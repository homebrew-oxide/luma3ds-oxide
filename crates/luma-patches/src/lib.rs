// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Finds and applies the patches for the firmware.
//!
//! Every function gets the part of the firmware that it changes. If the code in there does not look
//! as expected, the function returns [`PatchError`]. The first stage counts these errors and shows
//! their number to the user. What was already changed stays changed, because a firmware with a
//! failed patch never starts.
//!
//! Signature patches by an unknown author, for old firmware by SciresM and for prototypes by
//! PabloMK7. Code for firmware launches by delebile. Patches against writes to the FIRM partitions
//! by delebile. Idea for the patches of `svcBreak` from yellows8 and others on #3dsdev. Patches for
//! DSi firmware by Steveice10 and others.
#![no_std]
#![forbid(unsafe_code)]

mod code;
mod kernel11;
mod kernel9;
mod legacy;
mod process9;
mod prototype;
mod search;

pub use kernel9::{
    patch_exception_handlers, patch_panic, patch_supervisor_break, patch_unitinfo_value,
};
pub use kernel11::{Kernel11, patch_module_loading};
pub use legacy::{
    TWL_FILTER_SIZE, patch_agb_boot_splash, patch_legacy_kernel11, patch_legacy_module_loading,
    patch_legacy_signature_checks, patch_old_twl_flashcart_checks, patch_twl_filter,
    patch_twl_flashcart_checks, patch_twl_logo_checks, patch_twl_sha_checks,
    patch_twl_signature_checks, patch_twl_whitelist_checks,
};
pub use process9::{
    LaunchPatch, Process9, patch_access_checks, patch_developer_common_key_check,
    patch_firm_writes, patch_firmware_launches, patch_nand_ncch_check, patch_old_firm_writes,
    patch_old_signature_checks, patch_signature_checks, patch_ticket_wrapper,
    patch_title_version_checks, patch_zero_key_ncch_check,
};
pub use prototype::{patch_prototype_nand_signature_check, patch_prototype_unitinfo};
pub use search::find;

/// The code does not look as expected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PatchError;

impl core::fmt::Display for PatchError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("a patch does not fit the firmware")
    }
}

impl core::error::Error for PatchError {}

pub type Result<T = ()> = core::result::Result<T, PatchError>;

/// Version of a firmware title on the CTRNAND.
///
/// The numbers of the two console models have nothing to do with each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FirmVersion(pub u32);

impl FirmVersion {
    /// Firmware from a file and firmware on consoles for developers. Counts as newer than all others.
    pub const UNKNOWN: Self = Self(u32::MAX);
}

/// Firmware from the time before the console was released.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum Prototype {
    /// SDK 0.10.2.
    V236 = 236,
    /// Early SDK 0.10.0.
    V238 = 238,
    /// SDK 0.9, probably 0.9.7.
    V243 = 243,
    /// SDK 0.12.
    V1200 = 1200,
}
