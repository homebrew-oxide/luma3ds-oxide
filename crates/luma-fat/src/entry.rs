// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.
//! What a directory says about a file.

use core::fmt;
use core::ops::Deref;

use bitflags::bitflags;

use crate::disk::Timestamp;
use crate::name::{ENTRY_SIZE, LongName, SHORT_NAME_SIZE};
use crate::unicode::from_code_page;
use crate::{double_word, word};

pub(crate) const ATTRIBUTES: usize = 11;
pub(crate) const LOWER_CASE: usize = 12;
pub(crate) const CREATED: usize = 14;
pub(crate) const ACCESSED: usize = 18;
pub(crate) const CLUSTER_HIGH: usize = 20;
pub(crate) const MODIFIED: usize = 22;
pub(crate) const CLUSTER_LOW: usize = 26;
pub(crate) const SIZE: usize = 28;

/// First byte of an entry that was removed.
pub(crate) const REMOVED: u8 = 0xE5;
/// Stands for a first character that would look like [`REMOVED`].
pub(crate) const ESCAPED: u8 = 0x05;

/// The case bits of the byte at [`LOWER_CASE`].
pub(crate) const LOWER_CASE_BODY: u8 = 0x08;
pub(crate) const LOWER_CASE_EXTENSION: u8 = 0x10;

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Attributes: u8 {
        #[doc(alias = "AM_RDO")]
        const READ_ONLY = 0x01;
        #[doc(alias = "AM_HID")]
        const HIDDEN = 0x02;
        #[doc(alias = "AM_SYS")]
        const SYSTEM = 0x04;
        #[doc(alias = "AM_VOL")]
        const VOLUME_LABEL = 0x08;
        #[doc(alias = "AM_DIR")]
        const DIRECTORY = 0x10;
        #[doc(alias = "AM_ARC")]
        const ARCHIVE = 0x20;
        /// The entry has a part of a long name.
        #[doc(alias = "AM_LFN")]
        const LONG_NAME = 0x0F;
    }
}

impl Attributes {
    pub(crate) fn of(entry: &[u8]) -> Self {
        Self::from_bits_truncate(entry[ATTRIBUTES])
    }
}

/// Text in UTF-8 with at most `N` bytes.
#[derive(Clone, Copy)]
pub struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Text<N> {
    pub const fn new() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
        }
    }

    /// Appends a character, or returns [`None`] if it does not fit.
    fn push(&mut self, c: char) -> Option<()> {
        let end = self.len + c.len_utf8();
        c.encode_utf8(self.bytes.get_mut(self.len..end)?);
        self.len = end;
        Some(())
    }

    pub fn as_str(&self) -> &str {
        str::from_utf8(&self.bytes[..self.len]).expect("only characters are added")
    }
}

impl<const N: usize> Default for Text<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// Fails if the text gets too long. It then ends with the last character that fits.
impl<const N: usize> fmt::Write for Text<N> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        text.chars()
            .try_for_each(|c| self.push(c))
            .ok_or(fmt::Error)
    }
}

impl<const N: usize> Deref for Text<N> {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl<const N: usize> fmt::Display for Text<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

impl<const N: usize> fmt::Debug for Text<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

/// A file or directory.
#[doc(alias = "FILINFO")]
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// The long name, or the short one if there is no valid long one.
    #[doc(alias = "fname")]
    pub name: Text<255>,
    /// The name with eight and three characters. Empty if [`Self::name`] is the same.
    #[doc(alias = "altname")]
    pub short_name: Text<12>,
    #[doc(alias = "fsize")]
    pub size: u32,
    #[doc(alias("fdate", "ftime"))]
    pub modified: Timestamp,
    #[doc(alias = "fattrib")]
    pub attributes: Attributes,
}

impl Entry {
    #[doc(alias = "get_fileinfo")]
    pub(crate) fn new(entry: &[u8; ENTRY_SIZE], long_name: Option<&LongName>) -> Self {
        let lower_case = entry[LOWER_CASE];
        let mut short_name = short_name(entry).unwrap_or_default();
        let name = match long_name.and_then(long_text) {
            Some(name) if !name.is_empty() => name,
            _ => {
                let name = with_case(&short_name, lower_case);
                if lower_case == 0 {
                    short_name = Text::new();
                }
                name
            }
        };
        Self {
            name,
            short_name,
            size: double_word(entry, SIZE),
            modified: Timestamp(
                u32::from(word(entry, MODIFIED + 2)) << 16 | u32::from(word(entry, MODIFIED)),
            ),
            attributes: Attributes::of(entry),
        }
    }
}

/// Returns [`None`] if the name is no valid UTF-16 or too long in UTF-8.
fn long_text(name: &LongName) -> Option<Text<255>> {
    let mut text = Text::new();
    for c in char::decode_utf16(name.units().iter().copied()) {
        text.push(c.ok()?)?;
    }
    Some(text)
}

fn short_name(entry: &[u8; ENTRY_SIZE]) -> Option<Text<12>> {
    let mut text = Text::new();
    for (index, &byte) in entry[..SHORT_NAME_SIZE].iter().enumerate() {
        if byte == b' ' {
            continue;
        }
        if index == 8 && text.len < 12 {
            text.push('.')?;
        }
        let byte = if byte == ESCAPED { REMOVED } else { byte };
        // A zero byte makes the whole name invalid.
        text.push(Some(from_code_page(byte)).filter(|&c| c != '\0')?)?;
    }
    Some(text)
}

fn with_case(short_name: &Text<12>, lower_case: u8) -> Text<255> {
    let mut text = Text::new();
    let mut bit = LOWER_CASE_BODY;
    for c in short_name.chars() {
        if c == '.' {
            bit = LOWER_CASE_EXTENSION;
        }
        let c = if lower_case & bit != 0 {
            c.to_ascii_lowercase()
        } else {
            c
        };
        text.push(c).expect("the name is short");
    }
    if text.is_empty() {
        text.push('?').expect("the text is empty");
    }
    text
}
