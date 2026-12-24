// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.
//! Open files.

use bitflags::bitflags;

use crate::disk::{Disks, Drive, SECTOR_SIZE, Sector, sectors, sectors_mut};
use crate::entry::{ACCESSED, ATTRIBUTES, Attributes, CREATED, MODIFIED, SIZE};
use crate::name::NameFlags;
use crate::table::Link;
use crate::volume::Access;
use crate::{Error, Result, double_word, set_double_word, set_word};

const SECTOR: u32 = SECTOR_SIZE as u32;

bitflags! {
    /// How to open a file.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct OpenFlags: u8 {
        #[doc(alias = "FA_READ")]
        const READ = 0x01;
        #[doc(alias = "FA_WRITE")]
        const WRITE = 0x02;
        /// Create the file, and fail if it exists.
        #[doc(alias = "FA_CREATE_NEW")]
        const CREATE_NEW = 0x04;
        /// Create the file, or empty it if it exists.
        #[doc(alias = "FA_CREATE_ALWAYS")]
        const REPLACE = 0x08;
        /// Create the file if it does not exist.
        #[doc(alias = "FA_OPEN_ALWAYS")]
        const CREATE = 0x10;
        /// Like [`Self::CREATE`], but start at the end of the file.
        #[doc(alias = "FA_OPEN_APPEND")]
        const APPEND = 0x30;
    }
}

/// An open file with the sector around its position.
///
/// Changes are lost if the file is dropped without [`FileSystem::close`](crate::FileSystem::close).
#[doc(alias = "FIL")]
#[derive(Debug)]
#[must_use = "a file needs to be closed"]
pub struct File {
    pub(crate) drive: Drive,
    pub(crate) mount: u16,
    flags: OpenFlags,
    /// The directory entry is out of date.
    modified: bool,
    /// The buffer is not on the drive yet.
    dirty: bool,
    /// Stops every further access after an error in the middle of one.
    error: Option<Error>,
    /// Zero without content.
    first_cluster: u32,
    size: u32,
    position: u32,
    /// The cluster with the byte before the position.
    cluster: u32,
    entry_sector: u32,
    entry_offset: usize,
    /// Zero if the buffer is empty.
    sector: u32,
    buffer: Sector,
}

impl File {
    #[doc(alias = "f_size")]
    pub const fn size(&self) -> u32 {
        self.size
    }

    #[doc(alias = "f_tell")]
    pub const fn position(&self) -> u32 {
        self.position
    }

    #[doc(alias = "f_eof")]
    pub const fn is_at_end(&self) -> bool {
        self.position == self.size
    }

    #[doc(alias = "f_error")]
    pub const fn error(&self) -> Option<Error> {
        self.error
    }

    fn check(&self, needed: OpenFlags) -> Result {
        match self.error {
            Some(error) => Err(error),
            None if !self.flags.contains(needed) => Err(Error::Denied),
            None => Ok(()),
        }
    }

    /// Keeps the error of an access that stopped in the middle.
    fn keep_error<T>(&mut self, result: Result<T>) -> Result<T> {
        if let Err(error) = result {
            self.error = Some(error);
        }
        result
    }

    fn offset_in_sector(&self) -> usize {
        self.position as usize % SECTOR_SIZE
    }

    /// Sectors between the start of a direct transfer and the buffer, if it is part of the transfer.
    fn buffer_in(&self, first: u32, count: usize) -> Option<usize> {
        let index = self.sector.wrapping_sub(first) as usize;
        (index < count).then_some(index)
    }
}

impl<D: Disks> Access<'_, D> {
    #[doc(alias = "f_open")]
    pub fn open(&mut self, path: &str, flags: OpenFlags) -> Result<File> {
        let creates =
            flags.intersects(OpenFlags::CREATE_NEW | OpenFlags::REPLACE | OpenFlags::CREATE);
        let (mut cursor, mut found) = self.follow(path);
        if found.is_ok() && cursor.short.flags.contains(NameFlags::NO_NAME) {
            found = Err(Error::InvalidName);
        }
        let mut is_empty = flags.contains(OpenFlags::REPLACE);
        match found {
            Ok(()) if creates => {
                if cursor
                    .attributes
                    .intersects(Attributes::READ_ONLY | Attributes::DIRECTORY)
                {
                    return Err(Error::Denied);
                }
                if flags.contains(OpenFlags::CREATE_NEW) {
                    return Err(Error::Exists);
                }
            }
            Ok(()) => {
                if cursor.attributes.contains(Attributes::DIRECTORY) {
                    return Err(Error::NoFile);
                }
                if flags.contains(OpenFlags::WRITE)
                    && cursor.attributes.contains(Attributes::READ_ONLY)
                {
                    return Err(Error::Denied);
                }
            }
            Err(Error::NoFile) if creates => {
                self.create_entry(&mut cursor)?;
                is_empty = true;
            }
            Err(error) => return Err(error),
        }

        if is_empty {
            let now = self.disks.now().0;
            let old = self.first_cluster(self.entry(&cursor));
            let entry = self.entry_mut(&cursor);
            set_double_word(entry, CREATED, now);
            set_double_word(entry, MODIFIED, now);
            entry[ATTRIBUTES] = Attributes::ARCHIVE.bits();
            set_double_word(entry, SIZE, 0);
            self.set_first_cluster(cursor.offset_in_sector(), 0);
            if old != 0 {
                let sector = self.volume.window_sector();
                self.free_chain(old, None)?;
                // The next chain fills the hole.
                self.volume.last_allocated = old - 1;
                self.load(sector)?;
            }
        }

        let entry = self.entry(&cursor);
        let mut file = File {
            drive: self.drive,
            mount: self.volume.mount,
            flags,
            modified: is_empty,
            dirty: false,
            error: None,
            first_cluster: self.first_cluster(entry),
            size: double_word(entry, SIZE),
            position: 0,
            cluster: 0,
            entry_sector: self.volume.window_sector(),
            entry_offset: cursor.offset_in_sector(),
            sector: 0,
            buffer: [0; SECTOR_SIZE],
        };
        if flags.contains(OpenFlags::APPEND) && file.size > 0 {
            self.seek_end(&mut file)?;
        }
        Ok(file)
    }

    fn seek_end(&mut self, file: &mut File) -> Result {
        file.position = file.size;
        let cluster_size = self.volume.cluster_sectors * SECTOR;
        let mut rest = file.size;
        file.cluster = file.first_cluster;
        while rest > cluster_size {
            file.cluster = match self.link(file.cluster)? {
                Link::Free => return Err(Error::Damaged),
                Link::Next(next) => next,
                // No cluster has this number, so the next access finds the damage.
                Link::End => u32::MAX,
            };
            rest -= cluster_size;
        }
        if !rest.is_multiple_of(SECTOR) {
            let first = self.volume.cluster_sector(file.cluster)?;
            file.sector = first.wrapping_add(rest / SECTOR);
            self.fill_buffer(file)?;
        }
        Ok(())
    }

    fn fill_buffer(&mut self, file: &mut File) -> Result {
        let buffer = core::slice::from_mut(&mut file.buffer);
        Ok(self.disks.read(self.drive, file.sector, buffer)?)
    }

    fn flush_buffer(&mut self, file: &mut File) -> Result {
        if file.dirty {
            let buffer = core::slice::from_ref(&file.buffer);
            self.disks.write(self.drive, file.sector, buffer)?;
            file.dirty = false;
        }
        Ok(())
    }

    /// Returns the sector at the position, and the number of sectors in its cluster from there on.
    fn sector_at_position(&self, file: &File) -> Result<(u32, usize)> {
        let index = file.position / SECTOR % self.volume.cluster_sectors;
        let first = self.volume.cluster_sector(file.cluster)?;
        let rest = self.volume.cluster_sectors - index;
        Ok((first.wrapping_add(index), rest as usize))
    }

    fn is_at_cluster(&self, file: &File) -> bool {
        file.position
            .is_multiple_of(self.volume.cluster_sectors * SECTOR)
    }

    #[doc(alias = "f_read")]
    pub fn read(&mut self, file: &mut File, output: &mut [u8]) -> Result<usize> {
        file.check(OpenFlags::READ)?;
        let result = self.read_checked(file, output);
        file.keep_error(result)
    }

    fn read_checked(&mut self, file: &mut File, output: &mut [u8]) -> Result<usize> {
        let count = output
            .len()
            .min(file.size.wrapping_sub(file.position) as usize);
        let mut output = &mut output[..count];
        while !output.is_empty() {
            if file.offset_in_sector() == 0 {
                if self.is_at_cluster(file) {
                    file.cluster = if file.position == 0 {
                        file.first_cluster
                    } else {
                        match self.link(file.cluster)? {
                            Link::Next(next) => next,
                            _ => return Err(Error::Damaged),
                        }
                    };
                }
                let (sector, rest) = self.sector_at_position(file)?;
                let whole = (output.len() / SECTOR_SIZE).min(rest);
                if whole > 0 {
                    let (direct, others) = output.split_at_mut(whole * SECTOR_SIZE);
                    self.disks.read(self.drive, sector, sectors_mut(direct))?;
                    if file.dirty
                        && let Some(index) = file.buffer_in(sector, whole)
                    {
                        sectors_mut(direct)[index] = file.buffer;
                    }
                    file.position += direct.len() as u32;
                    output = others;
                    continue;
                }
                if file.sector != sector {
                    self.flush_buffer(file)?;
                    file.sector = sector;
                    self.fill_buffer(file)?;
                }
            }
            let buffered = &file.buffer[file.offset_in_sector()..];
            let len = buffered.len().min(output.len());
            let (part, others) = output.split_at_mut(len);
            part.copy_from_slice(&buffered[..len]);
            file.position += len as u32;
            output = others;
        }
        Ok(count)
    }

    #[doc(alias = "f_write")]
    pub fn write(&mut self, file: &mut File, input: &[u8]) -> Result<usize> {
        file.check(OpenFlags::WRITE)?;
        let result = self.write_checked(file, input);
        file.keep_error(result)
    }

    fn write_checked(&mut self, file: &mut File, input: &[u8]) -> Result<usize> {
        // A file has less than 4 GiB.
        let count = input.len().min((u32::MAX - file.position) as usize);
        let mut input = &input[..count];
        while !input.is_empty() {
            if file.offset_in_sector() == 0 {
                if self.is_at_cluster(file) {
                    let next = if file.position == 0 && file.first_cluster != 0 {
                        Some(file.first_cluster)
                    } else {
                        self.extend_chain((file.position != 0).then_some(file.cluster))?
                    };
                    // Without a cluster the volume is full.
                    let Some(next) = next else { break };
                    file.cluster = next;
                    if file.first_cluster == 0 {
                        file.first_cluster = next;
                    }
                }
                self.flush_buffer(file)?;
                let (sector, rest) = self.sector_at_position(file)?;
                let whole = (input.len() / SECTOR_SIZE).min(rest);
                if whole > 0 {
                    let (direct, others) = input.split_at(whole * SECTOR_SIZE);
                    self.disks.write(self.drive, sector, sectors(direct))?;
                    if let Some(index) = file.buffer_in(sector, whole) {
                        file.buffer = sectors(direct)[index];
                    }
                    file.position += direct.len() as u32;
                    file.size = file.size.max(file.position);
                    input = others;
                    continue;
                }
                let is_loaded = file.sector == sector;
                file.sector = sector;
                if !is_loaded && file.position < file.size {
                    self.fill_buffer(file)?;
                }
            }
            let start = file.offset_in_sector();
            let buffered = &mut file.buffer[start..];
            let len = buffered.len().min(input.len());
            let (part, others) = input.split_at(len);
            buffered[..len].copy_from_slice(part);
            file.dirty = true;
            file.position += len as u32;
            file.size = file.size.max(file.position);
            input = others;
        }
        file.modified = true;
        Ok(count - input.len())
    }

    /// Brings the content and the directory entry to the drive.
    #[doc(alias = "f_sync")]
    pub fn sync_file(&mut self, file: &mut File) -> Result {
        if !file.modified {
            return Ok(());
        }
        self.flush_buffer(file)?;
        let now = self.disks.now().0;
        self.load(file.entry_sector)?;
        self.set_first_cluster(file.entry_offset, file.first_cluster);
        let entry = self.entry_at_mut(file.entry_offset);
        entry[ATTRIBUTES] |= Attributes::ARCHIVE.bits();
        set_double_word(entry, SIZE, file.size);
        set_double_word(entry, MODIFIED, now);
        set_word(entry, ACCESSED, 0);
        file.modified = false;
        self.sync()
    }

    #[doc(alias = "f_lseek")]
    pub fn seek(&mut self, file: &mut File, position: u32) -> Result {
        file.check(OpenFlags::empty())?;
        let result = self.seek_checked(file, position);
        file.keep_error(result)
    }

    fn seek_checked(&mut self, file: &mut File, position: u32) -> Result {
        let writes = file.flags.contains(OpenFlags::WRITE);
        let target = if writes {
            position
        } else {
            position.min(file.size)
        };
        let old = file.position;
        file.position = 0;
        let mut sector = 0;
        if target > 0 {
            let cluster_size = self.volume.cluster_sectors * SECTOR;
            let mut rest = target;
            let mut cluster = Some(file.cluster);
            if old > 0 && (target - 1) / cluster_size >= (old - 1) / cluster_size {
                file.position = (old - 1) & !(cluster_size - 1);
                rest -= file.position;
            } else {
                if file.first_cluster == 0 {
                    file.first_cluster = self.extend_chain(None)?.unwrap_or(0);
                }
                file.cluster = file.first_cluster;
                cluster = Some(file.first_cluster).filter(|&cluster| cluster != 0);
            }
            if let Some(mut cluster) = cluster {
                while rest > cluster_size {
                    rest -= cluster_size;
                    file.position += cluster_size;
                    let next = if writes {
                        self.extend_chain(Some(cluster))?
                    } else {
                        match self.link(cluster)? {
                            Link::Next(next) => Some(next),
                            _ => return Err(Error::Damaged),
                        }
                    };
                    let Some(next) = next else {
                        // The volume is full, so the file ends here.
                        rest = 0;
                        break;
                    };
                    cluster = next;
                    file.cluster = next;
                }
                file.position += rest;
                if !rest.is_multiple_of(SECTOR) {
                    let first = self.volume.cluster_sector(cluster)?;
                    sector = first.wrapping_add(rest / SECTOR);
                }
            }
        }
        if file.position > file.size {
            file.size = file.position;
            file.modified = true;
        }
        if file.offset_in_sector() != 0 && sector != file.sector {
            self.flush_buffer(file)?;
            file.sector = sector;
            self.fill_buffer(file)?;
        }
        Ok(())
    }

    #[doc(alias = "f_truncate")]
    pub fn truncate(&mut self, file: &mut File) -> Result {
        file.check(OpenFlags::WRITE)?;
        if file.position >= file.size {
            return Ok(());
        }
        let result = self.free_rest(file);
        file.size = file.position;
        file.modified = true;
        let result = result.and_then(|()| self.flush_buffer(file));
        file.keep_error(result)
    }

    fn free_rest(&mut self, file: &mut File) -> Result {
        if file.position == 0 {
            let first = core::mem::take(&mut file.first_cluster);
            return self.free_chain(first, None);
        }
        match self.link(file.cluster)? {
            Link::Free => Err(Error::Damaged),
            Link::Next(next) => self.free_chain(next, Some(file.cluster)),
            Link::End => Ok(()),
        }
    }
}
