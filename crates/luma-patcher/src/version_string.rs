// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use ctru_services::fs::ArchiveId;

use crate::{File, System};

/// Length of `CUSTOM` in the settings, which it has to fit in.
const MAX_UNITS: usize = 19;
const MAX_FILE_SIZE: usize = 62;

/// What the system settings show in place of `Ver.` in front of the system version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VersionString {
    units: [u16; MAX_UNITS],
    len: usize,
}

impl VersionString {
    /// Tells SysNAND and the EmuNANDs apart.
    pub const fn standard(emunand: Option<u32>) -> Self {
        let text = match emunand {
            None => b" Sys",
            Some(0) => b" Emu",
            Some(1) => b"Emu2",
            Some(2) => b"Emu3",
            Some(_) => b"Emu4",
        };
        let mut units = [0; MAX_UNITS];
        let mut index = 0;
        while index < text.len() {
            units[index] = text[index] as u16;
            index += 1;
        }
        Self {
            units,
            len: text.len(),
        }
    }

    /// The text that the user chose. There is only one file for all EmuNANDs.
    #[doc(alias = "loadCustomVerString")]
    pub fn load(system: &mut impl System, archive: ArchiveId, emunand: bool) -> Option<Self> {
        let path = if emunand {
            c"/luma/customversion_emu.txt"
        } else {
            c"/luma/customversion_sys.txt"
        };
        let file = system.open(archive, path)?;
        let size = usize::try_from(file.size().ok()?).ok()?;
        let mut text = [0; MAX_FILE_SIZE];
        let text = text.get_mut(..size)?;
        file.read_all(0, text).ok()?;
        Self::parse(text)
    }

    /// Takes one line of UTF-8 up to the first character that does not fit in one unit of UTF-16.
    fn parse(text: &[u8]) -> Option<Self> {
        let mut text = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(text);
        let mut units = [0; MAX_UNITS];
        let mut len = 0;
        while len < MAX_UNITS {
            let tail = |index: usize| {
                let byte = *text.get(index)?;
                (byte & 0xC0 == 0x80).then_some(u16::from(byte & 0x3F))
            };
            let (unit, size) = match text.first() {
                Some(&byte @ 0..0x80) if byte != b'\n' && byte != b'\r' => (Some(byte.into()), 1),
                Some(&byte @ 0xC0..0xE0) => {
                    let unit = tail(1).map(|low| u16::from(byte & 0x1F) << 6 | low);
                    (unit, 2)
                }
                Some(&byte @ 0xE0..0xF0) => {
                    let unit = tail(1)
                        .zip(tail(2))
                        .map(|(middle, low)| u16::from(byte & 0xF) << 12 | middle << 6 | low);
                    (unit, 3)
                }
                _ => break,
            };
            let Some(unit) = unit else { break };
            units[len] = unit;
            len += 1;
            text = &text[size..];
        }
        // The settings go on with the rest of their own text without a zero.
        if len > 5 && len < MAX_UNITS {
            len += 1;
        }
        (len != 0).then_some(Self { units, len })
    }

    pub fn as_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.units[..self.len])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn parse(text: &[u8]) -> Option<Vec<u16>> {
        VersionString::parse(text).map(|string| string.units[..string.len].to_vec())
    }

    fn units(text: &str) -> Option<Vec<u16>> {
        Some(text.encode_utf16().collect())
    }

    #[test]
    fn short_texts_have_no_zero() {
        assert_eq!(parse(b"Ver2\r\n"), units("Ver2"));
        assert_eq!(parse(b"\xEF\xBB\xBFVer.5"), units("Ver.5"));
        assert_eq!(parse(b"Vers.5"), units("Vers.5\0"));
        assert_eq!(parse(b"123456789012345678"), units("123456789012345678\0"));
        assert_eq!(
            parse(b"1234567890123456789012"),
            units("1234567890123456789")
        );
    }

    #[test]
    fn characters() {
        assert_eq!(
            parse("\u{E000}\u{E4}!".as_bytes()),
            units("\u{E000}\u{E4}!")
        );
        assert_eq!(parse("ab\u{1F600}cd".as_bytes()), units("ab"));
        assert_eq!(parse(b"ab\xE0\x80"), units("ab"));
        assert_eq!(parse(b"\nab"), None);
        assert_eq!(parse(b""), None);
    }

    #[test]
    fn standard_texts() {
        let bytes = |emunand| VersionString::standard(emunand).as_bytes().to_vec();
        assert_eq!(bytes(None), b" \0S\0y\0s\0");
        assert_eq!(bytes(Some(0)), b" \0E\0m\0u\0");
        assert_eq!(bytes(Some(3)), b"E\0m\0u\x004\0");
    }
}
