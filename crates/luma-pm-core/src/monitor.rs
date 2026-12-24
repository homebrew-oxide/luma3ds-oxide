// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! The thread that watches the processes end and clears up after them.

use ctru_sys::RawHandle;

use crate::process::{self, Process, Status};
use crate::termination::{self, PROCESS_ENDED};
use crate::{Manager, System, load, publish, require, reslimit};

/// What the watching thread waits for: a new process, then the end of each running one.
#[derive(Clone, Copy, Debug)]
pub struct Watch {
    handles: [RawHandle; 0x41],
    len: usize,
}

impl Watch {
    /// Collects the handles, and reports that the notified processes are gone when they are.
    #[doc(alias = "processMonitor")]
    pub fn new(system: &impl System, manager: &Manager) -> Self {
        let mut watch = Self {
            handles: [RawHandle::NULL; 0x41],
            len: 1,
        };
        watch.handles[0] = manager.new_process_event();
        let mut ending = false;
        {
            let processes = system.processes();
            let list = processes.borrow();
            for id in list.live() {
                let process = list.get(id);
                if process.status != Status::Terminated {
                    watch.handles[watch.len] = process.handle;
                    watch.len += 1;
                    ending |= process.status == Status::NotificationSent;
                }
            }
        }
        if load(&manager.waiting_for_termination) && !ending {
            require(system.signal_event(manager.terminated_event()));
        }
        watch
    }

    pub fn handles(&self) -> &[RawHandle] {
        &self.handles[..self.len]
    }

    /// Takes the index that the wait for [`Self::handles`] gave.
    pub fn signaled(&self, system: &impl System, manager: &Manager, index: i32) {
        // Index 0 only says that there is a new process. A failed wait has no index.
        let Some(&handle) = self.handles().get(index as usize).filter(|_| index != 0) else {
            return;
        };
        let ended = {
            let processes = system.processes();
            let mut list = processes.borrow_mut();
            list.find_by_handle(handle).map(|id| {
                let process = list.get_mut(id);
                process.status = Status::Terminated;
                if process.has(process::NOTIFY_TERMINATION) {
                    process.flags |= process::NOTIFY_TERMINATION_TERMINATED;
                }
                let ended = *process;
                // The others stay until they are unregistered by command.
                if !ended.has(process::NOTIFY_TERMINATION_TERMINATED) {
                    list.delete(id);
                }
                ended
            })
        };
        if let Some(process) = ended {
            clean_up(system, manager, &process);
            if !process.has(process::NOTIFY_TERMINATION_TERMINATED) {
                system.close_handle(process.handle);
            }
        }
    }
}

#[doc(alias = "cleanupProcess")]
fn clean_up(system: &impl System, manager: &Manager, process: &Process) {
    if process.has(process::DEPENDENCIES_LOADED) {
        let mut exheader = system.exheader();
        let _ = termination::terminate_dependencies(system, process.program, &mut exheader);
    }
    if !process.has(process::KIP) {
        let _ = system.unregister_services(process.pid);
        let _ = system.unregister_storage(process.pid);
        let _ = system.unregister_program(process.program);
    }

    {
        let processes = system.processes();
        let holds = |id: Option<usize>| {
            id.is_some_and(|id| processes.borrow().get(id).handle == process.handle)
        };
        let application = processes.borrow().running_application;
        if holds(application) {
            if system.console().app_memory_type == 6 {
                require(reslimit::reset_app_memory(system, manager));
            }
            processes.borrow_mut().running_application = None;
            // Not before now, so that the extended header of the next start of the title matches
            // the one at this end.
            system.select_homebrew_title();
        }
        let queued = processes.borrow().queued_for_debugger;
        if holds(queued) {
            processes.borrow_mut().queued_for_debugger = None;
        }
    }

    if process.has(process::NOTIFY_TERMINATION) {
        publish(
            system,
            PROCESS_ENDED + u32::from(process.notification_variation),
        );
    }
}

/// Removes a process that ended and asked to stay, and closes its handle.
#[doc(alias = "UnregisterProcess")]
pub(crate) fn unregister(system: &impl System, title_id: u64) {
    let processes = system.processes();
    let found = processes
        .borrow()
        .find_by_title(crate::info::without_n3ds_bits(title_id));
    if let Some(id) = found {
        let handle = {
            let mut list = processes.borrow_mut();
            if list.running_application == Some(id) {
                list.running_application = None;
            }
            if list.queued_for_debugger == Some(id) {
                list.queued_for_debugger = None;
            }
            list.get(id).handle
        };
        system.close_handle(handle);
        processes.borrow_mut().delete(id);
    }
}
