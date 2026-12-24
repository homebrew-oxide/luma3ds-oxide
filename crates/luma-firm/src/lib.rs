// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Loads, checks and patches firmware and payloads.
//!
//! [`Loader::load`] puts a FIRM to [`FIRM_ADDRESS`] and [`Loader::patch`] makes it ready to start.
//! Payloads come from [`Loader::load_payload`]. The chainloader copies the sections and starts both
//! processors.
//!
//! [`DeliverArgument`] is what the firmware of 3DS and DSi titles leaves in memory for the next
//! start.
#![no_std]
#![deny(unsafe_code)]

mod compression;
mod deliver;
mod error;
mod extension;
mod image;
mod launch;
mod legacy;
mod load;
mod memory;
mod modules;
mod native;
mod prototype;

pub use deliver::{DeliverArgument, RestartConsole};
pub use error::Error;
pub use launch::Start;
#[cfg(target_arch = "arm")]
pub use launch::launch_patch;
pub use load::{Firmware, FirmwareFiles};
pub use memory::{FIRM_ADDRESS, Memory};
pub use native::{EmuNandPatch, Patched};

use luma_arm9_hw::soc::Model;
use luma_crypto::{Aes, AesRegisters, Keys, Sha, ShaRegisters};

pub type Result<T = ()> = core::result::Result<T, Error>;

/// Everything that loading and patching needs.
pub struct Loader<'a, F, A = AesRegisters, H = ShaRegisters> {
    pub memory: Memory<'a>,
    pub files: F,
    pub aes: Aes<A>,
    pub sha: Sha<H>,
    pub keys: &'a Keys,
    pub model: Model,
}
