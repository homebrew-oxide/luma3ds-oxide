// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! `KernelSetState`, and small supervisor calls for the hardware and for code in the kernel.

use core::arch::naked_asm;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};

use luma_abi::svc::{KernelState, RosalinaState};
use luma_k11::locale::Locale;
use luma_k11::result::ResultCode;

use crate::kernel::call;
use crate::lock::{CriticalSection, OwnLock};
use crate::{cpu, plugin, scheduler, user, watchpoint};

use super::{FILTERS, SIGNALS, request, signal};

#[doc(alias = "rosalinaState")]
static ROSALINA_STATE: AtomicU32 = AtomicU32::new(0);
#[doc(alias = "hasStartedRosalinaNetworkFuncsOnce")]
static HAS_USED_NETWORK: AtomicBool = AtomicBool::new(false);
/// Keeps a New 3DS at its full speed.
#[doc(alias = "forceBetterSoc")]
static IS_SPEED_LOCKED: AtomicBool = AtomicBool::new(false);
#[doc(alias = "disableThreadRedirection")]
static IS_THREAD_REDIRECTION_DISABLED: AtomicBool = AtomicBool::new(false);
static LED_BRIGHTNESS_OVERRIDE: AtomicU8 = AtomicU8::new(0);

pub fn rosalina_state() -> RosalinaState {
    RosalinaState::from_bits_retain(ROSALINA_STATE.load(Relaxed))
}

/// Whether Rosalina has used the network since the start.
pub fn has_used_network() -> bool {
    HAS_USED_NETWORK.load(Relaxed)
}

pub fn is_thread_redirection_disabled() -> bool {
    IS_THREAD_REDIRECTION_DISABLED.load(Relaxed)
}

pub fn led_brightness_override() -> u8 {
    LED_BRIGHTNESS_OVERRIDE.load(Relaxed)
}

pub fn set_led_brightness_override(value: u8) {
    LED_BRIGHTNESS_OVERRIDE.store(value, Relaxed);
}

#[doc(alias = "KernelSetStateHook")]
pub extern "C" fn kernel_set_state(kind: u32, a: u32, b: u32, c: u32) -> ResultCode {
    const CONFIGURE_NEW_3DS_CPU: u32 = 0xA;
    match KernelState::from_raw(kind) {
        Some(KernelState::ToggleRosalinaState) => toggle_rosalina_state(a),
        Some(KernelState::SetTitleLocale) => {
            let title = u64::from(c) << 32 | u64::from(b);
            if !request::add_locale(Locale::new(title, a)) {
                return ResultCode::TOO_MANY_LOCALES;
            }
        }
        Some(KernelState::SetSyscallDebugEventMask) => {
            return set_syscall_filter(a, b != 0, c).into();
        }
        Some(KernelState::EnableMonitorModeDebugging) => watchpoint::enable_monitor_mode(),
        Some(KernelState::DisableWatchpoint) => watchpoint::disable(a),
        Some(KernelState::SetWatchpoint0) => watchpoint::set(false, a, b, c),
        Some(KernelState::SetWatchpoint1) => watchpoint::set(true, a, b, c),
        Some(KernelState::SetPluginEvent) => plugin::set_done_event(a),
        Some(KernelState::SetLedBrightnessOverride) => set_led_brightness_override(a as u8),
        Some(KernelState::DisableThreadRedirection) => {
            IS_THREAD_REDIRECTION_DISABLED.store(a != 0, Relaxed);
        }
        None if kind == CONFIGURE_NEW_3DS_CPU => return configure_cpu(a, b, c),
        // SAFETY: the kernel checks the arguments.
        None => return unsafe { call::kernel_set_state(kind, a, b, c) },
    }
    ResultCode::SUCCESS
}

/// Two more bits of the mode lock the full speed and give it free again.
fn configure_cpu(mode: u32, b: u32, c: u32) -> ResultCode {
    const LOCK: u32 = 1 << 2;
    const UNLOCK: u32 = 1 << 3;
    const CLOCK_AND_CACHE: u32 = 3;
    if mode & (LOCK | UNLOCK) != 0 {
        IS_SPEED_LOCKED.store(mode & LOCK != 0, Relaxed);
        return ResultCode::SUCCESS;
    }
    let mode = if IS_SPEED_LOCKED.load(Relaxed) {
        CLOCK_AND_CACHE
    } else {
        mode
    };
    // SAFETY: the kernel checks the arguments.
    unsafe { call::kernel_set_state(0xA, mode, b, c) }
}

fn toggle_rosalina_state(change: u32) {
    let change = RosalinaState::from_bits_retain(change);
    ROSALINA_STATE.fetch_xor(change.bits(), Relaxed);
    if rosalina_state().contains(RosalinaState::NETWORK) {
        HAS_USED_NETWORK.store(true, Relaxed);
    }
    for group in [
        RosalinaState::LOCK_INPUT,
        RosalinaState::LOCK_GSP,
        RosalinaState::LOCK_APPLICATIONS,
    ] {
        if change.contains(group) {
            scheduler::set_group_locked(group, rosalina_state().contains(group));
        }
    }
}

/// Adds or removes the calls of a process that its debugger wants to hear about.
#[doc(alias = "SetSyscallDebugEventMask")]
fn set_syscall_filter(process: u32, is_enabled: bool, mask: u32) -> Result<(), ResultCode> {
    #[doc(alias = "syscallDebugEventMaskLock")]
    static LOCK: OwnLock = OwnLock::new();

    if is_enabled && FILTERS.is_full() {
        return Err(ResultCode::TOO_MANY_SYSCALL_FILTERS);
    }
    let mask = is_enabled.then(|| user::read_words(mask)).transpose()?;
    let _section = CriticalSection::enter();
    let _guard = LOCK.lock();
    if let Some(mask) = mask {
        FILTERS.insert(process, &mask);
        SIGNALS.fetch_or(signal::DEBUGGER, Relaxed);
    } else {
        if !FILTERS.remove(process) {
            return Err(ResultCode::NO_SYSCALL_FILTER);
        }
        SIGNALS.fetch_and(!signal::DEBUGGER, Relaxed);
    }
    Ok(())
}

/// Always allows access to the GPU registers.
#[doc(alias = "SetGpuProt")]
pub extern "C" fn set_gpu_protection() -> ResultCode {
    ResultCode::SUCCESS
}

#[doc(alias = "SetWifiEnabled")]
pub extern "C" fn set_wifi_enabled(is_enabled: u32) -> ResultCode {
    cpu::WIFI_CONTROL.update(|value| value & !1 | u8::from(is_enabled != 0));
    ResultCode::SUCCESS
}

/// Runs a function of the program in the kernel, on the stack of the program and with interrupts.
#[doc(alias = "Backdoor")]
#[unsafe(naked)]
pub unsafe extern "C" fn backdoor() {
    naked_asm!(
        "bic r1, sp, #0xFF",
        "orr r1, r1, #0xF00",
        "add r1, r1, #0x28", // Stack pointer of the program.
        "ldr r2, [r1]",
        "stmdb r2!, {{sp, lr}}",
        "mov sp, r2",
        "blx r0",
        "pop {{r0, r1}}",
        "mov sp, r0",
        "bx r1",
    )
}

/// Runs a function of the program in the kernel, on the stack of the kernel. It gets r1 to r3.
#[doc(alias = "CustomBackdoor")]
#[unsafe(naked)]
pub unsafe extern "C" fn custom_backdoor() {
    naked_asm!(
        "push {{r4, lr}}",
        "mov r4, r0",
        "mov r0, r1",
        "mov r1, r2",
        "mov r2, r3",
        "blx r4",
        "pop {{r4, pc}}",
    )
}
