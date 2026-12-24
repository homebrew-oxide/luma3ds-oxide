// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Work for a thread of its own, so that the services of Rosalina stay available meanwhile.

use ctru_sys::thread::{Processor, Stack, StaticThread};
use ctru_sys::tls;
use luma_module::require;
use luma_module::tasks::TaskRunner;

/// Core of the system modules.
#[doc(alias = "CORE_SYSTEM")]
pub const SYSTEM_CORE: Processor = Processor::Core(1);

static RUNNER: TaskRunner<fn()> = TaskRunner::new();
static STACK: Stack<0x1000> = Stack::new();
static THREAD: StaticThread = StaticThread::new(&STACK);

/// Runs `task` on the thread. Waits until the task before has finished, so a task must not call
/// this.
#[doc(alias = "TaskRunner_RunTask")]
pub fn run(task: fn()) {
    RUNNER.run(task);
}

#[doc(alias = "taskRunnerCreateThread")]
pub fn start() {
    require(THREAD.start(58, SYSTEM_CORE, || {
        tls::set_srv_non_blocking(true);
        RUNNER.handle(|task| task());
    }));
}

/// Ends the thread after the last task.
#[doc(alias = "TaskRunner_Terminate")]
pub fn stop() {
    RUNNER.stop();
    THREAD.join_timeout(ctru_sys::svc::WAIT_FOREVER);
}
