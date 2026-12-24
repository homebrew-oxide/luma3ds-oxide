// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH

use luma_fat::Sector;

/// Place of a copy of a NAND on the SD card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmuNand {
    offset: u32,
    header: u32,
}

impl EmuNand {
    /// What a sector of the NAND has to be moved by to get the sector of the SD card.
    #[doc(alias("emuOffset", "emunandPatchNandOffset"))]
    pub const fn offset(self) -> u32 {
        self.offset
    }

    /// Where the copy has the first sector of the NAND, which holds the partition table. This comes
    /// on top of [`Self::offset`].
    #[doc(alias("emuHeader", "emunandPatchNcsdHeaderOffset"))]
    pub const fn header(self) -> u32 {
        self.header
    }
}

/// The distances between several EmuNANDs, in the order in which they are tried.
#[derive(Clone, Copy, PartialEq)]
enum Spacing {
    /// 1 GiB or 2 GiB.
    Legacy,
    /// The size of the NAND, rounded up to 4 MiB.
    Default,
    /// The smallest size that any NAND of this model needs.
    MinimumSize,
}

impl Spacing {
    const ALL: [Self; 3] = [Self::Legacy, Self::Default, Self::MinimumSize];

    fn sectors(self, nand_sectors: u32, new_3ds: bool) -> u32 {
        match self {
            Self::Legacy if nand_sectors > 0x20_0000 => 0x40_0000,
            Self::Legacy => 0x20_0000,
            Self::Default => (nand_sectors + 1).next_multiple_of(0x2000),
            Self::MinimumSize => minimum_size(new_3ds),
        }
    }
}

const fn minimum_size(new_3ds: bool) -> u32 {
    if new_3ds { 0x26_E000 } else { 0x1D_8000 }
}

/// Finds the EmuNAND `index`, or else the first one, and returns its index with it. `read` returns
/// a sector of the SD card.
pub(crate) fn locate(
    index: u32,
    nand_sectors: u32,
    new_3ds: bool,
    mut read: impl FnMut(u32) -> Option<Sector>,
) -> Option<(u32, EmuNand)> {
    // The first partition has the files. All EmuNANDs lie before it.
    let table = read(0)?;
    let end = u32::from_le_bytes([table[0x1C6], table[0x1C7], table[0x1C8], table[0x1C9]]);
    let mut has_header =
        |sector| read(sector).is_some_and(|content| content[0x100..0x104] == *b"NCSD");

    let mut try_index = |index: u32| {
        // The first one has the same place with every spacing.
        let count = if index == 0 { 1 } else { Spacing::ALL.len() };
        Spacing::ALL[..count].iter().find_map(|&spacing| {
            let start = spacing.sectors(nand_sectors, new_3ds).checked_mul(index)?;
            if end < start.checked_add(minimum_size(new_3ds))? {
                return None;
            }
            if has_header(start + 1) {
                let (offset, header) = (start + 1, 0);
                return Some(EmuNand { offset, header });
            }
            let header = nand_sectors;
            (spacing != Spacing::MinimumSize && has_header(start + header)).then_some(EmuNand {
                offset: start,
                header,
            })
        })
    };
    let mut found = |index| try_index(index).map(|emunand| (index, emunand));
    match found(index) {
        None if index != 0 => found(0),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    const OLD: u32 = 0x1D_7800;
    const NEW: u32 = 0x26_C000;
    const LARGE: u32 = 0x3B_0000;

    fn card(files: u32, headers: &'static [u32]) -> impl FnMut(u32) -> Option<Sector> {
        move |sector| {
            let mut content = [0; 512];
            if sector == 0 {
                content[0x1C6..0x1CA].copy_from_slice(&files.to_le_bytes());
            }
            if headers.contains(&sector) {
                content[0x100..0x104].copy_from_slice(b"NCSD");
            }
            Some(content)
        }
    }

    fn found(index: u32, offset: u32, header: u32) -> Option<(u32, EmuNand)> {
        Some((index, EmuNand { offset, header }))
    }

    #[test]
    fn finds_the_first_one() {
        let first =
            |new, files, headers| locate(0, if new { NEW } else { OLD }, new, card(files, headers));
        assert_eq!(first(false, 0x1D_8000, &[1]), found(0, 1, 0));
        assert_eq!(first(false, 0x1D_7FFF, &[1]), None);
        assert_eq!(first(false, 0x1D_8000, &[OLD]), found(0, 0, OLD));
        assert_eq!(first(false, 0x1D_8000, &[1, OLD]), found(0, 1, 0));
        assert_eq!(first(false, 0x1D_8000, &[2]), None);
        assert_eq!(first(true, 0x26_E000, &[1]), found(0, 1, 0));
        assert_eq!(first(true, 0x26_DFFF, &[1]), None);
        assert_eq!(first(true, 0x26_E000, &[NEW]), found(0, 0, NEW));
    }

    #[test]
    fn finds_others_with_every_spacing() {
        const FILES: u32 = 0x200_0000;
        for (nand, new_3ds, index, headers, expected) in [
            // Legacy, with both sizes.
            (OLD, false, 1, &[1, 0x20_0001][..], found(1, 0x20_0001, 0)),
            (OLD, false, 2, &[0x40_0000 + OLD], found(2, 0x40_0000, OLD)),
            (NEW, true, 1, &[0x40_0001], found(1, 0x40_0001, 0)),
            (0x20_0000, true, 1, &[0x20_0001], found(1, 0x20_0001, 0)),
            (0x20_0001, true, 1, &[0x40_0001], found(1, 0x40_0001, 0)),
            // The size of the NAND, rounded up.
            (LARGE, true, 1, &[0x3B_2001], found(1, 0x3B_2001, 0)),
            (
                LARGE,
                true,
                3,
                &[3 * 0x3B_2000 + LARGE],
                found(3, 3 * 0x3B_2000, LARGE),
            ),
            // The smallest size. The format of Gateway does not fit there.
            (LARGE, true, 1, &[0x26_E001], found(1, 0x26_E001, 0)),
            (LARGE, true, 1, &[0x26_E000 + LARGE], None),
            (0x1E_0000, false, 2, &[0x3B_0001], found(2, 0x3B_0001, 0)),
            // The first one instead of a missing one.
            (OLD, false, 3, &[1, 0x20_0001], found(0, 1, 0)),
            (OLD, false, 3, &[], None),
        ] {
            let result = locate(index, nand, new_3ds, card(FILES, headers));
            assert_eq!(result, expected, "{index} {headers:X?}");
        }
    }

    #[test]
    fn stays_before_the_files() {
        let second = |files| locate(1, OLD, false, card(files, &[0x20_0001]));
        assert_eq!(second(0x3D_8000), found(1, 0x20_0001, 0));
        assert_eq!(second(0x3D_7FFF), None);
    }

    #[test]
    fn needs_a_readable_card() {
        assert_eq!(locate(0, OLD, false, |_| None), None);
        let mut sectors = Vec::new();
        let mut read = card(0x200_0000, &[]);
        let result = locate(0, OLD, false, |sector| {
            sectors.push(sector);
            read(sector)
        });
        assert_eq!((result, &sectors[..]), (None, &[0, 1, OLD][..]));

        sectors.clear();
        let mut read = card(0x200_0000, &[]);
        let result = locate(1, OLD, false, |sector| {
            sectors.push(sector);
            read(sector).filter(|_| sector != 0x20_0001)
        });
        assert_eq!(result, None);
        assert_eq!(
            sectors,
            [
                0,
                0x20_0001,
                0x20_0000 + OLD,
                0x1D_8001,
                0x1D_8000 + OLD,
                0x1D_8001,
                1,
                OLD
            ]
        );
    }
}
