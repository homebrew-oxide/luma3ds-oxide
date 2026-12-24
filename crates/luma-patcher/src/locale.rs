// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use ctru_services::fs::ArchiveId;

use crate::{File, System, TitlePath};

const REGIONS: &[u8] = b"JPNUSAEURAUSCHNKORTWN";
const LANGUAGES: &[u8] = b"JPENFRDEITESZHKONLPTRUTW";
/// Two letters for each country code. Codes without a country have two dashes.
const COUNTRIES: &[u8] = b"\
    --JP------------AIAGARAWBSBBBZBOBRVGCAKYCLCOCRDM\
    DOECSVGFGDGPGTGYHTHNJMMQMXMSANNIPAPYPEKNLCVCSRTT\
    TCUSUYVIVE----------------------ALAUATBEBABWBGHR\
    CYCZDKEEFIFRDEGRHUISIEITLVLSLILTLUMKMTMEMZNANLNZ\
    NOPLPTRORURSSKSIZAESSZSECHTRGBZMZWAZMRMLNETDSDER\
    DJSOADGIGGIMJEMCTW--------------KR--------------\
    HKMO------------IDSGTHPHMY------CN--------------\
    AEINEGOMQAKWSASYBHJO------------SMVABM";

/// Region, language and address that a title gets to see instead of those of the console. What is
/// `None` stays as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Locale {
    pub region: Option<u8>,
    pub language: Option<u8>,
    pub country: Option<u8>,
    pub state: Option<u8>,
}

impl Locale {
    /// Length of the text with all parts.
    const TEXT_LEN: usize = 12;

    /// Parses a text like `EUR IT IT 08`. Later parts can be missing.
    ///
    /// The characters between the parts do not matter. An unknown part counts as missing, but two
    /// dashes as country give code 2, the first one without a country.
    fn parse(text: &[u8]) -> Self {
        let part = |start: usize, len: usize| text.get(start..start + len);
        let index = |names: &[u8], part: Option<&[u8]>| {
            let part = part?;
            let index = names.chunks(part.len()).position(|name| name == part)?;
            Some(index as u8)
        };
        let digit = |at: usize| {
            let digit = char::from(*text.get(at)?).to_digit(16)?;
            Some(digit as u8)
        };
        Self {
            region: index(REGIONS, part(0, 3)),
            language: index(LANGUAGES, part(4, 2)),
            country: index(&COUNTRIES[2..], part(7, 2)).map(|index| index + 1),
            state: digit(10).and_then(|high| Some(high << 4 | digit(11)?)),
        }
    }

    /// The form that the kernel extension takes. The low four bits tell which parts are there.
    pub fn packed(self) -> u32 {
        let parts = [
            (self.region, 4),
            (self.language, 8),
            (self.country, 16),
            (self.state, 24),
        ];
        let mut packed = 0;
        for (index, (part, shift)) in parts.into_iter().enumerate() {
            if let Some(value) = part {
                packed |= u32::from(value) << shift | 1 << index;
            }
        }
        packed
    }

    /// Reads `locale.txt` of a title.
    #[doc(alias = "loadTitleLocaleConfig")]
    pub(crate) fn load(system: &mut impl System, archive: ArchiveId, title: u64) -> Option<Self> {
        let path = TitlePath::in_title_folder(title, "locale.txt");
        let file = system.open(archive, path.as_c_str())?;
        let size = file.size().ok()?.min(Self::TEXT_LEN as u64) as usize;
        if size < 3 {
            return None;
        }
        let mut text = [b'-'; Self::TEXT_LEN];
        file.read_all(0, &mut text[..size]).ok()?;
        Some(Self::parse(&text[..size]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_text() {
        let locale = Locale::parse(b"EUR IT IT 0a");
        assert_eq!(locale.region, Some(2));
        assert_eq!(locale.language, Some(4));
        assert_eq!(locale.country, Some(83));
        assert_eq!(locale.state, Some(10));
        assert_eq!(locale.packed(), 0x0A53_042F);
    }

    #[test]
    fn missing_and_unknown_parts() {
        assert_eq!(Locale::parse(b"JPN").packed(), 0x01);
        assert_eq!(Locale::parse(b"USA E").packed(), 0x11);
        assert_eq!(Locale::parse(b"usa EN").packed(), 0x102);
        assert_eq!(Locale::parse(b"--- -- US 0").packed(), 49 << 16 | 4);
        assert_eq!(Locale::parse(b"--- -- XX 0g").packed(), 0);
        // Not aligned to an entry of the table.
        assert_eq!(Locale::parse(b"PNU PE").packed(), 0);
    }

    #[test]
    fn dashes_are_the_first_code_without_a_country() {
        assert_eq!(Locale::parse(b"TWN TW --").country, Some(2));
        assert_eq!(Locale::parse(b"TWN TW BM").country, Some(186));
    }
}
