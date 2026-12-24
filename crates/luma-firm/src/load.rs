// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Firmware from the CTRNAND or from files, and payloads.

use luma_abi::boot::{FirmwareType, NandType};
use luma_config::Options;
use luma_crypto::{Registers, decrypt_exefs, decrypt_title};
use luma_headers::{Cxi, Firm};
use luma_patches::{FirmVersion, Prototype};

use crate::{Error, Loader, Result, Start, image};

/// Size of the header of a firmware title together with that of its ExeFS.
const HEADERS: usize = size_of::<Cxi>() + 0x200;
/// Largest firmware title.
const MAX_FIRMWARE: usize = 0x40_0000 + HEADERS;
const CETK_SIZE: usize = 0xA50;
/// Behind the signature of the ticket.
const TICKET_OFFSET: usize = 0x140;

/// Files that firmware comes from. Paths start in the folder `luma`.
pub trait FirmwareFiles {
    /// Size of a file, zero if there is none.
    #[doc(alias = "getFileSize")]
    fn size(&mut self, path: &str) -> usize;
    /// Reads a whole file and returns its size. A file that is larger than `buffer` reads like a
    /// missing one.
    #[doc(alias = "fileRead")]
    fn read(&mut self, path: &str, buffer: &mut [u8]) -> usize;
    /// Mounts the CTRNAND of the SysNAND or EmuNAND, if Luma3DS does not run from there anyway.
    /// Returns `false` if that fails.
    #[doc(alias = "remountCtrNandPartition")]
    fn mount_ctrnand(&mut self) -> bool;
    /// Reads the encrypted content of a firmware title from the CTRNAND and returns its version.
    #[doc(alias = "firmRead")]
    fn read_firmware(&mut self, kind: FirmwareType, buffer: &mut [u8]) -> Option<u32>;
}

/// A loaded firmware.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Firmware {
    pub kind: FirmwareType,
    pub version: FirmVersion,
    #[doc(alias = "firmProtoVersion")]
    pub prototype: Option<Prototype>,
}

/// Hashes of the section with the kernel of the ARM11 in old firmware, and which one it is.
const OLD_FIRMWARE: [([u8; 0x20], u32, Option<Prototype>); 7] = [
    (
        [
            0xD7, 0x43, 0x0F, 0x27, 0x8D, 0xC9, 0x3F, 0x4C, 0x96, 0xB5, 0xA8, 0x91, 0x48, 0xDB,
            0x08, 0x8A, 0x7E, 0x46, 0xB3, 0x95, 0x65, 0xA2, 0x05, 0xF1, 0xF2, 0x41, 0x21, 0xF1,
            0x0C, 0x59, 0x6A, 0x9D,
        ],
        0,
        Some(Prototype::V243),
    ),
    (
        [
            0x82, 0xCD, 0x41, 0x1E, 0x80, 0xF6, 0xEA, 0x8C, 0xA8, 0xDE, 0x4A, 0x27, 0x5D, 0xDF,
            0xFD, 0xAE, 0x06, 0x4B, 0xF7, 0x21, 0x17, 0x55, 0x1F, 0x51, 0x36, 0xEB, 0x19, 0x9A,
            0x8E, 0x09, 0xFA, 0x7C,
        ],
        0,
        Some(Prototype::V236),
    ),
    (
        [
            0x93, 0xDF, 0x49, 0xA1, 0x24, 0x86, 0xBB, 0x6F, 0xAF, 0x49, 0x99, 0x2D, 0xD0, 0x8D,
            0xB1, 0x88, 0x8A, 0x00, 0xB6, 0xDD, 0x36, 0x89, 0xC0, 0xE2, 0xC9, 0xA9, 0x99, 0x62,
            0x57, 0x5E, 0x6C, 0x23,
        ],
        0,
        Some(Prototype::V238),
    ),
    (
        [
            0xD4, 0x91, 0xBC, 0x28, 0xFA, 0xBE, 0xC8, 0xF6, 0x80, 0xD2, 0x62, 0x51, 0xAF, 0x4B,
            0x37, 0xBA, 0x69, 0x1B, 0x33, 0x8B, 0x51, 0xA0, 0x35, 0x35, 0xF0, 0x2C, 0x66, 0xA6,
            0x3A, 0xFB, 0xD5, 0xE7,
        ],
        0,
        Some(Prototype::V1200),
    ),
    (
        [
            0x39, 0x75, 0xB5, 0x28, 0x24, 0x5E, 0x8B, 0x56, 0xBC, 0x83, 0x79, 0x41, 0x09, 0x2C,
            0x42, 0xE6, 0x26, 0xB6, 0x80, 0x59, 0xA5, 0x56, 0xF9, 0xF9, 0x6E, 0xF3, 0x63, 0x05,
            0x58, 0xDF, 0x35, 0xEF,
        ],
        0x18,
        None,
    ),
    (
        [
            0x81, 0x9E, 0x71, 0x58, 0xE5, 0x44, 0x73, 0xF7, 0x48, 0x78, 0x7C, 0xEF, 0x5E, 0x30,
            0xE2, 0x28, 0x78, 0x0B, 0x21, 0x23, 0x94, 0x63, 0xE8, 0x4E, 0x06, 0xBB, 0xD6, 0x8D,
            0xA0, 0x99, 0xAE, 0x98,
        ],
        0x1D,
        None,
    ),
    (
        [
            0x1D, 0xD5, 0xB0, 0xC2, 0xD9, 0x4A, 0x4A, 0xF3, 0x23, 0xDD, 0x2F, 0x65, 0x21, 0x95,
            0x9B, 0x7E, 0xF2, 0x71, 0x7E, 0xB6, 0x7A, 0x3A, 0x74, 0x78, 0x0D, 0xE3, 0xB5, 0x0C,
            0x2B, 0x7F, 0x85, 0x37,
        ],
        0x1F,
        None,
    ),
];

/// Name of the file with the firmware and that of its ticket.
const fn external_files(kind: FirmwareType) -> (&'static str, &'static str) {
    match kind {
        FirmwareType::Native | FirmwareType::Native1x2x | FirmwareType::NativePrototype => {
            ("native.firm", "cetk")
        }
        FirmwareType::Twl => ("twl.firm", "cetk_twl"),
        FirmwareType::Agb => ("agb.firm", "cetk_agb"),
        FirmwareType::Safe => ("safe.firm", "cetk_safe"),
        FirmwareType::SystemUpdater => ("sysupdater.firm", "cetk_sysupdater"),
    }
}

impl<F: FirmwareFiles, A: Registers, H: Registers> Loader<'_, F, A, H> {
    fn is_valid(&mut self, size: usize) -> bool {
        image::is_valid(self.memory.firm, &mut self.sha, size as u32)
    }

    /// Returns `false` if there is no file.
    #[doc(alias = "loadFirmFromStorage")]
    fn load_external(&mut self, kind: FirmwareType) -> Result<bool> {
        let (firmware, ticket) = external_files(kind);
        let buffer = &mut self.memory.firm[..MAX_FIRMWARE];
        let mut size = self.files.read(firmware, buffer);
        if size == 0 {
            return Ok(false);
        }
        if size <= HEADERS {
            return Err(Error::InvalidExternalFirm);
        }
        if !buffer.starts_with(&Firm::MAGIC) {
            if size <= HEADERS + 0x200 {
                return Err(Error::InvalidExternalFirm);
            }
            let mut cetk = [0; CETK_SIZE];
            if self.files.read(ticket, &mut cetk) != CETK_SIZE {
                return Err(Error::Cetk);
            }
            let ticket = &cetk[TICKET_OFFSET..][..size_of::<luma_headers::Ticket>()];
            let ticket = bytemuck::pod_read_unaligned(ticket);
            size = decrypt_title(&mut self.aes, self.keys, &ticket, self.memory.firm, size)?
                .ok_or(Error::DecryptExternalFirm)?;
        }
        if self.is_valid(size) {
            Ok(true)
        } else {
            Err(Error::CorruptedExternalFirm)
        }
    }

    fn load_from_ctrnand(&mut self, kind: FirmwareType) -> Option<FirmVersion> {
        let buffer = &mut self.memory.firm[..MAX_FIRMWARE];
        let version = self.files.read_firmware(kind, buffer)?;
        let size = decrypt_exefs(&mut self.aes, self.memory.firm)?;
        self.is_valid(size).then_some(FirmVersion(version))
    }

    /// Loads the firmware that `start` asks for. The CTRNAND and files take the place of each
    /// other, and the options say what is tried first.
    #[doc(alias = "loadNintendoFirm")]
    pub fn load(&mut self, start: &Start<'_>) -> Result<Firmware> {
        let mut kind = start.choice.firmware;
        let options = start.config.options;
        let prefers_files = options.contains(Options::EXTERNAL_FIRMWARE_AND_MODULES);

        let mut external = prefers_files && self.load_external(kind)?;
        let mut version = FirmVersion::UNKNOWN;
        if !external {
            let is_mounted = !start.is_sd_mode || self.files.mount_ctrnand();
            let found = if is_mounted {
                self.load_from_ctrnand(kind)
            } else {
                None
            };
            match found {
                Some(found) => version = found,
                None if !prefers_files && self.load_external(kind)? => external = true,
                None => return Err(Error::NoFirm),
            }
        }

        let sections = image::header(self.memory.firm).sections;
        let is_old_3ds_firm = sections[3].offset == 0 && sections[2].address == 0x0800_6800;
        let mut prototype = None;
        if external || self.model.developer {
            version = FirmVersion::UNKNOWN;
            let known = OLD_FIRMWARE
                .iter()
                .find(|(hash, ..)| *hash == sections[1].hash);
            if is_old_3ds_firm
                && kind == FirmwareType::Native
                && let Some(&(_, old, found)) = known
            {
                version = FirmVersion(old);
                prototype = found;
                if prototype.is_some() {
                    kind = FirmwareType::NativePrototype;
                }
            }
        }

        let arm9 = if sections[3].offset != 0 {
            &sections[3]
        } else {
            &sections[2]
        };
        let expected = if self.model.new_3ds {
            0x0800_6000
        } else {
            0x0800_6800
        };
        if prototype.is_none() && arm9.address != expected {
            return Err(Error::WrongConsole { external });
        }

        if !self.model.new_3ds && kind == FirmwareType::Native && sections[0].address == 0x1FF8_0000
        {
            if start.choice.nand != NandType::SysNand {
                return Err(Error::OldEmuNand);
            }
            if start.choice.safe_mode {
                return Err(Error::OldSafeMode);
            }
            kind = FirmwareType::Native1x2x;
        }
        Ok(Firmware {
            kind,
            version,
            prototype,
        })
    }

    /// Loads the payload at `path`. `None` if it is not valid, or else whether it wants to start
    /// with the screens on.
    #[doc(alias = "loadHomebrewFirm")]
    pub fn load_payload(&mut self, path: &str) -> Option<bool> {
        let size = self.files.read(path, self.memory.firm);
        if size <= Firm::HEADER_SIZE as usize || !self.is_valid(size) {
            return None;
        }
        Some(image::header(self.memory.firm).reserved[0] & 1 != 0)
    }
}
