// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The last steps of the first stage. They run in the ITCM, because the sections of the next
//! firmware overwrite the rest of the program. They are written in assembly, so that no build of the
//! compiler adds a call out of it.
#![allow(unsafe_code)]

use core::mem::offset_of;

use luma_abi::arm11::{ENTRY_ADDRESS, FRAMEBUFFERS, Framebuffers};
use luma_headers::{Firm, FirmSection};

use crate::chainloader::{Launch, PATH_SIZE};

// The stack of this stage holds both arguments, both pairs of frames and the path.
const FRAMES: usize = 8;
const FRAMES_SIZE: usize = size_of::<[Framebuffers; 2]>();
const PATH: usize = FRAMES + FRAMES_SIZE;
const LOCALS: usize = (PATH + PATH_SIZE).next_multiple_of(8);

/// Copies the sections of the FIRM at `firm` to their addresses and starts both processors.
///
/// The new firmware gets `argc`, `argv` and the number 0x4BEEF. With `argc` of one or more,
/// `argv[0]` is a path, and with two `argv[1]` points to both pairs of frames. Both are moved to
/// the ITCM first.
///
/// # Safety
///
/// `firm` must point to a checked FIRM that does not overlap the targets of its sections, `argv`
/// must hold what `argc` says, the helper on the ARM11 must wait for its entry point, and no other
/// code of the program may be needed again.
#[doc(alias("chainloader_main", "disableMpuAndJumpToEntrypoints"))]
#[unsafe(naked)]
#[unsafe(link_section = ".itcm.text")]
pub unsafe extern "C" fn chainload(argc: i32, argv: *const *const u8, firm: *const Firm) -> ! {
    core::arch::naked_asm!(
        "ldr sp, =__itcm_stack_top__",
        "sub sp, sp, #{locals}",
        "mov r4, r0",
        "mov r5, r1",
        "mov r6, r2",
        "mov r0, #0",
        "str r0, [sp]",
        "str r0, [sp, #4]",
        // The path, cut off at the end of its buffer.
        "cmp r4, #0",
        "ble 4f",
        "ldr r1, [r5]",
        "add r2, sp, #{path}",
        "str r2, [sp]",
        "ldr r3, ={path_length}",
        "2:",
        "ldrb r0, [r1], #1",
        "cmp r0, #0",
        "beq 3f",
        "strb r0, [r2], #1",
        "subs r3, r3, #1",
        "bne 2b",
        "3:",
        "mov r0, #0",
        "strb r0, [r2]",
        "4:",
        "cmp r4, #2",
        "bne 6f",
        "ldr r1, [r5, #4]",
        "add r2, sp, #{frames}",
        "str r2, [sp, #4]",
        "mov r3, #{frames_size}",
        "5:",
        "ldrb r0, [r1], #1",
        "strb r0, [r2], #1",
        "subs r3, r3, #1",
        "bne 5b",
        // The four sections, byte by byte.
        "6:",
        "add r7, r6, #{sections}",
        "mov r8, #4",
        "7:",
        "ldr r0, [r7, #{offset}]",
        "ldr r1, [r7, #{address}]",
        "ldr r2, [r7, #{size}]",
        "add r0, r6, r0",
        "cmp r2, #0",
        "beq 9f",
        "8:",
        "ldrb r3, [r0], #1",
        "strb r3, [r1], #1",
        "subs r2, r2, #1",
        "bne 8b",
        "9:",
        "add r7, r7, #{section_size}",
        "subs r8, r8, #1",
        "bne 7b",
        "ldr r7, [r6, #{arm11}]",
        "ldr r6, [r6, #{arm9}]",
        "mov r5, sp",
        // The boot ROM writes back the data cache and drops the instruction cache.
        "ldr r12, =0xFFFF0830",
        "blx r12",
        "ldr r12, =0xFFFF0AB4",
        "blx r12",
        // Instruction cache, data cache and MPU off.
        "mrc p15, 0, r0, c1, c0, 0",
        "bic r0, r0, #(1 << 12)",
        "bic r0, r0, #(1 << 2)",
        "bic r0, r0, #(1 << 0)",
        "mcr p15, 0, r0, c1, c0, 0",
        "ldr r0, ={entry}",
        "str r7, [r0]",
        "mov r0, r4",
        "mov r1, r5",
        "ldr r2, =0x4BEEF",
        "bx r6",
        ".ltorg",
        locals = const LOCALS,
        path = const PATH,
        path_length = const PATH_SIZE - 1,
        frames = const FRAMES,
        frames_size = const FRAMES_SIZE,
        sections = const offset_of!(Firm, sections),
        section_size = const size_of::<FirmSection>(),
        offset = const offset_of!(FirmSection, offset),
        address = const offset_of!(FirmSection, address),
        size = const offset_of!(FirmSection, size),
        arm9 = const offset_of!(Firm, arm9_entry),
        arm11 = const offset_of!(Firm, arm11_entry),
        entry = const ENTRY_ADDRESS,
    )
}

/// Starts a payload from the chainloader, which gets its path and, with screens, the frames.
///
/// # Safety
///
/// The rules of [`chainload`] count. `firm` must be the FIRM that [`Launch`] is about.
pub unsafe fn start_payload(launch: &Launch, firm: *const Firm) -> ! {
    let argv = [
        launch.path.as_bytes_with_nul().as_ptr(),
        FRAMEBUFFERS.as_ptr().cast(),
    ];
    let argc = if launch.with_screens { 2 } else { 1 };
    // SAFETY: `argv` holds two arguments. The rest is the duty of the caller.
    unsafe { chainload(argc, argv.as_ptr(), firm) }
}
