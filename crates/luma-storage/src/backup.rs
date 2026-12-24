// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use core::fmt::Write;

use luma_abi::IS_FOR_EXPLOIT_DEVELOPMENT;
use luma_fat::{Drive, Text};

use crate::{Drives, Hardware, Result, Storage};

/// While this file exists, the update of the files does not write to the NAND.
const OPT_OUT: &str = "sdmc:/luma/.i_am_fine_with_outdated_luma_on_nand";

/// Files that only this console has. The names in the backup are the same.
const FILES: [(&str, &str); 6] = [
    ("nand:/ro/sys/", "HWCAL0.dat"),
    ("nand:/ro/sys/", "HWCAL1.dat"),
    ("nand:/rw/sys/", "LocalFriendCodeSeed_A"),
    ("nand:/rw/sys/", "LocalFriendCodeSeed_B"),
    ("nand:/rw/sys/", "SecureInfo_A"),
    ("nand:/rw/sys/", "SecureInfo_B"),
];

/// Names and SHA-256 hashes of the boot ROMs.
const BOOT_ROMS: [(&str, [u8; 0x20]); 2] = [
    (
        "boot9.bin",
        [
            0x2F, 0x88, 0x74, 0x4F, 0xEE, 0xD7, 0x17, 0x85, 0x63, 0x86, 0x40, 0x0A, 0x44, 0xBB,
            0xA4, 0xB9, 0xCA, 0x62, 0xE7, 0x6A, 0x32, 0xC7, 0x15, 0xD4, 0xF3, 0x09, 0xC3, 0x99,
            0xBF, 0x28, 0x16, 0x6F,
        ],
    ),
    (
        "boot11.bin",
        [
            0x74, 0xDA, 0xAC, 0xE1, 0xF8, 0x06, 0x7B, 0x66, 0xCC, 0x81, 0xFC, 0x30, 0x7A, 0x3F,
            0xDB, 0x50, 0x9C, 0xBE, 0xDC, 0x32, 0xF9, 0x03, 0xAE, 0xBE, 0x90, 0x61, 0x44, 0xDE,
            0xA7, 0xA0, 0x75, 0x12,
        ],
    ),
];

const EEPROM_SIZE: usize = 0x1000;

/// Whether the calibration data of a console is in a chip of its own. This is so on consoles for
/// developers, except for some old ones.
const fn has_eeprom(console_type: u8, new_3ds: bool) -> bool {
    match console_type {
        2 | 4 | 6 => true,
        5 => new_3ds,
        _ => false,
    }
}

type Name = Text<64>;

fn join(directory: &str, name: &str) -> Name {
    let mut path = Name::new();
    write!(path, "{directory}{name}").expect("all paths of backups are short");
    path
}

impl<H: Hardware> Storage<Drives<H>> {
    /// Updates the files after a new version of Luma3DS started for the first time.
    ///
    /// Copies the running `boot.firm` to the CTRNAND if it comes from the SD card, except in builds
    /// for work on exploits, saves what only
    /// this console has, and removes old files. `launched` is the path of `boot.firm`, and
    /// `console_type` is the first byte that the MCU tells about the console.
    ///
    /// [`Self::enter`] has to run before. This also goes on after errors, and returns the first one
    /// from the copy and the backup.
    #[doc(alias = "doLumaUpgradeProcess")]
    pub fn upgrade(&mut self, launched: &str, console_type: u8) -> Result {
        let is_on_sd = self.main_drive() == Some(Drive::SdCard);
        // If this fails, the copies below fail too.
        let _ = self.mount(Drive::CtrNand);
        let keep_nand = self.mount(Drive::SdCard).is_ok() && self.system.metadata(OPT_OUT).is_ok();

        let mut copied = Ok(());
        if !IS_FOR_EXPLOIT_DEVELOPMENT && !keep_nand && is_on_sd && launched.starts_with("sdmc:") {
            copied = self.copy(launched, "nand:/boot.firm", true);
        }
        let mut saved = Ok(());
        if !keep_nand || is_on_sd {
            saved = self.back_up(console_type);
        }

        // Usually these files are gone and these directories are there.
        let _ = self.remove("sdmc:/luma/config.bin");
        if !keep_nand {
            let _ = self.remove("nand:/rw/luma/config.bin");
        }
        let _ = self.create_directory("sdmc:/luma/payloads");
        if !keep_nand {
            let _ = self.create_directory("nand:/rw/luma/payloads");
        }
        copied.and(saved)
    }

    /// Saves files and memory to `backups` in the current directory. What is there already stays.
    #[doc(alias = "backupEssentialFiles")]
    fn back_up(&mut self, console_type: u8) -> Result {
        let mut directory = Name::new();
        let device_id = self.drives().hardware.device_id();
        write!(directory, "backups/{device_id:08X}/").expect("the path is short");
        // If these fail, the first write does too.
        let _ = self.system.create_directory("backups");
        let _ = self.system.create_directory(&directory);

        for (from, name) in FILES {
            self.copy(&join(from, name), &join(&directory, name), false)?;
        }

        let otp = self.drives().hardware.otp();
        self.save(&join(&directory, "otp.bin"), &otp)?;

        let new_3ds = self.drives().hardware.model().new_3ds;
        if has_eeprom(console_type, new_3ds) {
            let mut content = [0; EEPROM_SIZE];
            self.drives().hardware.read_eeprom(&mut content);
            self.save(&join(&directory, "HWCAL_01_EEPROM.dat"), &content)?;
        }

        for ((name, hash), content) in BOOT_ROMS.into_iter().zip(H::boot_roms()) {
            if self.drives().sha256(content) == hash {
                self.save(&join(&directory, name), content)?;
            }
        }
        Ok(())
    }

    /// Writes a file, unless there is one with the same size.
    fn save(&mut self, path: &str, content: &[u8]) -> Result {
        if self
            .size(path)
            .is_ok_and(|size| size as usize == content.len())
        {
            return Ok(());
        }
        self.write(path, content)
    }
}
