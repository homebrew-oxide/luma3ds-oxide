// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Commands that the user enters after `monitor`.

use ctru_sys::ResultCode;
use ctru_sys::svc::ThreadContextFlags;

use crate::breakpoints::{ARM_BREAKPOINT, THUMB_BREAKPOINT};
use crate::context::Session;
use crate::packet::{CONTENT_SIZE, Packet, Reply};
use crate::platform::Platform;
use crate::query::{Command, find};
use crate::registers::{CPSR, IS_THUMB, NO_REGISTERS, PC, R0, R12};
use crate::request::{Base, Request, is_space};
use crate::{Errno, HandleDescription};

const INVALID_PROCESS: &str = "Invalid process (wtf?)\n";
const INVALID_HANDLE: &str = "Invalid handle.\n";
const INVALID_THREAD: &str = "Invalid or running thread.\n";

/// Room for all handles that a process can have.
const HANDLES: usize = 0x100;

/// Offset of the command buffer in the thread local storage.
const COMMAND_BUFFER: u32 = 0x80;

/// The supervisor call with this number sends a request to a service.
const SEND_SYNC_REQUEST: u32 = 0x32;
const ARM_CALL: u32 = 0xef00_0000;
const THUMB_CALL: u32 = 0xdf00;
/// Calls with this number take the real one from r12.
const INDIRECT_CALL: u32 = 0xfe;

/// Reads one number, with nothing but spaces after it.
/// Reads the only argument of a command.
fn single_number(request: Request<'_>) -> Option<u32> {
    let (value, len) = request.number(Base::Any, u32::MAX.into())?;
    let mut rest = request.text()[len..].iter();
    let is_valid = !request.is_empty() && rest.all(|&byte| is_space(byte));
    is_valid.then_some(value as u32)
}

impl<'s, P: Platform> Session<'s, P> {
    const MONITOR: [(&'static str, Command<'s, P>); 10] = [
        ("convertvatopa", Self::convert_address),
        ("syncrequestinfo", Self::show_sync_request),
        ("translatehandle", Self::show_handle),
        ("listallhandles", Self::list_handles),
        ("getmmuconfig", Self::show_tables),
        ("getmemregions", |session, _| session.show_memory_map()),
        ("flushcaches", Self::flush_caches),
        ("toggleextmemaccess", |session, _| {
            session.toggle_system_memory()
        }),
        ("catchsvc", Self::catch_syscalls),
        ("getthreadpriority", |session, _| session.show_priority()),
    ];

    /// `qRcmd` runs a command. Its text comes as hexadecimal digits.
    #[doc(alias = "GDB_HandleQueryRcmd")]
    pub fn query_command(&mut self, request: Request<'_>) -> Reply {
        let digits = request.text();
        let size = digits.len() / 2;
        // There is always a zero after the command.
        let mut command = [0; CONTENT_SIZE / 2 + 1];
        if digits.is_empty()
            || !digits.len().is_multiple_of(2)
            || request.decode_hex(&mut command[..size]) != size
        {
            return Err(Errno::Malformed);
        }
        let command = Request::new(&command);
        let (name, rest) = command.split(b" \t\n\x0b\x0c\r");
        let mut arguments = rest.unwrap_or(command.skip(name.len()));
        while is_space(arguments.at(0)) {
            arguments = arguments.skip(1);
        }
        match find(&Self::MONITOR, name) {
            Some(command) => command(self, arguments),
            None => self.show("Unrecognized command.\n"),
        }
    }

    /// Shows text to the user.
    fn show(&mut self, text: &str) -> Reply {
        self.reply_hex(b"", text.as_bytes())
    }

    /// Shows why a command does not work.
    #[inline(never)]
    fn fail(&mut self, text: &str) -> Errno {
        self.show(text).err().unwrap_or(Errno::Answered)
    }

    #[inline(never)]
    fn open_process(&mut self) -> Result<P::Handle, Errno> {
        let process = self.platform.open_process(self.process);
        process.map_err(|_| self.fail(INVALID_PROCESS))
    }

    fn reply_code(&mut self, code: ResultCode) -> Reply {
        self.reply_output(format_args!("An error occured: {:08X}\n", code.0))
    }

    #[doc(alias = "GDB_HandleRemoteCommandConvertVAToPA")]
    fn convert_address(&mut self, arguments: Request<'_>) -> Reply {
        /// From here on, all processes see the same.
        const SYSTEM: u32 = 0x4000_0000;
        /// Lets the kernel cache what it reads from there.
        const MIRROR: u32 = 1 << 31;

        let number = arguments.number(Base::Any, u32::MAX.into());
        let number = number.filter(|_| !arguments.is_empty());
        let (address, _) = number.ok_or(Errno::Malformed)?;
        let address = address as u32;
        let physical = if address >= SYSTEM {
            self.platform.physical_address(address).unwrap_or(0)
        } else {
            let process = self.open_process()?;
            match self.platform.physical_address_in(&process, address) {
                Ok(physical) => physical,
                Err(code) => return self.reply_code(code),
            }
        };
        let mirror = physical | MIRROR;
        self.reply_output(format_args!(
            "va: 0x{address:08X}, pa: 0x{physical:08X}, b31: 0x{mirror:08X}\n"
        ))
    }

    /// Tells which service the selected thread waits for.
    #[doc(alias = "GDB_HandleRemoteCommandSyncRequestInfo")]
    fn show_sync_request(&mut self, arguments: Request<'_>) -> Reply {
        if !arguments.is_empty() {
            return Err(Errno::Malformed);
        }
        let thread = self.select_thread();
        if thread == 0 {
            return self.show("Cannot run this command without a selected thread.\n");
        }
        let process = self.open_process()?;
        let mut registers = NO_REGISTERS;
        let request = self
            .read_thread(thread, ThreadContextFlags::CPU_REGS, &mut registers)
            .ok()
            .and_then(|()| self.threads.local_storage(thread))
            .map(|address| address.wrapping_add(COMMAND_BUFFER))
            .and_then(|address| Some((address, self.read_word(address, 4)?)));
        let (address, header) = request.ok_or_else(|| self.fail(INVALID_THREAD))?;

        let is_thumb = registers[CPSR] & IS_THUMB != 0;
        let (size, breakpoint, call) = if is_thumb {
            (2, THUMB_BREAKPOINT, THUMB_CALL)
        } else {
            (4, ARM_BREAKPOINT, ARM_CALL)
        };
        let mut instruction = self.read_word(registers[PC], size);
        if instruction == Some(breakpoint) {
            instruction = self.breakpoints.instruction(registers[PC]).or(instruction);
        }
        let is_request = instruction == Some(call | SEND_SYNC_REQUEST)
            || (instruction == Some(call | INDIRECT_CALL) && registers[R12] == SEND_SYNC_REQUEST);
        if !is_request {
            return self.show(
                "The selected thread is not currently performing a sync request (svc 0x32).\n",
            );
        }
        let session = self.copy_handle(&process, registers[R0])?;
        let name = self.platform.service_name(&session);
        self.packet
            .start_output()
            .push_name(&name)
            .format(format_args!(" 0x{header:x}, 0x{address:08x}\n"));
        self.send_packet()
    }

    #[inline(never)]
    fn copy_handle(&mut self, process: &P::Handle, handle: u32) -> Result<P::Handle, Errno> {
        let copy = self.platform.copy_handle(process, handle);
        copy.map_err(|_| self.fail(INVALID_HANDLE))
    }

    #[inline(never)]
    fn read_word(&self, address: u32, size: usize) -> Option<u32> {
        let mut bytes = [0; 4];
        let debug = self.debug().ok()?;
        self.platform
            .read_memory(debug, address, &mut bytes[..size])
            .ok()?;
        Some(u32::from_le_bytes(bytes))
    }

    #[doc(alias = "GDB_HandleRemoteCommandTranslateHandle")]
    fn show_handle(&mut self, arguments: Request<'_>) -> Reply {
        let handle = single_number(arguments).ok_or(Errno::Malformed)?;
        let process = self.open_process()?;
        let handle = self.copy_handle(&process, handle)?;
        let description = self.platform.describe_handle(&handle);
        push_handle(self.packet.start_output(), &description);
        self.send_packet()
    }

    #[doc(alias = "GDB_HandleRemoteCommandListAllHandles")]
    fn list_handles(&mut self, arguments: Request<'_>) -> Reply {
        /// The original ends the list here.
        const LAST_START: usize = 512 - 20;

        let class_token = if arguments.is_empty() {
            0
        } else {
            single_number(arguments).ok_or(Errno::Malformed)?
        };
        let process = self.open_process()?;
        let mut handles = [0; HANDLES];
        let count = self
            .platform
            .process_handles(&process, class_token, &mut handles);
        let count = match count {
            Ok(0) => return self.show("Process has no handles ?\n"),
            Ok(count) => count,
            Err(code) => return self.reply_code(code),
        };
        let mut packet = self.packet.start_output();
        packet = packet.format(format_args!("Found {count} handles.\n"));
        for (index, handle) in handles.iter().take(count).enumerate() {
            if packet.output_len() >= LAST_START {
                break;
            }
            let separator = if index % 8 == 0 { "" } else { ", " };
            packet = packet.format(format_args!("{separator}0x{handle:08X}"));
            if index % 8 == 7 {
                packet = packet.push_text(b"\n");
            }
        }
        self.send_packet()
    }

    #[doc(alias = "GDB_HandleRemoteCommandGetMmuConfig")]
    fn show_tables(&mut self, arguments: Request<'_>) -> Reply {
        if !arguments.is_empty() {
            return Err(Errno::Malformed);
        }
        let platform = self.platform;
        let process = self.open_process()?;
        let mut packet = self.packet.start_output().format(format_args!(
            "TTBCR = {}\nTTBR0 = 0x{:08x}\nTTBR1 =",
            platform.table_control(),
            platform.process_table(&process)
        ));
        for core in 0..platform.cores() {
            let separator = if core == 0 { "" } else { " /" };
            let table = platform.kernel_table(core);
            packet = packet.format(format_args!("{separator} 0x{table:08x}"));
        }
        packet.push_text(b"\n");
        self.send_packet()
    }

    #[doc(alias = "GDB_HandleRemoteCommandGetMemRegions")]
    fn show_memory_map(&mut self) -> Reply {
        let platform = self.platform;
        let process = self.open_process()?;
        let packet = self.packet.start_output();
        platform.write_memory_map(&process, CONTENT_SIZE / 2, packet)?;
        self.send_packet()
    }

    #[doc(alias = "GDB_HandleRemoteCommandFlushCaches")]
    fn flush_caches(&mut self, arguments: Request<'_>) -> Reply {
        if !arguments.is_empty() {
            return Err(Errno::Malformed);
        }
        self.platform.flush_caches();
        self.reply_ok()
    }

    #[doc(alias = "GDB_HandleRemoteCommandToggleExternalMemoryAccess")]
    fn toggle_system_memory(&mut self) -> Reply {
        self.has_system_memory = !self.has_system_memory;
        self.show(if self.has_system_memory {
            "External memory access enabled successfully.\n"
        } else {
            "External memory access disabled successfully.\n"
        })
    }

    #[doc(alias = "GDB_HandleRemoteCommandGetThreadPriority")]
    fn show_priority(&mut self) -> Reply {
        let thread = self.selected_thread as i32;
        let priority = self.thread_priority(self.selected_thread);
        self.reply_output(format_args!(
            "Thread ({thread}) priority: 0x{priority:02X}\n"
        ))
    }

    /// Selects the supervisor calls that the process stops at: `0` for none, `1` for all, or a
    /// list after `1`. `QCatchSyscalls` does the same.
    #[doc(alias("GDB_HandleQueryCatchSyscalls", "GDB_HandleRemoteCommandCatchSvc"))]
    pub fn catch_syscalls(&mut self, request: Request<'_>) -> Reply {
        let mask = match (request.at(0), request.at(1)) {
            (b'0', _) => None,
            (b'1', b';') => Some(parse_syscalls(request.skip(2))?),
            (b'1', _) => Some([u32::MAX; 8]),
            _ => return Err(Errno::Malformed),
        };
        self.platform
            .set_syscall_mask(self.process, mask.as_ref())
            .map_err(|_| Errno::NotPermitted)?;
        self.reply_ok()
    }
}

fn parse_syscalls(mut request: Request<'_>) -> Result<[u32; 8], Errno> {
    /// Calls from here on are for debuggers.
    const END: u32 = 0xfe;

    let mut mask = [0; 8];
    loop {
        let ([call], rest) = request.hex(b";")?;
        if call < END {
            mask[(call / 32) as usize] |= 1 << (31 - call % 32);
        }
        if rest.is_empty() {
            return Ok(mask);
        }
        request = rest.skip(1);
    }
}

fn push_handle(packet: &mut Packet, handle: &HandleDescription) {
    let references = handle.references;
    let plural = if references == 1 { "" } else { "s" };

    let mut packet = packet
        .push_text(b"(")
        .push_name(&handle.class)
        .format(format_args!(" *)0x{:08x} /* ", handle.address));
    let mut owner = None;
    if handle.service[0] != 0 {
        packet = packet.push_name(&handle.service).push_text(b" handle, ");
    } else if let Some(name) = &handle.process {
        packet = packet
            .push_text(b"process: ")
            .push_name(name)
            .push_text(b", ");
    } else {
        owner = handle.owner.as_ref();
    }
    packet = packet.format(format_args!("{references} reference{plural}"));
    if let Some(name) = owner {
        packet = packet.push_text(b" owner: ").push_name(name);
    }
    packet.push_text(b" */\n");
}
