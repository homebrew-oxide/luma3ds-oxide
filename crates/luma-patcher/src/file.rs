// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use core::ffi::CStr;

use ctru_services::Result;
use ctru_services::fs::ArchiveId;

use crate::Locale;

/// An open file.
pub trait File {
    fn size(&self) -> Result<u64>;

    /// Reads from `offset` on and returns the number of bytes. It can be less than asked for.
    fn read(&self, offset: u64, buffer: &mut [u8]) -> Result<usize>;

    /// Reads until `buffer` is full or the file ends.
    #[doc(alias("IFile_Read", "IFile_ReadAt"))]
    fn read_all(&self, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        let mut done = 0;
        while done < buffer.len() {
            match self.read(offset + done as u64, &mut buffer[done..])? {
                0 => break,
                count => done += count,
            }
        }
        Ok(done)
    }

    /// Fills `buffer`, or fails if the file ends before.
    fn read_exact(&self, offset: u64, buffer: &mut [u8]) -> Option<()> {
        (self.read_all(offset, buffer) == Ok(buffer.len())).then_some(())
    }
}

/// What the patches need from the console.
pub trait System {
    type File: File;

    /// Opens a file for reading.
    fn open(&mut self, archive: ArchiveId, path: &CStr) -> Option<Self::File>;

    #[doc(alias = "dirCheck")]
    fn has_folder(&mut self, archive: ArchiveId, path: &CStr) -> bool;

    /// Has the kernel extension report this region and language to the title.
    fn set_title_locale(&mut self, title: u64, locale: Locale);

    /// Lends out the free memory for applications, but not more than 30 MiB. There is no
    /// application at this time.
    #[doc(alias = "ScopedAppHeap")]
    fn with_application_memory<T>(&mut self, work: impl FnOnce(&mut [u8]) -> T) -> T;
}
