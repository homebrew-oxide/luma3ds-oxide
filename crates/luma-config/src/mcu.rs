// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Options in the memory of the MCU, which survives while the console is off.

use bitflags::bitflags;
use bytemuck::{Pod, Zeroable};

bitflags! {
    #[doc(alias = "MCUCFG_FLAG")]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Pod, Zeroable)]
    #[repr(transparent)]
    pub struct McuFlags: u8 {
        #[doc(alias = "MCUCFG_FLAG_ENHANCE_TOP_SCREEN_COLORS")]
        const ENHANCE_TOP_SCREEN_COLORS = 1 << 0;
        #[doc(alias = "MCUCFG_FLAG_ENHANCE_BOTTOM_SCREEN_COLORS")]
        const ENHANCE_BOTTOM_SCREEN_COLORS = 1 << 1;
        /// Two bits with an [`AudioRouting`].
        #[doc(alias = "MCUCFG_FLAGS_AUDIO_ROUTING_MASK")]
        const AUDIO_ROUTING = 3 << 2;
        #[doc(alias = "MCUCFG_FLAG_TEMPERATURE_IN_FAHRENHEIT")]
        const FAHRENHEIT = 1 << 4;
    }
}

/// Where sound comes out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum AudioRouting {
    /// Headphones when they are plugged in.
    #[default]
    #[doc(alias = "AUDIO_ROUTING_AUTO")]
    Auto = 0,
    #[doc(alias = "AUDIO_ROUTING_SPEAKERS")]
    Speakers = 1,
    #[doc(alias = "AUDIO_ROUTING_HEADPHONES")]
    Headphones = 2,
}

impl McuFlags {
    #[doc(alias = "MCUCFG_FLAGS_AUDIO_ROUTING_SHIFT")]
    const AUDIO_ROUTING_SHIFT: u32 = 2;

    /// `None` for the value without a meaning.
    #[doc(alias = "LumaConfig_GetAudioRouting")]
    pub const fn audio_routing(self) -> Option<AudioRouting> {
        match self.bits() >> Self::AUDIO_ROUTING_SHIFT & 3 {
            0 => Some(AudioRouting::Auto),
            1 => Some(AudioRouting::Speakers),
            2 => Some(AudioRouting::Headphones),
            _ => None,
        }
    }

    pub const fn with_audio_routing(self, routing: AudioRouting) -> Self {
        let other = self.bits() & !Self::AUDIO_ROUTING.bits();
        Self::from_bits_retain(other | (routing as u8) << Self::AUDIO_ROUTING_SHIFT)
    }
}

/// A percentage that replaces a setting of the system. Turning it off keeps the percentage.
///
/// Bit 7 turns it off. The other bits are the percentage, and values above 100 stand for none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Pod, Zeroable)]
#[repr(transparent)]
pub struct PercentOverride(pub u8);

impl PercentOverride {
    /// Off and without a percentage.
    #[doc(alias("MCUCFG_UNSET_PERCENTAGE_OVERRIDE", "PCT_OVERRIDE_UNSET"))]
    pub const UNSET: Self = Self(0xFF);

    #[doc(alias = "PctOverride_IsEnabled")]
    pub const fn is_enabled(self) -> bool {
        self.0 & 0x80 == 0
    }

    #[doc(alias("PctOverride_GetPercentage", "PctOverride_HasValue"))]
    pub const fn percentage(self) -> Option<u8> {
        match self.0 & 0x7F {
            value @ 0..=100 => Some(value),
            _ => None,
        }
    }

    /// The percentage if it is turned on.
    #[doc(alias = "PctOverride_IsActive")]
    pub const fn active(self) -> Option<u8> {
        if self.is_enabled() {
            self.percentage()
        } else {
            None
        }
    }

    #[doc(alias = "PctOverride_SetEnabled")]
    pub const fn with_enabled(self, enabled: bool) -> Self {
        Self(if enabled {
            self.0 & 0x7F
        } else {
            self.0 | 0x80
        })
    }

    /// Values above 100 count as 100.
    #[doc(alias = "PctOverride_SetPercentage")]
    pub const fn with_percentage(self, percentage: u8) -> Self {
        let value = if percentage > 100 { 100 } else { percentage };
        Self(self.0 & 0x80 | value)
    }
}

/// The last bytes of the free area of the MCU, at [`REGISTER_OFFSET`].
///
/// The first four can change while the system runs. The checksum only covers the others.
#[doc(alias("CfgDataMcu", "LumaMcuConfig"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct McuData {
    pub flags: McuFlags,
    pub volume_override: PercentOverride,
    /// From -100 for left to 100 for right. Only for sound that goes through the first I2S line.
    pub volume_balance: i8,
    pub led_brightness_override: PercentOverride,
    /// See [`mcu_version`].
    pub luma_version: u16,
    /// Low byte of [`crate::BootOptions`].
    pub boot_options: u8,
    pub checksum: u8,
}

const _: () = {
    use core::mem::offset_of;
    assert!(size_of::<McuData>() == 8);
    assert!(offset_of!(McuData, led_brightness_override) == 3);
    assert!(offset_of!(McuData, luma_version) == 4);
    assert!(offset_of!(McuData, boot_options) == 6);
    assert!(offset_of!(McuData, checksum) == 7);
};

/// Offset of [`McuData`] in the 200 bytes that the MCU keeps for programs.
pub const REGISTER_OFFSET: u8 = 200 - size_of::<McuData>() as u8;

/// Form of the Luma3DS version in [`McuData`].
#[doc(alias = "MAKE_LUMA_VERSION_MCU")]
pub const fn mcu_version(major: u8, minor: u8, build: u8) -> u16 {
    (major as u16) << 8 | (minor as u16 & 0x1F) << 5 | build as u16 & 7
}

impl Default for McuData {
    /// Data without any version, for a console that has none yet.
    #[doc(alias = "resetConfigMcu")]
    fn default() -> Self {
        Self {
            volume_override: PercentOverride::UNSET,
            led_brightness_override: PercentOverride::UNSET,
            ..Self::zeroed()
        }
    }
}

impl McuData {
    /// Oldest version whose data still counts.
    pub const OLDEST_VERSION: u16 = mcu_version(10, 3, 0);

    #[doc(alias = "computeConfigMcuChecksum")]
    pub fn computed_checksum(&self) -> u8 {
        let [low, high] = self.luma_version.to_le_bytes();
        !(low.wrapping_add(high).wrapping_add(self.boot_options))
    }

    /// Whether a supported version of Luma3DS has written the data.
    pub fn is_valid(&self) -> bool {
        self.checksum == self.computed_checksum() && self.luma_version >= Self::OLDEST_VERSION
    }

    /// Replaces values without a meaning. The checksum does not cover these fields.
    pub fn sanitize(&mut self) {
        if self.flags.audio_routing().is_none() {
            self.flags = self.flags.with_audio_routing(AudioRouting::Auto);
        }
        if !(-100..=100).contains(&self.volume_balance) {
            self.volume_balance = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_order() {
        assert_eq!(mcu_version(13, 5, 0), 0x0DA0);
        assert!(mcu_version(13, 5, 0) > McuData::OLDEST_VERSION);
    }

    #[test]
    fn checks_only_the_covered_bytes() {
        let mut data = McuData {
            luma_version: mcu_version(13, 5, 0),
            boot_options: 3,
            ..McuData::default()
        };
        assert!(!data.is_valid());
        data.checksum = data.computed_checksum();
        assert_eq!(data.checksum, !(0xA0u8.wrapping_add(0x0D).wrapping_add(3)));
        assert!(data.is_valid());
        data.volume_balance = 7;
        assert!(data.is_valid());
        data.boot_options = 4;
        assert!(!data.is_valid());
    }

    #[test]
    fn sanitizes_values_without_meaning() {
        let mut data = McuData {
            flags: McuFlags::all(),
            volume_balance: 101,
            ..McuData::default()
        };
        data.sanitize();
        assert_eq!(data.flags, McuFlags::all() - McuFlags::AUDIO_ROUTING);
        assert_eq!(data.volume_balance, 0);
    }

    #[test]
    fn percentages() {
        let value = PercentOverride::UNSET;
        assert_eq!((value.is_enabled(), value.percentage()), (false, None));
        let value = value.with_percentage(120);
        assert_eq!((value.percentage(), value.active()), (Some(100), None));
        assert_eq!(value.with_enabled(true).active(), Some(100));
    }
}
