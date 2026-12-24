// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Handlers that turn a crash on the ARM9 into a dump and restart the console.
//!
//! They stay in the ITCM, so they also catch crashes of the firmware that Luma3DS starts. The next
//! start finds the dump at [`luma_abi::crash::DUMP_ADDRESS`].

#[cfg(any(target_os = "none", test))]
mod dump;

use core::cell::UnsafeCell;
#[cfg(target_os = "none")]
use core::ptr;

#[repr(transparent)]
struct Shared<T>(UnsafeCell<T>);
// SAFETY: the ARM9 has one core. The handlers only read what is written before they are in use.
unsafe impl<T> Sync for Shared<T> {}

/// Address of `svcBreak` in the running kernel, or zero.
#[cfg_attr(target_os = "none", unsafe(link_section = ".itcm.bss"))]
static SVC_BREAK_ADDRESS: Shared<u32> = Shared(UnsafeCell::new(0));

/// Tells the handlers where `svcBreak` is in the kernel that starts next. The patched call stops at
/// a breakpoint, and the dump shows the program that made the call.
#[doc(alias = "arm9ExceptionHandlerSvcBreakAddress")]
pub fn set_svc_break_address(address: u32) {
    // SAFETY: nothing holds a reference to the cell.
    unsafe { SVC_BREAK_ADDRESS.0.get().write_volatile(address) };
}

/// Makes the exception vectors lead to the handlers.
#[doc(alias = "installArm9Handlers")]
#[cfg(target_os = "none")]
pub fn install() {
    use handlers::{data_abort, fiq, prefetch_abort, undefined_instruction};

    /// `ldr pc, [pc, #-4]`
    const JUMP_TO_NEXT_WORD: u32 = 0xE51F_F004;
    /// The boot ROM has a jump to this table in each vector. The entries for interrupts and
    /// supervisor calls stay, because the firmware sets them itself.
    const VECTORS: *mut [u32; 2] = ptr::with_exposed_provenance_mut(0x0800_0000);

    let handlers: [(usize, unsafe extern "C" fn()); 4] = [
        (1, fiq),
        (3, undefined_instruction),
        (4, prefetch_abort),
        (5, data_abort),
    ];
    for (index, handler) in handlers {
        let address = (handler as *const ()).expose_provenance() as u32;
        // SAFETY: the start of the memory of the ARM9 belongs to the vectors.
        unsafe {
            VECTORS
                .add(index)
                .write_volatile([JUMP_TO_NEXT_WORD, address]);
        }
    }
}

#[cfg(target_os = "none")]
mod handlers {
    use luma_abi::crash::DUMP_ADDRESS;

    use super::dump::{self, REGISTER_COUNT};
    use super::*;
    use crate::i2c::Device;
    use crate::{cache, power};

    unsafe extern "C" {
        #[link_name = "arm9_fiq_handler"]
        pub fn fiq();
        #[link_name = "arm9_undefined_instruction_handler"]
        pub fn undefined_instruction();
        #[link_name = "arm9_prefetch_abort_handler"]
        pub fn prefetch_abort();
        #[link_name = "arm9_data_abort_handler"]
        pub fn data_abort();

        /// The data abort handler lets it return early when it cannot read a byte.
        #[doc(alias = "safecpy")]
        #[link_name = "arm9_safe_copy"]
        fn safe_copy(target: *mut u8, source: *const u8, size: u32) -> u32;
    }

    #[unsafe(link_section = ".itcm.bss")]
    static REGISTERS: Shared<[u32; REGISTER_COUNT]> = Shared(UnsafeCell::new([0; REGISTER_COUNT]));

    core::arch::global_asm!(
        ".section .itcm.text, \"ax\", %progbits",
        ".arm",
        ".balign 4",

        // Saves the registers and leaves the number of the exception in r0.
        ".macro save_registers index",
        "    ldr sp, ={registers}",
        "    stmia sp, {{r0-r7}}",
        "    mov r0, #\\index",
        "    b 9f",
        ".endm",

        ".global arm9_fiq_handler",
        "arm9_fiq_handler:",
        "    save_registers 0",
        ".global arm9_undefined_instruction_handler",
        "arm9_undefined_instruction_handler:",
        "    save_registers 1",

        ".global arm9_prefetch_abort_handler",
        "arm9_prefetch_abort_handler:",
        // Abort mode without interrupts.
        "    msr cpsr_cx, #0xD7",
        "    mrs sp, spsr",
        "    and sp, sp, #0x3F",
        "    cmp sp, #0x13",
        "    bne 1f",
        "    ldr sp, ={svc_break_address}",
        "    ldr sp, [sp]",
        "    cmp sp, #0",
        "    beq 1f",
        "    add sp, sp, #8",
        "    cmp lr, sp",
        "    bne 1f",
        // The patched svcBreak left its stack pointer in r8. Get the state of the caller from there.
        "    mov sp, r8",
        "    pop {{r8-r11}}",
        "    ldr lr, [sp, #8]!",
        "    ldr sp, [sp, #4]",
        "    msr spsr_cxsf, sp",
        "    tst sp, #0x20",
        "    addne lr, lr, #2",
        "1:",
        "    save_registers 2",

        ".global arm9_data_abort_handler",
        "arm9_data_abort_handler:",
        "    msr cpsr_cx, #0xD7",
        "    mrs sp, spsr",
        "    and sp, sp, #0x3F",
        "    cmp sp, #0x1F",
        "    bne 2f",
        "    sub lr, lr, #8",
        "    adr sp, arm9_safe_copy",
        "    cmp lr, sp",
        "    blo 1f",
        "    adr sp, 4f",
        "    cmp lr, sp",
        "    bhs 1f",
        // Go on behind the load in arm9_safe_copy, with the zero in r12 that ends its loop.
        "    msr spsr_f, #(1 << 30)",
        "    mov r12, #0",
        "    adds pc, lr, #4",
        "1:",
        "    add lr, lr, #8",
        "2:",
        "    save_registers 3",

        ".global arm9_safe_copy",
        "arm9_safe_copy:",
        "    push {{r4, lr}}",
        "    mov r3, #0",
        "    movs r12, #1",
        "1:",
        "    ldrb r4, [r1, r3]",
        "    cmp r12, #0",
        "    beq 2f",
        "    strb r4, [r0, r3]",
        "    add r3, r3, #1",
        "    cmp r3, r2",
        "    blo 1b",
        "2:",
        "    mov r0, r3",
        "    pop {{r4, pc}}",
        "4:",

        "9:",
        "    mov r1, r0",
        "    mov r0, sp",
        "    mrs r2, spsr",
        "    mrs r3, cpsr",
        "    add r6, r0, #(8 * 4)",
        "    orr r3, r3, #0xC0",
        "    msr cpsr_cx, r3",
        // Read r8 to lr of the mode that crashed. User mode shares them with system mode.
        "    ands r4, r2, #0xF",
        "    moveq r4, #0xF",
        "    bic r5, r3, #0xF",
        "    orr r5, r5, r4",
        "    msr cpsr_c, r5",
        "    stmia r6!, {{r8-lr}}",
        "    msr cpsr_c, r3",
        "    str lr, [r6], #4",
        "    str r2, [r6]",
        // System mode, so that a crash in here gets to the handlers too.
        "    msr cpsr_cxsf, #0xDF",
        "    ldr sp, =0x02000000",
        "    b {main}",
        "    .ltorg",
        ".purgem save_registers",
        ".text",
        registers = sym REGISTERS,
        svc_break_address = sym SVC_BREAK_ADDRESS,
        main = sym main,
    );

    #[doc(alias = "arm9ExceptionHandlerMain")]
    #[unsafe(link_section = ".itcm.text")]
    unsafe extern "C" fn main(registers: *mut [u32; REGISTER_COUNT], exception: u32) -> ! {
        let memory = ptr::with_exposed_provenance_mut(DUMP_ADDRESS as usize);
        // SAFETY: the assembly passes the saved registers. The memory for the dump belongs to
        // whatever crashed.
        unsafe { dump::write(memory, &mut *registers, exception, safe_copy) };
        if power::are_screens_on() {
            power::turn_screens_off();
        }
        cache::flush_data();
        let _ = Device::MCU.write_register(0x20, 1 << 2);
        loop {
            core::hint::spin_loop();
        }
    }
}
