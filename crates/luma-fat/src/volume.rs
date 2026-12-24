// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.
//! Mounted volumes and the sector that they keep in memory.

use crate::disk::{Disks, Drive, SECTOR_SIZE, Sector};
use crate::name::{ENTRY_SIZE, LongName};
use crate::{Error, Result, double_word, set_double_word, set_word, word};

const ENTRIES_PER_SECTOR: u32 = (SECTOR_SIZE / ENTRY_SIZE) as u32;

// More clusters than the specification allows, like DOS and Windows.
const MAX_FAT12: u32 = 0xFF5;
const MAX_FAT16: u32 = 0xFFF5;
const MAX_FAT32: u32 = 0x0FFF_FFF5;

const NO_SECTOR: u32 = u32::MAX;
const SIGNATURE: u16 = 0xAA55;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Fat12,
    Fat16,
    Fat32,
}

/// State of the sector with the number of free clusters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Info {
    Missing,
    Current,
    Outdated,
}

#[derive(Debug)]
pub(crate) struct Volume {
    pub registered: bool,
    /// [`None`] until the volume is mounted.
    pub format: Option<Format>,
    /// Differs after each mount.
    pub mount: u16,
    pub cluster_sectors: u32,
    pub root_entries: u32,
    /// Number of the last cluster plus one.
    pub cluster_end: u32,
    pub last_allocated: u32,
    /// Higher than the number of clusters if unknown.
    pub free: u32,
    /// First cluster of the current directory, or zero for the root.
    pub current_directory: u32,
    base: u32,
    pub fat: u32,
    fat_sectors: u32,
    has_second_fat: bool,
    /// Sector of the root directory, or its cluster on FAT32.
    pub root: u32,
    data: u32,
    info: Info,
    window_sector: u32,
    window_dirty: bool,
    window: Sector,
}

impl Volume {
    pub const fn new() -> Self {
        Self {
            registered: false,
            format: None,
            mount: 0,
            cluster_sectors: 0,
            root_entries: 0,
            cluster_end: 0,
            last_allocated: 0,
            free: 0,
            current_directory: 0,
            base: 0,
            fat: 0,
            fat_sectors: 0,
            has_second_fat: false,
            root: 0,
            data: 0,
            info: Info::Missing,
            window_sector: NO_SECTOR,
            window_dirty: false,
            window: [0; SECTOR_SIZE],
        }
    }

    pub fn has_cluster(&self, cluster: u32) -> bool {
        (2..self.cluster_end).contains(&cluster)
    }

    pub fn cluster_count(&self) -> u32 {
        self.cluster_end - 2
    }

    #[doc(alias = "clst2sect")]
    pub fn cluster_sector(&self, cluster: u32) -> Result<u32> {
        if !self.has_cluster(cluster) {
            return Err(Error::Damaged);
        }
        let offset = self.cluster_sectors.wrapping_mul(cluster - 2);
        match self.data.wrapping_add(offset) {
            0 => Err(Error::Damaged),
            sector => Ok(sector),
        }
    }

    /// Notes that the number of free clusters on the drive has to change.
    pub fn outdate_info(&mut self) {
        if self.info == Info::Current {
            self.info = Info::Outdated;
        }
    }

    pub fn window(&self) -> &Sector {
        &self.window
    }

    /// The window for a change, which reaches the drive before the window moves on.
    pub fn window_mut(&mut self) -> &mut Sector {
        self.window_dirty = true;
        &mut self.window
    }

    pub fn window_sector(&self) -> u32 {
        self.window_sector
    }
}

/// A volume with everything that an operation needs.
pub(crate) struct Access<'a, D> {
    pub disks: &'a mut D,
    pub drive: Drive,
    pub volume: &'a mut Volume,
    /// The name that the operation looks for or finds.
    pub name: &'a mut LongName,
}

impl<D: Disks> Access<'_, D> {
    #[doc(alias = "sync_window")]
    fn flush(&mut self) -> Result {
        let volume = &mut *self.volume;
        if !volume.window_dirty {
            return Ok(());
        }
        let window = core::slice::from_ref(&volume.window);
        self.disks.write(self.drive, volume.window_sector, window)?;
        volume.window_dirty = false;
        let is_in_fat = volume.window_sector.wrapping_sub(volume.fat) < volume.fat_sectors;
        if is_in_fat && volume.has_second_fat {
            let copy = volume.window_sector.wrapping_add(volume.fat_sectors);
            // Only the first FAT is ever read.
            let _ = self.disks.write(self.drive, copy, window);
        }
        Ok(())
    }

    /// Moves the window to a sector.
    #[doc(alias = "move_window")]
    pub fn load(&mut self, sector: u32) -> Result {
        if sector == self.volume.window_sector {
            return Ok(());
        }
        self.flush()?;
        let volume = &mut *self.volume;
        let window = core::slice::from_mut(&mut volume.window);
        let result = self.disks.read(self.drive, sector, window);
        volume.window_sector = if result.is_ok() { sector } else { NO_SECTOR };
        Ok(result?)
    }

    /// Brings all changes to the drive, except for those that files keep.
    #[doc(alias = "sync_fs")]
    pub fn sync(&mut self) -> Result {
        self.flush()?;
        let volume = &mut *self.volume;
        if volume.format == Some(Format::Fat32) && volume.info == Info::Outdated {
            volume.window.fill(0);
            set_double_word(&mut volume.window, 0, INFO_START);
            set_double_word(&mut volume.window, 484, INFO_FIELDS);
            set_double_word(&mut volume.window, 488, volume.free);
            set_double_word(&mut volume.window, 492, volume.last_allocated);
            set_word(&mut volume.window, 510, SIGNATURE);
            volume.window_sector = volume.base.wrapping_add(1);
            // The numbers only save time.
            let window = core::slice::from_ref(&volume.window);
            let _ = self.disks.write(self.drive, volume.window_sector, window);
            volume.info = Info::Current;
        }
        Ok(())
    }

    /// Fills a cluster with zeros, and moves the window to its first sector.
    #[doc(alias = "dir_clear")]
    pub fn clear_cluster(&mut self, cluster: u32) -> Result {
        self.flush()?;
        let volume = &mut *self.volume;
        let first = volume.cluster_sector(cluster)?;
        volume.window_sector = first;
        volume.window.fill(0);
        for index in 0..volume.cluster_sectors {
            let window = core::slice::from_ref(&volume.window);
            self.disks
                .write(self.drive, first.wrapping_add(index), window)?;
        }
        Ok(())
    }

    /// Finds the volume on the drive and reads its layout.
    #[doc(alias = "mount_volume")]
    pub fn mount(&mut self) -> Result {
        self.volume.format = None;
        self.disks
            .initialize(self.drive)
            .map_err(|_| Error::NotReady)?;
        match self.find_volume() {
            BootSector::Fat => {}
            BootSector::Unreadable => return Err(Error::Disk),
            BootSector::Other | BootSector::Invalid => return Err(Error::NoFileSystem),
        }
        let format = self.read_layout().ok_or(Error::NoFileSystem)?;

        let volume = &mut *self.volume;
        volume.last_allocated = u32::MAX;
        volume.free = u32::MAX;
        volume.info = Info::Missing;
        if format == Format::Fat32 && word(&volume.window, 48) == 1 {
            let sector = volume.base.wrapping_add(1);
            if self.load(sector).is_ok() {
                let volume = &mut *self.volume;
                volume.info = Info::Current;
                if word(&volume.window, 510) == SIGNATURE
                    && double_word(&volume.window, 0) == INFO_START
                    && double_word(&volume.window, 484) == INFO_FIELDS
                {
                    volume.free = double_word(&volume.window, 488);
                    volume.last_allocated = double_word(&volume.window, 492);
                }
            }
        }
        self.volume.format = Some(format);
        self.volume.current_directory = 0;
        Ok(())
    }

    /// Looks at the first sector, and at the partitions in the table that may be there.
    fn find_volume(&mut self) -> BootSector {
        let mut found = self.check_boot_sector(0);
        if found != BootSector::Other {
            return found;
        }
        let partitions: [u32; 4] =
            core::array::from_fn(|index| double_word(&self.volume.window, 446 + index * 16 + 8));
        for first in partitions {
            found = match first {
                0 => BootSector::Invalid,
                _ => self.check_boot_sector(first),
            };
            if found == BootSector::Fat {
                break;
            }
        }
        found
    }

    #[doc(alias = "check_fs")]
    fn check_boot_sector(&mut self, sector: u32) -> BootSector {
        self.volume.window_dirty = false;
        self.volume.window_sector = NO_SECTOR;
        if self.load(sector).is_err() {
            return BootSector::Unreadable;
        }
        let window = &self.volume.window;
        let signed = word(window, 510) == SIGNATURE;
        if matches!(window[0], 0xEB | 0xE9 | 0xE8) {
            if signed && &window[82..90] == b"FAT32   " {
                return BootSector::Fat;
            }
            // Volumes from early versions of DOS have no signature.
            if usize::from(word(window, 11)) == SECTOR_SIZE
                && window[13].is_power_of_two()
                && word(window, 14) != 0
                && matches!(window[16], 1 | 2)
                && word(window, 17) != 0
                && (word(window, 19) >= 128 || double_word(window, 32) >= 0x1_0000)
                && word(window, 22) != 0
            {
                return BootSector::Fat;
            }
        }
        if signed {
            BootSector::Other
        } else {
            BootSector::Invalid
        }
    }

    /// Reads the layout from the boot sector in the window. Returns [`None`] if it is not possible.
    fn read_layout(&mut self) -> Option<Format> {
        let volume = &mut *self.volume;
        let boot = &volume.window;
        let word = |offset| u32::from(word(boot, offset));
        // Zero in the older field of 16 bits means that the value is in the newer one.
        let either = |old, new| match word(old) {
            0 => double_word(boot, new),
            value => value,
        };
        if word(11) as usize != SECTOR_SIZE {
            return None;
        }
        let base = volume.window_sector;
        let fat_sectors = either(22, 36);
        let fat_count = u32::from(boot[16]);
        let cluster_sectors = u32::from(boot[13]);
        let root_entries = word(17);
        let sectors = either(19, 32);
        let reserved = word(14);
        if !matches!(fat_count, 1 | 2)
            || !cluster_sectors.is_power_of_two()
            || !root_entries.is_multiple_of(ENTRIES_PER_SECTOR)
            || reserved == 0
        {
            return None;
        }
        let all_fats = fat_sectors.wrapping_mul(fat_count);
        let before_data = reserved
            .wrapping_add(all_fats)
            .wrapping_add(root_entries / ENTRIES_PER_SECTOR);
        let clusters = sectors.checked_sub(before_data)? / cluster_sectors;
        let format = if clusters == 0 {
            return None;
        } else if clusters <= MAX_FAT12 {
            Format::Fat12
        } else if clusters <= MAX_FAT16 {
            Format::Fat16
        } else if clusters <= MAX_FAT32 {
            Format::Fat32
        } else {
            return None;
        };
        let cluster_end = clusters + 2;
        let fat = base.wrapping_add(reserved);
        let (root, fat_size) = match format {
            Format::Fat32 => {
                if word(42) != 0 || root_entries != 0 {
                    return None;
                }
                (double_word(boot, 44), cluster_end * 4)
            }
            _ if root_entries == 0 => return None,
            Format::Fat16 => (fat.wrapping_add(all_fats), cluster_end * 2),
            Format::Fat12 => (
                fat.wrapping_add(all_fats),
                cluster_end * 3 / 2 + (cluster_end & 1),
            ),
        };
        if fat_sectors < fat_size.div_ceil(SECTOR_SIZE as u32) {
            return None;
        }
        volume.cluster_sectors = cluster_sectors;
        volume.root_entries = root_entries;
        volume.cluster_end = cluster_end;
        volume.base = base;
        volume.fat = fat;
        volume.fat_sectors = fat_sectors;
        volume.has_second_fat = fat_count == 2;
        volume.root = root;
        volume.data = base.wrapping_add(before_data);
        Some(format)
    }
}

const INFO_START: u32 = u32::from_le_bytes(*b"RRaA");
const INFO_FIELDS: u32 = u32::from_le_bytes(*b"rrAa");

/// What the first sector of a drive or partition is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BootSector {
    Fat,
    /// Something else with the signature of a boot sector.
    Other,
    Invalid,
    Unreadable,
}
