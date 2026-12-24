// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Files in the `luma` folder.

use core::ffi::CStr;
use core::fmt::Display;

use ctru_services::fs::{ArchiveId, Attributes, File, OpenFlags, Path, PathType, WriteFlags};
use ctru_sys::{Horizon, Result, ResultCode};
use luma_abi::svc::SystemInfo;

use crate::format::Text;
use crate::system;

/// Longest path, without the zero at the end.
const PATH_SIZE: usize = 100;

/// Where the `luma` folder is: on the SD card, or in the NAND without one.
pub fn archive() -> ArchiveId {
    if system::info(SystemInfo::IS_SD_MODE) != 0 {
        ArchiveId::SDMC
    } else {
        ArchiveId::NAND_RW
    }
}

/// Creates folders, each inside of the one before. They may exist already.
pub fn create_folders(paths: &[&CStr]) -> Result {
    create_folders_in(archive(), paths)
}

pub(crate) fn create_folders_in(archive: ArchiveId, paths: &[&CStr]) -> Result {
    const ALREADY_EXISTS: ResultCode = ResultCode(0xC820_44BE_u32 as i32);

    let fs = &system::get().fs;
    let archive = fs.open_archive(archive, Path::EMPTY)?;
    paths.iter().try_for_each(|path| {
        match fs.create_directory(archive.raw(), Path::ascii(path), Attributes::empty()) {
            Err(ALREADY_EXISTS) => Ok(()),
            result => result,
        }
    })
}

/// An open file with a position.
#[doc(alias = "IFile")]
#[derive(Debug)]
pub struct LumaFile {
    file: File<Horizon>,
    position: u64,
}

impl LumaFile {
    /// Opens a file by its path from the root of the [`archive`].
    #[doc(alias = "IFile_Open")]
    pub fn open(path: impl Display, flags: OpenFlags) -> Result<Self> {
        Self::open_from(archive(), path, flags)
    }

    /// Opens a file by its path from the root of `archive`.
    pub fn open_from(archive: ArchiveId, path: impl Display, flags: OpenFlags) -> Result<Self> {
        let path = Text::<{ PATH_SIZE + 1 }>::new(format_args!("{path}\0"));
        Self::open_path(archive, Path::new(PathType::ASCII, path.as_bytes()), flags)
    }

    /// Like [`Self::open_from`] for paths of any length.
    pub fn open_path(archive: ArchiveId, path: Path<'_>, flags: OpenFlags) -> Result<Self> {
        let fs = &system::get().fs;
        let file = fs.open_file_directly(archive, Path::EMPTY, path, flags, Attributes::empty())?;
        Ok(Self { file, position: 0 })
    }

    /// Opens a file to write to. Its old content stays until it is written over.
    pub fn create(path: impl Display) -> Result<Self> {
        Self::create_in(archive(), path)
    }

    pub(crate) fn create_in(archive: ArchiveId, path: impl Display) -> Result<Self> {
        Self::open_from(archive, path, OpenFlags::CREATE | OpenFlags::WRITE)
    }

    // The stack of a thread may have room for only one request at a time.
    #[doc(alias = "IFile_GetSize")]
    #[inline(never)]
    pub fn size(&self) -> Result<u64> {
        self.file.size()
    }

    #[doc(alias = "IFile_SetSize")]
    pub fn set_size(&self, size: u64) -> Result {
        self.file.set_size(size)
    }

    /// Another file that consists of a part of this one.
    pub fn open_part(&self, offset: u64, size: u64) -> Result<File<Horizon>> {
        self.file.open_sub_file(offset, size)
    }

    pub const fn seek(&mut self, position: u64) {
        self.position = position;
    }

    /// Fills `data` as far as the file goes. Returns how much that was.
    #[doc(alias = "IFile_Read")]
    pub fn read(&mut self, data: &mut [u8]) -> Result<usize> {
        let mut total = 0;
        while total < data.len() {
            let count = self.file.read(self.position, &mut data[total..])?;
            if count == 0 {
                break;
            }
            self.position += u64::from(count);
            total += count as usize;
        }
        Ok(total)
    }

    #[doc(alias = "IFile_Write")]
    pub fn write(&mut self, data: &[u8]) -> Result {
        self.write_with(data, WriteFlags::empty())
    }

    pub fn write_with(&mut self, mut data: &[u8], flags: WriteFlags) -> Result {
        const NOTHING_WRITTEN: ResultCode = ResultCode(-1);

        while !data.is_empty() {
            let count = self.file.write(self.position, data, flags)?;
            if count == 0 {
                return Err(NOTHING_WRITTEN);
            }
            self.position += u64::from(count);
            data = &data[count as usize..];
        }
        Ok(())
    }

    /// Closes the file and reports whether that worked.
    #[doc(alias = "IFile_Close")]
    pub fn close(self) -> Result {
        self.file.close()
    }
}
