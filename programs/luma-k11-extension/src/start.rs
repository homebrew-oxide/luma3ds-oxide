// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Header of the extension, see `luma_abi::kext::header`.

use core::cell::UnsafeCell;

use luma_abi::kext::Parameters;

core::arch::global_asm!(
    ".section .text.start, \"ax\", %progbits",
    ".arm",
    ".global _start",
    "_start:",
    "    b 1f", // FCRAM layout hook
    "    b 1f", // MMU hook, at physical addresses
    "    b 1f", // SGI0 hook
    "    b 1f", // configuration page hook
    "    b 1f", // undefined instruction
    "    b 1f", // supervisor call
    "    b 1f", // prefetch abort
    "    b 1f", // data abort
    "    .word __end__",
    "    .word {parameters}",
    "    .word 1",
    "    b 1f", // KThread::DebugReschedule
    // None of the hooks exist yet. A kernel that gets here must not go on.
    "1:",
    "    b 1b",
    ".text",
    parameters = sym PARAMETERS,
);

#[repr(transparent)]
struct SharedParameters(UnsafeCell<Parameters>);
// SAFETY: the first stage writes them before the kernel runs.
unsafe impl Sync for SharedParameters {}

// They belong to the image, because the first stage fills them in before the extension clears its
// zeroed data.
#[unsafe(link_section = ".data.parameters")]
static PARAMETERS: SharedParameters = SharedParameters(UnsafeCell::new(Parameters {
    base_address: 0x1234_5678,
    // SAFETY: the type is `Zeroable`.
    ..unsafe { core::mem::zeroed() }
}));
