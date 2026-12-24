// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! Ending processes: they are asked with a notification and killed when they take too long.

use core::sync::atomic::Ordering;

use ctru_services::exheader;
use ctru_sys::{RawHandle, ResultCode};

use crate::info::{Dependencies, NO_APPLICATION, REBOOTING};
use crate::launch::{self, FAKE_DEPENDENCIES, QUEUE_DEBUG, USE_UPDATE_TITLE};
use crate::process::{self, Id, Status};
use crate::{Manager, Result, System, Task, load, publish, require, reslimit, store};

const TERMINATE: u32 = 0x100;
const READY_FOR_REBOOT: u32 = 0x179;
/// Published to whoever asked to hear of the end of a process, plus a number that it chose.
pub(crate) const PROCESS_ENDED: u32 = 0x110;
/// Published by Luma3DS before all processes end.
const PREPARE_FOR_SHUTDOWN: u32 = 0x2000;

const TIMEOUT_DESCRIPTION: i32 = 1022;
const NOT_FOUND_SUMMARY: i32 = 4;
const TICKS_PER_SECOND: i64 = 268_111_856;
const SECOND: i64 = 1_000_000_000;

const ROSALINA_PID: u32 = 5;
const PXI_PID: u32 = 4;

fn handle_of(system: &impl System, id: Id) -> RawHandle {
    system.processes().borrow().get(id).handle
}

#[doc(alias = "ProcessData_SendTerminationNotification")]
fn notify_termination(system: &impl System, id: Id) -> Result {
    let result = system.notify_process(TERMINATE, handle_of(system, id));
    // A full queue of notifications cannot be waited out.
    assert!(result != Err(crate::QUEUE_FULL), "notification queue full");
    system.processes().borrow_mut().get_mut(id).status = match result {
        Ok(()) => Status::NotificationSent,
        Err(_) => Status::NotificationFailed,
    };
    result
}

/// Asks the dependencies that no other process needs any more to end.
#[doc(alias = "terminateUnusedDependencies")]
fn terminate_unused(system: &impl System, dependencies: &Dependencies) -> Result {
    let processes = system.processes();
    let mut result = Ok(());
    let live = processes.borrow().live();
    for id in live {
        {
            let mut list = processes.borrow_mut();
            let process = list.get_mut(id);
            if process.status != Status::Running
                || !process.has(process::AUTOLOADED)
                || !dependencies.titles().contains(&process.title_id)
            {
                continue;
            }
            process.references = process.references.wrapping_sub(1);
            if process.references > 0 {
                continue;
            }
        }
        result = notify_termination(system, id).or_else(|code| {
            if code.0 >> 21 & 0x3f == NOT_FOUND_SUMMARY {
                Ok(())
            } else {
                Err(code)
            }
        });
        if result.is_err() {
            require(system.terminate_process(handle_of(system, id)));
        }
    }
    result
}

#[doc(alias = "listAndTerminateDependencies")]
pub(crate) fn terminate_dependencies(
    system: &impl System,
    program: u64,
    exheader: &mut exheader::Info,
) -> Result {
    let dependencies = Dependencies::of(system, program, exheader)?;
    terminate_unused(system, &dependencies)
}

#[doc(alias = "terminateProcessImpl")]
fn terminate(system: &impl System, id: Id, exheader: &mut exheader::Info) {
    let process = *system.processes().borrow().get(id);
    if !process.has(process::DEPENDENCIES_LOADED) {
        let _ = notify_termination(system, id);
        return;
    }
    // Listed before the notification, as the process may be gone right after it.
    let Ok(dependencies) = Dependencies::of(system, process.program, exheader) else {
        return;
    };
    system.processes().borrow_mut().get_mut(id).flags &= !process::DEPENDENCIES_LOADED;
    let _ = notify_termination(system, id);
    let _ = terminate_unused(system, &dependencies);
}

fn start_waiting(system: &impl System, manager: &Manager) {
    require(system.clear_event(manager.terminated_event()));
    store(&manager.waiting_for_termination, true);
}

fn wait(system: &impl System, manager: &Manager, timeout: i64) -> ResultCode {
    let code = system.wait_terminated(manager, manager.terminated_event(), timeout);
    assert!(code.ok().is_ok(), "wait failed: {code:?}");
    code
}

/// Waits for the processes that were notified, and kills those that are still there after
/// `timeout`.
#[doc(alias = "commitPendingTerminations")]
fn commit(system: &impl System, manager: &Manager, timeout: i64) -> Result {
    let mut result = Ok(());
    let mut listeners = false;
    {
        let processes = system.processes();
        let live = processes.borrow().live();
        for id in live {
            let process = *processes.borrow().get(id);
            match process.status {
                Status::NotificationSent => listeners = true,
                Status::NotificationFailed => result = system.terminate_process(process.handle),
                Status::Running | Status::Terminated => {}
            }
        }
    }
    if !listeners {
        return Ok(());
    }

    if wait(system, manager, timeout).0 & 0x3ff == TIMEOUT_DESCRIPTION {
        {
            let processes = system.processes();
            let live = processes.borrow().live();
            for id in live {
                let process = *processes.borrow().get(id);
                if process.status == Status::NotificationSent {
                    let _ = system.terminate_process(process.handle);
                }
            }
        }
        wait(system, manager, -1);
    }
    result
}

/// Ends the processes with this process ID or, `by_title`, this title ID.
#[doc(alias = "TerminateProcessOrTitleAsync")]
pub(crate) fn terminate_matching(
    system: &impl System,
    manager: &Manager,
    id: u64,
    timeout: i64,
    by_title: bool,
) {
    if timeout >= 0 {
        start_waiting(system, manager);
    }
    let mut variation = None;
    {
        let mut exheader = system.exheader();
        let processes = system.processes();
        let live = processes.borrow().live();
        for slot in live {
            {
                let mut list = processes.borrow_mut();
                let process = list.get_mut(slot);
                // A process ID matches in either case.
                if !(by_title && process.title_id == id || u64::from(process.pid) == id) {
                    continue;
                }
                if process.has(process::NOTIFY_TERMINATION) {
                    variation = Some(process.notification_variation);
                    process.flags &= !process::NOTIFY_TERMINATION;
                    process.flags |= process::NOTIFY_TERMINATION_TERMINATED;
                }
            }
            terminate(system, slot, &mut exheader);
            if !by_title {
                break;
            }
        }
    }
    if timeout >= 0 {
        let _ = commit(system, manager, timeout);
        store(&manager.waiting_for_termination, false);
        if let Some(variation) = variation {
            publish(system, PROCESS_ENDED + u32::from(variation));
        }
    }
}

#[doc(alias("TerminateProcess", "TerminateTitle", "TerminateProcessOrTitle"))]
pub(crate) fn request_termination(
    system: &impl System,
    manager: &Manager,
    id: u64,
    timeout: i64,
    by_title: bool,
) -> Result {
    if !load(&manager.preparing_for_reboot) {
        let task = Task::Terminate {
            id,
            timeout,
            by_title,
        };
        system.run_task(manager, task);
        return Ok(());
    }
    // The task thread is busy ending everything, so this only kills at once.
    if timeout != 0 {
        return Err(REBOOTING);
    }
    let processes = system.processes();
    let live = processes.borrow().live();
    for slot in live {
        let process = *processes.borrow().get(slot);
        if by_title && process.title_id == id || u64::from(process.pid) == id {
            require(system.terminate_process(process.handle));
            if !by_title {
                break;
            }
        }
    }
    Ok(())
}

#[doc(alias = "TerminateApplication")]
pub(crate) fn terminate_application(
    system: &impl System,
    manager: &Manager,
    timeout: i64,
) -> Result {
    if load(&manager.preparing_for_reboot) {
        return Err(REBOOTING);
    }
    let mut exheader = system.exheader();
    start_waiting(system, manager);
    {
        let processes = system.processes();
        let application = processes.borrow().running_application;
        if let Some(id) = application {
            terminate(system, id, &mut exheader);
        }
    }
    let result = commit(system, manager, timeout);
    store(&manager.waiting_for_termination, false);
    result
}

/// Nanoseconds left until `deadline`, in ticks of the system clock.
fn remaining(system: &impl System, deadline: u64) -> i64 {
    let ticks = deadline.wrapping_sub(system.system_tick()) as i64;
    if ticks >= 0 {
        SECOND.wrapping_mul(ticks) / TICKS_PER_SECOND
    } else {
        0
    }
}

/// Ends everything that the kernel did not start, then PXI and Rosalina. The dependencies of
/// `caller` stay, so it can still use them. Returns its slot.
#[doc(alias = "terminateAllProcesses")]
fn terminate_all(
    system: &impl System,
    manager: &Manager,
    caller: Option<u32>,
    timeout: i64,
) -> Option<Id> {
    let ticks = timeout.wrapping_mul(TICKS_PER_SECOND) / SECOND;
    let deadline = system.system_tick().wrapping_add(ticks as u64);
    let kips = system.system_info(26, 0).1;
    let mut caller_slot = None;
    let mut dependencies = Dependencies::new();
    {
        let mut exheader = system.exheader();
        start_waiting(system, manager);

        if let Some(pid) = caller {
            let processes = system.processes();
            let found = processes.borrow().find_by_pid(pid);
            if let Some(id) = found {
                caller_slot = Some(id);
                let program = processes.borrow().get(id).program;
                if let Ok(listed) = Dependencies::of(system, program, &mut exheader) {
                    dependencies = listed;
                }
            }
        }

        let processes = system.processes();
        // Rosalina then gives up its services and stops the debugger.
        if kips >= 6 {
            publish(system, PREPARE_FOR_SHUTDOWN);
        }
        let application = processes.borrow().running_application;
        if let Some(id) = application {
            processes.borrow_mut().get_mut(id).flags &= !process::DEPENDENCIES_LOADED;
            let _ = notify_termination(system, id);
        }

        let live = processes.borrow().live();
        for id in live {
            {
                let mut list = processes.borrow_mut();
                let process = list.get_mut(id);
                if process.has(process::KIP) {
                    continue;
                }
                if Some(id) == caller_slot && process.has(process::AUTOLOADED) {
                    process.add_references(1);
                    continue;
                }
                if dependencies.titles().contains(&process.title_id) {
                    process.add_references(1);
                    continue;
                }
            }
            let _ = notify_termination(system, id);
        }
    }

    let _ = commit(system, manager, remaining(system, deadline));
    store(&manager.waiting_for_termination, false);

    // Process9 has to mount the SD card while PXI still runs, to load a firmware from there.
    if caller.is_none() {
        let (result, from_sd) = system.system_info(0x1_0000, 0x203);
        if result.ok().is_ok() && from_sd != 0 {
            require(system.mount_sd_card());
        }
    }

    start_waiting(system, manager);
    {
        let processes = system.processes();
        let notify = |pid| {
            let found = processes.borrow().find_by_pid(pid);
            let _ = notify_termination(system, found.expect("a process of the kernel is gone"));
        };
        if kips >= 6 {
            notify(ROSALINA_PID);
        }
        notify(PXI_PID);
    }

    // Both get an extra second and a half.
    let extra = remaining(system, deadline).wrapping_add(1500 * 1000 * 1000);
    let _ = commit(system, manager, extra);
    store(&manager.waiting_for_termination, false);
    caller_slot
}

/// Ends all processes for a firmware launch.
pub(crate) fn terminate_for_firmware(system: &impl System, manager: &Manager) {
    terminate_all(system, manager, None, 4 * SECOND);
}

#[doc(alias = "PrepareForRebootAsync")]
pub(crate) fn reboot(system: &impl System, manager: &Manager, caller: u32, timeout: i64) {
    // The process ID -1 stands for no caller, as for the original.
    let caller = (caller != u32::MAX).then_some(caller);
    if let Some(id) = terminate_all(system, manager, caller, timeout) {
        let result = system.notify_process(READY_FOR_REBOOT, handle_of(system, id));
        assert!(result != Err(crate::QUEUE_FULL), "notification queue full");
    }
}

#[doc(alias = "PrepareForReboot")]
pub(crate) fn prepare_for_reboot(
    system: &impl System,
    manager: &Manager,
    caller: u32,
    timeout: i64,
) -> Result {
    if manager.preparing_for_reboot.swap(true, Ordering::SeqCst) {
        return Err(REBOOTING);
    }
    system.run_task(manager, Task::PrepareForReboot { caller, timeout });
    Ok(())
}

/// An addition of Luma3DS for SAFE_FIRM: ends the application and starts its title again, which
/// is how the Homebrew Menu gets back.
#[doc(alias = "ChainloadHomebrewDirtyAsync")]
pub(crate) fn chainload(system: &impl System, manager: &Manager) {
    let mut application = None;
    let ended = {
        let mut exheader = system.exheader();
        start_waiting(system, manager);
        {
            let processes = system.processes();
            let running = processes.borrow().running_application;
            if let Some(id) = running {
                let process = {
                    let mut list = processes.borrow_mut();
                    let process = list.get_mut(id);
                    // APT is not told, and the dependencies stay for the same title.
                    process.flags &= !(process::DEPENDENCIES_LOADED | process::NOTIFY_TERMINATION);
                    *process
                };
                application = Some(process);
                terminate(system, id, &mut exheader);
            }
        }
        // Older libctru deadlocks when a process is killed while it exits.
        system.sleep(manager, 50 * 1000 * 1000);
        let result = commit(system, manager, 3 * SECOND);
        store(&manager.waiting_for_termination, false);
        result
    };

    let Some(application) = application else {
        return;
    };
    if ended.is_err() {
        return;
    }
    // Until the watching thread has cleared it away.
    loop {
        system.sleep(manager, 100 * 1000 * 1000);
        if system.processes().borrow().running_application.is_none() {
            break;
        }
    }

    let flags = application.launch_flags & !(USE_UPDATE_TITLE | QUEUE_DEBUG) | FAKE_DEPENDENCIES;
    require(reslimit::set_app_cpu_time(system, manager, 0));
    let program = ctru_services::fs::ProgramInfo {
        program_id: application.title_id,
        media_type: application.media_type,
        ..bytemuck::Zeroable::zeroed()
    };
    let _ = launch::launch_title(system, manager, &mut 0, &program, flags, false);
}

/// Handles the notification that asks for [`chainload`].
#[doc(alias = "ChainloadHomebrewDirty")]
pub fn chainload_homebrew(system: &impl System, manager: &Manager) -> Result {
    if load(&manager.preparing_for_reboot) {
        return Err(REBOOTING);
    }
    if system.processes().borrow().running_application.is_none() {
        return Err(NO_APPLICATION);
    }
    system.run_task(manager, Task::ChainloadHomebrew);
    Ok(())
}
