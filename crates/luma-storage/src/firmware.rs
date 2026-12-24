// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH

use core::fmt::Write;

use luma_abi::boot::FirmwareType;
use luma_fat::{Disks, Text};
use luma_headers::Cxi;
use luma_patches::FirmVersion;

use crate::{Error, Result, Storage};

const MAX_SIZE: usize = 0x40_0000 + size_of::<Cxi>() + 0x200;
/// Files up to this size have no code.
const HEADERS: usize = size_of::<Cxi>() + 0x400;

/// Low half of the title for the old and the New 3DS.
const fn titles(firmware: FirmwareType) -> Option<[&'static str; 2]> {
    Some(match firmware {
        FirmwareType::Native => ["00000002", "20000002"],
        FirmwareType::Twl => ["00000102", "20000102"],
        FirmwareType::Agb => ["00000202", "20000202"],
        FirmwareType::Safe => ["00000003", "20000003"],
        FirmwareType::SystemUpdater => ["00000001", "20000001"],
        FirmwareType::Native1x2x | FirmwareType::NativePrototype => return None,
    })
}

/// Reads a hexadecimal number like the original, which takes any character for a digit.
#[doc(alias = "hexAtoi")]
fn number(digits: &str) -> u32 {
    digits.bytes().take(8).fold(0u32, |number, digit| {
        let zero = if digit > b'9' { b'A' - 10 } else { b'0' };
        u32::from(digit)
            .wrapping_sub(zero.into())
            .wrapping_add(number << 4)
    })
}

impl<D: Disks> Storage<D> {
    /// Reads the firmware that is installed on the CTRNAND, still encrypted, and returns its
    /// version. If there are several versions, the lowest one counts.
    #[doc(alias = "firmRead")]
    pub fn read_firmware(
        &mut self,
        firmware: FirmwareType,
        new_3ds: bool,
        output: &mut [u8],
    ) -> Result<FirmVersion> {
        let titles = titles(firmware).ok_or(Error::NoFirmware)?;
        let title = titles[usize::from(new_3ds)];
        let mut path = Text::<64>::new();
        write!(path, "nand:/title/00040138/{title}/content").expect("the path is short");

        let mut directory = self.system.open_directory(&path)?;
        let mut version = FirmVersion::UNKNOWN;
        while let Ok(Some(entry)) = self.system.read_directory(&mut directory) {
            let name = entry.name.as_bytes();
            if name.len() == 12 && name[9] == b'a' {
                version = version.min(FirmVersion(number(&entry.short_name)));
            }
        }
        if version == FirmVersion::UNKNOWN {
            return Err(Error::NoFirmware);
        }

        write!(path, "/{:08x}.app", version.0).expect("the path is short");
        let size = output.len().min(MAX_SIZE);
        if self.read(&path, &mut output[..size])? <= HEADERS {
            return Err(Error::NoFirmware);
        }
        Ok(version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_numbers_like_the_original() {
        assert_eq!(number("0000004C.APP"), 0x4C);
        assert_eq!(number("FFFFFFFF.APP"), u32::MAX);
        assert_eq!(number("12"), 0x12);
        assert_eq!(number(""), 0);
        assert_eq!(number("LONGN~1.APP"), 0x6981_B70E);
    }
}
