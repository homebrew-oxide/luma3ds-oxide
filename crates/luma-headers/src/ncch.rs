// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH

use bytemuck::{Pod, Zeroable};

use crate::layout;

/// Unit of most sizes and offsets in an NCCH.
pub const MEDIA_UNIT: u32 = 0x200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct CodeSetInfo {
    pub address: u32,
    /// Size in memory, in pages.
    #[doc(alias = "phyRegionSize")]
    pub page_count: u32,
    pub size: u32,
}
layout!(CodeSetInfo, 0xC, { address: 0x0, page_count: 0x4, size: 0x8 });

#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct SystemInfo {
    pub save_data_size: [u32; 2],
    pub jump_id: [u32; 2],
    pub reserved: [u8; 0x30],
}
layout!(SystemInfo, 0x40, { save_data_size: 0x0, jump_id: 0x8, reserved: 0x10 });

#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct SystemControlInfo {
    /// Padded with zero bytes.
    #[doc(alias = "appTitle")]
    pub name: [u8; 8],
    pub reserved: [u8; 5],
    /// Bit 0 for compressed code, bit 1 for a title on the SD card.
    pub flags: u8,
    pub remaster_version: [u8; 2],
    pub text: CodeSetInfo,
    pub stack_size: u32,
    pub rodata: CodeSetInfo,
    pub reserved2: [u8; 4],
    pub data: CodeSetInfo,
    pub bss_size: u32,
    /// Title IDs of the system modules that the title needs.
    #[doc(alias = "depends")]
    pub dependencies: [[u8; 8]; 48],
    pub system_info: SystemInfo,
}
layout!(SystemControlInfo, 0x200, {
    name: 0x0, reserved: 0x8, flags: 0xD, remaster_version: 0xE, text: 0x10, stack_size: 0x1C,
    rodata: 0x20, reserved2: 0x2C, data: 0x30, bss_size: 0x3C, dependencies: 0x40,
    system_info: 0x1C0,
});

/// Extended header of an NCCH that holds a program.
///
/// `ctru-services` has the whole access control information for system modules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct ExHeader {
    pub system_control_info: SystemControlInfo,
    #[doc(alias = "aci")]
    pub access_control_info: [u8; 0x200],
    #[doc(alias = "accessDescSig")]
    pub access_descriptor_signature: [u8; 0x100],
    pub ncch_public_key: [u8; 0x100],
    #[doc(alias = "aciLim")]
    pub access_control_limits: [u8; 0x200],
}
layout!(ExHeader, 0x800, {
    system_control_info: 0x0, access_control_info: 0x200, access_descriptor_signature: 0x400,
    ncch_public_key: 0x500, access_control_limits: 0x600,
});

/// Header of an NCCH. Sizes and offsets are in [`MEDIA_UNIT`]s, except for the extended header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct Ncch {
    /// RSA-2048 with SHA-256 over the rest of the header.
    pub signature: [u8; 0x100],
    pub magic: [u8; 4],
    pub content_size: u32,
    pub partition_id: [u8; 8],
    pub maker_code: [u8; 2],
    pub version: u16,
    pub reserved: [u8; 4],
    #[doc(alias = "programID")]
    pub program_id: [u8; 8],
    pub reserved2: [u8; 0x10],
    pub logo_hash: [u8; 0x20],
    pub product_code: [u8; 0x10],
    #[doc(alias = "exHeaderHash")]
    pub extended_header_hash: [u8; 0x20],
    /// In bytes.
    #[doc(alias = "exHeaderSize")]
    pub extended_header_size: u32,
    pub reserved3: u32,
    pub flags: [u8; 8],
    pub plain_offset: u32,
    pub plain_size: u32,
    pub logo_offset: u32,
    pub logo_size: u32,
    pub exefs_offset: u32,
    pub exefs_size: u32,
    pub exefs_hash_size: u32,
    pub reserved4: u32,
    pub romfs_offset: u32,
    pub romfs_size: u32,
    pub romfs_hash_size: u32,
    pub reserved5: u32,
    /// SHA-256 of the first [`Self::exefs_hash_size`] units.
    pub exefs_hash: [u8; 0x20],
    pub romfs_hash: [u8; 0x20],
}
layout!(Ncch, 0x200, {
    signature: 0x0, magic: 0x100, content_size: 0x104, partition_id: 0x108, maker_code: 0x110,
    version: 0x112, reserved: 0x114, program_id: 0x118, reserved2: 0x120, logo_hash: 0x130,
    product_code: 0x150, extended_header_hash: 0x160, extended_header_size: 0x180,
    reserved3: 0x184, flags: 0x188, plain_offset: 0x190, plain_size: 0x194, logo_offset: 0x198,
    logo_size: 0x19C, exefs_offset: 0x1A0, exefs_size: 0x1A4, exefs_hash_size: 0x1A8,
    reserved4: 0x1AC, romfs_offset: 0x1B0, romfs_size: 0x1B4, romfs_hash_size: 0x1B8,
    reserved5: 0x1BC, exefs_hash: 0x1C0, romfs_hash: 0x1E0,
});

impl Ncch {
    pub const MAGIC: [u8; 4] = *b"NCCH";
}

#[doc(alias = "ExeFsFileHeader")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct ExeFsFile {
    /// Padded with zero bytes.
    pub name: [u8; 8],
    /// In bytes from the end of the [`ExeFsHeader`].
    pub offset: u32,
    /// In bytes.
    pub size: u32,
}
layout!(ExeFsFile, 0x10, { name: 0x0, offset: 0x8, size: 0xC });

#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct ExeFsHeader {
    pub files: [ExeFsFile; 10],
    pub reserved: [u8; 0x20],
    /// SHA-256 of the files. The hash of the first file is the last one here.
    pub file_hashes: [[u8; 0x20]; 10],
}
layout!(ExeFsHeader, 0x200, { files: 0x0, reserved: 0xA0, file_hashes: 0xC0 });

/// Start of an NCCH that holds a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct Cxi {
    pub ncch: Ncch,
    #[doc(alias = "exHeader")]
    pub extended_header: ExHeader,
}
layout!(Cxi, 0xA00, { ncch: 0x0, extended_header: 0x200 });
