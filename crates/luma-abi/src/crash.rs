// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Crash dumps, which the exception handlers leave in memory and the next start saves to a file.

use bytemuck::{Pod, Zeroable};

use crate::layout;

/// Physical address of the dump that survives the restart.
#[doc(alias = "FINAL_BUFFER")]
pub const DUMP_ADDRESS: u32 = 0x2500_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ExceptionType {
    Fiq = 0,
    UndefinedInstruction = 1,
    PrefetchAbort = 2,
    DataAbort = 3,
}

/// Start of a crash dump. Registers, code, stack and additional data follow in this order.
#[doc(alias = "ExceptionDumpHeader")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct DumpHeader {
    pub magic: [u32; 2],
    pub version_minor: u16,
    pub version_major: u16,
    /// 9 or 11.
    pub processor: u16,
    pub core: u16,
    /// An [`ExceptionType`].
    #[doc(alias = "type")]
    pub exception: u32,
    /// Size of everything, in bytes like the sizes that follow.
    pub total_size: u32,
    pub register_dump_size: u32,
    pub code_dump_size: u32,
    pub stack_dump_size: u32,
    pub additional_data_size: u32,
}
layout!(DumpHeader, 0x28, {
    magic: 0x0, version_minor: 0x8, version_major: 0xA, processor: 0xC, core: 0xE, exception: 0x10,
    total_size: 0x14, register_dump_size: 0x18, code_dump_size: 0x1C, stack_dump_size: 0x20,
    additional_data_size: 0x24,
});

impl DumpHeader {
    pub const MAGIC: [u32; 2] = [0xDEAD_C0DE, 0xDEAD_CAFE];
    pub const VERSION_MAJOR: u16 = 1;
    pub const VERSION_MINOR: u16 = 3;
}
