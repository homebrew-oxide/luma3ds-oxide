// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.
//! Directories and their entries.

use crate::disk::{Disks, SECTOR_SIZE};
use crate::entry::{Attributes, CLUSTER_HIGH, CLUSTER_LOW, Entry, LOWER_CASE, REMOVED};
use crate::name::{
    CHECKSUM, ENTRY_SIZE, LAST_PART, NameFlags, SHORT_NAME_SIZE, ShortName, checksum,
};
use crate::table::Link;
use crate::volume::{Access, Format};
use crate::{Error, Result, set_word, word};

const ENTRY: u32 = ENTRY_SIZE as u32;
const SECTOR: u32 = SECTOR_SIZE as u32;
/// Size of the largest directory in bytes.
#[doc(alias = "MAX_DIR")]
const MAX_SIZE: u32 = 0x20_0000;

/// A position in a directory.
#[derive(Clone, Debug)]
pub(crate) struct Cursor {
    /// First cluster of the directory, or zero for the root.
    pub directory: u32,
    /// Attributes of the entry that was found.
    pub attributes: Attributes,
    /// In bytes from the start of the directory.
    pub offset: u32,
    /// Zero in the root directory of FAT12 and FAT16, which has no clusters.
    cluster: u32,
    /// [`None`] behind the last entry.
    sector: Option<u32>,
    /// The name that is looked for.
    pub short: ShortName,
    /// Where the entries of the long name start.
    long_offset: Option<u32>,
}

impl Cursor {
    pub const fn new(directory: u32) -> Self {
        Self {
            directory,
            attributes: Attributes::empty(),
            offset: 0,
            cluster: 0,
            sector: None,
            short: ShortName::NONE,
            long_offset: None,
        }
    }

    /// Offset of the entry in its sector.
    pub fn offset_in_sector(&self) -> usize {
        self.offset as usize % SECTOR_SIZE
    }
}

/// Follows the parts of a long name, which are stored from the last to the first.
struct Parts {
    /// Number of the part that has to come next. [`None`] without a valid name.
    next: Option<u8>,
    checksum: u8,
}

impl Parts {
    const NONE: Self = Self {
        next: None,
        checksum: 0,
    };

    /// Takes the next part. `check` looks at what the entry has of the name.
    fn add(&mut self, entry: &[u8], check: impl FnOnce(&[u8]) -> bool) {
        let mut number = entry[0];
        if number & LAST_PART != 0 {
            number &= !LAST_PART;
            self.next = Some(number);
            self.checksum = entry[CHECKSUM];
        }
        let is_next = self.next == Some(number) && self.checksum == entry[CHECKSUM];
        self.next = (is_next && check(entry)).then(|| number.wrapping_sub(1));
    }

    /// Whether the name is complete and belongs to the short name.
    fn belong_to(&self, entry: &[u8]) -> bool {
        self.next == Some(0) && self.checksum == checksum(entry)
    }
}

impl<D: Disks> Access<'_, D> {
    /// The entry at a position, which has to be in the window.
    pub fn entry(&self, cursor: &Cursor) -> &[u8; ENTRY_SIZE] {
        let start = cursor.offset_in_sector();
        self.volume.window()[start..]
            .first_chunk()
            .expect("entries fit in a sector")
    }

    pub fn entry_mut(&mut self, cursor: &Cursor) -> &mut [u8; ENTRY_SIZE] {
        self.entry_at_mut(cursor.offset_in_sector())
    }

    pub fn entry_at_mut(&mut self, offset: usize) -> &mut [u8; ENTRY_SIZE] {
        self.volume.window_mut()[offset..]
            .first_chunk_mut()
            .expect("entries fit in a sector")
    }

    /// Reads the first cluster from an entry.
    #[doc(alias = "ld_clust")]
    pub fn first_cluster(&self, entry: &[u8; ENTRY_SIZE]) -> u32 {
        let low = u32::from(word(entry, CLUSTER_LOW));
        if self.volume.format == Some(Format::Fat32) {
            low | u32::from(word(entry, CLUSTER_HIGH)) << 16
        } else {
            low
        }
    }

    /// Writes the first cluster to the entry at an offset in the window.
    #[doc(alias = "st_clust")]
    pub fn set_first_cluster(&mut self, offset: usize, cluster: u32) {
        let is_fat32 = self.volume.format == Some(Format::Fat32);
        let entry = self.entry_at_mut(offset);
        set_word(entry, CLUSTER_LOW, cluster as u16);
        if is_fat32 {
            set_word(entry, CLUSTER_HIGH, (cluster >> 16) as u16);
        }
    }

    /// Moves to an offset in the directory.
    #[doc(alias = "dir_sdi")]
    pub fn seek_entry(&mut self, cursor: &mut Cursor, offset: u32) -> Result {
        if offset >= MAX_SIZE || !offset.is_multiple_of(ENTRY) {
            return Err(Error::Damaged);
        }
        cursor.offset = offset;
        let mut cluster = cursor.directory;
        if cluster == 0 && self.volume.format == Some(Format::Fat32) {
            cluster = self.volume.root;
        }
        let mut rest = offset;
        let first = if cluster == 0 {
            if offset / ENTRY >= self.volume.root_entries {
                return Err(Error::Damaged);
            }
            self.volume.root
        } else {
            let size = self.volume.cluster_sectors * SECTOR;
            while rest >= size {
                let Link::Next(next) = self.link(cluster)? else {
                    return Err(Error::Damaged);
                };
                cluster = next;
                rest -= size;
            }
            self.volume.cluster_sector(cluster)?
        };
        cursor.cluster = cluster;
        cursor.sector = Some(first.wrapping_add(rest / SECTOR));
        Ok(())
    }

    /// Moves to the next entry. Behind the last one, it makes the directory larger with `grow`, or
    /// returns [`Error::NoFile`].
    #[doc(alias = "dir_next")]
    pub fn next_entry(&mut self, cursor: &mut Cursor, grow: bool) -> Result {
        let offset = cursor.offset + ENTRY;
        if offset >= MAX_SIZE {
            cursor.sector = None;
        }
        let mut sector = cursor.sector.ok_or(Error::NoFile)?;
        if offset.is_multiple_of(SECTOR) {
            sector = sector.wrapping_add(1);
            cursor.sector = Some(sector);
            if cursor.cluster == 0 {
                if offset / ENTRY >= self.volume.root_entries {
                    cursor.sector = None;
                    return Err(Error::NoFile);
                }
            } else if (offset / SECTOR).is_multiple_of(self.volume.cluster_sectors) {
                let next = match self.link(cursor.cluster)? {
                    Link::Free => return Err(Error::Damaged),
                    Link::Next(next) => next,
                    Link::End if !grow => {
                        cursor.sector = None;
                        return Err(Error::NoFile);
                    }
                    Link::End => {
                        let next = self
                            .extend_chain(Some(cursor.cluster))?
                            .ok_or(Error::Denied)?;
                        self.clear_cluster(next)?;
                        next
                    }
                };
                cursor.cluster = next;
                cursor.sector = Some(self.volume.cluster_sector(next)?);
            }
        }
        cursor.offset = offset;
        Ok(())
    }

    /// Moves the window to the position, or returns [`Error::NoFile`] behind the last entry.
    fn load_entry(&mut self, cursor: &Cursor) -> Result {
        self.load(cursor.sector.ok_or(Error::NoFile)?)
    }

    /// Finds `count` free entries in a row and moves to the last of them.
    #[doc(alias = "dir_alloc")]
    fn allocate_entries(&mut self, cursor: &mut Cursor, count: u32) -> Result {
        self.seek_entry(cursor, 0)?;
        let mut free = 0;
        loop {
            self.load_entry(cursor)?;
            if matches!(self.entry(cursor)[0], REMOVED | 0) {
                free += 1;
                if free == count {
                    return Ok(());
                }
            } else {
                free = 0;
            }
            self.next_entry(cursor, true)?;
        }
    }

    /// Moves to the next file or directory from the current position on, and reads its long name.
    #[doc(alias = "dir_read")]
    pub fn read_entry(&mut self, cursor: &mut Cursor) -> Result {
        let result = self.find_used_entry(cursor);
        if result.is_err() {
            cursor.sector = None;
        }
        result
    }

    fn find_used_entry(&mut self, cursor: &mut Cursor) -> Result {
        let mut parts = Parts::NONE;
        loop {
            self.load_entry(cursor)?;
            let entry = *self.entry(cursor);
            if entry[0] == 0 {
                return Err(Error::NoFile);
            }
            let attributes = Attributes::of(&entry);
            cursor.attributes = attributes;
            let is_label = attributes - Attributes::ARCHIVE == Attributes::VOLUME_LABEL;
            if matches!(entry[0], REMOVED | b'.') || is_label {
                parts = Parts::NONE;
            } else if attributes == Attributes::LONG_NAME {
                if entry[0] & LAST_PART != 0 {
                    cursor.long_offset = Some(cursor.offset);
                }
                parts.add(&entry, |entry| self.name.take(entry));
            } else {
                if !parts.belong_to(&entry) {
                    cursor.long_offset = None;
                }
                return Ok(());
            }
            self.next_entry(cursor, false)?;
        }
    }

    /// What the entry that was read or found says.
    pub fn describe(&self, cursor: &Cursor) -> Entry {
        let long_name = cursor.long_offset.is_some().then_some(&*self.name);
        Entry::new(self.entry(cursor), long_name)
    }

    /// Finds the entry with the name of the operation. The window is there afterwards.
    #[doc(alias = "dir_find")]
    pub fn find_entry(&mut self, cursor: &mut Cursor) -> Result {
        self.seek_entry(cursor, 0)?;
        let mut parts = Parts::NONE;
        cursor.long_offset = None;
        loop {
            self.load_entry(cursor)?;
            let entry = *self.entry(cursor);
            if entry[0] == 0 {
                return Err(Error::NoFile);
            }
            let attributes = Attributes::of(&entry);
            cursor.attributes = attributes;
            if attributes == Attributes::LONG_NAME && entry[0] != REMOVED {
                if !cursor.short.flags.contains(NameFlags::SHORT_ONLY) {
                    if entry[0] & LAST_PART != 0 {
                        cursor.long_offset = Some(cursor.offset);
                    }
                    parts.add(&entry, |entry| self.name.matches(entry));
                }
            } else {
                let has_name =
                    entry[0] != REMOVED && !attributes.contains(Attributes::VOLUME_LABEL);
                if has_name {
                    let is_same = !cursor.short.flags.contains(NameFlags::LOSSY)
                        && entry[..SHORT_NAME_SIZE] == cursor.short.bytes;
                    if parts.belong_to(&entry) || is_same {
                        return Ok(());
                    }
                }
                parts = Parts::NONE;
                cursor.long_offset = None;
            }
            self.next_entry(cursor, false)?;
        }
    }

    /// Creates an entry with the name of the operation. The rest of it is zero.
    #[doc(alias = "dir_register")]
    pub fn create_entry(&mut self, cursor: &mut Cursor) -> Result {
        let name = cursor.short;
        if name.flags.intersects(NameFlags::DOTS | NameFlags::NO_NAME) {
            return Err(Error::InvalidName);
        }
        if name.flags.contains(NameFlags::LOSSY) {
            cursor.short.flags = NameFlags::SHORT_ONLY;
            let mut numbers = 1..100;
            loop {
                let number = numbers.next().ok_or(Error::Denied)?;
                cursor.short.set_number(&name.bytes, self.name, number);
                match self.find_entry(cursor) {
                    Ok(()) => {}
                    Err(Error::NoFile) => break,
                    Err(error) => return Err(error),
                }
            }
            cursor.short.flags = name.flags;
        }

        let parts = if name.flags.contains(NameFlags::NEEDS_LONG_NAME) {
            self.name.parts()
        } else {
            0
        };
        self.allocate_entries(cursor, u32::from(parts) + 1)
            .map_err(|error| match error {
                Error::NoFile => Error::Denied,
                error => error,
            })?;
        if parts > 0 {
            let first = cursor.offset - u32::from(parts) * ENTRY;
            self.seek_entry(cursor, first)?;
            let checksum = checksum(&cursor.short.bytes);
            for part in (1..=parts).rev() {
                self.load_entry(cursor)?;
                let start = cursor.offset_in_sector();
                let entry = &mut self.volume.window_mut()[start..start + ENTRY_SIZE];
                self.name.store(entry, part, checksum);
                self.next_entry(cursor, false)?;
            }
        }

        self.load_entry(cursor)?;
        let short = cursor.short;
        let entry = self.entry_mut(cursor);
        entry.fill(0);
        entry[..SHORT_NAME_SIZE].copy_from_slice(&short.bytes);
        let case = NameFlags::LOWER_CASE_BODY | NameFlags::LOWER_CASE_EXTENSION;
        entry[LOWER_CASE] = (short.flags & case).bits();
        Ok(())
    }

    /// Removes the entry and those of its long name.
    #[doc(alias = "dir_remove")]
    pub fn remove_entry(&mut self, cursor: &mut Cursor) -> Result {
        let last = cursor.offset;
        if let Some(first) = cursor.long_offset {
            self.seek_entry(cursor, first)?;
        }
        loop {
            self.load_entry(cursor)?;
            self.entry_mut(cursor)[0] = REMOVED;
            if cursor.offset >= last {
                return Ok(());
            }
            self.next_entry(cursor, false)
                .map_err(|error| match error {
                    Error::NoFile => Error::Damaged,
                    error => error,
                })?;
        }
    }
}
