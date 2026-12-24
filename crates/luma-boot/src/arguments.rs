// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! What the program that started Luma3DS handed over.

use core::fmt::{self, Write};

use luma_abi::boot::{BootType, FirmwareType, LAUNCHED_PATH_LEN};

/// Size of the path for the file system, with a zero at the end.
const FILE_PATH_LEN: usize = 256;
const MAX_PATH: usize = LAUNCHED_PATH_LEN - 1;

/// What the boot ROM notes about the devices that it tried.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootRomStatus {
    pub media: [u8; 4],
    pub partitions: [u32; 2],
}

impl BootRomStatus {
    /// Address of [`Self::media`].
    pub const MEDIA_ADDRESS: usize = 0x1FFF_E00C;
    /// Address of [`Self::partitions`].
    pub const PARTITIONS_ADDRESS: usize = 0x1FFF_E010;

    /// The lid was closed, the DS cartridge had no error and the NAND was not even tried.
    #[doc(alias = "isNtrBoot")]
    pub const fn is_ntr_boot(&self) -> bool {
        self.media[3] == 2
            && self.media[1] == 0
            && self.partitions[0] == 0
            && self.partitions[1] == 0
    }

    const fn failed_firm0(&self) -> bool {
        self.partitions[0].to_le_bytes()[2] != 0
    }
}

/// The kind of loader, from the number that it leaves in the third register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loader {
    /// boot9strap and other programs that load payloads. The first argument is the path.
    Payload,
    /// A firmware that starts another one. The arguments are the path in UTF-16 and the low half of
    /// the title ID as hexadecimal digits in UTF-16.
    Firmware,
    /// The boot ROM, without arguments.
    BootRom,
}

/// Luma3DS does not know who started it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidLoader;

impl Loader {
    pub const fn detect(argument_count: i32, magic: u32) -> Result<Self, InvalidLoader> {
        if magic & 0xFFFF == 0xBEEF && argument_count >= 1 {
            Ok(Self::Payload)
        } else if magic == 0xBABE && argument_count == 2 {
            Ok(Self::Firmware)
        } else if magic == 0xB002 {
            Ok(Self::BootRom)
        } else {
            Err(InvalidLoader)
        }
    }
}

/// How Luma3DS was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Launch {
    pub boot_type: BootType,
    /// Path of the running `boot.firm` in UTF-16, for the kernel extension and the patches.
    #[doc(alias = "launchedPath")]
    pub path: [u16; LAUNCHED_PATH_LEN],
    /// The same path for our own file system.
    #[doc(alias = "launchedPathForFatfs")]
    pub file_path: [u8; FILE_PATH_LEN],
    /// Low half of the title ID of the firmware to start. Zero unless a firmware started us.
    #[doc(alias = "firmlaunchTidLow")]
    pub title: u32,
}

impl Launch {
    const fn new(boot_type: BootType) -> Self {
        Self {
            boot_type,
            path: [0; LAUNCHED_PATH_LEN],
            file_path: [0; FILE_PATH_LEN],
            title: 0,
        }
    }

    /// `path` has to end at its zero or go on for at least 255 bytes.
    pub fn from_payload_loader(path: impl Iterator<Item = u8>, status: &BootRomStatus) -> Self {
        let mut launch = Self::new(if status.is_ntr_boot() {
            BootType::Boot9strapNtr
        } else {
            BootType::Boot9strap
        });
        for (index, byte) in path.take(FILE_PATH_LEN - 1).enumerate() {
            launch.file_path[index] = byte;
            if index < MAX_PATH {
                launch.path[index] = byte.into();
            }
        }
        launch
    }

    /// `path` has to end at its zero or go on for at least 80 units.
    pub fn from_firmware(path: impl Iterator<Item = u16>, title: [u8; 8]) -> Self {
        let mut launch = Self::new(BootType::FirmLaunch);
        for (index, unit) in path.take(MAX_PATH).enumerate() {
            launch.path[index] = unit;
            launch.file_path[index] = unit as u8;
        }
        launch.title = title.into_iter().fold(0, |title, digit| {
            let base = if digit > b'9' { b'a' - 10 } else { b'0' };
            u32::from(digit).wrapping_sub(base.into()) | title << 4
        });
        launch
    }

    pub fn from_boot_rom(status: &BootRomStatus) -> Self {
        if status.is_ntr_boot() {
            return Self::new(BootType::Ntr);
        }
        let (boot_type, path) = if status.failed_firm0() {
            (BootType::Firm1, b"firm1:")
        } else {
            (BootType::Firm0, b"firm0:")
        };
        let mut launch = Self::new(boot_type);
        for (index, &byte) in path.iter().enumerate() {
            launch.path[index] = byte.into();
            launch.file_path[index] = byte;
        }
        launch
    }

    /// What [`Self::path`] starts with.
    pub fn mount_point(&self) -> MountPoint {
        MountPoint([0, 1, 2, 3].map(|index| self.path[index] as u8))
    }

    /// Whether the path is on `device`, which is four characters long.
    pub fn is_on(&self, device: &[u8; 4]) -> bool {
        self.path[..4].iter().copied().eq(device.map(u16::from))
    }

    /// The firmware that the title ID stands for. `None` for a number without a firmware.
    pub const fn firmware(&self) -> Option<FirmwareType> {
        Some(match self.title & 0xF {
            1 => FirmwareType::SystemUpdater,
            2 => match self.title >> 8 & 0xF {
                0 => FirmwareType::Native,
                1 => FirmwareType::Twl,
                2 => FirmwareType::Agb,
                3 => FirmwareType::Safe,
                4 => FirmwareType::SystemUpdater,
                5 => FirmwareType::Native1x2x,
                6 => FirmwareType::NativePrototype,
                _ => return None,
            },
            3 => FirmwareType::Safe,
            _ => FirmwareType::Native,
        })
    }
}

/// The part of a path before the colon, at most four characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MountPoint([u8; 4]);

impl fmt::Display for MountPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = self.0.iter().take_while(|&&byte| byte != b':' && byte != 0);
        name.map(|&byte| char::from(byte))
            .try_for_each(|character| f.write_char(character))
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::{String, ToString};

    use super::*;

    const NTR: BootRomStatus = BootRomStatus {
        media: [0, 0, 0, 2],
        partitions: [0, 0],
    };
    const NAND: BootRomStatus = BootRomStatus {
        media: [0, 0, 0, 0],
        partitions: [1, 0],
    };

    fn text(launch: &Launch) -> String {
        let end = launch.path.iter().position(|&unit| unit == 0).unwrap();
        String::from_utf16(&launch.path[..end]).unwrap()
    }

    #[test]
    fn detects_loaders() {
        assert_eq!(Loader::detect(1, 0xBEEF), Ok(Loader::Payload));
        assert_eq!(Loader::detect(2, 0x4_BEEF), Ok(Loader::Payload));
        assert_eq!(Loader::detect(0, 0xBEEF), Err(InvalidLoader));
        assert_eq!(Loader::detect(2, 0xBABE), Ok(Loader::Firmware));
        assert_eq!(Loader::detect(1, 0xBABE), Err(InvalidLoader));
        assert_eq!(Loader::detect(0, 0xB002), Ok(Loader::BootRom));
        assert_eq!(Loader::detect(1, 0), Err(InvalidLoader));
    }

    #[test]
    fn cuts_long_paths() {
        let launch = Launch::from_payload_loader(std::iter::repeat_n(b'x', 300), &NAND);
        assert_eq!(launch.boot_type, BootType::Boot9strap);
        assert_eq!(text(&launch).len(), 80);
        assert_eq!(launch.file_path[254..], [b'x', 0]);
        let launch = Launch::from_firmware(std::iter::repeat_n(0x178, 300), *b"00000002");
        assert_eq!((launch.path[79], launch.path[80]), (0x178, 0));
        assert_eq!((launch.file_path[79], launch.file_path[80]), (0x78, 0));
    }

    #[test]
    fn reads_firmware_launches() {
        let path = || "sdmc:/boot.firm".encode_utf16();
        let firmware = |title| Launch::from_firmware(path(), title).firmware();
        assert_eq!(
            text(&Launch::from_firmware(path(), [b'0'; 8])),
            "sdmc:/boot.firm"
        );
        assert_eq!(
            Launch::from_firmware(path(), *b"2000abcf").title,
            0x2000_ABCF
        );
        assert_eq!(firmware(*b"00000002"), Some(FirmwareType::Native));
        assert_eq!(firmware(*b"20000102"), Some(FirmwareType::Twl));
        assert_eq!(firmware(*b"00000202"), Some(FirmwareType::Agb));
        assert_eq!(firmware(*b"00000003"), Some(FirmwareType::Safe));
        assert_eq!(firmware(*b"00000001"), Some(FirmwareType::SystemUpdater));
        assert_eq!(firmware(*b"00000902"), None);
    }

    #[test]
    fn finds_the_partition_of_the_boot_rom() {
        let launch = Launch::from_boot_rom(&NAND);
        assert_eq!(
            (launch.boot_type, text(&launch)),
            (BootType::Firm0, "firm0:".into())
        );
        assert!(launch.is_on(b"firm") && !launch.is_on(b"sdmc"));
        let status = BootRomStatus {
            partitions: [0x2_0000, 0],
            ..NAND
        };
        let launch = Launch::from_boot_rom(&status);
        assert_eq!(
            (launch.boot_type, text(&launch)),
            (BootType::Firm1, "firm1:".into())
        );
        let launch = Launch::from_boot_rom(&NTR);
        assert_eq!(
            (launch.boot_type, text(&launch)),
            (BootType::Ntr, "".into())
        );
    }

    #[test]
    fn names_the_mount_point() {
        let mount_point = |path: &str| {
            let launch = Launch::from_payload_loader(path.bytes(), &NTR);
            assert_eq!(launch.boot_type, BootType::Boot9strapNtr);
            launch.mount_point().to_string()
        };
        assert_eq!(mount_point("ab:/x"), "ab");
        assert_eq!(mount_point("ntrboot:/x"), "ntrb");
        assert_eq!(mount_point("a"), "a");
    }
}
