// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The console as the server sees it.

use core::fmt;
use core::mem::ManuallyDrop;
use core::net::{Ipv4Addr, SocketAddrV4};
use core::time::Duration;

use ctru_services::fs::{
    ArchiveId, Attributes, File, Fs, MediaType, OpenArchive, OpenFlags, Path, ProgramInfo,
    WriteFlags,
};
use ctru_services::soc::{
    AddressFamily, Error, Linger, MessageFlags, PollEvents, PollFd, Protocol, SOL_SOCKET, Soc,
    Socket, SocketOption, SocketType,
};
use ctru_sys::os;
use ctru_sys::svc::{
    self, DebugEventInfo, DebugFlags, DebugThreadParameter, MemoryRegion, ResetType, ThreadContext,
    ThreadContextFlags, WAIT_FOREVER,
};
use ctru_sys::{Handle, Horizon, RawHandle, Result, ResultCode};
use luma_abi::svc::{HandleInfo, KernelState, ProcessInfo, SystemInfo, system_info_type};
use luma_gdb_core::{
    HandleDescription, Launch, MemoryUsage, Platform, Ready, Registers, SocketError, Version,
};
use luma_menu::memory::{MemoryMap, process_name};
use luma_menu::network::{self, Network};
use luma_menu::{sleep, system};

use crate::system_memory;

const FAILED: ResultCode = ResultCode(-1);

type SocketResult<T> = core::result::Result<T, SocketError>;

/// Each thread has its own one, because a request to a service blocks the others with the same
/// session.
pub struct Console {
    network: Result<Network>,
}

impl Console {
    pub fn open() -> Self {
        Self {
            network: Network::open(),
        }
    }

    pub const fn without_network() -> Self {
        Self {
            network: Err(FAILED),
        }
    }

    /// Returns why there are no sockets.
    pub fn check_network(&self) -> Result {
        self.network.as_ref().map(drop).map_err(|&code| code)
    }

    fn soc(&self) -> SocketResult<&Soc<Horizon>> {
        match &self.network {
            Ok(network) => Ok(network.soc()),
            Err(code) => Err(SocketError::Service(*code)),
        }
    }

    /// The server closes its sockets itself.
    fn socket(&self, id: i32) -> SocketResult<ManuallyDrop<Socket<'_, Horizon>>> {
        Ok(ManuallyDrop::new(Socket::from_id(self.soc()?, id)))
    }
}

fn socket_error(error: Error) -> SocketError {
    if network::is_service_error(error) {
        SocketError::Service(network::socket_code(error))
    } else {
        SocketError::Call
    }
}

fn nanoseconds(duration: Duration) -> i64 {
    duration.as_nanos() as i64
}

/// Changes something in the kernel extension that takes only values.
#[allow(unsafe_code)]
#[inline(never)]
fn set_kernel_state(state: KernelState, parameters: [u32; 3]) {
    // SAFETY: the callers only use states without addresses of this process.
    let _ = unsafe { luma_svc::set_kernel_state(state, parameters) };
}

fn cfw_info(parameter: SystemInfo) -> u32 {
    system::info(parameter) as u32
}

/// Register of the MMU.
fn mmu_info(parameter: u32) -> u32 {
    svc::system_info(system_info_type::MMU, parameter as i32).unwrap_or(0) as u32
}

impl Platform for Console {
    type Handle = Handle;
    type Socket = i32;
    type File = File<Horizon>;

    fn raw(handle: &Handle) -> RawHandle {
        handle.raw()
    }

    fn create_event(&self, sticky: bool) -> Result<Handle> {
        svc::create_event(if sticky {
            ResetType::Sticky
        } else {
            ResetType::OneShot
        })
    }

    fn signal(&self, event: &Handle) {
        let _ = svc::signal_event(event.raw());
    }

    #[inline(never)]
    fn clear(&self, event: &Handle) {
        let _ = svc::clear_event(event.raw());
    }

    fn wait(&self, objects: &[RawHandle], timeout: Option<Duration>) -> Option<usize> {
        let timeout = timeout.map_or(WAIT_FOREVER, nanoseconds);
        // A timeout is a success code too.
        let (index, code) = svc::wait_synchronization_n(objects, false, timeout);
        (code.0 == 0).then_some(index as usize)
    }

    fn sleep(&self, duration: Duration) {
        svc::sleep_thread(nanoseconds(duration));
    }

    fn termination(&self) -> RawHandle {
        system::get().termination_event()
    }

    fn wait_until_open(&self) -> bool {
        sleep::wait_until_open()
    }

    fn is_connected(&self) -> bool {
        network::is_connected()
    }

    fn create_socket(&self) -> SocketResult<i32> {
        let socket = self
            .soc()?
            .socket(AddressFamily::INET, SocketType::STREAM, Protocol::IP);
        let socket = socket.map_err(socket_error)?;
        Ok(ManuallyDrop::new(socket).id())
    }

    fn listen(&self, socket: i32, port: u16) -> SocketResult<()> {
        let address = self.soc()?.host_id().map_err(SocketError::Service)?;
        let socket = self.socket(socket)?;
        socket
            .bind(SocketAddrV4::new(address, port))
            .and_then(|()| socket.listen(2))
            .map_err(socket_error)
    }

    fn accept(&self, socket: i32) -> SocketResult<(i32, Ipv4Addr)> {
        let socket = self.socket(socket)?;
        let (client, address) = socket.accept().map_err(socket_error)?;
        let address = address
            .ipv4()
            .map_or(Ipv4Addr::UNSPECIFIED, |address| *address.ip());
        Ok((ManuallyDrop::new(client).id(), address))
    }

    fn poll(&self, sockets: &[Option<i32>], timeout: Duration) -> SocketResult<Ready> {
        const SOCKETS: usize = 8;

        let mut sent = [PollFd::new(-1, PollEvents::POLLIN); SOCKETS];
        let mut count = 0;
        for &socket in sockets.iter().flatten() {
            sent[count].id = socket;
            count += 1;
        }
        let mut received = [PollFd::new(-1, PollEvents::empty()); SOCKETS];
        self.soc()?
            .poll_into(
                &sent[..count],
                &mut received[..count],
                timeout.as_millis() as i32,
            )
            .map_err(socket_error)?;

        let broken = PollEvents::POLLHUP | PollEvents::POLLERR | PollEvents::POLLNVAL;
        let mut received = received.iter();
        let mut ready = Ready::default();
        for (index, socket) in sockets.iter().enumerate() {
            if socket.is_some()
                && let Some(PollFd { returned, .. }) = received.next()
            {
                ready.readable |= u32::from(returned.contains(PollEvents::POLLIN)) << index;
                ready.broken |= u32::from(returned.intersects(broken)) << index;
            }
        }
        Ok(ready)
    }

    fn peek(&self, socket: i32, buffer: &mut [u8]) -> SocketResult<usize> {
        self.socket(socket)?
            .receive(buffer, MessageFlags::MSG_PEEK)
            .map_err(socket_error)
    }

    fn receive(&self, socket: i32, buffer: &mut [u8]) -> SocketResult<usize> {
        self.socket(socket)?
            .receive(buffer, MessageFlags::empty())
            .map_err(socket_error)
    }

    fn send(&self, socket: i32, data: &[u8]) -> SocketResult<usize> {
        self.socket(socket)?
            .send(data, MessageFlags::empty())
            .map_err(socket_error)
    }

    fn close(&self, socket: i32) {
        if let Ok(socket) = self.socket(socket) {
            drop(ManuallyDrop::into_inner(socket));
        }
    }

    fn abort(&self, socket: i32) {
        if let Ok(socket) = self.socket(socket) {
            let linger = Linger { on: 1, seconds: 0 };
            let _ = socket.set_option(SOL_SOCKET, SocketOption::SO_LINGER.0, &[linger]);
            drop(ManuallyDrop::into_inner(socket));
        }
    }

    fn debug_process(&self, process: u32) -> Result<Handle> {
        svc::debug_active_process(process)
    }

    #[doc(alias = "PMDBG_LaunchTitleDebug")]
    fn launch(&self, launch: &Launch) -> Result<Handle> {
        let program = ProgramInfo {
            program_id: launch.title_id,
            media_type: MediaType(launch.media_type),
            padding: [0; 7],
        };
        let pm = &system::get().pm_dbg;
        pm.launch_title_debug(&program, launch.flags)
    }

    #[doc(alias = "PMDBG_DebugNextApplicationByForce")]
    fn debug_next_application(&self, debug: bool) -> Result {
        system::get().pm_dbg.debug_next_application(debug)
    }

    #[doc(alias = "PMDBG_RunQueuedProcess")]
    fn waiting_application(&self) -> Option<Handle> {
        system::get().pm_dbg.run_queued_process().ok()
    }

    fn next_event(&self, debug: &Handle) -> Result<DebugEventInfo> {
        svc::process_debug_event(debug.raw())
    }

    fn continue_event(&self, debug: &Handle, flags: DebugFlags) -> Result {
        svc::continue_debug_event(debug.raw(), flags)
    }

    fn break_process(&self, debug: &Handle) -> Result {
        svc::break_debug_process(debug.raw())
    }

    fn terminate_process(&self, debug: &Handle) {
        let _ = svc::terminate_debug_process(debug.raw());
    }

    fn thread_registers(
        &self,
        debug: &Handle,
        thread: u32,
        flags: ThreadContextFlags,
        registers: &mut Registers,
    ) -> Result {
        read_context(
            &svc::debug_thread_context(debug.raw(), thread, flags)?,
            registers,
        );
        Ok(())
    }

    fn set_thread_registers(
        &self,
        debug: &Handle,
        thread: u32,
        registers: &Registers,
        flags: ThreadContextFlags,
    ) -> Result {
        svc::set_debug_thread_context(debug.raw(), thread, &thread_context(registers), flags)
    }

    fn thread_parameter(
        &self,
        debug: &Handle,
        thread: u32,
        parameter: DebugThreadParameter,
    ) -> Result<u32> {
        svc::debug_thread_parameter(debug.raw(), thread, parameter).map(|(_, value)| value)
    }

    fn read_memory(&self, debug: &Handle, address: u32, buffer: &mut [u8]) -> Result {
        svc::read_process_memory(debug.raw(), address, buffer)
    }

    fn write_memory(&self, debug: &Handle, address: u32, data: &[u8]) -> Result {
        svc::write_process_memory(debug.raw(), address, data)
    }

    fn context_id(&self, debug: &Handle) -> Result<u32> {
        luma_svc::handle_info(debug.raw(), HandleInfo::ContextId).map(|id| id as u32)
    }

    fn enable_watchpoints(&self) {
        set_kernel_state(KernelState::EnableMonitorModeDebugging, [0; 3]);
    }

    fn set_watchpoint(&self, index: usize, address: u32, control: u32, context_id: u32) {
        let state = if index == 0 {
            KernelState::SetWatchpoint0
        } else {
            KernelState::SetWatchpoint1
        };
        set_kernel_state(state, [address, control, context_id]);
    }

    fn disable_watchpoint(&self, index: usize) {
        set_kernel_state(KernelState::DisableWatchpoint, [index as u32, 0, 0]);
    }

    #[allow(unsafe_code)]
    fn set_syscall_mask(&self, process: u32, mask: Option<&[u32; 8]>) -> Result {
        let address = mask.map_or(0, |mask| mask.as_ptr().expose_provenance() as u32);
        let parameters = [process, mask.is_some().into(), address];
        // SAFETY: the kernel copies the mask, which has the 256 bits that it expects.
        unsafe { luma_svc::set_kernel_state(KernelState::SetSyscallDebugEventMask, parameters) }
    }

    fn process_address_limit(&self) -> u32 {
        1u32.checked_shl(32 - self.table_control()).unwrap_or(0)
    }

    fn read_system_memory(&self, address: u32, buffer: &mut [u8]) -> bool {
        system_memory::read(address, buffer)
    }

    fn write_system_memory(&self, address: u32, data: &[u8]) -> bool {
        system_memory::write(address, data)
    }

    fn physical_address(&self, address: u32) -> Option<u32> {
        luma_svc::physical_address(address, false)
    }

    fn flush_caches(&self) {
        luma_svc::flush_data_cache();
        luma_svc::invalidate_instruction_cache();
    }

    fn open_process(&self, process: u32) -> Result<Handle> {
        svc::open_process(process)
    }

    fn processes(&self, ids: &mut [u32]) -> usize {
        svc::process_list(ids).map_or(0, |count| count.min(ids.len()))
    }

    fn process_name(&self, process: &Handle) -> [u8; 8] {
        process_name(process.raw()).unwrap_or_default()
    }

    fn thread_priority(&self, process: &Handle, thread: u32) -> Option<i32> {
        let thread = svc::open_thread(process.raw(), thread).ok()?;
        svc::thread_priority(thread.raw()).ok()
    }

    fn physical_address_in(&self, process: &Handle, address: u32) -> Result<u32> {
        luma_svc::physical_address_in(process.raw(), address)
    }

    fn copy_handle(&self, process: &Handle, handle: u32) -> Result<Handle> {
        let own = RawHandle::CURRENT_PROCESS;
        let copy = luma_svc::copy_handle(own, RawHandle(handle), process.raw())?;
        Ok(Handle::new(Horizon, copy))
    }

    fn describe_handle(&self, handle: &Handle) -> HandleDescription {
        /// Class token of `KProcess`.
        const PROCESS: i64 = 0xC5;
        /// Type of [`svc::handle_info`] for the number of references.
        const REFERENCES: u32 = 1;

        let raw = handle.raw();
        let (address, class) = luma_svc::translate_handle(raw).unwrap_or_default();
        let is_process = luma_svc::handle_info(raw, HandleInfo::ClassToken) == Ok(PROCESS);
        let owner = luma_svc::handle_info(raw, HandleInfo::Owner);
        let mut description = HandleDescription {
            address,
            class,
            references: (svc::handle_info(raw, REFERENCES).unwrap_or(1) as u32).wrapping_sub(1),
            service: self.service_name(handle),
            process: None,
            owner: None,
        };
        if is_process {
            description.process = Some(self.process_name(handle));
        }
        if let Ok(owner) = owner {
            let owner = Handle::new(Horizon, RawHandle(owner as u32));
            description.owner = Some(self.process_name(&owner));
        }
        description
    }

    fn service_name(&self, session: &Handle) -> [u8; 12] {
        luma_svc::service_name(session.raw()).unwrap_or_default()
    }

    // The list takes a lot of the stack, which the caller needs for its reply.
    #[inline(never)]
    #[allow(unsafe_code)]
    fn process_handles(
        &self,
        process: &Handle,
        class_token: u32,
        handles: &mut [u32; 0x100],
    ) -> Result<usize> {
        /// Type of [`svc::process_info`] for the number of open handles.
        const OPEN_HANDLES: u32 = 4;
        /// Twice as many as programs usually may have.
        const CAPACITY: usize = 0x400;

        let mut all = [RawHandle(0); CAPACITY];
        let count = svc::process_info(process.raw(), OPEN_HANDLES)?;
        if !(0..=CAPACITY as i64 / 2).contains(&count) {
            return Err(FAILED);
        }
        let class_token = (class_token != 0).then_some(class_token);
        // SAFETY: there is room for twice as many handles as the process has.
        let count = unsafe { luma_svc::process_handles(process.raw(), class_token, &mut all) }?;
        for (handle, raw) in handles.iter_mut().zip(&all) {
            *handle = raw.0;
        }
        Ok(count)
    }

    fn write_memory_map(
        &self,
        process: &Handle,
        size: usize,
        out: &mut dyn fmt::Write,
    ) -> fmt::Result {
        let process = process.raw();
        write!(out, "{}", MemoryMap { process, size })
    }

    fn table_control(&self) -> u32 {
        mmu_info(0)
    }

    fn process_table(&self, process: &Handle) -> u32 {
        let table = luma_svc::process_info(process.raw(), ProcessInfo::TranslationTableBase);
        table.unwrap_or(0) as u32
    }

    fn kernel_table(&self, core: u32) -> u32 {
        mmu_info(1 + core)
    }

    fn cores(&self) -> u32 {
        if system::get().is_new_3ds { 4 } else { 2 }
    }

    fn version(&self) -> Version {
        let [_, build, minor, major] = cfw_info(SystemInfo::VERSION).to_le_bytes();
        Version {
            major,
            minor,
            build,
            commit: cfw_info(SystemInfo::COMMIT_HASH),
            is_release: cfw_info(SystemInfo::IS_RELEASE) != 0,
        }
    }

    fn memory_usage(&self) -> [MemoryUsage; 3] {
        [
            MemoryRegion::Application,
            MemoryRegion::System,
            MemoryRegion::Base,
        ]
        .map(|region| MemoryUsage {
            used: os::memory_region_used(region).unwrap_or(0),
            size: os::memory_region_size(region),
        })
    }

    fn create_file(&self, path: &[u16]) -> Result {
        const EXISTS: ResultCode = ResultCode(0x0820_44BE);

        let (fs, archive) = sd_card()?;
        let (archive, path) = (archive.raw(), utf16(path)?);
        // The code of the service for this may be one that counts as a success.
        if fs
            .open_file(archive, path, OpenFlags::READ, Attributes::empty())
            .is_ok()
        {
            return Err(EXISTS);
        }
        fs.create_file(archive, path, Attributes::empty(), 0)
    }

    fn open_file(&self, path: &[u16], flags: OpenFlags) -> Result<File<Horizon>> {
        let (fs, archive) = sd_card()?;
        fs.open_file(archive.raw(), utf16(path)?, flags, Attributes::empty())
    }

    fn open_directory(&self, path: &[u16]) -> Result {
        let (fs, archive) = sd_card()?;
        fs.open_directory(archive.raw(), utf16(path)?).map(drop)
    }

    fn delete_file(&self, path: &[u16]) -> Result {
        let (fs, archive) = sd_card()?;
        fs.delete_file(archive.raw(), utf16(path)?)
    }

    fn file_size(&self, file: &File<Horizon>) -> Result<u64> {
        file.size()
    }

    fn set_file_size(&self, file: &File<Horizon>, size: u64) -> Result {
        file.set_size(size)
    }

    fn read_file(&self, file: &File<Horizon>, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        file.read(offset, buffer).map(|size| size as usize)
    }

    fn write_file(&self, file: &File<Horizon>, offset: u64, data: &[u8]) -> Result<usize> {
        let size = file.write(offset, data, WriteFlags::empty())?;
        Ok(size as usize)
    }

    fn close_file(&self, file: File<Horizon>) -> Result {
        file.close()
    }
}

#[inline(never)]
fn sd_card() -> Result<(&'static Fs<Horizon>, OpenArchive<'static, Horizon>)> {
    let fs = &system::get().fs;
    Ok((fs, fs.open_archive(ArchiveId::SDMC, Path::EMPTY)?))
}

fn utf16(path: &[u16]) -> Result<Path<'_>> {
    Path::utf16(path).ok_or(FAILED)
}

/// Number of the first floating point register, after the ones of the processor.
const S0: usize = 17;

fn read_context(context: &ThreadContext, registers: &mut Registers) {
    let ThreadContext { cpu, fpu } = context;
    registers[..13].copy_from_slice(&cpu.r);
    registers[13] = cpu.sp;
    registers[14] = cpu.lr;
    registers[15] = cpu.pc;
    registers[16] = cpu.cpsr;
    for (register, value) in registers[S0..].iter_mut().zip(&fpu.s) {
        *register = value.to_bits();
    }
    registers[49] = fpu.fpscr;
    registers[50] = fpu.fpexc;
}

fn thread_context(registers: &Registers) -> ThreadContext {
    let mut context = ThreadContext::default();
    let ThreadContext { cpu, fpu } = &mut context;
    cpu.r.copy_from_slice(&registers[..13]);
    cpu.sp = registers[13];
    cpu.lr = registers[14];
    cpu.pc = registers[15];
    cpu.cpsr = registers[16];
    for (value, register) in fpu.s.iter_mut().zip(&registers[S0..]) {
        *value = f32::from_bits(*register);
    }
    fpu.fpscr = registers[49];
    fpu.fpexc = registers[50];
    context
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_have_the_order_of_the_packets() {
        // Some of these are NaNs with a payload, which has to survive.
        let values: Registers = core::array::from_fn(|index| 0x7F80_0100 + index as u32);
        let context = thread_context(&values);
        assert_eq!(context.cpu.r[12], values[12]);
        assert_eq!(context.cpu.pc, values[15]);
        assert_eq!(context.cpu.cpsr, values[16]);
        assert_eq!(context.fpu.s[31].to_bits(), values[48]);
        assert_eq!(context.fpu.fpexc, values[50]);
        let mut registers = [0; _];
        read_context(&context, &mut registers);
        assert_eq!(registers, values);
    }
}
