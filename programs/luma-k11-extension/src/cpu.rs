// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The processor and its registers.

use core::arch::asm;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use luma_mmio::Reg;

/// The extension maps the physical memory up to 0x3000_0000 here, uncached and with all rights.
#[doc(alias = "PA_PTR")]
pub const fn uncached(physical: u32) -> u32 {
    physical | 1 << 31
}

/// Pointer to the uncached memory behind a virtual address.
#[doc(alias = "PA_FROM_VA_PTR")]
pub fn uncached_pointer<T>(address: u32) -> *mut T {
    ptr::with_exposed_provenance_mut(uncached(physical_address(address, false)) as usize)
}

/// Register at a physical address.
///
/// # Safety
///
/// See [`Reg::new`].
const unsafe fn register<T: luma_mmio::Width>(physical: u32) -> Reg<T> {
    // SAFETY: forwarded to the caller. All registers are in the uncached mapping.
    unsafe { Reg::new(uncached(physical) as usize) }
}

/// Bit 0 turns the wireless hardware on.
// SAFETY: a register that only affects the wireless hardware.
#[doc(alias = "CFG11_WIFICNT")]
pub const WIFI_CONTROL: Reg<u8> = unsafe { register(0x1014_0180) };
// SAFETY: a register without side effects of reads. The extension only reads it.
#[doc(alias = "CFG11_MPCORE_CFG")]
pub const CPU_CONFIG: Reg<u16> = unsafe { register(0x1014_0FFC) };
// SAFETY: as above.
#[doc(alias = "CFG11_MPCORE_CLKCNT")]
pub const CPU_CLOCK: Reg<u16> = unsafe { register(0x1014_1300) };
// SAFETY: as above.
#[doc(alias = "L2C_CTRL")]
pub const L2_CACHE_CONTROL: Reg<u32> = unsafe { register(0x17E1_0100) };
// SAFETY: as above.
#[doc(alias = "MPCORE_SCU_CFG")]
const SNOOP_CONFIG: Reg<u32> = unsafe { register(0x17E0_0004) };
// SAFETY: interrupts between cores only make them run their handlers.
#[doc(alias = "MPCORE_GID_SGI")]
const SOFTWARE_INTERRUPT: Reg<u32> = unsafe { register(0x17E0_1F00) };

#[doc(alias = "getNumberOfCores")]
pub fn core_count() -> u32 {
    (SNOOP_CONFIG.read() & 3) + 1
}

#[doc(alias = "getCurrentCoreID")]
pub fn core() -> u32 {
    let id: u32;
    // SAFETY: reads a register without side effects.
    unsafe {
        asm!("mrc p15, 0, {}, c0, c0, 5", out(reg) id, options(nomem, nostack, preserves_flags))
    };
    id & 3
}

/// Raises `interrupt` on the cores in the bit mask `cores`, or with `others` on all but this one.
pub fn interrupt_cores(interrupt: u32, cores: u32, others: bool) {
    SOFTWARE_INTERRUPT.write(u32::from(others) << 24 | cores << 16 | interrupt);
}

/// Waits until all writes have reached the memory.
#[inline(always)]
pub fn synchronize_data() {
    // SAFETY: only waits.
    unsafe { asm!("mcr p15, 0, {}, c7, c10, 4", in(reg) 0, options(nostack, preserves_flags)) };
}

/// Makes the processor fetch the instructions behind this again.
#[inline(always)]
pub fn flush_prefetch_buffer() {
    // SAFETY: only waits.
    unsafe { asm!("mcr p15, 0, {}, c7, c5, 4", in(reg) 0, options(nostack, preserves_flags)) };
}

#[inline(always)]
pub fn send_event() {
    // SAFETY: only wakes other cores.
    unsafe { asm!("sev", options(nostack, preserves_flags)) };
}

#[inline(always)]
pub fn wait_for_event() {
    // SAFETY: only waits.
    unsafe { asm!("wfe", options(nostack, preserves_flags)) };
}

/// Size of the part of the address space that belongs to processes, as a power of two.
pub fn translation_control() -> u32 {
    let value;
    // SAFETY: reads a register without side effects.
    unsafe {
        asm!("mrc p15, 0, {}, c2, c0, 2", out(reg) value, options(nomem, nostack, preserves_flags))
    };
    value
}

/// Stops this core at once, with a crash dump.
pub fn abort() -> ! {
    // SAFETY: the handler for undefined instructions does not return.
    unsafe { asm!("udf #0", options(noreturn, nostack)) }
}

/// Runs `action` while this core takes no interrupts.
pub fn without_interrupts<R>(action: impl FnOnce() -> R) -> R {
    let state: u32;
    // SAFETY: the old state comes back below.
    unsafe {
        asm!("mrs {}, cpsr", "cpsid i", out(reg) state, options(nostack, preserves_flags));
    }
    let result = action();
    // SAFETY: restores the state from above.
    unsafe { asm!("msr cpsr_c, {}", in(reg) state, options(nostack, preserves_flags)) };
    result
}

/// Physical address behind a virtual one, or zero if the kernel cannot read there or, with
/// `for_write`, not write.
pub fn physical_address(address: u32, for_write: bool) -> u32 {
    // Another thread on this core could use the register for the result as well.
    let result = without_interrupts(|| {
        let result: u32;
        // SAFETY: the translation only changes the register for the result.
        unsafe {
            if for_write {
                asm!("mcr p15, 0, {}, c7, c8, 1", in(reg) address & !0xFFF, options(nostack, preserves_flags));
            } else {
                asm!("mcr p15, 0, {}, c7, c8, 0", in(reg) address & !0xFFF, options(nostack, preserves_flags));
            }
            asm!("mrc p15, 0, {}, c7, c4, 0", out(reg) result, options(nostack, preserves_flags));
        }
        result
    });
    if result & 1 == 0 {
        result & !0xFFF | address & 0xFFF
    } else {
        0
    }
}

/// Registers of the debug unit.
pub mod debug {
    use core::arch::asm;

    /// Control bits of a breakpoint that matches a context ID and belongs to a watchpoint: linked,
    /// all bytes, all modes, on.
    const LINKED_CONTEXT: u32 = 1 << 21 | 1 << 20 | 0xF << 5 | 3 << 1 | 1;

    macro_rules! coprocessor {
        ($read:ident, $write:ident, $register:literal, $operation:literal) => {
            fn $read() -> u32 {
                let value;
                // SAFETY: reads a register without side effects.
                unsafe {
                    asm!(concat!("mrc p14, 0, {}, c0, ", $register, ", ", $operation),
                        out(reg) value, options(nostack, preserves_flags));
                }
                value
            }

            fn $write(value: u32) {
                // SAFETY: debug events end in the handlers for aborts.
                unsafe {
                    asm!(concat!("mcr p14, 0, {}, c0, ", $register, ", ", $operation),
                        in(reg) value, options(nostack, preserves_flags));
                }
            }
        };
    }

    coprocessor!(status, set_status, "c1", "0");
    coprocessor!(_address_0, set_address_0, "c0", "6");
    coprocessor!(control_0, set_control_0, "c0", "7");
    coprocessor!(_address_1, set_address_1, "c1", "6");
    coprocessor!(control_1, set_control_1, "c1", "7");
    coprocessor!(_context_4, set_context_4, "c4", "4");
    coprocessor!(context_control_4, set_context_control_4, "c4", "5");
    coprocessor!(_context_5, set_context_5, "c5", "4");
    coprocessor!(context_control_5, set_context_control_5, "c5", "5");

    /// Turns debug events into aborts.
    pub fn enable_monitor_mode() {
        set_status(status() | 1 << 15);
    }

    /// Turns a watchpoint and the breakpoint for its context ID off.
    #[doc(alias("disableWatchpoint0", "disableWatchpoint1"))]
    pub fn disable_watchpoint(second: bool) {
        if second {
            set_control_1(control_1() & !1);
            set_context_control_5(context_control_5() & !1);
        } else {
            set_control_0(control_0() & !1);
            set_context_control_4(context_control_4() & !1);
        }
    }

    /// Sets a watchpoint that only counts in one process.
    #[doc(alias("setWatchpoint0WithContextId", "setWatchpoint1WithContextId"))]
    pub fn set_watchpoint(second: bool, address: u32, control: u32, context_id: u32) {
        disable_watchpoint(second);
        if second {
            set_address_1(address);
            set_context_5(context_id);
            set_control_1(control);
            set_context_control_5(LINKED_CONTEXT);
        } else {
            set_address_0(address);
            set_context_4(context_id);
            set_control_0(control);
            set_context_control_4(LINKED_CONTEXT);
        }
    }
}

/// Handler of the interrupt that the extension sends to all cores.
#[doc(alias = "SGI0Handler_t")]
pub type CoreFunction = extern "C" fn(event: u32, interrupt: u32) -> u32;

/// Interrupt event of the kernel whose only virtual function is [`CORE_FUNCTION`].
#[doc(alias = "customInterruptEvent")]
#[repr(transparent)]
pub struct CoreEvent(&'static AtomicU32);

static CORE_FUNCTION: AtomicU32 = AtomicU32::new(0);
pub static CORE_EVENT: CoreEvent = CoreEvent(&CORE_FUNCTION);

/// Runs `function` on all cores as an interrupt handler. Does not wait for it.
#[doc(alias = "executeFunctionOnCores")]
pub fn run_on_all_cores(function: CoreFunction) {
    CORE_FUNCTION.store((function as *const ()).expose_provenance() as u32, Relaxed);
    interrupt_cores(0, 0xF, false);
}

/// Stops the other cores for good by running `function` there, which does not return.
pub extern "C" fn stop_other_cores(function: u32) {
    CORE_FUNCTION.store(function, Relaxed);
    interrupt_cores(0, 0xF, true);
}
