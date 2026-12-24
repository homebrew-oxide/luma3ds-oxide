// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! Resource limits of the four application memory types, and the share of the second core.

use ctru_sys::ResultCode;
use ctru_sys::svc::ResourceLimit;

use crate::{Manager, Result, System, load, require, store_handle};

const INVALID: ResultCode = ResultCode(0xD8E0_5BF4_u32 as i32);

const NAMES: [ResourceLimit; 10] = [
    ResourceLimit::Commit,
    ResourceLimit::Priority,
    ResourceLimit::Thread,
    ResourceLimit::Event,
    ResourceLimit::Mutex,
    ResourceLimit::Semaphore,
    ResourceLimit::Timer,
    ResourceLimit::SharedMemory,
    ResourceLimit::AddressArbiter,
    ResourceLimit::CpuTime,
];

/// In the order of [`NAMES`] for applications, system applets, library applets and everything
/// else. The memory of the first column depends on the console and is filled in.
type Table = [[u32; 10]; 4];

#[rustfmt::skip]
const OLD_3DS: Table = [
    [0x400_0000, 0x18, 32, 32, 32, 8, 8, 16, 2, 0],
    [0x260_6000, 4, 14, 8, 8, 4, 4, 8, 3, 10000],
    [0x060_2000, 4, 14, 8, 8, 4, 4, 8, 1, 10000],
    [0x168_2000, 4, 202, 248, 35, 64, 43, 30, 43, 1000],
];

#[rustfmt::skip]
const NEW_3DS: Table = [
    [0x7C0_0000, 0x18, 32, 32, 32, 8, 8, 16, 2, 0],
    [0x5E0_6000, 4, 29, 11, 8, 4, 4, 8, 3, 10000],
    [0x060_2000, 4, 14, 8, 8, 4, 4, 8, 1, 10000],
    [0x218_2000, 4, 225, 264, 37, 67, 44, 31, 45, 1000],
];

/// Titles of the first system version that get the second core without asking for it, and what
/// they get.
#[rustfmt::skip]
const CPU_TIME_OVERRIDES: [(u32, u32); 16] = [
    (0x205, 10000), (0x215, 10000), (0x225, 10000), (0x304, 10000),
    (0x32E, 10000), (0x334, 30), (0x335, 30), (0x336, 30),
    (0x348, 10000), (0x349, 10000), (0x368, 10000), (0x370, 10000),
    (0x389, 10000), (0x490, 10000), (0x491, 10000), (0x562, 10000),
];

/// The limits of this console, with the memory divided between the categories.
fn limits(system: &impl System, manager: &Manager) -> Table {
    let console = system.console();
    // The limits are computed as if neither the extension of the kernel nor Rosalina took memory.
    let stolen = if system.system_info(0x2_0000, 0).0 == ResultCode(1) {
        system.system_info(0x1_0000, 0x301).1 as u32
    } else {
        0
    };
    let system_memory = console.system_region_size.wrapping_add(stolen);

    let new = console.is_new_3ds();
    let mut table = if new { NEW_3DS } else { OLD_3DS };
    let applet_minimum: u32 = 0x120_0000;
    let default: u32 = if new { 0x640_0000 } else { 0x2C0_0000 };
    let overcommit: u32 = if new { 0x18_0000 } else { 0x28_0000 };
    let base: u32 = if new { 0x200_0000 } else { 0x140_0000 };

    if system_memory < applet_minimum {
        table[1][0] = system_memory.wrapping_sub(applet_minimum / 3);
        table[2][0] = 0;
        table[3][0] = base + overcommit;
    } else {
        let excess = system_memory.saturating_sub(default);
        table[1][0] = (excess.wrapping_mul(3) / 4)
            .wrapping_add(system_memory)
            .wrapping_sub(applet_minimum / 3);
        table[2][0] = excess / 4 + applet_minimum / 3;
        table[3][0] = base.wrapping_add(overcommit + excess / 4);
    }
    table[0][0] = console.app_region_size;
    manager.default_app_memory.store(
        console.app_region_size,
        core::sync::atomic::Ordering::SeqCst,
    );
    table
}

#[doc(alias = "initializeReslimits")]
pub(crate) fn create(system: &impl System, manager: &Manager) -> Result {
    let table = limits(system, manager);
    for (slot, values) in manager.reslimits.iter().zip(table) {
        let limit = system.create_resource_limit()?;
        store_handle(slot, limit);
        system.set_resource_limits(limit, &NAMES, &values.map(i64::from))?;
    }
    Ok(())
}

/// The high word of the value also updates the application memory size that programs read.
#[doc(alias = "setAppMemLimit")]
pub(crate) fn set_app_memory(system: &impl System, manager: &Manager, size: u32) -> Result {
    let value = u64::from(size) | u64::from(size) << 32;
    let names = [ResourceLimit::Commit];
    system.set_resource_limits(manager.reslimit(0), &names, &[value as i64])
}

#[doc(alias = "resetAppMemLimit")]
pub(crate) fn reset_app_memory(system: &impl System, manager: &Manager) -> Result {
    let size = manager
        .default_app_memory
        .load(core::sync::atomic::Ordering::SeqCst);
    set_app_memory(system, manager, size)
}

#[doc(alias = "setAppCpuTimeLimit")]
pub(crate) fn set_app_cpu_time(system: &impl System, manager: &Manager, limit: i64) -> Result {
    // A limit would let the kernel schedule application threads on the second core, which the
    // redirection of Luma3DS takes away from them.
    if system.console().is_new_3ds() && load(&manager.redirect_app_threads) {
        let (result, disabled) = system.system_info(0x1_0000, 0x181);
        if result.ok().is_ok() && disabled == 0 {
            return Ok(());
        }
    }
    let names = [ResourceLimit::CpuTime];
    system.set_resource_limits(manager.reslimit(0), &names, &[limit])
}

/// Sets how the second core is shared, from the first resource limit in the extended header.
#[doc(alias = "setAppCpuTimeLimitAndSchedModeFromDescriptor")]
pub(crate) fn apply_cpu_time_descriptor(
    system: &impl System,
    manager: &Manager,
    title_id: u64,
    descriptor: u16,
) {
    let mut cpu_time = descriptor as u8;
    require(set_app_cpu_time(system, manager, 0));

    let mut current = 0;
    if cpu_time == 0 {
        // The "single" mode with at most 80 percent.
        cpu_time = 80;
        let unique_id = (title_id >> 8) as u32 & 0xF_FFFF;
        let (first, value) = CPU_TIME_OVERRIDES[0];
        let (last, _) = CPU_TIME_OVERRIDES[CPU_TIME_OVERRIDES.len() - 1];
        // The original means to search the table, but its search never moves. Every title in the
        // range of the table gets the value of the first entry.
        if (first..=last).contains(&unique_id) {
            current = value;
        }
    }

    let single = u32::from(cpu_time & 0x80 == 0);
    require(system.kernel_set_state(6, [3, single, 0]));
    manager
        .max_app_cpu_time
        .store(cpu_time & 0x7f, core::sync::atomic::Ordering::SeqCst);
    if current != 0 {
        require(set_app_cpu_time(system, manager, current.into()));
    }
}

#[doc(alias = "SetAppResourceLimit")]
pub(crate) fn set_app_limit(
    system: &impl System,
    manager: &Manager,
    zero: u32,
    name: u32,
    value: u32,
    zero_2: u64,
) -> Result {
    let maximum = manager
        .max_app_cpu_time
        .load(core::sync::atomic::Ordering::SeqCst);
    if zero != 0
        || zero_2 != 0
        || name != ResourceLimit::CpuTime as u32
        || value > u32::from(maximum)
    {
        return Err(INVALID);
    }
    set_app_cpu_time(system, manager, value.into())
}

#[doc(alias = "GetAppResourceLimit")]
pub(crate) fn app_limit(
    system: &impl System,
    manager: &Manager,
    zero: u32,
    name: u32,
    zero_2: u32,
    zero_3: u64,
) -> Result<i64> {
    if zero != 0 || zero_2 != 0 || zero_3 != 0 || name != ResourceLimit::CpuTime as u32 {
        return Err(INVALID);
    }
    system.resource_limit_maximum(manager.reslimit(0), ResourceLimit::CpuTime)
}
