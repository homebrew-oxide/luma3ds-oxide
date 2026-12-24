// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! How the console started and which firmware it is about to run.

/// NAND that the firmware uses.
#[doc(alias = "FirmwareSource")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum NandType {
    #[default]
    #[doc(alias = "FIRMWARE_SYSNAND")]
    SysNand = 0,
    /// A copy on the SD card.
    #[doc(alias = "FIRMWARE_EMUNAND")]
    EmuNand = 1,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum FirmwareType {
    #[default]
    #[doc(alias = "NATIVE_FIRM")]
    Native = 0,
    /// Runs DSi and DS titles.
    #[doc(alias = "TWL_FIRM")]
    Twl = 1,
    /// Runs GBA titles.
    #[doc(alias = "AGB_FIRM")]
    Agb = 2,
    #[doc(alias = "SAFE_FIRM")]
    Safe = 3,
    #[doc(alias = "SYSUPDATER_FIRM")]
    SystemUpdater = 4,
    /// Versions 1.x and 2.x.
    #[doc(alias = "NATIVE_FIRM1X2X")]
    Native1x2x = 5,
    #[doc(alias = "NATIVE_PROTOTYPE")]
    NativePrototype = 6,
}

/// What started Luma3DS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum BootType {
    /// boot9strap from the NAND.
    #[doc(alias = "B9S")]
    Boot9strap = 0,
    /// boot9strap from a DS cartridge.
    #[doc(alias = "B9SNTR")]
    Boot9strapNtr = 1,
    #[doc(alias = "FIRM0")]
    Firm0 = 2,
    #[doc(alias = "FIRM1")]
    Firm1 = 3,
    /// Firmware that starts other firmware.
    #[doc(alias = "FIRMLAUNCH")]
    FirmLaunch = 4,
    /// The boot ROM, from a DS cartridge.
    #[doc(alias = "NTR")]
    Ntr = 5,
}

/// Size of the path of the running `boot.firm` in UTF-16 units, with a zero at the end.
pub const LAUNCHED_PATH_LEN: usize = 80 + 1;
