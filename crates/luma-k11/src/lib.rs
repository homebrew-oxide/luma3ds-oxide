// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Structures and logic of the kernel extension that need no kernel.
//!
//! Addresses are plain `u32` values here. The extension itself turns them into pointers.
#![no_std]
#![forbid(unsafe_code)]

pub mod arm;
pub mod crash;
pub mod locale;
pub mod mmu;
pub mod objects;
pub mod process;
pub mod request;
pub mod result;
pub mod session;
pub mod symbols;
pub mod syscall_filter;
pub mod system_info;
pub mod thread;

/// Checks size and field offsets against upstream.
macro_rules! layout {
    ($type:ty, $size:literal, { $($field:ident: $offset:literal),* $(,)? }) => {
        const _: () = {
            assert!(size_of::<$type>() == $size);
            $(assert!(core::mem::offset_of!($type, $field) == $offset);)*
        };
    };
}
use layout;

/// Version of the official kernel, as it stands in the configuration page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct KernelVersion(pub u32);

impl KernelVersion {
    /// The major number is 2 for all versions that Luma3DS supports.
    #[doc(alias = "GET_VERSION_MINOR")]
    pub const fn minor(self) -> u32 {
        self.0 >> 16 & 0xFF
    }
}
