// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Settings that the menu changes while the system runs.

use core::sync::atomic::{AtomicBool, AtomicI16, AtomicU32, Ordering::*};

use ctru_services::mcuhwc::McuHwc;
use ctru_sys::Result;
use ctru_sys::sync::Mutex;
use luma_abi::svc::SystemInfo;
use luma_config::{DEFAULT_MENU_COMBO, McuFlags, PercentOverride, REGISTER_OFFSET};

use crate::{filters, system, system_config};

static MENU_COMBO: AtomicU32 = AtomicU32::new(DEFAULT_MENU_COMBO);
static TIME_ZONE_OFFSET: AtomicI16 = AtomicI16::new(0);
static PLUGIN_LOADER_ENABLED: AtomicBool = AtomicBool::new(false);
static SAVE_REQUESTED: AtomicBool = AtomicBool::new(false);
static MCU: Mutex<McuSettings> = Mutex::new(McuSettings {
    flags: McuFlags::empty(),
    volume_override: PercentOverride::UNSET,
    volume_balance: 0,
    led_brightness_override: PercentOverride::UNSET,
});

/// The settings that the MCU keeps while the console is off.
#[doc(alias = "lumaMcuConfig")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct McuSettings {
    pub flags: McuFlags,
    pub volume_override: PercentOverride,
    /// See [`luma_config::McuData::volume_balance`].
    pub volume_balance: i8,
    pub led_brightness_override: PercentOverride,
}

/// Takes over what the first stage has read.
#[doc(alias = "LumaConfig_LoadMcuConfig")]
pub fn load() {
    let combo = system::info(SystemInfo::MENU_COMBO) as u32;
    if combo != 0 {
        MENU_COMBO.store(combo, Release);
    }
    let offset = system::info(SystemInfo::TIME_ZONE_OFFSET) as i16;
    TIME_ZONE_OFFSET.store(offset, Release);
    set_plugin_loader_enabled(system::info(SystemInfo::PLUGIN_LOADER_FLAGS) & 1 != 0);
    *MCU.lock() = McuSettings {
        flags: McuFlags::from_bits_retain(system::info(SystemInfo::MCU_FLAGS) as u8),
        volume_override: PercentOverride(system::info(SystemInfo::VOLUME_OVERRIDE) as u8),
        volume_balance: system::info(SystemInfo::VOLUME_BALANCE) as i8,
        led_brightness_override: PercentOverride(
            system::info(SystemInfo::LED_BRIGHTNESS_OVERRIDE) as u8
        ),
    };
}

/// The keys that open the menu.
#[doc(alias = "menuCombo")]
pub fn menu_combo() -> u32 {
    MENU_COMBO.load(Acquire)
}

pub fn set_menu_combo(combo: u32) {
    MENU_COMBO.store(combo, Release);
}

/// Minutes that are added to the time from the network.
#[doc(alias = "lastNtpTzOffset")]
pub fn time_zone_offset() -> i16 {
    TIME_ZONE_OFFSET.load(Acquire)
}

pub fn set_time_zone_offset(minutes: i16) {
    TIME_ZONE_OFFSET.store(minutes, Release);
}

/// Whether plugins start together with their game.
#[doc(alias = "PluginLoader__IsEnabled")]
pub fn plugin_loader_enabled() -> bool {
    PLUGIN_LOADER_ENABLED.load(Acquire)
}

pub fn set_plugin_loader_enabled(is_enabled: bool) {
    PLUGIN_LOADER_ENABLED.store(is_enabled, Release);
}

/// Has the thread of the menu write the settings to the file as soon as the menu is closed.
#[doc(alias = "LumaConfig_RequestSaveSettings")]
pub fn request_save() {
    SAVE_REQUESTED.store(true, Release);
}

/// Whether somebody asked for that since the last call.
pub(crate) fn take_save_request() -> bool {
    SAVE_REQUESTED.swap(false, AcqRel)
}

/// Applies settings again that the system resets while the console is closed.
#[doc(alias = "handleShellOpened")]
pub fn restore() {
    // `gsp` exists once it has started the GPU. Its registers must not be used before.
    if system::get().has_service("gsp::Gpu") {
        filters::restore();
    }
    system_config::restore();
}

pub fn mcu() -> McuSettings {
    *MCU.lock()
}

pub fn mcu_flags() -> McuFlags {
    mcu().flags
}

/// Changes the settings and writes them to the MCU at once if they are different now.
#[doc(alias("LumaConfig_SaveMcuConfig", "LumaConfig_SetMcuConfigFlags"))]
pub fn update_mcu(change: impl FnOnce(&mut McuSettings)) -> Result {
    let mut settings = MCU.lock();
    let before = *settings;
    change(&mut settings);
    if *settings == before {
        return Ok(());
    }
    // The first write selects the byte. All in one transfer, because others use this area as well.
    // The MCU goes on to the next byte by itself.
    const SELECT_FREE_BYTE: u8 = 0x60;
    let data = [
        REGISTER_OFFSET,
        settings.flags.bits(),
        settings.volume_override.0,
        settings.volume_balance as u8,
        settings.led_brightness_override.0,
    ];
    McuHwc::open(&system::get().srv)?.write_register(SELECT_FREE_BYTE, &data)
}
