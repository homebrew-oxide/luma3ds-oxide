// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH

use core::fmt::{self, Write};

use luma_fat::{Disks, Drive, Entry, Error as FatError, FileSystem, OpenFlags, Text};

use crate::{Console, Drives, Hardware};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Fat(FatError),
    /// The file is larger than the memory for it.
    TooLarge,
    /// There was not enough space for the whole content.
    Full,
    /// The directory for the files of Luma3DS is missing and cannot be created.
    NoMainDirectory,
    /// The firmware is missing or too small.
    NoFirmware,
}

pub type Result<T = ()> = core::result::Result<T, Error>;

impl From<FatError> for Error {
    fn from(error: FatError) -> Self {
        Self::Fat(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fat(error) => error.fmt(f),
            Self::TooLarge => f.write_str("the file is too large"),
            Self::Full => f.write_str("the drive is full"),
            Self::NoMainDirectory => f.write_str("failed to create the luma directory"),
            Self::NoFirmware => f.write_str("there is no valid firmware"),
        }
    }
}

impl core::error::Error for Error {}

const COPY_BUFFER: usize = 0x10000;
/// Size of the parts in which data for the CTRNAND is encrypted.
pub(crate) const ENCRYPTED: usize = 0x4000;

/// Memory that [`Storage`] works with. It starts as zeros, so a static with it takes no space in
/// the program file.
pub struct Buffers {
    copy: [u8; COPY_BUFFER],
    encrypted: [u8; ENCRYPTED],
}

impl Buffers {
    pub const fn new() -> Self {
        Self {
            copy: [0; COPY_BUFFER],
            encrypted: [0; ENCRYPTED],
        }
    }
}

impl Default for Buffers {
    fn default() -> Self {
        Self::new()
    }
}

/// The files on the SD card and on the CTRNAND.
///
/// Paths are those of [`luma_fat`]. Without a drive and a leading `/`, they start at the directory
/// that [`Self::enter`] chose.
pub struct Storage<D: Disks = Drives<Console>> {
    pub(crate) system: FileSystem<D>,
    mounted: [bool; 2],
    main: Option<Drive>,
    buffer: &'static mut [u8; COPY_BUFFER],
}

impl Storage {
    /// The drives of the console. They start with the first mount.
    pub const fn new(buffers: &'static mut Buffers) -> Self {
        Self::with_hardware(Console, buffers)
    }
}

impl<H: Hardware> Storage<Drives<H>> {
    pub const fn with_hardware(hardware: H, buffers: &'static mut Buffers) -> Self {
        let Buffers { copy, encrypted } = buffers;
        Self {
            system: FileSystem::new(Drives::new(hardware, encrypted)),
            mounted: [false; 2],
            main: None,
            buffer: copy,
        }
    }
}

impl<D: Disks> Storage<D> {
    pub const fn drives(&mut self) -> &mut D {
        self.system.disks_mut()
    }

    /// The drive that [`Self::enter`] chose.
    #[doc(alias = "isSdMode")]
    pub const fn main_drive(&self) -> Option<Drive> {
        self.main
    }

    /// Mounts the file system of a drive, unless it already is.
    #[doc(alias("mountSdCardPartition", "remountCtrNandPartition"))]
    pub fn mount(&mut self, drive: Drive) -> Result {
        let mounted = &mut self.mounted[drive as usize];
        if !*mounted {
            self.system.mount(drive)?;
            *mounted = true;
        }
        Ok(())
    }

    /// Mounts a drive and goes to the directory with the files of Luma3DS, which is `/luma` on the
    /// SD card and `/rw/luma` on the CTRNAND. Creates the directory if there is none.
    #[doc(alias("mountSdCardPartition", "remountCtrNandPartition", "switchToMainDir"))]
    pub fn enter(&mut self, drive: Drive) -> Result {
        self.mount(drive)?;
        self.system.set_drive(drive);
        let directory = match drive {
            Drive::SdCard => "/luma",
            Drive::CtrNand => "/rw/luma",
        };
        if let Err(error) = self.system.set_directory(directory) {
            if error != FatError::NoPath {
                return Err(error.into());
            }
            self.system
                .create_directory(directory)
                .map_err(|_| Error::NoMainDirectory)?;
            self.system.set_directory(directory)?;
        }
        self.main = Some(drive);
        Ok(())
    }

    /// Mounts the CTRNAND again, after it has moved to another place.
    pub(crate) fn remount_ctrnand(&mut self) {
        let mounted = &mut self.mounted[Drive::CtrNand as usize];
        if !core::mem::take(mounted) {
            return;
        }
        // Whoever uses the drive next gets the error.
        if self.mount(Drive::CtrNand).is_ok() && self.main == Some(Drive::CtrNand) {
            let _ = self.enter(Drive::CtrNand);
        }
    }

    /// Unmounts both drives. The program does this before it starts something else.
    #[doc(alias = "unmountPartitions")]
    pub fn unmount(&mut self) {
        for drive in Drive::ALL {
            self.system.unmount(drive);
        }
        self.mounted = [false; 2];
    }

    /// Reads a whole file to the start of `output` and returns its size.
    #[doc(alias = "fileRead")]
    pub fn read(&mut self, path: &str, output: &mut [u8]) -> Result<usize> {
        let mut file = self.system.open(path, OpenFlags::READ)?;
        let result = match output.get_mut(..file.size() as usize) {
            Some(output) => self.system.read(&mut file, output).map_err(Error::Fat),
            None => Err(Error::TooLarge),
        };
        self.system.close(file)?;
        result
    }

    #[doc(alias = "getFileSize")]
    pub fn size(&mut self, path: &str) -> Result<u32> {
        let file = self.system.open(path, OpenFlags::READ)?;
        let size = file.size();
        self.system.close(file)?;
        Ok(size)
    }

    /// Replaces the content of a file. Creates the file and its directories if they are missing.
    #[doc(alias = "fileWrite")]
    pub fn write(&mut self, path: &str, content: &[u8]) -> Result {
        const FLAGS: OpenFlags = OpenFlags::WRITE.union(OpenFlags::CREATE);
        let mut file = match self.system.open(path, FLAGS) {
            Err(FatError::NoPath) => {
                self.create_parents(path)?;
                self.system.open(path, FLAGS)?
            }
            result => result?,
        };
        let written = self.system.write(&mut file, content);
        let truncated = written.and_then(|_| self.system.truncate(&mut file));
        self.system.close(file)?;
        truncated?;
        if written? != content.len() {
            return Err(Error::Full);
        }
        Ok(())
    }

    /// Creates all directories above `path`. Fails if the last one is already there.
    fn create_parents(&mut self, path: &str) -> Result {
        let mut result = Err(FatError::NoPath);
        for (end, _) in path.match_indices('/').filter(|&(end, _)| end > 0) {
            result = self.system.create_directory(&path[..end]);
        }
        Ok(result?)
    }

    #[doc(alias = "fileDelete")]
    pub fn remove(&mut self, path: &str) -> Result {
        Ok(self.system.remove(path)?)
    }

    /// Creates a directory, if there is none.
    #[doc(alias = "createDir")]
    pub fn create_directory(&mut self, path: &str) -> Result {
        match self.system.create_directory(path) {
            Err(FatError::Exists) => Ok(()),
            result => Ok(result?),
        }
    }

    /// Copies a file. Creates the last directory of `to` if it is missing.
    ///
    /// Nothing happens if there is no file to copy, or if there already is one at `to` and
    /// `replace` is not set. If the copy fails half way, it is removed. An error of the last access
    /// goes unnoticed as in the original, where the backup continues with the next file.
    #[doc(alias = "fileCopy")]
    pub fn copy(&mut self, from: &str, to: &str, replace: bool) -> Result {
        let Ok(mut source) = self.system.open(from, OpenFlags::READ) else {
            return Ok(());
        };
        let flags = OpenFlags::WRITE
            | if replace {
                OpenFlags::REPLACE
            } else {
                OpenFlags::CREATE_NEW
            };
        let mut target = match self.system.open(to, flags) {
            Err(FatError::Exists) => {
                let _ = self.system.close(source);
                return Ok(());
            }
            Err(FatError::NoPath) => {
                to.rsplit_once('/')
                    .map_or(Err(FatError::NoPath), |(directory, _)| {
                        self.system.create_directory(directory)?;
                        self.system.open(to, flags)
                    })
            }
            result => result,
        }?;

        let mut left = source.size() as usize;
        let mut result = Ok(());
        while left > 0 && result.is_ok() {
            let part = &mut self.buffer[..left.min(COPY_BUFFER)];
            left -= part.len();
            result = match self.system.read(&mut source, part) {
                Ok(size) if size == part.len() => match self.system.write(&mut target, part) {
                    Ok(size) if size == part.len() => Ok(()),
                    Ok(_) => Err(Error::Full),
                    Err(error) => Err(error.into()),
                },
                Ok(_) => Err(FatError::Damaged.into()),
                Err(error) => Err(error.into()),
            };
        }
        let _ = self.system.close(source);
        let _ = self.system.close(target);
        if result.is_err() {
            let _ = self.system.remove(to);
        }
        result
    }

    /// Gives the names of everything in a directory to `entry`, until it returns `false` or there is
    /// an error.
    #[doc(alias("f_opendir", "f_readdir"))]
    pub fn for_each(&mut self, directory: &str, mut entry: impl FnMut(&str) -> bool) -> Result {
        let mut directory = self.system.open_directory(directory)?;
        while let Ok(Some(found)) = self.system.read_directory(&mut directory) {
            if !entry(&found.name) {
                break;
            }
        }
        Ok(())
    }

    /// Finds the first name in a directory that fits a pattern with `*` and `?`.
    #[doc(alias = "f_findfirst")]
    pub fn find(&mut self, directory: &str, pattern: &str) -> Result<Option<Entry>> {
        let (_, entry) = self.system.find_first(directory, pattern)?;
        Ok(entry)
    }

    /// Finds a name in `directory` that no crash dump has.
    #[doc(alias = "findDumpFile")]
    pub fn dump_name(&mut self, directory: &str) -> Text<23> {
        let mut number = 0;
        loop {
            let mut name = Text::new();
            write!(name, "crash_dump_{number:08}.dmp").expect("the number has eight digits");
            if number == 99_999_999 || !matches!(self.find(directory, &name), Ok(Some(_))) {
                return name;
            }
            number += 1;
        }
    }
}
