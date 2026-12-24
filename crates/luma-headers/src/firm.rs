// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH

use bytemuck::{Pod, Zeroable};

use crate::layout;

/// How the boot ROM copies a section to its address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum CopyMethod {
    /// DMA unit of the ARM9.
    Ndma = 0,
    /// DMA unit of the ARM11.
    Xdma = 1,
    Memcpy = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct FirmSection {
    /// From the start of the FIRM. Zero for a section that is not there.
    pub offset: u32,
    pub address: u32,
    pub size: u32,
    /// A [`CopyMethod`].
    #[doc(alias = "procType")]
    pub copy_method: u32,
    /// SHA-256 of the data.
    pub hash: [u8; 0x20],
}
layout!(FirmSection, 0x30, { offset: 0x0, address: 0x4, size: 0x8, copy_method: 0xC, hash: 0x10 });

/// Start of a FIRM, without the signature that follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct Firm {
    pub magic: [u8; 4],
    /// Zero, or the boot priority.
    pub priority: u32,
    /// Zero when the ARM11 has nothing to run.
    pub arm11_entry: u32,
    pub arm9_entry: u32,
    pub reserved: [u8; 0x30],
    pub sections: [FirmSection; 4],
}
layout!(Firm, 0x100, {
    magic: 0x0, priority: 0x4, arm11_entry: 0x8, arm9_entry: 0xC, reserved: 0x10, sections: 0x40,
});

impl Firm {
    pub const MAGIC: [u8; 4] = *b"FIRM";
    /// Size of the header with its signature. The first section can start here.
    pub const HEADER_SIZE: u32 = 0x200;
}

/// Header of the encrypted ARM9 section of New 3DS firmware.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct Arm9Bin {
    pub key_x: [u8; 0x10],
    pub key_y: [u8; 0x10],
    pub counter: [u8; 0x10],
    /// Size of the encrypted data as decimal digits.
    pub size: [u8; 8],
    pub reserved: [u8; 8],
    pub control_block: [u8; 0x10],
    /// `K9L` and a version, or [`u8::MAX`] in the first version.
    pub magic: [u8; 4],
    pub reserved2: [u8; 0xC],
    #[doc(alias = "slot0x16keyX")]
    pub slot_0x16_key_x: [u8; 0x10],
}
layout!(Arm9Bin, 0x70, {
    key_x: 0x0, key_y: 0x10, counter: 0x20, size: 0x30, reserved: 0x38, control_block: 0x40,
    magic: 0x50, reserved2: 0x54, slot_0x16_key_x: 0x60,
});
