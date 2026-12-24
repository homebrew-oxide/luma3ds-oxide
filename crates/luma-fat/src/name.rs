// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.
//! Long names and the short names that go with them.

use bitflags::bitflags;

use crate::entry::{ATTRIBUTES, Attributes, CLUSTER_LOW, ESCAPED, REMOVED};
use crate::entry::{LOWER_CASE_BODY, LOWER_CASE_EXTENSION};
use crate::unicode::{to_code_page, upper_case};
use crate::{Error, Result, set_word, word};

pub(crate) const ENTRY_SIZE: usize = 32;
pub(crate) const SHORT_NAME_SIZE: usize = 11;

/// UTF-16 units of the longest name.
#[doc(alias = "FF_MAX_LFN")]
const MAX_LEN: usize = 255;
/// Units in one entry of a long name.
const UNITS_PER_ENTRY: usize = 13;
/// Where an entry of a long name has them.
#[doc(alias = "LfnOfs")]
const UNIT_OFFSETS: [usize; UNITS_PER_ENTRY] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
const TYPE: usize = 12;
pub(crate) const CHECKSUM: usize = 13;
/// Set in the number of the entry with the end of the name, which comes first.
#[doc(alias = "LLEF")]
pub(crate) const LAST_PART: u8 = 0x40;

bitflags! {
    /// How the short name relates to the name in the path.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct NameFlags: u8 {
        /// The short name lost something and needs a number.
        const LOSSY = 0x01;
        const NEEDS_LONG_NAME = 0x02;
        /// Nothing follows in the path.
        const LAST = 0x04;
        const LOWER_CASE_BODY = LOWER_CASE_BODY;
        const LOWER_CASE_EXTENSION = LOWER_CASE_EXTENSION;
        /// `.` or `..`
        const DOTS = 0x20;
        /// Compare short names only.
        const SHORT_ONLY = 0x40;
        /// The path is the directory where it starts.
        const NO_NAME = 0x80;
    }
}

/// A name in the form of a directory entry.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ShortName {
    pub bytes: [u8; SHORT_NAME_SIZE],
    pub flags: NameFlags,
}

impl ShortName {
    pub const NONE: Self = Self {
        bytes: [b' '; SHORT_NAME_SIZE],
        flags: NameFlags::empty(),
    };

    /// Appends a number, which makes the name unique. High numbers become a hash of the long name.
    #[doc(alias = "gen_numname")]
    pub fn set_number(&mut self, original: &[u8; SHORT_NAME_SIZE], long: &LongName, number: u32) {
        self.bytes = *original;
        let mut number = number;
        if number > 5 {
            for &unit in long.units() {
                for bit in 0..16 {
                    number = (number << 1) + u32::from(unit >> bit & 1);
                    if number & 0x1_0000 != 0 {
                        number ^= 0x1_1021;
                    }
                }
            }
        }
        let mut suffix = [0; 8];
        let mut start = 7;
        loop {
            suffix[start] = b"0123456789ABCDEF"[(number % 16) as usize];
            number /= 16;
            start -= 1;
            if start == 0 || number == 0 {
                break;
            }
        }
        suffix[start] = b'~';
        let suffix = &suffix[start..];
        let body = &mut self.bytes[..8];
        let end = body[..start]
            .iter()
            .position(|&byte| byte == b' ')
            .unwrap_or(start);
        body[end..].fill(b' ');
        body[end..end + suffix.len()].copy_from_slice(suffix);
    }
}

/// Ties the entries of a long name to that of the short name.
#[doc(alias = "sum_sfn")]
pub(crate) fn checksum(short_name: &[u8]) -> u8 {
    short_name[..SHORT_NAME_SIZE]
        .iter()
        .fold(0, |sum: u8, &byte| sum.rotate_right(1).wrapping_add(byte))
}

/// Buffer for a name in UTF-16 with a zero at the end.
#[derive(Clone, Debug)]
pub(crate) struct LongName([u16; MAX_LEN + 1]);

impl LongName {
    pub const fn new() -> Self {
        Self([0; MAX_LEN + 1])
    }

    /// The name without the zero.
    pub fn units(&self) -> &[u16] {
        let len = self.0.iter().position(|&unit| unit == 0);
        &self.0[..len.unwrap_or(MAX_LEN)]
    }

    /// First unit of the entry with the number `part`, which counts from one.
    fn start(part: u8) -> Option<usize> {
        Some(usize::from(part.checked_sub(1)?) * UNITS_PER_ENTRY)
    }

    /// Whether the entry has the part of this name that its number stands for.
    #[doc(alias = "cmp_lfn")]
    pub fn matches(&self, entry: &[u8]) -> bool {
        let Some(mut index) = Self::start(entry[0] & 0x3F) else {
            return false;
        };
        if word(entry, CLUSTER_LOW) != 0 {
            return false;
        }
        let mut ended = false;
        for offset in UNIT_OFFSETS {
            let unit = word(entry, offset);
            if ended {
                if unit != 0xFFFF {
                    return false;
                }
                continue;
            }
            match self.0.get(index) {
                Some(&own) if upper_case(own) == upper_case(unit) => {}
                _ => return false,
            }
            index += 1;
            ended = unit == 0;
        }
        // The rest of a longer name would be missing.
        ended || entry[0] & LAST_PART == 0 || self.0.get(index).is_none_or(|&unit| unit == 0)
    }

    /// Takes over the part of a name from an entry. Returns `false` if the entry is not valid.
    #[doc(alias = "pick_lfn")]
    pub fn take(&mut self, entry: &[u8]) -> bool {
        let Some(mut index) = Self::start(entry[0] & !LAST_PART) else {
            return false;
        };
        if word(entry, CLUSTER_LOW) != 0 {
            return false;
        }
        let mut ended = false;
        for offset in UNIT_OFFSETS {
            let unit = word(entry, offset);
            if ended {
                if unit != 0xFFFF {
                    return false;
                }
                continue;
            }
            let Some(own) = self.0.get_mut(index) else {
                return false;
            };
            *own = unit;
            index += 1;
            ended = unit == 0;
        }
        if entry[0] & LAST_PART != 0 && !ended {
            let Some(end) = self.0.get_mut(index) else {
                return false;
            };
            *end = 0;
        }
        true
    }

    /// Writes the part with the number `part` to an entry.
    #[doc(alias = "put_lfn")]
    pub fn store(&self, entry: &mut [u8], part: u8, checksum: u8) {
        entry[CHECKSUM] = checksum;
        entry[ATTRIBUTES] = Attributes::LONG_NAME.bits();
        entry[TYPE] = 0;
        set_word(entry, CLUSTER_LOW, 0);
        let rest = &self.units()[Self::start(part).expect("parts count from one")..];
        for (index, offset) in UNIT_OFFSETS.into_iter().enumerate() {
            let unit = match rest.get(index) {
                Some(&unit) => unit,
                None if index == rest.len() => 0,
                None => 0xFFFF,
            };
            set_word(entry, offset, unit);
        }
        let last = rest.len() <= UNITS_PER_ENTRY;
        entry[0] = if last { part | LAST_PART } else { part };
    }

    /// Entries that the name needs without that of the short name.
    pub fn parts(&self) -> u8 {
        self.units().len().div_ceil(UNITS_PER_ENTRY) as u8
    }

    /// Takes the first name off `path`, and returns its short form.
    #[doc(alias = "create_name")]
    pub fn take_from_path(&mut self, path: &mut &str) -> Result<ShortName> {
        let mut chars = path.chars();
        let mut len = 0;
        let mut flags = loop {
            let c = chars.next().unwrap_or('\0');
            match c {
                '\0'..' ' => break NameFlags::LAST,
                '/' | '\\' => {
                    let rest = chars.as_str().trim_start_matches(['/', '\\']);
                    chars = rest.chars();
                    break if rest.starts_with(|c| c >= ' ') {
                        NameFlags::empty()
                    } else {
                        NameFlags::LAST
                    };
                }
                '*' | ':' | '<' | '>' | '|' | '"' | '?' | '\x7F' => return Err(Error::InvalidName),
                _ => {}
            }
            let end = len + c.len_utf16();
            if end > MAX_LEN {
                return Err(Error::InvalidName);
            }
            c.encode_utf16(&mut self.0[len..end]);
            len = end;
        };
        *path = chars.as_str();

        const DOT: u16 = b'.' as u16;
        const SPACE: u16 = b' ' as u16;
        let name = &self.0[..len];
        if name == [DOT] || name == [DOT; 2] {
            self.0[len] = 0;
            let mut short = ShortName::NONE;
            short.bytes[..len].fill(b'.');
            short.flags = flags | NameFlags::DOTS;
            return Ok(short);
        }
        let len = name
            .iter()
            .rposition(|&unit| unit != SPACE && unit != DOT)
            .ok_or(Error::InvalidName)?
            + 1;
        self.0[len] = 0;

        let lossy = NameFlags::LOSSY | NameFlags::NEEDS_LONG_NAME;
        let name = &self.0[..len];
        let start = name.iter().take_while(|&&unit| unit == SPACE).count();
        if start > 0 || name[start] == DOT {
            flags |= lossy;
        }
        // Behind the last dot, or zero without an extension.
        let extension = name
            .iter()
            .rposition(|&unit| unit == DOT)
            .map_or(0, |dot| dot + 1);
        let mut short = [b' '; SHORT_NAME_SIZE];
        let (mut used, mut limit) = (0, 8);
        // Whether the body and the extension have small and capital letters.
        let mut case: [(bool, bool); 2] = [(false, false); 2];
        let mut index = start;
        while let Some(&unit) = name.get(index) {
            index += 1;
            if unit == SPACE || unit == DOT && index != extension {
                flags |= lossy;
                continue;
            }
            if used >= limit || index == extension {
                if limit == SHORT_NAME_SIZE {
                    flags |= lossy;
                    break;
                }
                if index != extension {
                    flags |= lossy;
                }
                if index > extension {
                    break;
                }
                (index, used, limit) = (extension, 8, SHORT_NAME_SIZE);
                continue;
            }
            let byte = match u8::try_from(unit) {
                Ok(byte) if byte.is_ascii() => Some(byte),
                _ => {
                    flags |= NameFlags::NEEDS_LONG_NAME;
                    to_code_page(unit)
                }
            };
            let (small, capital) = &mut case[usize::from(limit != 8)];
            short[used] = match byte {
                None | Some(b'+' | b',' | b';' | b'=' | b'[' | b']') => {
                    flags |= lossy;
                    b'_'
                }
                Some(byte) => {
                    *small |= byte.is_ascii_lowercase();
                    *capital |= byte.is_ascii_uppercase();
                    byte.to_ascii_uppercase()
                }
            };
            used += 1;
        }
        if short[0] == REMOVED {
            short[0] = ESCAPED;
        }
        if case.contains(&(true, true)) {
            flags |= NameFlags::NEEDS_LONG_NAME;
        }
        if !flags.contains(NameFlags::NEEDS_LONG_NAME) {
            flags.set(NameFlags::LOWER_CASE_BODY, case[0].0);
            flags.set(NameFlags::LOWER_CASE_EXTENSION, case[1].0);
        }
        Ok(ShortName {
            bytes: short,
            flags,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short(path: &str) -> (&'static str, NameFlags) {
        extern crate std;
        let mut rest = path;
        let short = LongName::new().take_from_path(&mut rest).unwrap();
        let bytes = std::boxed::Box::leak(std::boxed::Box::new(short.bytes));
        (str::from_utf8(bytes).unwrap(), short.flags)
    }

    #[test]
    fn makes_short_names() {
        use NameFlags as F;
        assert_eq!(short("BOOT.FIR"), ("BOOT    FIR", F::LAST));
        assert_eq!(
            short("code.bin"),
            (
                "CODE    BIN",
                F::LAST | F::LOWER_CASE_BODY | F::LOWER_CASE_EXTENSION
            )
        );
        assert_eq!(
            short("00000049.app/x"),
            ("00000049APP", F::LOWER_CASE_EXTENSION)
        );
        let long = F::NEEDS_LONG_NAME | F::LAST;
        assert_eq!(short("Code.bin"), ("CODE    BIN", long));
        assert_eq!(short("boot.firm"), ("BOOT    FIR", long | F::LOSSY));
        assert_eq!(short("a.b.c"), ("AB      C  ", long | F::LOSSY));
        assert_eq!(short(".hidden"), ("        HID", long | F::LOSSY));
        assert_eq!(short("a+b. ."), ("A_B        ", long | F::LOSSY));
        assert_eq!(short(".."), ("..         ", F::DOTS | F::LAST));
    }

    #[test]
    fn refuses_invalid_names() {
        for path in ["a*", "a:b", " ", "...", "\x7F", "/"] {
            let mut rest = path;
            assert!(
                LongName::new().take_from_path(&mut rest).is_err(),
                "{path:?}"
            );
        }
        extern crate std;
        let longest = std::string::String::from_iter(core::iter::repeat_n('a', 255));
        let mut name = LongName::new();
        assert!(name.take_from_path(&mut longest.as_str()).is_ok());
        assert_eq!((name.units().len(), name.parts()), (255, 20));
        let longer = longest + "a";
        assert!(name.take_from_path(&mut longer.as_str()).is_err());
    }

    #[test]
    fn stores_and_finds_long_names() {
        let mut name = LongName::new();
        name.take_from_path(&mut "a name with 26 characters.").ok();
        for path in ["thirteen char", "fourteen chars", "x"] {
            name.take_from_path(&mut &path[..]).unwrap();
            let mut copy = LongName::new();
            for part in (1..=name.parts()).rev() {
                let mut entry = [0; ENTRY_SIZE];
                name.store(&mut entry, part, 0x5A);
                assert_eq!(entry[0] & LAST_PART != 0, part == name.parts());
                assert!(name.matches(&entry) && copy.take(&entry));
            }
            assert_eq!(copy.units(), name.units());
        }
    }

    #[test]
    fn numbers_short_names() {
        let mut name = LongName::new();
        name.take_from_path(&mut "boot.firm").unwrap();
        let mut short = ShortName::NONE;
        short.set_number(b"BOOT    FIR", &name, 1);
        assert_eq!(&short.bytes, b"BOOT~1  FIR");
        short.set_number(b"LONGNAMEFIR", &name, 5);
        assert_eq!(&short.bytes, b"LONGNA~5FIR");
    }
}
