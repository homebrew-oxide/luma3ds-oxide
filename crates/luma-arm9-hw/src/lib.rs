// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Hardware that the ARM9 of the 3DS drives directly.
//!
//! The registers exist on the console only. On other computers the crate compiles, so that the
//! crates above it can be tested, but every access to a register crashes.
#![no_std]

pub mod cache;
pub mod exceptions;
pub mod i2c;
pub mod input;
pub mod power;
pub mod soc;
pub mod timer;
