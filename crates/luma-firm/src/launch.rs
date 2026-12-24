// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
// Code for firmware launches originally by delebile and mid-kid.
//! What the firmware gets from this start of Luma3DS, and the code that starts Luma3DS again.

use luma_abi::boot::LAUNCHED_PATH_LEN;
use luma_boot::Choice;
use luma_config::Config;
use luma_patches::LaunchPatch;

/// How this start of Luma3DS goes.
#[derive(Clone, Copy)]
pub struct Start<'a> {
    pub choice: &'a Choice,
    pub config: &'a Config,
    /// Luma3DS runs from the SD card and not from the CTRNAND.
    #[doc(alias = "isSdMode")]
    pub is_sd_mode: bool,
    /// Path of the running `boot.firm` in UTF-16.
    #[doc(alias = "launchedPath")]
    pub path: &'a [u16; LAUNCHED_PATH_LEN],
    /// First eight digits of the hash of the commit that this build is made of.
    #[doc(alias = "COMMIT_HASH")]
    pub commit_hash: u32,
    #[doc(alias = "ISRELEASE")]
    pub is_release: bool,
    /// Starts Luma3DS again when a title starts another firmware. On the console, this is the result
    /// of `launch_patch()`.
    pub launch_patch: LaunchPatch<'a>,
}

// SAFETY: only adds a section with its own symbols, whose code never runs in this program.
#[cfg(target_arch = "arm")]
#[allow(unsafe_code)]
mod code {
    core::arch::global_asm!(include_str!("launch.s"), options(raw));
}

/// Code that Process9 runs instead of its own when a title starts another firmware. It reads
/// `boot.firm` again and starts it with the ID of the wanted firmware.
#[doc(alias = "rebootPatch")]
#[cfg(target_arch = "arm")]
#[allow(unsafe_code)]
pub fn launch_patch() -> LaunchPatch<'static> {
    unsafe extern "C" {
        static luma_launch_patch: u8;
        static luma_launch_patch_open: u8;
        static luma_launch_patch_path: u8;
        static luma_launch_patch_end: u8;
    }
    let start = &raw const luma_launch_patch;
    let offset = |place: *const u8| place.addr() - start.addr();
    LaunchPatch {
        // SAFETY: the assembly has all bytes between the two symbols, and nothing changes them.
        code: unsafe {
            core::slice::from_raw_parts(start, offset(&raw const luma_launch_patch_end))
        },
        open_offset: offset(&raw const luma_launch_patch_open),
        path_offset: offset(&raw const luma_launch_patch_path),
    }
}
