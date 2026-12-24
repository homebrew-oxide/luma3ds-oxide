// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! What the parts of Luma3DS hand to each other.
//!
//! The first stage runs on the ARM9 with a helper on the ARM11. It leaves [`kext::Parameters`] for
//! the kernel extension, which answers the system modules through the calls in [`svc`].
#![no_std]
#![forbid(unsafe_code)]

pub mod arm11;
pub mod boot;
pub mod crash;
pub mod crc;
pub mod kext;
pub mod shared_config;
pub mod svc;

/// Version of Luma3DS that programs see. Homebrew and plugins compare it with what they need.
pub const VERSION: (u8, u8, u8) = (13, 5, 0);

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
