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

/// A build with the environment variable `BUILD_FOR_EXPLOIT_DEV` at 1, for work on exploits. It
/// leaves the kernel extension, the patches for firmware launches and all system modules but Loader
/// out, and randomizes the addresses of programs.
#[doc(alias = "BUILD_FOR_EXPLOIT_DEV")]
pub const IS_FOR_EXPLOIT_DEVELOPMENT: bool = matches!(
    option_env!("BUILD_FOR_EXPLOIT_DEV"),
    Some(value) if matches!(value.as_bytes(), b"1")
);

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
