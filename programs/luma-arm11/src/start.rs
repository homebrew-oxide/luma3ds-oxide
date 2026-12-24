// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Entry point of the helper on the ARM11.

use core::sync::atomic::{AtomicU32, Ordering};

use luma_abi::arm11::Operation;

core::arch::global_asm!(
    ".section .text.start, \"ax\", %progbits",
    ".arm",
    ".global _start",
    "_start:",
    "    b 1f",
    // The ARM9 writes its requests here, see `luma_abi::arm11::OPERATION_ADDRESS`.
    ".global arm11_operation",
    "arm11_operation:",
    "    .word 0",
    "1:",
    // Supervisor mode without interrupts.
    "    cpsid aif, #0x13",
    // Turn off the MMU and both caches.
    "    ldr r0, =0x54078",
    "    mcr p15, 0, r0, c1, c0, 0",
    // Turn on instruction folding, branch prediction and the return stack.
    "    mov r0, #0xF",
    "    mcr p15, 0, r0, c1, c0, 1",
    // Drop what is in the caches and wait for the memory.
    "    mov r0, #0",
    "    mcr p15, 0, r0, c7, c5, 4",
    "    mcr p15, 0, r0, c7, c7, 0",
    "    mcr p15, 0, r0, c7, c10, 4",
    "    ldr sp, =__stack_top__",
    "    mov fp, #0",
    "    ldr r0, =__bss_start__",
    "    ldr r1, =__bss_end__",
    "    mov r2, #0",
    "2:",
    "    cmp r0, r1",
    "    strlo r2, [r0], #4",
    "    blo 2b",
    "    b {main}",
    "    .ltorg",
    ".text",
    main = sym main,
);

unsafe extern "C" {
    #[link_name = "arm11_operation"]
    safe static OPERATION: AtomicU32;
}

extern "C" fn main() -> ! {
    OPERATION.store(Operation::Ready as u32, Ordering::Release);
    loop {
        core::hint::spin_loop();
    }
}
