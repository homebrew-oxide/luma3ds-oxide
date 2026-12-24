// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Supervisor calls for processes and their threads.

use core::ptr;
use core::sync::atomic::Ordering::Relaxed;

use luma_abi::svc::ProcessOperation;
use luma_config::Options;
use luma_k11::objects::Thread;
use luma_k11::process::ProcessFlags;
use luma_k11::result::ResultCode;
use luma_k11::thread::lock_bit;

use crate::exceptions::break_program;
use crate::kernel::call;
use crate::lock::CriticalSection;
use crate::object::{Caller, Object, Process};
use crate::plugin::{self, PluginEvent};
use crate::scheduler;
use crate::start::parameters;
use crate::user;

use super::{more_arguments, state, with_output};

more_arguments!(create_thread_entry => create_thread);

/// Moves threads of applications from core 1 to core 2 of a New 3DS, if the option is on.
#[doc(alias = "CreateThreadHook")]
extern "C" fn create_thread(
    priority: i32,
    entry: u32,
    argument: u32,
    stack_top: u32,
    mut processor: i32,
) -> u64 {
    const MEMORY_REGION: u32 = 0xF00;
    const APPLICATION: u32 = 0x100;
    if parameters()
        .info
        .options
        .contains(Options::REDIRECT_APP_THREADS)
        && !state::is_thread_redirection_disabled()
        && processor == 1
        && Caller::new().process().kernel_flags() & MEMORY_REGION == APPLICATION
    {
        processor = 2;
    }
    let mut handle = 0;
    // SAFETY: the kernel checks the arguments, and the variable is writable.
    let result = unsafe {
        call::create_thread(&mut handle, entry, argument, stack_top, priority, processor)
    };
    with_output(result, handle)
}

/// Tells the plugin loader that the application ends.
#[doc(alias = "ExitProcessHook")]
pub extern "C" fn exit_process() {
    let caller = Caller::new();
    let process = caller.process();
    if process.flags().contains(ProcessFlags::SIGNAL_EXIT) {
        if plugin::status() == plugin::status::RUNNING {
            plugin::signal(PluginEvent::Exit, None);
        }
        let section = CriticalSection::enter();
        for thread in scheduler::threads(&section) {
            let mask = thread.scheduling_mask();
            if thread.owner() == Some(process) && mask & lock_bit::PROCESS != 0 {
                thread.set_scheduling_mask(mask & !lock_bit::PROCESS);
            }
        }
    }
    // SAFETY: the kernel ends the process that makes the call.
    unsafe { call::exit_process() };
}

/// A process that something else ends never gets to [`exit_process`]. The plugin loader has to know
/// about it all the same, or it would keep the memory of the plugin and a handle to the process.
#[doc(alias = "TerminateProcessHook")]
pub extern "C" fn terminate_process(handle: u32) -> ResultCode {
    #[doc(alias = "PLG_TERMINATE_SIGNAL_TIMEOUT")]
    const TIMEOUT: i64 = 15_000_000_000;
    if let Ok(process) = Caller::new().process_by_handle(handle) {
        let process = process.get();
        if process.flags().contains(ProcessFlags::SIGNAL_EXIT)
            && matches!(
                plugin::status(),
                plugin::status::RUNNING | plugin::status::IN_HOME_MENU
            )
        {
            process.remove_flags(ProcessFlags::SIGNAL_EXIT);
            plugin::signal(PluginEvent::Exit, Some(TIMEOUT));
        }
    }
    // SAFETY: the kernel checks the handle.
    unsafe { call::terminate_process(handle) }
}

/// Shows the crash screen, unless a debugger can handle it.
#[doc(alias = "BreakHook")]
pub extern "C" fn break_process(reason: u32, info: u32, size: u32) -> ResultCode {
    // SAFETY: the kernel checks the arguments. The other function ends the program.
    unsafe {
        if Caller::new().process().is_debugged() {
            call::break_process(reason, info, size)
        } else {
            break_program()
        }
    }
}

#[doc(alias = "ControlProcess")]
pub extern "C" fn control_process(handle: u32, operation: u32, a: u32, b: u32) -> ResultCode {
    let caller = Caller::new();
    let process = match caller.process_by_handle(handle) {
        Ok(process) => process,
        Err(error) => return error,
    };
    let process = process.get();
    match ProcessOperation::from_raw(operation) {
        Some(ProcessOperation::GetAllHandles) => ResultCode(list_handles(process, a, b)),
        Some(ProcessOperation::SetMmuToRwx) => {
            process.insert_flags(ProcessFlags::ALL_ACCESS);
            process.memory().allow_all_access();
            ResultCode::SUCCESS
        }
        Some(ProcessOperation::GetOnMemoryChangeEvent) => {
            open_memory_change_event(&caller, process, a).into()
        }
        Some(ProcessOperation::SignalOnExit) => {
            process.insert_flags(ProcessFlags::SIGNAL_EXIT);
            ResultCode::SUCCESS
        }
        Some(ProcessOperation::GetPhysicalAddress) => {
            let physical = process.memory().physical_address(b);
            // SAFETY: the program vouches for the address.
            unsafe { user::write_unchecked(a, physical) };
            if physical == 0 {
                ResultCode::INVALID_ADDRESS
            } else {
                ResultCode::SUCCESS
            }
        }
        Some(ProcessOperation::ScheduleThreads) => {
            schedule_threads(process, a != 0, b);
            ResultCode::SUCCESS
        }
        None => ResultCode::NOT_IMPLEMENTED,
    }
}

/// Writes all handles to `output`, or those with a class token. Returns their number.
fn list_handles(process: Object<'_, Process>, output: u32, class_token: u32) -> u32 {
    let mut count = 0;
    for (handle, object) in process.handle_table().entries() {
        if class_token == 0 || class_token == u32::from(object.class().flags) {
            // SAFETY: the program vouches for the address and the size.
            unsafe { user::write_unchecked(output + 4 * count, handle) };
            count += 1;
        }
    }
    count
}

fn open_memory_change_event(
    caller: &Caller,
    process: Object<'_, Process>,
    output: u32,
) -> Result<(), ResultCode> {
    const ONE_SHOT: u32 = 0;
    // The handle of the event belongs to the process itself.
    if process != caller.process() {
        return Err(ResultCode::INVALID_HANDLE);
    }
    let event = process.memory_change_event();
    if event.load(Relaxed) == 0 {
        // SAFETY: the word belongs to the extension.
        unsafe { call::create_event(event.as_ptr(), ONE_SHOT) }.check()?;
    }
    process.insert_flags(ProcessFlags::SIGNAL_MEMORY_CHANGES);
    let table = process.handle_table();
    let event = table
        .object(event.load(Relaxed))
        .ok_or(ResultCode::INVALID_HANDLE)?;
    // SAFETY: the program vouches for the address. An error of this call has never been reported.
    unsafe {
        table.create_handle_at(
            event.get(),
            ptr::with_exposed_provenance_mut(output as usize),
        );
    }
    Ok(())
}

/// Stops the threads of a process or lets them go on. `filter` is null or a function that picks them.
fn schedule_threads(process: Object<'_, Process>, is_locked: bool, filter: u32) {
    type Filter = unsafe extern "C" fn(*mut Thread) -> bool;
    let filter: *const () = ptr::with_exposed_provenance(filter as usize);
    // SAFETY: the program vouches for the function. Null is `None`.
    let filter = unsafe { core::mem::transmute::<*const (), Option<Filter>>(filter) };
    let picks = |thread: Object<'_, Thread>| {
        thread.owner() == Some(process)
            // SAFETY: the thread is alive.
            && filter.is_none_or(|filter| unsafe { filter(thread.as_ptr()) })
    };
    if is_locked {
        scheduler::lock_threads(lock_bit::PROCESS, picks);
    } else {
        scheduler::unlock_threads(lock_bit::PROCESS, picks);
    }
}
