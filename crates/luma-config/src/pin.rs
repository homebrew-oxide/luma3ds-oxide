// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use bytemuck::{Pod, Zeroable};

/// Content of the file that holds the PIN.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct PinData {
    pub magic: [u8; 4],
    pub format_version_major: u16,
    pub format_version_minor: u16,
    pub length_hash: [u8; 32],
    pub hash: [u8; 32],
}

const _: () = assert!(size_of::<PinData>() == 0x48);
