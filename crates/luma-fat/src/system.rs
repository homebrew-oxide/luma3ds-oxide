// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.

use crate::directory::Cursor;
use crate::disk::{Disks, Drive, SECTOR_SIZE};
use crate::entry::{ATTRIBUTES, Attributes, Entry, MODIFIED};
use crate::file::{File, OpenFlags};
use crate::name::{ENTRY_SIZE, LongName, NameFlags};
use crate::path::take_drive;
use crate::pattern::matches;
use crate::volume::{Access, Volume};
use crate::{Error, Result, set_double_word};

/// An open directory with a position.
#[doc(alias("DIR", "f_closedir"))]
#[derive(Clone, Debug)]
pub struct Directory {
    drive: Drive,
    mount: u16,
    cursor: Cursor,
}

/// The volumes of both drives.
#[derive(Debug)]
pub struct FileSystem<D> {
    disks: D,
    volumes: [Volume; 2],
    current: Drive,
    mounts: u16,
    name: LongName,
}

impl<D> FileSystem<D> {
    /// Creates a file system without a mounted volume.
    pub const fn new(disks: D) -> Self {
        Self {
            disks,
            volumes: [Volume::new(), Volume::new()],
            current: Drive::SdCard,
            mounts: 0,
            name: LongName::new(),
        }
    }

    pub const fn disks(&self) -> &D {
        &self.disks
    }

    /// The drives below the file systems. Writing to a mounted volume here damages it.
    pub const fn disks_mut(&mut self) -> &mut D {
        &mut self.disks
    }

    /// Forgets a volume. Files on it cannot be used any more, and changes in open files are lost.
    #[doc(alias = "f_unmount")]
    pub fn unmount(&mut self, drive: Drive) {
        let volume = &mut self.volumes[drive as usize];
        volume.registered = false;
        volume.format = None;
    }

    /// Selects the drive for paths that do not name one.
    #[doc(alias = "f_chdrive")]
    pub const fn set_drive(&mut self, drive: Drive) {
        self.current = drive;
    }
}

impl<D: Disks> FileSystem<D> {
    /// Mounts the volume of a drive.
    ///
    /// If this fails, every later access to the drive tries it again until [`Self::unmount`].
    #[doc(alias = "f_mount")]
    pub fn mount(&mut self, drive: Drive) -> Result {
        self.unmount(drive);
        self.volumes[drive as usize].registered = true;
        self.access(drive).map(|_| ())
    }

    /// Returns the volume of a drive, and mounts it if that did not work before.
    fn access(&mut self, drive: Drive) -> Result<Access<'_, D>> {
        let volume = &mut self.volumes[drive as usize];
        if !volume.registered {
            return Err(Error::NotMounted);
        }
        let mut access = Access {
            disks: &mut self.disks,
            drive,
            volume,
            name: &mut self.name,
        };
        if access.volume.format.is_none() {
            access.mount()?;
            self.mounts = self.mounts.wrapping_add(1);
            access.volume.mount = self.mounts;
        }
        Ok(access)
    }

    /// Like [`Self::access`], for the drive that `path` names. Takes it off the path.
    fn access_path(&mut self, path: &mut &str) -> Result<Access<'_, D>> {
        let drive = take_drive(path)?.unwrap_or(self.current);
        self.access(drive)
    }

    /// Returns the volume of something that was opened before.
    #[doc(alias = "validate")]
    fn access_open(&mut self, drive: Drive, mount: u16) -> Result<Access<'_, D>> {
        let volume = &self.volumes[drive as usize];
        if volume.format.is_none() || volume.mount != mount {
            return Err(Error::Stale);
        }
        self.access(drive)
    }

    #[doc(alias = "f_open")]
    pub fn open(&mut self, mut path: &str, flags: OpenFlags) -> Result<File> {
        self.access_path(&mut path)?.open(path, flags)
    }

    /// Reads from the position on, and returns the number of bytes. There are fewer than `output`
    /// takes at the end of the file only.
    #[doc(alias = "f_read")]
    pub fn read(&mut self, file: &mut File, output: &mut [u8]) -> Result<usize> {
        self.access_open(file.drive, file.mount)?.read(file, output)
    }

    /// Writes at the position, and returns the number of bytes. There are fewer than `input` has if
    /// the volume is full.
    #[doc(alias = "f_write")]
    pub fn write(&mut self, file: &mut File, input: &[u8]) -> Result<usize> {
        self.access_open(file.drive, file.mount)?.write(file, input)
    }

    /// Moves the position. Behind the end, a file that is open for writing grows, and the new
    /// content is whatever was on the drive.
    #[doc(alias("f_lseek", "f_rewind"))]
    pub fn seek(&mut self, file: &mut File, position: u32) -> Result {
        self.access_open(file.drive, file.mount)?
            .seek(file, position)
    }

    /// Cuts the file at the position.
    #[doc(alias = "f_truncate")]
    pub fn truncate(&mut self, file: &mut File) -> Result {
        self.access_open(file.drive, file.mount)?.truncate(file)
    }

    /// Brings all changes to the drive.
    #[doc(alias = "f_sync")]
    pub fn sync(&mut self, file: &mut File) -> Result {
        self.access_open(file.drive, file.mount)?.sync_file(file)
    }

    /// Brings all changes to the drive and closes the file.
    #[doc(alias = "f_close")]
    pub fn close(&mut self, mut file: File) -> Result {
        self.sync(&mut file)
    }

    #[doc(alias = "f_opendir")]
    pub fn open_directory(&mut self, mut path: &str) -> Result<Directory> {
        let mut access = self.access_path(&mut path)?;
        let mut cursor = access.follow_directory(path)?;
        access.seek_entry(&mut cursor, 0)?;
        Ok(Directory {
            drive: access.drive,
            mount: access.volume.mount,
            cursor,
        })
    }

    /// Reads the next entry. Returns [`None`] behind the last one.
    #[doc(alias = "f_readdir")]
    pub fn read_directory(&mut self, directory: &mut Directory) -> Result<Option<Entry>> {
        let mut access = self.access_open(directory.drive, directory.mount)?;
        let cursor = &mut directory.cursor;
        match access.read_entry(cursor) {
            Ok(()) => {}
            Err(Error::NoFile) => return Ok(None),
            Err(error) => return Err(error),
        }
        let entry = access.describe(cursor);
        match access.next_entry(cursor, false) {
            Ok(()) | Err(Error::NoFile) => Ok(Some(entry)),
            Err(error) => Err(error),
        }
    }

    #[doc(alias = "f_rewinddir")]
    pub fn rewind_directory(&mut self, directory: &mut Directory) -> Result {
        self.access_open(directory.drive, directory.mount)?
            .seek_entry(&mut directory.cursor, 0)
    }

    /// Opens a directory and reads the first entry with a name that fits `pattern`, in which `*`
    /// stands for any characters and `?` for one.
    #[doc(alias = "f_findfirst")]
    pub fn find_first(&mut self, path: &str, pattern: &str) -> Result<(Directory, Option<Entry>)> {
        let mut directory = self.open_directory(path)?;
        let entry = self.find_next(&mut directory, pattern)?;
        Ok((directory, entry))
    }

    #[doc(alias = "f_findnext")]
    pub fn find_next(&mut self, directory: &mut Directory, pattern: &str) -> Result<Option<Entry>> {
        while let Some(entry) = self.read_directory(directory)? {
            if matches(pattern, &entry.name) {
                return Ok(Some(entry));
            }
        }
        Ok(None)
    }

    /// Selects the directory for paths on its drive that do not start with a separator.
    #[doc(alias = "f_chdir")]
    pub fn set_directory(&mut self, mut path: &str) -> Result {
        let mut access = self.access_path(&mut path)?;
        let directory = access.follow_directory(path)?.directory;
        access.volume.current_directory = directory;
        Ok(())
    }

    /// Returns what the directory says about a file. A long name has the letter case of `path`, not
    /// the one on the volume.
    #[doc(alias = "f_stat")]
    pub fn metadata(&mut self, mut path: &str) -> Result<Entry> {
        let mut access = self.access_path(&mut path)?;
        let (cursor, found) = access.follow(path);
        found?;
        if cursor.short.flags.contains(NameFlags::NO_NAME) {
            return Err(Error::InvalidName);
        }
        Ok(access.describe(&cursor))
    }

    /// Returns the free space of a drive in bytes.
    #[doc(alias = "f_getfree")]
    pub fn free_space(&mut self, drive: Drive) -> Result<u64> {
        let mut access = self.access(drive)?;
        let clusters = u64::from(access.free_clusters()?);
        Ok(clusters * u64::from(access.volume.cluster_sectors) * SECTOR_SIZE as u64)
    }

    /// Creates a directory in one that exists.
    #[doc(alias = "f_mkdir")]
    pub fn create_directory(&mut self, mut path: &str) -> Result {
        self.access_path(&mut path)?.create_directory(path)
    }

    /// Removes a file or an empty directory.
    #[doc(alias("f_unlink", "f_rmdir"))]
    pub fn remove(&mut self, mut path: &str) -> Result {
        self.access_path(&mut path)?.remove(path)
    }

    /// Renames or moves a file or directory on its drive. A drive in the new name does not matter.
    #[doc(alias = "f_rename")]
    pub fn rename(&mut self, mut old: &str, mut new: &str) -> Result {
        let _ = take_drive(&mut new);
        self.access_path(&mut old)?.rename(old, new)
    }
}

impl<D: Disks> Access<'_, D> {
    /// Finds a directory. The cursor has it as [`Cursor::directory`].
    fn follow_directory(&mut self, path: &str) -> Result<Cursor> {
        let (mut cursor, found) = self.follow(path);
        found.map_err(|error| match error {
            Error::NoFile => Error::NoPath,
            error => error,
        })?;
        if !cursor.short.flags.contains(NameFlags::NO_NAME) {
            if !cursor.attributes.contains(Attributes::DIRECTORY) {
                return Err(Error::NoPath);
            }
            cursor.directory = self.first_cluster(self.entry(&cursor));
        }
        Ok(cursor)
    }

    fn create_directory(&mut self, path: &str) -> Result {
        let (mut cursor, found) = self.follow(path);
        match found {
            Ok(()) => return Err(Error::Exists),
            Err(Error::NoFile) if cursor.short.flags.contains(NameFlags::DOTS) => {
                return Err(Error::InvalidName);
            }
            Err(Error::NoFile) => {}
            Err(error) => return Err(error),
        }
        let cluster = self.extend_chain(None)?.ok_or(Error::Denied)?;
        let now = self.disks.now().0;
        let result = self
            .create_dots(cluster, cursor.directory, now)
            .and_then(|()| self.create_entry(&mut cursor));
        if let Err(error) = result {
            let _ = self.free_chain(cluster, None);
            return Err(error);
        }
        let entry = self.entry_mut(&cursor);
        set_double_word(entry, MODIFIED, now);
        entry[ATTRIBUTES] = Attributes::DIRECTORY.bits();
        self.set_first_cluster(cursor.offset_in_sector(), cluster);
        self.sync()
    }

    /// Fills the cluster of a new directory.
    fn create_dots(&mut self, cluster: u32, parent: u32, now: u32) -> Result {
        self.clear_cluster(cluster)?;
        for (index, cluster) in [cluster, parent].into_iter().enumerate() {
            let offset = index * ENTRY_SIZE;
            let entry = self.entry_at_mut(offset);
            entry[..11].fill(b' ');
            entry[..=index].fill(b'.');
            entry[ATTRIBUTES] = Attributes::DIRECTORY.bits();
            set_double_word(entry, MODIFIED, now);
            self.set_first_cluster(offset, cluster);
        }
        Ok(())
    }

    fn remove(&mut self, path: &str) -> Result {
        let (mut cursor, found) = self.follow(path);
        found?;
        if cursor
            .short
            .flags
            .intersects(NameFlags::DOTS | NameFlags::NO_NAME)
        {
            return Err(Error::InvalidName);
        }
        if cursor.attributes.contains(Attributes::READ_ONLY) {
            return Err(Error::Denied);
        }
        let first = self.first_cluster(self.entry(&cursor));
        if cursor.attributes.contains(Attributes::DIRECTORY) {
            if first == self.volume.current_directory {
                return Err(Error::Denied);
            }
            let mut content = Cursor::new(first);
            self.seek_entry(&mut content, 0)?;
            match self.read_entry(&mut content) {
                Ok(()) => return Err(Error::Denied),
                Err(Error::NoFile) => {}
                Err(error) => return Err(error),
            }
        }
        self.remove_entry(&mut cursor)?;
        if first != 0 {
            self.free_chain(first, None)?;
        }
        self.sync()
    }

    fn rename(&mut self, old_path: &str, new_path: &str) -> Result {
        let (mut old, found) = self.follow(old_path);
        found?;
        if old
            .short
            .flags
            .intersects(NameFlags::DOTS | NameFlags::NO_NAME)
        {
            return Err(Error::InvalidName);
        }
        let saved = *self.entry(&old);
        let (mut new, found) = self.follow(new_path);
        match found {
            Err(Error::NoFile) => {}
            // Only the case of the name changes.
            Ok(()) if new.directory == old.directory && new.offset == old.offset => {}
            Ok(()) => return Err(Error::Exists),
            Err(error) => return Err(error),
        }
        self.create_entry(&mut new)?;
        let entry = self.entry_mut(&new);
        entry[13..].copy_from_slice(&saved[13..]);
        entry[ATTRIBUTES] = saved[ATTRIBUTES];
        let is_directory = Attributes::of(&saved).contains(Attributes::DIRECTORY);
        if !is_directory {
            entry[ATTRIBUTES] |= Attributes::ARCHIVE.bits();
        }
        if is_directory && old.directory != new.directory {
            let sector = self.volume.cluster_sector(self.first_cluster(&saved))?;
            self.load(sector)?;
            if self.volume.window()[ENTRY_SIZE + 1] == b'.' {
                self.set_first_cluster(ENTRY_SIZE, new.directory);
            }
        }
        self.remove_entry(&mut old)?;
        self.sync()
    }
}
