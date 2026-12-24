// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Firmware from before the console was released.

use core::fmt::Write;

use luma_abi::boot::NandType;
use luma_config::Options;
use luma_crypto::{Aes, KeyKind, KeySlot, Registers, Sha};
use luma_patches::*;

use crate::memory::BOOT_ROM_SIZE;
use crate::native::{EmuNandPatch, Failures, find_process9};
use crate::{Error, Firmware, FirmwareFiles, Loader, Result, Start, image};

/// SHA-256 of the ROM of the ARM9.
#[doc(alias = "boot9Sha256")]
const BOOT_ROM_HASH: [u8; 0x20] = [
    0x2F, 0x88, 0x74, 0x4F, 0xEE, 0xD7, 0x17, 0x85, 0x63, 0x86, 0x40, 0x0A, 0x44, 0xBB, 0xA4, 0xB9,
    0xCA, 0x62, 0xE7, 0x6A, 0x32, 0xC7, 0x15, 0xD4, 0xF3, 0x09, 0xC3, 0x99, 0xBF, 0x28, 0x16, 0x6F,
];

/// Offsets of the keys for developers in the ROM, and the slots from the first to the last one that
/// get them.
#[doc(alias = "key_X")]
const KEYS_X: [(usize, u8, u8); 8] = [
    (0xDDD0, 0x2C, 0x2F),
    (0xDDE0, 0x30, 0x33),
    (0xDDF0, 0x34, 0x37),
    (0xDE00, 0x38, 0x3B),
    (0xDE10, 0x3C, 0x3C),
    (0xDE20, 0x3D, 0x3D),
    (0xDE30, 0x3E, 0x3E),
    (0xDE40, 0x3F, 0x3F),
];
#[doc(alias = "key_Y")]
const KEYS_Y: [(usize, u8, u8); 4] = [
    (0xDE90, 0x08, 0x08),
    (0xDEA0, 0x09, 0x09),
    (0xDEB0, 0x0A, 0x0A),
    (0xDEC0, 0x0B, 0x0B),
];

/// `backups/`, eight digits and `/boot9.bin`.
struct BackupPath {
    bytes: [u8; 26],
    length: usize,
}

impl BackupPath {
    fn new(device_id: u32) -> Self {
        let mut path = Self {
            bytes: [0; 26],
            length: 0,
        };
        // The text always has the size of the buffer.
        let _ = write!(path, "backups/{device_id:08X}/boot9.bin");
        path
    }

    fn as_str(&self) -> &str {
        str::from_utf8(&self.bytes).unwrap_or_default()
    }
}

impl Write for BackupPath {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let target = self.bytes[self.length..].get_mut(..text.len());
        target
            .ok_or(core::fmt::Error)?
            .copy_from_slice(text.as_bytes());
        self.length += text.len();
        Ok(())
    }
}

fn is_boot_rom(sha: &mut Sha<impl Registers>, data: &[u8]) -> bool {
    sha.sha256(data) == BOOT_ROM_HASH
}

fn set_keys(aes: &mut Aes<impl Registers>, boot_rom: &[u8]) {
    for (kind, keys) in [(KeyKind::X, &KEYS_X[..]), (KeyKind::Y, &KEYS_Y[..])] {
        for &(offset, first, last) in keys {
            let key = boot_rom[offset..].first_chunk().unwrap();
            for slot in first..=last {
                aes.set_key(KeySlot::new(slot), kind, key);
            }
        }
    }
}

impl<F: FirmwareFiles, A: Registers, H: Registers> Loader<'_, F, A, H> {
    /// Gives a retail console the keys that prototypes expect.
    fn set_developer_keys(&mut self) -> Result {
        if is_boot_rom(&mut self.sha, self.memory.boot_rom) {
            set_keys(&mut self.aes, self.memory.boot_rom);
        } else {
            // Without boot9strap, there may be a file. It goes behind the firmware.
            let device_id = self.memory.device_id;
            let free = self.memory.firm.len().checked_sub(BOOT_ROM_SIZE);
            let buffer = free.map(|start| &mut self.memory.firm[start..]);
            let path = BackupPath::new(device_id);
            let error = Error::NoBootRom { device_id };
            let buffer = buffer.ok_or(error)?;
            if self.files.read(path.as_str(), buffer) != BOOT_ROM_SIZE
                || !is_boot_rom(&mut self.sha, buffer)
            {
                return Err(error);
            }
            set_keys(&mut self.aes, buffer);
        }
        let key = self.keys.key_x_0x25_dev.get()?;
        self.aes.set_key(KeySlot::new(0x25), KeyKind::X, key);
        Ok(())
    }

    #[doc(alias = "patchPrototypeNative")]
    pub(crate) fn patch_prototype(
        &mut self,
        firmware: &Firmware,
        start: &Start<'_>,
        emunand: &mut impl EmuNandPatch,
    ) -> Result<Failures> {
        let prototype = firmware.prototype.ok_or(Error::Process9)?;
        let section = image::section(self.memory.firm, 2);
        let (kernel, Process9 { code, .. }) = find_process9(section, Some(prototype))?;
        let mut failures = Failures::default();

        if start.config.options.contains(Options::PATCH_UNITINFO)
            && !self.model.developer
            && prototype == Prototype::V1200
        {
            self.set_developer_keys()?;
            let section = image::section(self.memory.firm, 2);
            failures.add(patch_prototype_unitinfo(section, code.clone()));
        }

        let section = image::section(self.memory.firm, 2);
        let process9 = &mut section[code];
        failures.add(patch_prototype_nand_signature_check(process9, prototype));
        if start.choice.nand != NandType::SysNand {
            failures.count += emunand.patch_prototype(process9, prototype);
        }
        failures.add(patch_exception_handlers(&mut section[kernel]));
        Ok(failures)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use luma_crypto::model::AesModel;

    use super::*;

    #[test]
    fn keys_of_the_boot_rom() {
        let boot_rom: Vec<u8> = (0..BOOT_ROM_SIZE as u32)
            .map(|at| (at / 16 * 7 + at % 16) as u8)
            .collect();
        let mut model = AesModel::default();
        set_keys(&mut Aes::with_registers(&mut model), &boot_rom);
        let key = |offset: usize| *boot_rom[offset..].first_chunk::<16>().unwrap();
        for (slot, offset) in [
            (0x2C, 0xDDD0),
            (0x2F, 0xDDD0),
            (0x30, 0xDDE0),
            (0x37, 0xDDF0),
            (0x3B, 0xDE00),
            (0x3C, 0xDE10),
            (0x3D, 0xDE20),
            (0x3E, 0xDE30),
            (0x3F, 0xDE40),
        ] {
            assert_eq!(model.key(slot)[1], key(offset));
        }
        for (slot, offset) in [(8, 0xDE90), (9, 0xDEA0), (10, 0xDEB0), (11, 0xDEC0)] {
            assert_eq!(model.key(slot)[2], key(offset));
        }
        assert_eq!(model.key(0x2B)[1], [0; 16]);
    }

    #[test]
    fn path_of_the_backup() {
        let path = BackupPath::new(0xAB_CDEF);
        assert_eq!(path.as_str(), "backups/00ABCDEF/boot9.bin");
    }
}
