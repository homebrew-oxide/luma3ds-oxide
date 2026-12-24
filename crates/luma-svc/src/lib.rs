// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Supervisor calls that the kernel extension of Luma3DS adds.
//!
//! They only exist while Luma3DS runs. `luma_abi::svc` has the numbers and constants.
#![no_std]

mod call;

use core::ffi::CStr;

use ctru_sys::svc::{self, MemoryOperation, Permission};
use ctru_sys::{Handle, Horizon, RawHandle, Result, ResultCode};
use luma_abi::svc::{
    HandleInfo, KernelState, MAP_PROCESS_MEMORY_EX_MAGIC, MapFlags, New3dsInfo, ProcessInfo,
    ProcessOperation, ServiceOperation, SystemInfo, THREAD_INFO_LOCAL_STORAGE, number,
    system_info_type,
};

use call::{checked, raw};

const fn own(raw: u32) -> Handle {
    Handle::new(Horizon, RawHandle(raw))
}

/// Runs `function` in supervisor mode with the interrupts on.
///
/// # Safety
///
/// `function` runs with kernel rights and on the kernel stack.
#[doc(alias = "svcCustomBackdoor")]
pub unsafe fn run_in_kernel(
    function: unsafe extern "C" fn(u32, u32, u32) -> u32,
    [a, b, c]: [u32; 3],
) -> u32 {
    let function = (function as *const ()).addr() as u32;
    // SAFETY: forwarded to the caller.
    let registers = unsafe { raw::<{ number::CUSTOM_BACKDOOR }>([function, a, b, c, 0, 0]) };
    registers[0]
}

/// Physical address of `address` in the current process, if it is mapped there and, with
/// `writable`, the kernel can write to it.
#[doc(alias = "svcConvertVAToPA")]
pub fn physical_address(address: u32, writable: bool) -> Option<u32> {
    // SAFETY: the kernel only looks at the address.
    let registers =
        unsafe { raw::<{ number::CONVERT_VA_TO_PA }>([address, writable.into(), 0, 0, 0, 0]) };
    (registers[0] != 0).then_some(registers[0])
}

/// Writes back and drops a range of the data cache, with the L2 cache.
///
/// # Safety
///
/// The range must be mapped.
#[doc(alias = "svcFlushDataCacheRange")]
pub unsafe fn flush_data_cache_range(address: u32, size: u32) {
    // SAFETY: forwarded to the caller.
    unsafe { raw::<{ number::FLUSH_DATA_CACHE_RANGE }>([address, size, 0, 0, 0, 0]) };
}

/// Writes back and drops the data cache, with the L2 cache.
#[doc(alias = "svcFlushEntireDataCache")]
pub fn flush_data_cache() {
    // SAFETY: the call has no arguments and does not change what the memory holds.
    unsafe { raw::<{ number::FLUSH_ENTIRE_DATA_CACHE }>([0; 6]) };
}

/// Drops a range of the instruction cache.
///
/// # Safety
///
/// The range must be mapped.
#[doc(alias = "svcInvalidateInstructionCacheRange")]
pub unsafe fn invalidate_instruction_cache_range(address: u32, size: u32) {
    // SAFETY: forwarded to the caller.
    unsafe { raw::<{ number::INVALIDATE_INSTRUCTION_CACHE_RANGE }>([address, size, 0, 0, 0, 0]) };
}

/// Drops the instruction cache.
#[doc(alias = "svcInvalidateEntireInstructionCache")]
pub fn invalidate_instruction_cache() {
    // SAFETY: the call has no arguments and does not change what the memory holds.
    unsafe { raw::<{ number::INVALIDATE_ENTIRE_INSTRUCTION_CACHE }>([0; 6]) };
}

/// Maps `size` bytes at `source_address` of the process `source` to `address` of the process
/// `target`, readable and writable. The size is cut to whole pages.
///
/// # Safety
///
/// If `target` is the current process, nothing may expect the range to stay unmapped. The memory
/// is shared with `source`, so ordinary references to it are not allowed while that process runs.
#[doc(alias = "svcMapProcessMemoryEx")]
pub unsafe fn map_process_memory(
    target: RawHandle,
    address: u32,
    source: RawHandle,
    source_address: u32,
    size: u32,
    flags: MapFlags,
) -> Result {
    let args = [
        MAP_PROCESS_MEMORY_EX_MAGIC,
        address,
        source.0,
        source_address,
        size,
        flags.bits(),
    ];
    // SAFETY: forwarded to the caller.
    let result = unsafe { call::map_process_memory(args, target.0) };
    ResultCode(result as i32).ok().map(drop)
}

/// Unmaps what [`map_process_memory`] mapped.
///
/// # Safety
///
/// If `process` is the current process, nothing may use the range any more.
#[doc(alias = "svcUnmapProcessMemoryEx")]
pub unsafe fn unmap_process_memory(process: RawHandle, address: u32, size: u32) -> Result {
    let args = [process.0, address, size, 0, 0, 0];
    // SAFETY: forwarded to the caller.
    unsafe { checked::<{ number::UNMAP_PROCESS_MEMORY_EX }>(args) }.map(drop)
}

/// [`svc::control_memory`] with the choice to take the memory region of a loader. Returns the
/// address of the range.
///
/// # Safety
///
/// The affected range must not hold memory that Rust code still uses.
#[doc(alias = "svcControlMemoryEx")]
pub unsafe fn control_memory(
    operation: MemoryOperation,
    address0: u32,
    address1: u32,
    size: u32,
    permission: Permission,
    is_loader: bool,
) -> Result<u32> {
    let args = [
        operation.0,
        address0,
        address1,
        size,
        permission.bits(),
        is_loader.into(),
    ];
    // SAFETY: forwarded to the caller.
    unsafe { checked::<{ number::CONTROL_MEMORY_EX }>(args) }.map(|registers| registers[1])
}

/// Allocates or frees memory without the checks of the kernel. Memory from here must be freed
/// here.
///
/// # Safety
///
/// The affected range must not hold memory that Rust code still uses.
#[doc(alias("svcControlMemoryUnsafe", "svcFreeMemory"))]
pub unsafe fn control_memory_unchecked(
    operation: MemoryOperation,
    address: u32,
    size: u32,
    permission: Permission,
) -> Result {
    // The kernel would store the address again through the first argument.
    let args = [0, address, size, operation.0, permission.bits(), 0];
    // SAFETY: forwarded to the caller.
    unsafe { checked::<{ number::CONTROL_MEMORY_UNSAFE }>(args) }.map(drop)
}

/// Name of the service or port that `session` belongs to, with zero bytes at the end.
#[doc(alias("svcControlService", "SERVICEOP_GET_NAME"))]
pub fn service_name(session: RawHandle) -> Result<[u8; 12]> {
    let mut name = [0; 12];
    let address = name.as_mut_ptr().expose_provenance() as u32;
    let operation = ServiceOperation::GetName as u32;
    // SAFETY: the kernel writes at most 12 bytes to the buffer.
    unsafe { checked::<{ number::CONTROL_SERVICE }>([operation, address, session.0, 0, 0, 0]) }?;
    Ok(name)
}

/// Opens one more handle to a client session that another process has with the service or port
/// `name`.
#[doc(alias("svcControlService", "SERVICEOP_STEAL_CLIENT_SESSION"))]
pub fn steal_client_session(name: &CStr) -> Result<Handle> {
    let mut handle = 0u32;
    let output = (&raw mut handle).expose_provenance() as u32;
    let name = name.as_ptr().expose_provenance() as u32;
    let operation = ServiceOperation::StealClientSession as u32;
    // SAFETY: the kernel reads the name up to its zero and writes one word.
    unsafe { checked::<{ number::CONTROL_SERVICE }>([operation, output, name, 0, 0, 0]) }?;
    Ok(own(handle))
}

/// Gives the process `target` a handle to the object that `handle` names in the process `source`.
/// Returns the number of the new handle, which belongs to `target`.
#[doc(alias = "svcCopyHandle")]
pub fn copy_handle(target: RawHandle, handle: RawHandle, source: RawHandle) -> Result<RawHandle> {
    let args = [0, target.0, handle.0, source.0, 0, 0];
    // SAFETY: the call only takes values.
    let registers = unsafe { checked::<{ number::COPY_HANDLE }>(args) }?;
    Ok(RawHandle(registers[1]))
}

/// Kernel address and class name of the object behind a handle. The name ends with zero bytes.
#[doc(alias = "svcTranslateHandle")]
pub fn translate_handle(handle: RawHandle) -> Result<(u32, [u8; 32])> {
    let mut name = [0; 32];
    let address = name.as_mut_ptr().expose_provenance() as u32;
    let args = [0, address, handle.0, 0, 0, 0];
    // SAFETY: the longest class name of the kernel, KSynchronizationObject, fits.
    let registers = unsafe { checked::<{ number::TRANSLATE_HANDLE }>(args) }?;
    Ok((registers[1], name))
}

/// # Safety
///
/// The arguments must fit the operation.
unsafe fn control_process(
    process: RawHandle,
    operation: ProcessOperation,
    [a, b]: [u32; 2],
) -> Result<u32> {
    let args = [process.0, operation as u32, a, b, 0, 0];
    // SAFETY: forwarded to the caller.
    unsafe { checked::<{ number::CONTROL_PROCESS }>(args) }.map(|registers| registers[0])
}

/// Lists the handles of `process`, all of them or those with `class_token`. Returns how many there
/// are.
///
/// # Safety
///
/// The kernel does not know the size of `handles`. It must have room for every handle that the
/// process can have open.
#[doc(alias = "PROCESSOP_GET_ALL_HANDLES")]
pub unsafe fn process_handles(
    process: RawHandle,
    class_token: Option<u32>,
    handles: &mut [RawHandle],
) -> Result<usize> {
    let args = [
        handles.as_mut_ptr().expose_provenance() as u32,
        class_token.unwrap_or(0),
    ];
    // SAFETY: forwarded to the caller.
    unsafe { control_process(process, ProcessOperation::GetAllHandles, args) }
        .map(|count| count as usize)
}

/// Makes all memory of `process` readable, writable and executable.
#[doc(alias = "PROCESSOP_SET_MMU_TO_RWX")]
pub fn unprotect_process(process: RawHandle) -> Result {
    // SAFETY: the operation takes no arguments. Access that was fine before still is.
    unsafe { control_process(process, ProcessOperation::SetMmuToRwx, [0, 0]) }.map(drop)
}

/// Event that is signaled each time the memory layout of the current process changes.
#[doc(alias = "PROCESSOP_GET_ON_MEMORY_CHANGE_EVENT")]
pub fn memory_change_event() -> Result<Handle> {
    let mut handle = 0u32;
    let output = (&raw mut handle).expose_provenance() as u32;
    // SAFETY: the kernel writes one word.
    unsafe {
        control_process(
            RawHandle::CURRENT_PROCESS,
            ProcessOperation::GetOnMemoryChangeEvent,
            [output, 0],
        )
    }?;
    Ok(own(handle))
}

/// Has the kernel signal the event of [`KernelState::SetPluginEvent`] when `process` exits.
#[doc(alias = "PROCESSOP_SIGNAL_ON_EXIT")]
pub fn signal_on_exit(process: RawHandle) -> Result {
    // SAFETY: the operation takes no arguments.
    unsafe { control_process(process, ProcessOperation::SignalOnExit, [0, 0]) }.map(drop)
}

/// Physical address of `address` in `process`.
#[doc(alias = "PROCESSOP_GET_PA_FROM_VA")]
pub fn physical_address_in(process: RawHandle, address: u32) -> Result<u32> {
    let mut physical = 0u32;
    let output = (&raw mut physical).expose_provenance() as u32;
    let operation = ProcessOperation::GetPhysicalAddress;
    // SAFETY: the kernel writes one word.
    unsafe { control_process(process, operation, [output, address]) }?;
    Ok(physical)
}

/// Stops the threads of `process`, or lets them go on.
///
/// `filter` is the address of a function that gets each thread object of the kernel and returns
/// whether to include it. Zero stands for all threads.
///
/// # Safety
///
/// `filter` runs in supervisor mode with the scheduler locked. Stopped threads keep the locks that
/// they hold.
#[doc(alias = "PROCESSOP_SCHEDULE_THREADS")]
pub unsafe fn schedule_threads(process: RawHandle, stop: bool, filter: u32) -> Result {
    let args = [stop.into(), filter];
    // SAFETY: forwarded to the caller.
    unsafe { control_process(process, ProcessOperation::ScheduleThreads, args) }.map(drop)
}

/// Settings and state of Luma3DS.
#[doc(alias = "svcGetSystemInfo")]
pub fn system_info(parameter: SystemInfo) -> Result<i64> {
    svc::system_info(system_info_type::CFW, parameter.0 as i32)
}

/// Fails on an Old 3DS.
#[doc(alias = "svcGetSystemInfo")]
pub fn new_3ds_info(parameter: New3dsInfo) -> Result<i64> {
    svc::system_info(system_info_type::NEW_3DS, parameter as i32)
}

#[doc(alias = "svcGetProcessInfo")]
pub fn process_info(process: RawHandle, kind: ProcessInfo) -> Result<i64> {
    svc::process_info(process, kind as u32)
}

#[doc(alias = "svcGetHandleInfo")]
pub fn handle_info(handle: RawHandle, kind: HandleInfo) -> Result<i64> {
    svc::handle_info(handle, kind as u32)
}

/// Address of the thread local storage of a thread, in its process.
#[doc(alias = "svcGetThreadInfo")]
pub fn thread_local_storage(thread: RawHandle) -> Result<u32> {
    // SAFETY: the call only takes values. `ctru_sys` has no name for this type.
    unsafe { checked::<0x2c>([0, thread.0, THREAD_INFO_LOCAL_STORAGE, 0, 0, 0]) }
        .map(|registers| registers[1])
}

/// # Safety
///
/// The parameters must fit `kind`. Addresses among them must stay valid as [`KernelState`] says.
#[doc(alias = "svcKernelSetState")]
pub unsafe fn set_kernel_state(kind: KernelState, parameters: [u32; 3]) -> Result {
    // SAFETY: forwarded to the caller.
    unsafe { svc::kernel_set_state(kind as u32, parameters) }
}
