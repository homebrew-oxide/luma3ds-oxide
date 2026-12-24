// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Interface between the first stage and the kernel extension.
//!
//! The FIRM puts the extension at [`LOAD_ADDRESS`]. The first stage fills in [`Parameters`] and
//! patches the kernel, so that it calls into the [`header`] of the extension.

use bitflags::bitflags;
use bytemuck::{Pod, Zeroable};
use luma_config::{
    BootOptions, Config, McuFlags, MultiOptions, Options, PercentOverride, ScreenFilter,
};

use crate::boot::LAUNCHED_PATH_LEN;
use crate::layout;

/// Address that the extension runs at.
#[doc(alias = "K11EXT_VA")]
pub const BASE_ADDRESS: u32 = 0x7000_0000;
/// Physical address that the boot ROM or a FIRM loader copies the extension to.
pub const LOAD_ADDRESS: u32 = 0x1800_0000;

/// Offsets of what the first stage and the patched kernel use at the start of the extension.
pub mod header {
    /// Hook for the setup of the FCRAM layout.
    pub const START: u32 = 0x00;
    /// Hook for the setup of the MMU. It runs at physical addresses.
    pub const START_PHYSICAL: u32 = 0x04;
    pub const BIND_SGI0_HOOK: u32 = 0x08;
    /// Hook that runs when the kernel has filled in the configuration page.
    pub const CONFIG_HOOK: u32 = 0x0C;
    /// Handlers for undefined instructions, supervisor calls, prefetch aborts and data aborts.
    pub const EXCEPTION_HANDLERS: u32 = 0x10;
    /// Word with the virtual address of the end, including zeroed data.
    pub const END: u32 = 0x20;
    /// Word with the virtual address of [`super::Parameters`].
    pub const PARAMETERS: u32 = 0x24;
    /// Word that replaces a setting of the kernel: whether programs can handle their exceptions.
    pub const ENABLE_USER_EXCEPTION_HANDLERS: u32 = 0x28;
    pub const DEBUG_RESCHEDULE: u32 = 0x2C;
}

/// What the first stage tells the extension.
#[doc(alias = "KExtParameters")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct Parameters {
    /// Physical address that the extension moves itself to.
    #[doc(alias = "basePA")]
    pub base_address: u32,
    /// Bytes taken away from the SYSTEM memory region.
    #[doc(alias = "stolenSystemMemRegionSize")]
    pub stolen_system_memory: u32,
    /// Addresses of the handlers that [`header::EXCEPTION_HANDLERS`] replaces.
    pub original_handlers: [u32; 4],
    /// The extension stores the address of the first MMU table of each core here.
    #[doc(alias = "L1MMUTableAddrs")]
    pub mmu_tables: [u32; 4],
    /// Core 0 sets it when the extension is in place. The other cores wait for it.
    pub done: u8,
    #[doc(hidden)]
    pub _padding: [u8; 7],
    pub info: CfwInfo,
}
layout!(Parameters, 0x190, {
    base_address: 0x0, stolen_system_memory: 0x4, original_handlers: 0x8, mmu_tables: 0x18,
    done: 0x28, info: 0x30,
});

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Pod, Zeroable)]
    #[repr(transparent)]
    pub struct CfwFlags: u8 {
        const RELEASE = 1 << 0;
        #[doc(alias = "ISN3DS")]
        const NEW_3DS = 1 << 4;
        /// The system modules have to start the SD card, because the firmware does not.
        #[doc(alias = "needToInitSd")]
        const INITIALIZE_SD = 1 << 5;
        /// Luma3DS runs from the SD card and not from the CTRNAND.
        #[doc(alias = "isSdMode")]
        const SD_MODE = 1 << 6;
    }
}

/// Version and options of the running Luma3DS.
///
/// System modules get them one by one through [`crate::svc::SystemInfo`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct CfwInfo {
    pub magic: [u8; 4],
    pub version_major: u8,
    pub version_minor: u8,
    pub version_build: u8,
    pub flags: CfwFlags,
    pub commit_hash: u32,
    pub format_version_major: u16,
    pub format_version_minor: u16,
    pub options: Options,
    pub multi_options: MultiOptions,
    pub boot_options: BootOptions,
    pub splash_duration: u32,
    pub mcu_flags: McuFlags,
    pub volume_override: PercentOverride,
    pub volume_balance: i8,
    pub led_brightness_override: PercentOverride,
    #[doc(hidden)]
    pub _padding: u32,
    pub homebrew_title: u64,
    pub menu_combo: u32,
    pub plugin_loader_flags: u32,
    pub time_zone_offset: i16,
    #[doc(hidden)]
    pub _padding2: [u16; 3],
    pub top_filter: ScreenFilter,
    pub bottom_filter: ScreenFilter,
    pub twl_autoboot_title: u64,
    pub autoboot_memory_type: u8,
    pub autoboot_uses_ns: u8,
    /// Path of the running `boot.firm` in UTF-16, with a zero at the end.
    pub launched_path: [u16; LAUNCHED_PATH_LEN],
    #[doc(hidden)]
    pub _padding3: [u16; 2],
}
layout!(CfwInfo, 0x160, {
    magic: 0x0, version_major: 0x4, version_minor: 0x5, version_build: 0x6, flags: 0x7,
    commit_hash: 0x8, format_version_major: 0xC, format_version_minor: 0xE, options: 0x10,
    multi_options: 0x14, boot_options: 0x18, splash_duration: 0x1C, mcu_flags: 0x20,
    volume_override: 0x21, volume_balance: 0x22, led_brightness_override: 0x23,
    homebrew_title: 0x28, menu_combo: 0x30, plugin_loader_flags: 0x34, time_zone_offset: 0x38,
    top_filter: 0x40, bottom_filter: 0x78, twl_autoboot_title: 0xB0, autoboot_memory_type: 0xB8,
    autoboot_uses_ns: 0xB9, launched_path: 0xBA,
});

impl CfwInfo {
    pub const MAGIC: [u8; 4] = *b"LUMA";

    pub fn new(
        config: &Config,
        commit_hash: u32,
        flags: CfwFlags,
        launched_path: [u16; LAUNCHED_PATH_LEN],
    ) -> Self {
        let (version_major, version_minor, version_build) = crate::VERSION;
        Self {
            magic: Self::MAGIC,
            version_major,
            version_minor,
            version_build,
            flags,
            commit_hash,
            format_version_major: config.format_version_major,
            format_version_minor: config.format_version_minor,
            options: config.options,
            multi_options: config.multi_options,
            boot_options: config.boot_options,
            splash_duration: config.splash_duration,
            mcu_flags: config.mcu_flags,
            volume_override: config.volume_override,
            volume_balance: config.volume_balance,
            led_brightness_override: config.led_brightness_override,
            _padding: 0,
            homebrew_title: config.homebrew_title,
            menu_combo: config.menu_combo,
            plugin_loader_flags: config.plugin_loader_flags,
            time_zone_offset: config.time_zone_offset,
            _padding2: [0; 3],
            top_filter: config.top_filter,
            bottom_filter: config.bottom_filter,
            twl_autoboot_title: config.twl_autoboot_title,
            autoboot_memory_type: config.autoboot_memory_type,
            autoboot_uses_ns: config.autoboot_uses_ns,
            launched_path,
            _padding3: [0; 2],
        }
    }
}
