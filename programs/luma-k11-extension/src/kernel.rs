// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The official kernel: what the start code has found out about it, and its functions.

use core::cell::UnsafeCell;
use core::mem;

use luma_k11::KernelVersion;
use luma_k11::objects::{
    AutoObject, Event, FcramDescriptor, FcramLayout, HandleTable, LinkedList, MemoryInfo,
    ObjectMutex, RecursiveLock, Scheduler, Thread,
};
use luma_k11::process::ProcessLayout;
use luma_k11::result::ResultCode;
use luma_k11::symbols::Symbols;

/// Data that only the start code writes.
#[repr(transparent)]
pub struct BootData<T>(UnsafeCell<T>);

// SAFETY: `set` asks for the only access while it writes. After that nothing changes.
unsafe impl<T: Sync> Sync for BootData<T> {}

impl<T> BootData<T> {
    pub const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }

    pub fn get(&self) -> &T {
        // SAFETY: nothing writes any more, see `set`.
        unsafe { &*self.0.get() }
    }

    /// # Safety
    ///
    /// Only the start code may call this, while no other core and no reference uses the data.
    pub unsafe fn set(&self, value: T) {
        // SAFETY: forwarded to the caller.
        unsafe { *self.0.get() = value };
    }

    /// # Safety
    ///
    /// As for [`Self::set`].
    pub unsafe fn as_ptr(&self) -> *mut T {
        self.0.get()
    }
}

/// What is known as soon as the kernel sets its memory up.
#[repr(C)]
pub struct Kernel {
    pub symbols: Symbols,
    /// The addresses of `luma_abi::kext::Parameters::original_handlers`.
    pub original_handlers: [u32; 4],
    /// End of the stack for exceptions, on all cores.
    pub exception_stack_top: u32,
    /// Address of the memory of core 0. The memory of the others follows.
    #[doc(alias = "coreCtxs")]
    pub cores: u32,
    pub core_count: u32,
    #[doc(alias = "isN3DS")]
    pub is_new_3ds: bool,
    #[doc(alias = "TTBCR")]
    pub translation_control: u32,
    pub fcram_layout: FcramLayout,
    /// Processes with a lower ID are the system modules in the FIRM.
    #[doc(alias = "nbSection0Modules")]
    pub built_in_modules: u32,
}

pub static KERNEL: BootData<Kernel> = BootData::new(
    // SAFETY: all fields are integers.
    unsafe { mem::zeroed() },
);

pub fn kernel() -> &'static Kernel {
    KERNEL.get()
}

/// What is known once the kernel has filled in its configuration page.
pub struct Configuration {
    /// Virtual address of the page.
    pub page: u32,
    #[doc(alias = "kernelVersion")]
    pub version: KernelVersion,
    pub process: ProcessLayout,
}

pub static CONFIGURATION: BootData<Configuration> = BootData::new(
    // SAFETY: all fields are integers.
    unsafe { mem::zeroed() },
);

pub fn version() -> KernelVersion {
    CONFIGURATION.get().version
}

macro_rules! kernel_functions {
    ($($(#[$attribute:meta])* fn $name:ident($($argument:ident: $type:ty),*) $(-> $result:ty)?;)*) => {$(
        $(#[$attribute])*
        ///
        /// # Safety
        ///
        /// Pointers must be valid for what the function does, and objects must be alive.
        #[inline]
        #[allow(clippy::too_many_arguments, reason = "the kernel decides about them")]
        pub unsafe fn $name($($argument: $type),*) $(-> $result)? {
            type Function = unsafe extern "C" fn($($type),*) $(-> $result)?;
            let address = kernel().symbols.$name as usize;
            // SAFETY: the function at this address has this type.
            let function = unsafe { mem::transmute::<usize, Function>(address) };
            // SAFETY: forwarded to the caller.
            unsafe { function($($argument),*) }
        }
    )*};
}

/// Functions of the official kernel. `Symbols` has a field with the address of each.
pub mod call {
    use super::*;

    kernel_functions! {
        fn lock(lock: *mut RecursiveLock);
        fn unlock(lock: *mut RecursiveLock);
        /// Waits for a mutex that another thread owns.
        fn wait_for_mutex(mutex: *mut ObjectMutex);
        /// Second half of the release of a mutex.
        fn wake_mutex_waiters(mutex: *mut ObjectMutex);
        fn add_reference(object: *mut AutoObject);
        /// Null if the handle is not valid. The caller owns a reference otherwise.
        fn process_by_handle(table: *mut HandleTable, handle: u32) -> u32;
        /// Null if the handle is not valid. The caller owns a reference otherwise.
        fn thread_by_handle(table: *mut HandleTable, handle: u32) -> u32;
        /// Null if the handle is not valid. The caller owns a reference otherwise.
        fn object_by_handle(table: *mut HandleTable, handle: u32) -> u32;
        fn create_handle(table: *mut HandleTable, handle: *mut u32, object: *mut AutoObject, class_token: u8) -> ResultCode;
        fn signal_event_object(event: *mut Event) -> ResultCode;
        fn wait_synchronization(unused: u32, thread: *mut Thread, object: *mut Event, timeout: i64) -> ResultCode;
        fn adjust_thread(scheduler: *mut Scheduler, thread: *mut Thread, old_mask: u32);
        fn map_interrupt(manager: u32, event: u32, interrupt: u32, core: u32, priority: u32, disable_upon_receipt: bool, is_level_high: bool) -> ResultCode;
        fn signal_debug_event(event: u32, info: u32, extra: u32) -> ResultCode;

        fn query_memory(memory: u32, info: *mut MemoryInfo, page_info: *mut u32, address: u32) -> ResultCode;
        fn unmap_process_memory(memory: u32, address: u32, page_count: u32) -> ResultCode;
        fn check_state(memory: u32, address: u32, size: u32, state: u32, permissions: u32) -> ResultCode;
        fn list_blocks(memory: u32, blocks: *mut LinkedList, address: u32, page_count: u32) -> ResultCode;
        fn map_blocks(memory: u32, address: u32, blocks: *mut LinkedList, state: u32, permissions: u32, zero: u32) -> ResultCode;
        fn clear_blocks(blocks: *mut LinkedList);
        fn change_memory(memory: u32, address: u32, page_count: u32, physical: u32, state: u32, permissions: u32, zero: u32, region: u32) -> ResultCode;
        fn allocate_pages(fcram: *mut FcramDescriptor, page_count: u32, alignment: u32, region: u32) -> *mut u8;
        fn flush_data_cache(address: u32, size: u32);
        fn invalidate_instruction_cache(address: u32, size: u32);

        fn copy_from_user(target: *mut u8, source: u32, size: u32) -> bool;
        /// Number of bytes with the zero, or a negative value.
        fn copy_string_from_user(target: *mut u8, source: u32, size: u32) -> i32;
        fn copy_to_user(target: u32, source: *const u8, size: u32) -> bool;
        fn copy_words_to_user(target: u32, source: *const u32, size: u32) -> bool;

        /// Waits until all cores have called it.
        fn core_barrier();
        fn postprocess_syscall();

        fn control_memory(output: *mut u32, address0: u32, address1: u32, size: u32, operation: u32, permissions: u32, is_loader: bool) -> ResultCode;
        fn create_thread(handle: *mut u32, entry: u32, argument: u32, stack_top: u32, priority: i32, processor: i32) -> ResultCode;
        fn create_event(handle: *mut u32, reset_type: u32) -> ResultCode;
        fn handle_info(output: *mut i64, handle: u32, kind: u32) -> ResultCode;
        fn system_info(output: *mut i64, kind: u32, parameter: u32) -> ResultCode;
        fn process_info(output: *mut i64, process: u32, kind: u32) -> ResultCode;
        fn thread_info(output: *mut i64, thread: u32, kind: u32) -> ResultCode;
        fn connect_to_port(handle: *mut u32, name: u32) -> ResultCode;
        fn kernel_set_state(kind: u32, a: u32, b: u32, c: u32) -> ResultCode;
        fn exit_process();
        fn signal_event(event: u32) -> ResultCode;
        fn close_handle(handle: u32) -> ResultCode;
        fn send_sync_request(session: u32) -> ResultCode;
        fn break_process(reason: u32, info: u32, size: u32) -> ResultCode;
        fn unmap_process_memory_call(process: u32, address: u32, size: u32) -> ResultCode;
        fn terminate_process(process: u32) -> ResultCode;
    }
}

/// Writes back and drops the data cache.
#[doc(alias = "flushEntireDataCache")]
pub extern "C" fn flush_entire_data_cache() {
    // SAFETY: a range that is larger than the cache makes the kernel flush all of it, without a look
    // at the addresses.
    unsafe { call::flush_data_cache(0, u32::MAX) };
}

/// Drops the instruction cache.
#[doc(alias = "invalidateEntireInstructionCache")]
pub extern "C" fn invalidate_entire_instruction_cache() {
    // SAFETY: as above.
    unsafe { call::invalidate_instruction_cache(0, u32::MAX) };
}
