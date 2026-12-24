// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use bitflags::bitflags;
use bytemuck::{Pod, Zeroable};

bitflags! {
    /// Options that are on or off.
    #[doc(alias("singleOptions", "CONFIG"))]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Pod, Zeroable)]
    #[repr(transparent)]
    pub struct Options: u32 {
        #[doc(alias = "AUTOBOOTEMU")]
        const AUTOBOOT_EMUNAND = 1 << 0;
        #[doc(alias = "LOADEXTFIRMSANDMODULES")]
        const EXTERNAL_FIRMWARE_AND_MODULES = 1 << 1;
        #[doc(alias = "PATCHGAMES")]
        const GAME_PATCHING = 1 << 2;
        #[doc(alias = "REDIRECTAPPTHREADS")]
        const REDIRECT_APP_THREADS = 1 << 3;
        #[doc(alias = "PATCHVERSTRING")]
        const PATCH_VERSION_STRING = 1 << 4;
        #[doc(alias = "SHOWGBABOOT")]
        const SHOW_GBA_BOOT_SCREEN = 1 << 5;
        #[doc(alias = "PATCHUNITINFO")]
        const PATCH_UNITINFO = 1 << 6;
        #[doc(alias = "ENABLEDSIEXTFILTER")]
        const DSI_EXTERNAL_FILTER = 1 << 7;
        #[doc(alias = "DISABLEARM11EXCHANDLERS")]
        const DISABLE_ARM11_EXCEPTION_HANDLERS = 1 << 8;
        #[doc(alias = "ENABLESAFEFIRMROSALINA")]
        const SAFE_FIRM_ROSALINA = 1 << 9;
    }
}

impl Options {
    /// Options with a lower bit show up in the configuration menu. The rest is only in `config.ini`.
    #[doc(alias = "NUMCONFIGURABLE")]
    pub const CONFIGURABLE_COUNT: u32 = 6;
}

/// Options with up to four values.
#[doc(alias = "multiOptions")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum MultiOption {
    /// EmuNAND that boots without a button, from zero.
    #[doc(alias = "DEFAULTEMU")]
    DefaultEmunand = 0,
    /// Zero is the brightest.
    #[doc(alias = "BRIGHTNESS")]
    Brightness = 1,
    /// Off, before payloads, after payloads.
    #[doc(alias = "SPLASH")]
    Splash = 2,
    /// No PIN, or one of four, six or eight digits.
    #[doc(alias = "PIN")]
    Pin = 3,
    /// Bit 0 for the clock and bit 1 for the L2 cache of the New 3DS.
    #[doc(alias = "NEWCPU")]
    NewCpu = 4,
    /// Off, 3DS, DSi.
    #[doc(alias = "AUTOBOOTMODE")]
    AutobootMode = 5,
}

/// The values of all [`MultiOption`]s, two bits each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Pod, Zeroable)]
#[repr(transparent)]
pub struct MultiOptions(pub u32);

impl MultiOptions {
    #[doc(alias = "MULTICONFIG")]
    pub const fn get(self, option: MultiOption) -> u32 {
        self.0 >> (2 * option as u32) & 3
    }

    /// Stores the low two bits of `value`.
    pub const fn set(&mut self, option: MultiOption, value: u32) {
        let shift = 2 * option as u32;
        self.0 = self.0 & !(3 << shift) | (value & 3) << shift;
    }
}

/// What the console booted with last. A restart without buttons uses the same again.
#[doc(alias = "BOOTCONFIG")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Pod, Zeroable)]
#[repr(transparent)]
pub struct BootOptions(pub u32);

impl BootOptions {
    pub const fn new(emunand: bool, index: u32, no_force: bool, ntrcard: bool) -> Self {
        Self((ntrcard as u32) << 4 | (no_force as u32) << 3 | (index & 3) << 1 | emunand as u32)
    }

    #[doc(alias = "BOOTCFG_NAND")]
    pub const fn is_emunand(self) -> bool {
        self.0 & 1 != 0
    }

    #[doc(alias = "BOOTCFG_EMUINDEX")]
    pub const fn emunand_index(self) -> u32 {
        self.0 >> 1 & 3
    }

    /// Whether the next restart must not use these options again.
    #[doc(alias = "BOOTCFG_NOFORCEFLAG")]
    pub const fn no_force(self) -> bool {
        self.0 >> 3 & 1 != 0
    }

    /// Whether the console booted from a DS cartridge.
    #[doc(alias = "BOOTCFG_NTRCARDBOOT")]
    pub const fn is_ntrcard_boot(self) -> bool {
        self.0 >> 4 & 1 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_options_do_not_touch_each_other() {
        let mut options = MultiOptions(u32::MAX);
        options.set(MultiOption::Splash, 1);
        assert_eq!(options.0, 0xFFFF_FFDF);
        assert_eq!(options.get(MultiOption::Splash), 1);
        options.set(MultiOption::AutobootMode, 6);
        assert_eq!(options.get(MultiOption::AutobootMode), 2);
        assert_eq!(options.get(MultiOption::NewCpu), 3);
    }

    #[test]
    fn boot_options_pack_like_upstream() {
        let options = BootOptions::new(true, 2, false, true);
        assert_eq!(options.0, 0b1_0101);
        assert!(options.is_emunand() && options.is_ntrcard_boot() && !options.no_force());
        assert_eq!(options.emunand_index(), 2);
    }
}
