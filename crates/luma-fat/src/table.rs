// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.
//! The FAT, which links clusters to chains.

use crate::disk::{Disks, SECTOR_SIZE};
use crate::volume::{Access, Format};
use crate::{Error, Result, double_word, set_double_word, set_word, word};

/// Marks the last cluster of a chain.
pub(crate) const END: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    Free,
    Next(u32),
    End,
}

/// Sector in the FAT and offset in it.
fn locate(byte: u32) -> (u32, usize) {
    (byte / SECTOR_SIZE as u32, byte as usize % SECTOR_SIZE)
}

impl<D: Disks> Access<'_, D> {
    /// Moves the window to a byte of the FAT and returns the offset in the window.
    fn load_fat(&mut self, byte: u32) -> Result<usize> {
        let (sector, offset) = locate(byte);
        self.load(self.volume.fat.wrapping_add(sector))?;
        Ok(offset)
    }

    /// Returns what follows a cluster.
    #[doc(alias = "get_fat")]
    pub fn link(&mut self, cluster: u32) -> Result<Link> {
        let format = self.volume.format.ok_or(Error::Damaged)?;
        if !self.volume.has_cluster(cluster) {
            return Err(Error::Damaged);
        }
        let value = match format {
            Format::Fat12 => {
                let byte = cluster + cluster / 2;
                let offset = self.load_fat(byte)?;
                let low = u32::from(self.volume.window()[offset]);
                let offset = self.load_fat(byte + 1)?;
                let value = low | u32::from(self.volume.window()[offset]) << 8;
                if cluster & 1 != 0 {
                    value >> 4
                } else {
                    value & 0xFFF
                }
            }
            Format::Fat16 => {
                let offset = self.load_fat(cluster * 2)?;
                word(self.volume.window(), offset).into()
            }
            Format::Fat32 => {
                let offset = self.load_fat(cluster * 4)?;
                double_word(self.volume.window(), offset) & 0x0FFF_FFFF
            }
        };
        match value {
            0 => Ok(Link::Free),
            1 => Err(Error::Damaged),
            next if next < self.volume.cluster_end => Ok(Link::Next(next)),
            _ => Ok(Link::End),
        }
    }

    /// Links a cluster to the cluster `value`, to [`END`], or frees it with zero.
    #[doc(alias = "put_fat")]
    fn set_link(&mut self, cluster: u32, value: u32) -> Result {
        let format = self.volume.format.ok_or(Error::Damaged)?;
        if !self.volume.has_cluster(cluster) {
            return Err(Error::Damaged);
        }
        match format {
            Format::Fat12 => {
                let byte = cluster + cluster / 2;
                let is_odd = cluster & 1 != 0;
                let [low, high, ..] = value.to_le_bytes();
                let offset = self.load_fat(byte)?;
                let entry = &mut self.volume.window_mut()[offset];
                *entry = if is_odd {
                    *entry & 0x0F | low << 4
                } else {
                    low
                };
                let offset = self.load_fat(byte + 1)?;
                let entry = &mut self.volume.window_mut()[offset];
                *entry = if is_odd {
                    (value >> 4) as u8
                } else {
                    *entry & 0xF0 | high & 0x0F
                };
            }
            Format::Fat16 => {
                let offset = self.load_fat(cluster * 2)?;
                set_word(self.volume.window_mut(), offset, value as u16);
            }
            Format::Fat32 => {
                let offset = self.load_fat(cluster * 4)?;
                let window = self.volume.window_mut();
                let reserved = double_word(window, offset) & 0xF000_0000;
                set_double_word(window, offset, value & 0x0FFF_FFFF | reserved);
            }
        }
        Ok(())
    }

    /// Frees a chain. `previous` becomes the end of what stays in front of it.
    #[doc(alias = "remove_chain")]
    pub fn free_chain(&mut self, first: u32, previous: Option<u32>) -> Result {
        if !self.volume.has_cluster(first) {
            return Err(Error::Damaged);
        }
        if let Some(previous) = previous {
            self.set_link(previous, END)?;
        }
        let mut cluster = first;
        loop {
            let link = self.link(cluster)?;
            if link == Link::Free {
                return Ok(());
            }
            self.set_link(cluster, 0)?;
            let volume = &mut *self.volume;
            if volume.free < volume.cluster_count() {
                volume.free += 1;
                volume.outdate_info();
            }
            match link {
                Link::Next(next) => cluster = next,
                _ => return Ok(()),
            }
        }
    }

    /// Returns the cluster after `last`, and allocates it if `last` is the end of its chain. Without
    /// `last`, it starts a new chain. Returns [`None`] if the volume is full.
    #[doc(alias = "create_chain")]
    pub fn extend_chain(&mut self, last: Option<u32>) -> Result<Option<u32>> {
        let end = self.volume.cluster_end;
        let hint = self.volume.last_allocated;
        let mut start = match last {
            None if hint == 0 || hint >= end => 1,
            None => hint,
            Some(last) => match self.link(last)? {
                Link::Free => return Err(Error::Damaged),
                Link::Next(next) => return Ok(Some(next)),
                Link::End => last,
            },
        };
        if self.volume.free == 0 {
            return Ok(None);
        }

        let mut found = None;
        if let Some(last) = last {
            let next = if last + 1 >= end { 2 } else { last + 1 };
            if self.link(next)? == Link::Free {
                found = Some(next);
            } else if self.volume.has_cluster(hint) {
                start = hint;
            }
        }
        let cluster = match found {
            Some(cluster) => cluster,
            None => match self.find_free(start)? {
                Some(cluster) => cluster,
                None => return Ok(None),
            },
        };

        self.set_link(cluster, END)?;
        if let Some(last) = last {
            self.set_link(last, cluster)?;
        }
        let volume = &mut *self.volume;
        volume.last_allocated = cluster;
        if volume.free <= volume.cluster_count() {
            volume.free -= 1;
        }
        volume.outdate_info();
        Ok(Some(cluster))
    }

    /// Finds the first free cluster behind `start`, which is the last one that it tries.
    fn find_free(&mut self, start: u32) -> Result<Option<u32>> {
        let mut cluster = start;
        loop {
            cluster += 1;
            if cluster >= self.volume.cluster_end {
                cluster = 2;
                if cluster > start {
                    return Ok(None);
                }
            }
            if self.link(cluster)? == Link::Free {
                return Ok(Some(cluster));
            }
            if cluster == start {
                return Ok(None);
            }
        }
    }

    /// Counts the free clusters if their number is not known yet.
    #[doc(alias = "f_getfree")]
    pub fn free_clusters(&mut self) -> Result<u32> {
        let count = self.volume.cluster_count();
        if self.volume.free <= count {
            return Ok(self.volume.free);
        }
        let mut free = 0;
        if self.volume.format == Some(Format::Fat12) {
            for cluster in 2..self.volume.cluster_end {
                free += u32::from(self.link(cluster)? == Link::Free);
            }
        } else {
            // The two reserved entries at the start are never zero.
            let size = if self.volume.format == Some(Format::Fat16) {
                2
            } else {
                4
            };
            for index in 0..self.volume.cluster_end {
                let (sector, offset) = locate(index * size);
                if offset == 0 {
                    self.load(self.volume.fat.wrapping_add(sector))?;
                }
                let window = self.volume.window();
                let is_free = if size == 2 {
                    word(window, offset) == 0
                } else {
                    double_word(window, offset) & 0x0FFF_FFFF == 0
                };
                free += u32::from(is_free);
            }
        }
        self.volume.free = free;
        self.volume.outdate_info();
        Ok(free)
    }
}
