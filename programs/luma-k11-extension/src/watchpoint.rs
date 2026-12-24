// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Watchpoints, which every core has to set for itself.

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use crate::cpu;
use crate::kernel::call;
use crate::lock::OwnLock;

/// Arguments for the other cores: whether it is the second watchpoint, address, control register and
/// context ID.
#[doc(alias(
    "dbgParamWatchpointId",
    "dbgParamDVA",
    "dbgParamWCR",
    "dbgParamContextId"
))]
static ARGUMENTS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
#[doc(alias = "dbgParamsLock")]
static LOCK: OwnLock = OwnLock::new();

/// Changes the debug unit at the same time on all cores.
fn on_core(change: impl FnOnce()) -> u32 {
    // SAFETY: all cores run the same function and call this twice.
    unsafe { call::core_barrier() };
    change();
    cpu::synchronize_data();
    // SAFETY: as above.
    unsafe { call::core_barrier() };
    0
}

#[doc(alias = "enableMonitorModeDebugging")]
extern "C" fn enable_on_core(_event: u32, _interrupt: u32) -> u32 {
    on_core(cpu::debug::enable_monitor_mode)
}

#[doc(alias = "disableWatchpoint")]
extern "C" fn disable_on_core(_event: u32, _interrupt: u32) -> u32 {
    on_core(|| cpu::debug::disable_watchpoint(ARGUMENTS[0].load(Relaxed) != 0))
}

#[doc(alias = "setWatchpointWithContextId")]
extern "C" fn set_on_core(_event: u32, _interrupt: u32) -> u32 {
    let [second, address, control, context_id] =
        ARGUMENTS.each_ref().map(|argument| argument.load(Relaxed));
    on_core(|| cpu::debug::set_watchpoint(second != 0, address, control, context_id))
}

pub fn enable_monitor_mode() {
    cpu::run_on_all_cores(enable_on_core);
}

/// Every number but zero stands for the second watchpoint.
pub fn disable(number: u32) {
    let _guard = LOCK.lock();
    ARGUMENTS[0].store(number, Relaxed);
    cpu::run_on_all_cores(disable_on_core);
}

pub fn set(second: bool, address: u32, control: u32, context_id: u32) {
    let _guard = LOCK.lock();
    for (argument, value) in ARGUMENTS
        .iter()
        .zip([second.into(), address, control, context_id])
    {
        argument.store(value, Relaxed);
    }
    cpu::run_on_all_cores(set_on_core);
}
