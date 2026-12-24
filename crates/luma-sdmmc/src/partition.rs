// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use core::ops::Range;

use crate::{Error, Result, SECTOR_SIZE, Sector};

const PARTITIONS: usize = 8;
const MAGIC: usize = 0x100;
const TYPES: usize = 0x110;
const EXTENTS: usize = 0x120;
/// Type of a partition that holds file systems. The first one of a NAND belongs to the DSi mode.
const NORMAL: u8 = 1;

/// Finds the sectors of the CTR partition in the header of a NAND or of a copy of one.
pub fn find_ctr_partition(header: &Sector) -> Option<Range<u32>> {
    if header[MAGIC..MAGIC + 4] != *b"NCSD" {
        return None;
    }
    let index = (1..PARTITIONS).find(|index| header[TYPES + index] == NORMAL)?;
    let word = |offset: usize| {
        let bytes = [0, 1, 2, 3].map(|byte| header[EXTENTS + index * 8 + offset + byte]);
        u32::from_le_bytes(bytes)
    };
    let (first, size) = (word(0), word(4));
    let end = first.checked_add(size)?;
    (first != 0 && size != 0).then_some(first..end)
}

/// The partition of the NAND that holds the system software of the 3DS, and permission to write to
/// it.
///
/// It comes from [`Sdmmc::ctr_partition`](crate::Sdmmc::ctr_partition) only.
#[derive(Debug, PartialEq, Eq)]
pub struct CtrPartition {
    sectors: Range<u32>,
}

impl CtrPartition {
    pub(crate) fn from_header(header: &Sector) -> Option<Self> {
        find_ctr_partition(header).map(|sectors| Self { sectors })
    }

    /// The sectors of the NAND that belong to the partition.
    pub fn sectors(&self) -> Range<u32> {
        self.sectors.clone()
    }

    /// Turns a sector of the partition into one of the NAND, if `count` sectors from there on
    /// belong to the partition.
    pub(crate) fn locate(&self, first: u32, count: usize) -> Result<u32> {
        let size = self.sectors.end - self.sectors.start;
        match u32::try_from(count)
            .ok()
            .and_then(|count| first.checked_add(count))
        {
            Some(end) if end <= size => Ok(self.sectors.start + first),
            _ => Err(Error),
        }
    }
}

const _: () = assert!(EXTENTS + PARTITIONS * 8 <= SECTOR_SIZE);
