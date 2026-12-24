// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The options in `config.ini` and in the MCU.

use core::fmt::{self, Write};

use luma_config::{Config, FILE_NAME, McuData, MultiOption, REGISTER_OFFSET, mcu_version};
use luma_ini::{Build, MAX_FILE_SIZE};
use luma_screen9::{Panel, Screens};

use crate::{Error, Files, Mcu, Result};

/// Selects a byte of the memory that the MCU keeps for programs.
const FREE_INDEX: u8 = 0x60;
/// Reads and writes that memory from the selected byte on.
const FREE_DATA: u8 = 0x61;
/// Brightness of all LEDs that the power LED does not use.
const LED_BRIGHTNESS: u8 = 0x28;

/// What a start of a newer version of Luma3DS does once.
pub trait Upgrade {
    /// Copies `boot.firm` to CTRNAND, saves files of the console and removes old ones. A failure
    /// does not stop the start.
    #[doc(alias = "doLumaUpgradeProcess")]
    fn upgrade(&mut self);
}

#[derive(Debug)]
pub struct Settings {
    pub config: Config,
    saved: Config,
    mcu: McuData,
    version: u16,
    /// Nothing usable was stored, so both places still have to be written.
    missing: bool,
}

fn write_mcu_data(mcu: &mut impl Mcu, data: &mut McuData, version: u16, boot_options: u8) {
    data.luma_version = version;
    data.boot_options = boot_options;
    data.checksum = data.computed_checksum();
    mcu.write_registers(FREE_INDEX, &[REGISTER_OFFSET]);
    mcu.write_registers(FREE_DATA, bytemuck::bytes_of(data));
}

impl Settings {
    /// Reads both places and applies the brightness of the LEDs and of `screens`.
    ///
    /// Without usable data in both, all options but those of the MCU get their default, and
    /// [`Self::is_missing`] says so.
    #[doc(alias("readConfig", "readConfigMcu", "readLumaIniConfig"))]
    pub fn load<S: Files + Mcu + Upgrade>(
        screens: &mut Screens<impl Panel>,
        system: &mut S,
        version: (u8, u8, u8),
    ) -> Self {
        let version = mcu_version(version.0, version.1, version.2);

        let mut bytes = [0; size_of::<McuData>()];
        system.write_registers(FREE_INDEX, &[REGISTER_OFFSET]);
        system.read_registers(FREE_DATA, &mut bytes);
        let mut data: McuData = bytemuck::cast(bytes);
        let mcu_valid = data.is_valid();
        if mcu_valid {
            data.sanitize();
            if data.luma_version < version {
                system.upgrade();
                // Upstream has not read its options at this point, so an update resets them.
                write_mcu_data(system, &mut data, version, 0);
            }
        } else {
            data = McuData::default();
            system.upgrade();
            write_mcu_data(system, &mut data, version, 0);
        }

        if let Some(percentage) = data.led_brightness_override.active()
            && percentage < 100
        {
            let level = (255 * u32::from(percentage) + 50) / 100;
            system.write_registers(LED_BRIGHTNESS, &[level as u8]);
        }

        let mut file = [0; MAX_FILE_SIZE];
        let length = system.read(FILE_NAME, &mut file);
        let parsed = (length != 0)
            .then(|| luma_ini::parse(&file[..length]))
            .flatten()
            .filter(|config| mcu_valid && config.has_current_format());
        let missing = parsed.is_none();
        let mut config = parsed.unwrap_or_default();
        config.set_mcu_data(&data);
        screens.brightness = config.multi_options.get(MultiOption::Brightness);

        Self {
            config,
            saved: config,
            mcu: data,
            version,
            missing,
        }
    }

    /// Whether the menu has to show up because nothing usable was stored.
    #[doc(alias = "CREATE_CONFIGURATION")]
    pub fn is_missing(&self) -> bool {
        self.missing
    }

    /// Writes `config.ini` if the options of the menu changed.
    #[doc(alias("writeConfig", "writeLumaIniConfig"))]
    pub fn save_options(&mut self, files: &mut impl Files, build: Build) -> Result {
        let changed = self.config.options != self.saved.options
            || self.config.multi_options != self.saved.multi_options;
        let write = self.missing || changed;
        self.missing = false;
        if !write {
            return Ok(());
        }
        let mut text = Buffer {
            bytes: [0; MAX_FILE_SIZE],
            length: 0,
        };
        luma_ini::write(&mut text, &self.config, build).map_err(|_| Error::WriteConfig)?;
        if !files.write(FILE_NAME, &text.bytes[..text.length]) {
            return Err(Error::WriteConfig);
        }
        Ok(())
    }

    /// Keeps what the console boots with in the MCU if that changed.
    #[doc(alias("writeConfig", "writeConfigMcu"))]
    pub fn save_boot_options(&mut self, mcu: &mut impl Mcu) {
        let changed = self.config.boot_options != self.saved.boot_options;
        let write = self.missing || changed;
        self.missing = false;
        if write {
            let boot_options = self.config.boot_options.0 as u8;
            write_mcu_data(mcu, &mut self.mcu, self.version, boot_options);
        }
    }
}

struct Buffer {
    bytes: [u8; MAX_FILE_SIZE],
    length: usize,
}

impl Write for Buffer {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.length + text.len();
        let target = self.bytes.get_mut(self.length..end).ok_or(fmt::Error)?;
        target.copy_from_slice(text.as_bytes());
        self.length = end;
        Ok(())
    }
}
