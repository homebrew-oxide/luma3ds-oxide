// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Answers of `GetSystemInfo` about Luma3DS.

use luma_abi::boot::LAUNCHED_PATH_LEN;
use luma_abi::kext::{CfwFlags, CfwInfo};
use luma_abi::svc::SystemInfo;

/// What [`SystemInfo`] covers besides [`CfwInfo`].
#[derive(Clone, Copy, Debug)]
pub struct RuntimeInfo {
    pub led_brightness_override: u8,
    pub is_thread_redirection_disabled: bool,
    pub application_memory_size: u32,
    pub extension_address: u32,
    pub extension_size: u32,
    pub stolen_system_memory: u32,
}

/// Value of a parameter of [`luma_abi::svc::system_info_type::CFW`], if it exists.
pub fn cfw_info(parameter: u32, info: &CfwInfo, runtime: &RuntimeInfo) -> Option<i64> {
    if let offset @ 0..0x100 = parameter.wrapping_sub(SystemInfo::LAUNCHED_PATH.0) {
        return Some(launched_path(&info.launched_path, offset));
    }
    let flag = |flag| i64::from(info.flags.contains(flag));
    let (top, bottom) = (&info.top_filter, &info.bottom_filter);
    Some(match SystemInfo(parameter) {
        SystemInfo::VERSION => {
            let version = [
                0,
                info.version_build,
                info.version_minor,
                info.version_major,
            ];
            i32::from_le_bytes(version).into()
        }
        SystemInfo::COMMIT_HASH => info.commit_hash.into(),
        SystemInfo::CONFIG_FORMAT_VERSION => (i32::from(info.format_version_major) << 16
            | i32::from(info.format_version_minor))
        .into(),
        SystemInfo::OPTIONS => info.options.bits().into(),
        SystemInfo::MULTI_OPTIONS => info.multi_options.0.into(),
        SystemInfo::BOOT_OPTIONS => info.boot_options.0.into(),
        SystemInfo::SPLASH_DURATION => info.splash_duration.into(),
        SystemInfo::VOLUME_OVERRIDE => info.volume_override.0.into(),
        SystemInfo::VOLUME_BALANCE => info.volume_balance.into(),
        SystemInfo::LED_BRIGHTNESS_OVERRIDE => runtime.led_brightness_override.into(),
        SystemInfo::MCU_FLAGS => info.mcu_flags.bits().into(),
        SystemInfo::TWL_AUTOBOOT_TITLE => info.twl_autoboot_title as i64,
        SystemInfo::AUTOBOOT_MEMORY_TYPE => info.autoboot_memory_type.into(),
        SystemInfo::AUTOBOOT_USES_NS => info.autoboot_uses_ns.into(),
        SystemInfo::APPLICATION_MEMORY_SIZE => runtime.application_memory_size.into(),
        SystemInfo::HOMEBREW_TITLE => info.homebrew_title as i64,
        SystemInfo::MENU_COMBO => info.menu_combo.into(),
        SystemInfo::TOP_TEMPERATURE => top.temperature.into(),
        SystemInfo::TIME_ZONE_OFFSET => info.time_zone_offset.into(),
        SystemInfo::TOP_GAMMA => top.gamma[0],
        SystemInfo::TOP_CONTRAST => top.contrast[0],
        SystemInfo::TOP_INVERT => top.invert.into(),
        SystemInfo::BOTTOM_TEMPERATURE => bottom.temperature.into(),
        SystemInfo::BOTTOM_GAMMA => bottom.gamma[0],
        SystemInfo::BOTTOM_CONTRAST => bottom.contrast[0],
        SystemInfo::BOTTOM_INVERT => bottom.invert.into(),
        SystemInfo(0x110) => top.gamma[1],
        SystemInfo(0x111) => top.gamma[2],
        SystemInfo(0x112) => top.contrast[1],
        SystemInfo(0x113) => top.contrast[2],
        SystemInfo(0x114) => bottom.gamma[1],
        SystemInfo(0x115) => bottom.gamma[2],
        SystemInfo(0x116) => bottom.contrast[1],
        SystemInfo(0x117) => bottom.contrast[2],
        SystemInfo::PLUGIN_LOADER_FLAGS => info.plugin_loader_flags.into(),
        SystemInfo::THREAD_REDIRECTION_DISABLED => runtime.is_thread_redirection_disabled.into(),
        SystemInfo::IS_RELEASE => flag(CfwFlags::RELEASE),
        SystemInfo::IS_NEW_3DS => flag(CfwFlags::NEW_3DS),
        SystemInfo::INITIALIZE_SD => flag(CfwFlags::INITIALIZE_SD),
        SystemInfo::IS_SD_MODE => flag(CfwFlags::SD_MODE),
        SystemInfo::KERNEL_EXTENSION => {
            i64::from(runtime.extension_address) << 32 | i64::from(runtime.extension_size)
        }
        SystemInfo::STOLEN_SYSTEM_MEMORY => runtime.stolen_system_memory.into(),
        _ => return None,
    })
}

/// Eight bytes of the path from `offset` on, with zero bytes behind its end.
fn launched_path(path: &[u16; LAUNCHED_PATH_LEN], offset: u32) -> i64 {
    let bytes = path
        .iter()
        .flat_map(|unit| unit.to_le_bytes())
        .skip(offset as usize);
    let mut value = [0; 8];
    value
        .iter_mut()
        .zip(bytes)
        .for_each(|(target, byte)| *target = byte);
    i64::from_le_bytes(value)
}

#[cfg(test)]
mod tests {
    use bytemuck::Zeroable;
    use luma_config::PercentOverride;

    use super::*;

    const RUNTIME: RuntimeInfo = RuntimeInfo {
        led_brightness_override: 7,
        is_thread_redirection_disabled: true,
        application_memory_size: 0x400_0000,
        extension_address: 0xAEBF_5000,
        extension_size: 0xB000,
        stolen_system_memory: 0xA000,
    };

    #[test]
    fn values_have_the_sign_of_upstream() {
        let mut info = CfwInfo::zeroed();
        info.version_major = 13;
        info.version_minor = 5;
        info.version_build = 1;
        info.volume_balance = -5;
        info.volume_override = PercentOverride(0xFF);
        info.time_zone_offset = -60;
        info.commit_hash = 0xFFFF_FFFF;
        info.top_filter.gamma = [1, 2, 3];
        info.top_filter.contrast = [4, 5, 6];
        info.bottom_filter.gamma = [7, 8, 9];
        info.bottom_filter.contrast = [10, 11, -12];
        info.flags = CfwFlags::NEW_3DS | CfwFlags::SD_MODE;
        let get = |parameter: SystemInfo| cfw_info(parameter.0, &info, &RUNTIME);

        assert_eq!(get(SystemInfo::VERSION), Some(0x0D05_0100));
        assert_eq!(get(SystemInfo::COMMIT_HASH), Some(0xFFFF_FFFF));
        assert_eq!(get(SystemInfo::VOLUME_BALANCE), Some(-5));
        assert_eq!(get(SystemInfo::VOLUME_OVERRIDE), Some(0xFF));
        assert_eq!(get(SystemInfo::LED_BRIGHTNESS_OVERRIDE), Some(7));
        assert_eq!(get(SystemInfo::TIME_ZONE_OFFSET), Some(-60));
        for channel in 0..3 {
            let index = i64::from(channel);
            assert_eq!(get(SystemInfo::top_gamma(channel)), Some(1 + index));
            assert_eq!(get(SystemInfo::top_contrast(channel)), Some(4 + index));
            assert_eq!(get(SystemInfo::bottom_gamma(channel)), Some(7 + index));
        }
        assert_eq!(get(SystemInfo::bottom_contrast(2)), Some(-12));
        assert_eq!(get(SystemInfo::IS_NEW_3DS), Some(1));
        assert_eq!(get(SystemInfo::IS_RELEASE), Some(0));
        assert_eq!(
            get(SystemInfo::KERNEL_EXTENSION),
            Some(0xAEBF_5000_0000_B000u64 as i64)
        );
        assert_eq!(get(SystemInfo(0x106)), None);
        assert_eq!(get(SystemInfo(0xB)), None);
        assert_eq!(get(SystemInfo(0x500)), None);
        assert_eq!(get(SystemInfo(u32::MAX)), None);
    }

    #[test]
    fn path_comes_in_pieces() {
        let mut info = CfwInfo::zeroed();
        for (unit, character) in info
            .launched_path
            .iter_mut()
            .zip("sdmc:/boot.firm".encode_utf16())
        {
            *unit = character;
        }
        info.launched_path[80] = 0x4241;
        let get = |offset: u32| cfw_info(0x400 + offset, &info, &RUNTIME);
        assert_eq!(get(0), Some(i64::from_le_bytes(*b"s\0d\0m\0c\0")));
        assert_eq!(get(9), Some(i64::from_le_bytes(*b"\0/\0b\0o\0o")));
        assert_eq!(get(156), Some(0x4241_0000_0000));
        assert_eq!(get(161), Some(0x42));
        assert_eq!(get(162), Some(0));
        assert_eq!(get(0xFF), Some(0));
    }
}
