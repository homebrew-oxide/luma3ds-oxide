// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Entry point of the first stage.

use core::ffi::{c_char, c_int};

core::arch::global_asm!(
    ".section .text.start, \"ax\", %progbits",
    ".arm",
    ".global _start",
    "_start:",
    // Supervisor mode without interrupts.
    "    msr cpsr_cxsf, #0xD3",
    // The boot ROM passes no arguments. It leaves r0 to r2 at zero and its own MPU regions, which
    // tell it apart from every other loader.
    "    cmp r0, #0",
    "    cmpeq r1, #0",
    "    cmpeq r2, #0",
    "    ldreq r4, =0x20000035",
    "    mrceq p15, 0, r5, c6, c0, 0",
    "    cmpeq r4, r5",
    "    mrceq p15, 0, r5, c6, c5, 0",
    "    ldreq r4, =0x07FF801D",
    "    cmpeq r4, r5",
    "    mrceq p15, 0, r5, c6, c7, 0",
    "    ldreq r4, =0x1FFFE019",
    "    cmpeq r4, r5",
    "    ldreq r2, =0xB002",
    "    mov r9, r0",
    "    mov r10, r1",
    "    mov r11, r2",
    "    ldr sp, =__stack_top__",
    // Turn off the DTCM, both caches and the MPU.
    "    mrc p15, 0, r4, c1, c0, 0",
    "    bic r4, r4, #(1 << 16)",
    "    bic r4, r4, #(1 << 12)",
    "    bic r4, r4, #(1 << 2)",
    "    bic r4, r4, #(1 << 0)",
    "    mcr p15, 0, r4, c1, c0, 0",
    // Drop what is in the caches and drain the write buffer.
    "    mov r4, #0",
    "    mcr p15, 0, r4, c7, c5, 0",
    "    mcr p15, 0, r4, c7, c6, 0",
    "    mcr p15, 0, r4, c7, c10, 4",
    // Allow every access in all regions.
    "    ldr r0, =0x33333333",
    "    mcr p15, 0, r0, c5, c0, 2",
    "    mcr p15, 0, r0, c5, c0, 3",
    "    ldr r0, =0xFFFF001D", // 32 KiB, boot ROM
    "    ldr r1, =0xFFF0001B", // 16 KiB, DTCM
    "    ldr r2, =0x01FF801D", // 32 KiB, ITCM
    "    ldr r3, =0x08000027", // 1 MiB, memory of the ARM9
    "    ldr r4, =0x10000029", // 2 MiB, registers
    "    ldr r5, =0x20000035", // 128 MiB, FCRAM
    "    ldr r6, =0x1FF00027", // 1 MiB, DSP memory and AXI WRAM
    "    ldr r7, =0x1800002D", // 8 MiB, VRAM
    "    mcr p15, 0, r0, c6, c0, 0",
    "    mcr p15, 0, r1, c6, c1, 0",
    "    mcr p15, 0, r2, c6, c2, 0",
    "    mcr p15, 0, r3, c6, c3, 0",
    "    mcr p15, 0, r4, c6, c4, 0",
    "    mcr p15, 0, r5, c6, c5, 0",
    "    mcr p15, 0, r6, c6, c6, 0",
    "    mcr p15, 0, r7, c6, c7, 0",
    // Regions 0, 3 and 5 are cached and buffered.
    "    mov r8, #0x29",
    "    mcr p15, 0, r8, c3, c0, 0",
    "    mcr p15, 0, r8, c2, c0, 0",
    "    mcr p15, 0, r8, c2, c0, 1",
    "    ldr r1, =0xFFF0000A",
    "    mcr p15, 0, r1, c9, c1, 0",
    // Turn on ITCM, DTCM, high exception vectors, both caches and the MPU.
    "    mrc p15, 0, r0, c1, c0, 0",
    "    orr r0, r0, #(1 << 18)",
    "    orr r0, r0, #(1 << 16)",
    "    orr r0, r0, #(1 << 13)",
    "    orr r0, r0, #(1 << 12)",
    "    orr r0, r0, #(1 << 2)",
    "    orr r0, r0, #(1 << 0)",
    "    mcr p15, 0, r0, c1, c0, 0",
    "    ldr r0, =__bss_start__",
    "    ldr r1, =__bss_end__",
    "    mov r2, #0",
    "1:",
    "    cmp r0, r1",
    "    strlo r2, [r0], #4",
    "    blo 1b",
    "    mov r0, r9",
    "    mov r1, r10",
    "    mov r2, r11",
    "    b {main}",
    "    .ltorg",
    ".text",
    main = sym main,
);

/// Gets the arguments of the loader and a number that says which kind of loader it was.
extern "C" fn main(_argc: c_int, _argv: *const *const c_char, _magic: u32) -> ! {
    loop {}
}
