// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Work that a service must not wait for, on a thread of its own.

use core::mem;

use ctru_sys::svc::ResetType;
use ctru_sys::sync::{Event, Mutex};

enum Slot<T> {
    Empty,
    Task(T),
    Stop,
}

/// Hands tasks to one thread, which runs them one after the other.
pub struct TaskRunner<T> {
    ready: Event,
    filled: Event,
    slot: Mutex<Slot<T>>,
}

impl<T> TaskRunner<T> {
    #[doc(alias = "TaskRunner_Init")]
    pub const fn new() -> Self {
        Self {
            ready: Event::new(ResetType::OneShot),
            filled: Event::new(ResetType::OneShot),
            slot: Mutex::new(Slot::Empty),
        }
    }

    /// Waits until the thread has finished the task before, then hands over `task`.
    ///
    /// A task that calls this waits for itself forever.
    #[doc(alias = "TaskRunner_RunTask")]
    pub fn run(&self, task: T) {
        self.fill(Slot::Task(task));
    }

    /// Ends [`Self::handle`] when the last task has finished.
    #[doc(alias = "TaskRunner_Terminate")]
    pub fn stop(&self) {
        self.fill(Slot::Stop);
    }

    fn fill(&self, slot: Slot<T>) {
        self.ready.wait();
        *self.slot.lock() = slot;
        self.filled.signal();
    }

    /// Runs tasks until [`Self::stop`]. This is the main function of the thread.
    #[doc(alias = "TaskRunner_HandleTasks")]
    pub fn handle(&self, mut run: impl FnMut(T)) {
        loop {
            self.ready.signal();
            self.filled.wait();
            let slot = mem::replace(&mut *self.slot.lock(), Slot::Empty);
            match slot {
                Slot::Task(task) => run(task),
                Slot::Stop => return,
                Slot::Empty => {}
            }
        }
    }
}

impl<T> Default for TaskRunner<T> {
    fn default() -> Self {
        Self::new()
    }
}
