// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Options of Luma3DS and the forms they are stored in.
//!
//! The user edits `config.ini`. [`Config`] is what the first stage makes of it, and [`McuData`] are
//! the few bytes that survive in the MCU while the console is off. Older versions had a
//! `config.bin`, which Luma3DS only deletes.
#![no_std]
#![forbid(unsafe_code)]

mod mcu;
mod options;
mod pin;
mod screen_filter;

pub use mcu::{AudioRouting, McuData, McuFlags, PercentOverride, REGISTER_OFFSET, mcu_version};
pub use options::{BootOptions, MultiOption, MultiOptions, Options};
pub use pin::PinData;
pub use screen_filter::ScreenFilter;

use bytemuck::{Pod, Zeroable};

/// Name of the configuration file in the `luma` folder.
#[doc(alias = "CONFIG_FILE")]
pub const FILE_NAME: &str = "config.ini";
#[doc(alias = "CONFIG_VERSIONMAJOR")]
pub const FORMAT_VERSION_MAJOR: u16 = 3;
#[doc(alias = "CONFIG_VERSIONMINOR")]
pub const FORMAT_VERSION_MINOR: u16 = 16;

/// Title that DSi autoboot starts unless configured otherwise.
#[doc(alias = "AUTOBOOT_DEFAULT_TWL_TID")]
pub const DEFAULT_TWL_AUTOBOOT_TITLE: u64 = 0x0003_0004_4842_4C41;
/// Title that Luma3DS replaces with the homebrew launcher unless configured otherwise. A build with
/// the environment variable `HBLDR_DEFAULT_3DSX_TID` has another one.
#[doc(alias = "HBLDR_DEFAULT_3DSX_TID")]
pub const DEFAULT_HOMEBREW_TITLE: u64 = match option_env!("HBLDR_DEFAULT_3DSX_TID") {
    Some(digits) => match u64::from_str_radix(digits, 16) {
        Ok(title) => title,
        Err(_) => panic!("HBLDR_DEFAULT_3DSX_TID is not a hexadecimal number"),
    },
    None => 0x0004_0000_0D92_1E00,
};
/// What the menu calls [`DEFAULT_HOMEBREW_TITLE`], or the environment variable
/// `HBLDR_DEFAULT_3DSX_TITLE_NAME` of the build.
#[doc(alias = "HBLDR_DEFAULT_3DSX_TITLE_NAME")]
pub const DEFAULT_HOMEBREW_TITLE_NAME: &str = match option_env!("HBLDR_DEFAULT_3DSX_TITLE_NAME") {
    Some(name) => name,
    None => "hblauncher_loader",
};
/// L, Down and Select.
pub const DEFAULT_MENU_COMBO: u32 = 1 << 9 | 1 << 7 | 1 << 2;

/// All options, as the first stage keeps them in memory.
#[doc(alias = "CfgData")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct Config {
    pub format_version_major: u16,
    pub format_version_minor: u16,
    pub options: Options,
    pub multi_options: MultiOptions,
    pub boot_options: BootOptions,
    /// How long the splash screen stays, in milliseconds.
    pub splash_duration: u32,
    pub mcu_flags: McuFlags,
    pub volume_override: PercentOverride,
    /// See [`McuData::volume_balance`].
    pub volume_balance: i8,
    pub led_brightness_override: PercentOverride,
    /// Title that starts the homebrew launcher.
    pub homebrew_title: u64,
    /// Buttons that open the Rosalina menu, as bits of the HID register.
    pub menu_combo: u32,
    /// Bit 0 turns the plugin loader on.
    pub plugin_loader_flags: u32,
    /// Offset in minutes that is added to the time from the network.
    pub time_zone_offset: i16,
    #[doc(hidden)]
    pub _padding: [u16; 3],
    pub top_filter: ScreenFilter,
    pub bottom_filter: ScreenFilter,
    pub twl_autoboot_title: u64,
    /// Memory layout that autobooted homebrew runs with.
    pub autoboot_memory_type: u8,
    /// Not zero to start autobooted homebrew through NS.
    pub autoboot_uses_ns: u8,
    #[doc(hidden)]
    pub _padding2: [u8; 6],
}

const _: () = {
    use core::mem::offset_of;
    assert!(size_of::<Config>() == 0xB0);
    assert!(offset_of!(Config, options) == 0x4);
    assert!(offset_of!(Config, boot_options) == 0xC);
    assert!(offset_of!(Config, splash_duration) == 0x10);
    assert!(offset_of!(Config, mcu_flags) == 0x14);
    assert!(offset_of!(Config, volume_override) == 0x15);
    assert!(offset_of!(Config, volume_balance) == 0x16);
    assert!(offset_of!(Config, led_brightness_override) == 0x17);
    assert!(offset_of!(Config, homebrew_title) == 0x18);
    assert!(offset_of!(Config, menu_combo) == 0x20);
    assert!(offset_of!(Config, plugin_loader_flags) == 0x24);
    assert!(offset_of!(Config, time_zone_offset) == 0x28);
    assert!(offset_of!(Config, top_filter) == 0x30);
    assert!(offset_of!(Config, bottom_filter) == 0x68);
    assert!(offset_of!(Config, twl_autoboot_title) == 0xA0);
    assert!(offset_of!(Config, autoboot_memory_type) == 0xA8);
    assert!(offset_of!(Config, autoboot_uses_ns) == 0xA9);
};

impl Default for Config {
    /// The options of a new installation.
    fn default() -> Self {
        Self {
            format_version_major: FORMAT_VERSION_MAJOR,
            format_version_minor: FORMAT_VERSION_MINOR,
            options: Options::PATCH_VERSION_STRING,
            splash_duration: 3000,
            homebrew_title: DEFAULT_HOMEBREW_TITLE,
            menu_combo: DEFAULT_MENU_COMBO,
            top_filter: ScreenFilter::default(),
            bottom_filter: ScreenFilter::default(),
            twl_autoboot_title: DEFAULT_TWL_AUTOBOOT_TITLE,
            ..Self::zeroed()
        }
    }
}

impl Config {
    /// Whether the data has the format of this version. Any other is replaced by the default.
    pub const fn has_current_format(&self) -> bool {
        self.format_version_major == FORMAT_VERSION_MAJOR
            && self.format_version_minor == FORMAT_VERSION_MINOR
    }

    /// Takes over what the MCU has kept.
    pub const fn set_mcu_data(&mut self, data: &McuData) {
        self.boot_options = BootOptions(data.boot_options as u32);
        self.mcu_flags = data.flags;
        self.volume_override = data.volume_override;
        self.volume_balance = data.volume_balance;
        self.led_brightness_override = data.led_brightness_override;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_matches_upstream() {
        let config = Config::default();
        assert!(config.has_current_format());
        assert_eq!(config.options.bits(), 1 << 4);
        assert_eq!(config.multi_options.0, 0);
        assert_eq!(config.menu_combo, 0x284);
        assert_eq!(config.top_filter.temperature, 6500);
        assert_eq!(config.bottom_filter.gamma, [100_000_000; 3]);
        assert_eq!(config.volume_override.0, 0);
    }

    #[test]
    fn takes_over_mcu_data() {
        let data = McuData {
            boot_options: 0b1_0101,
            flags: McuFlags::FAHRENHEIT,
            volume_balance: -100,
            ..McuData::default()
        };
        let mut config = Config::default();
        config.set_mcu_data(&data);
        assert_eq!(config.boot_options.0, 0b1_0101);
        assert_eq!(config.mcu_flags, McuFlags::FAHRENHEIT);
        assert_eq!(config.volume_balance, -100);
        assert_eq!(config.volume_override, PercentOverride::UNSET);
    }
}
