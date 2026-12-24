// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Language and region of single titles.

/// What `cfg` tells one title.
#[doc(alias = "LangemuAttributes")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Locale {
    title: u64,
    /// Bits 0 to 3 say whether region, language, country and state count.
    mask: u8,
    region: u8,
    language: u8,
    country: u8,
    state: u8,
}

impl Locale {
    /// Takes the attributes the way `KernelSetState` gets them.
    pub const fn new(title: u64, attributes: u32) -> Self {
        let [low, language, country, state] = attributes.to_le_bytes();
        Self {
            title,
            mask: low & 0xF,
            region: low >> 4,
            language,
            country,
            state,
        }
    }
}

/// Change of a request to `cfg` that makes an answer of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Header of the response and value of its second parameter.
    Region { header: u32, region: u8 },
    /// Header of the response and first byte of the output buffer.
    Language { header: u32, language: u8 },
    /// Bytes 3 and 2 of the output buffer. The first two become zero, and the request itself stays
    /// as it is.
    Country {
        country: Option<u8>,
        state: Option<u8>,
    },
}

/// Header of `CFGU:SecureInfoGetRegion`, `CFGS:SecureInfoGetRegion` and `CFGI:SecureInfoGetRegion`.
pub const GET_REGION: [u32; 3] = [0x2_0000, 0x406_0000, 0x816_0000];

/// The titles that have a locale of their own.
pub struct LocaleTable {
    locales: [Locale; Self::CAPACITY],
}

impl LocaleTable {
    pub const CAPACITY: usize = 0x40;

    pub const fn new() -> Self {
        Self {
            locales: [Locale::new(0, 0); Self::CAPACITY],
        }
    }

    /// Returns whether there was room.
    pub fn insert(&mut self, locale: Locale) -> bool {
        let free = self.locales.iter_mut().find(|entry| entry.title == 0);
        free.map(|entry| *entry = locale).is_some()
    }

    /// What to do with a request of `title` to `cfg` that starts with `request`. The locale that was
    /// added last counts.
    #[doc(alias = "doLangEmu")]
    pub fn answer(&self, title: u64, request: [u32; 4]) -> Option<Answer> {
        let locale = self
            .locales
            .iter()
            .rev()
            .find(|entry| entry.title == title)?;
        let has = |bit: u8| locale.mask & bit != 0;
        let [command, size, block, mapping] = request;
        let command = command & 0xFFFF_0000;

        if GET_REGION.contains(&request[0]) && has(1) {
            Some(Answer::Region {
                header: command | 0x80,
                region: locale.region,
            })
        } else if (size, block, mapping) == (1, 0xA_0002, 0x1C) && has(2) {
            Some(Answer::Language {
                header: command | 0x40,
                language: locale.language,
            })
        } else if (size, block, mapping) == (4, 0xB_0000, 0x4C) && has(0xC) {
            Some(Answer::Country {
                country: has(4).then_some(locale.country),
                state: has(8).then_some(locale.state),
            })
        } else {
            None
        }
    }
}

impl Default for LocaleTable {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TITLE: u64 = 0x0004_0000_0012_3400;
    const LANGUAGE: [u32; 4] = [0x1_0082, 1, 0xA_0002, 0x1C];
    const COUNTRY: [u32; 4] = [0x801_0082, 4, 0xB_0000, 0x4C];

    fn table(attributes: u32) -> LocaleTable {
        let mut table = LocaleTable::new();
        assert!(table.insert(Locale::new(TITLE, attributes)));
        table
    }

    #[test]
    fn answers_what_the_mask_allows() {
        let all = table(0x0A31_052F);
        assert_eq!(
            all.answer(TITLE, [0x406_0000, 9, 9, 9]),
            Some(Answer::Region {
                header: 0x406_0080,
                region: 2
            })
        );
        assert_eq!(
            all.answer(TITLE, LANGUAGE),
            Some(Answer::Language {
                header: 0x1_0040,
                language: 5
            })
        );
        assert_eq!(
            all.answer(TITLE, COUNTRY),
            Some(Answer::Country {
                country: Some(0x31),
                state: Some(0xA)
            })
        );
        assert_eq!(all.answer(TITLE, [0x1_0082, 1, 0xA_0003, 0x1C]), None);
        assert_eq!(all.answer(TITLE + 1, LANGUAGE), None);

        let state = table(0x0A31_0528);
        assert_eq!(state.answer(TITLE, [0x2_0000, 0, 0, 0]), None);
        assert_eq!(state.answer(TITLE, LANGUAGE), None);
        assert_eq!(
            state.answer(TITLE, COUNTRY),
            Some(Answer::Country {
                country: None,
                state: Some(0xA)
            })
        );
    }

    #[test]
    fn last_locale_counts() {
        let mut table = table(0x0000_0102);
        assert!(table.insert(Locale::new(TITLE, 0x0000_0702)));
        assert_eq!(
            table.answer(TITLE, LANGUAGE),
            Some(Answer::Language {
                header: 0x1_0040,
                language: 7
            })
        );
        for title in 0..62 {
            assert!(table.insert(Locale::new(title + 1, 0)));
        }
        assert!(!table.insert(Locale::new(100, 0)));
    }
}
