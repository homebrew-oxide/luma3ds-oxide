// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use core::ffi::CStr;
use core::mem::ManuallyDrop;

use ctru_services::fs::{self, ArchiveId, Attributes, Fs, OpenFlags, Path};
use ctru_sys::{Horizon, Result};
use luma_abi::svc::KernelState;
use luma_patcher::{File, Locale, System};

use crate::memory;

/// The code in the ExeFS of a title.
const CODE_PATH: [u8; 12] = *b"\x01\0\0\0.code\0\0\0";

/// A file that closes itself on drop.
#[doc(alias = "IFile")]
pub struct OpenFile(ManuallyDrop<fs::File<Horizon>>);

impl Drop for OpenFile {
    fn drop(&mut self) {
        // SAFETY: nothing uses the field after this.
        let file = unsafe { ManuallyDrop::take(&mut self.0) };
        // Nothing is left to do about a file that does not close.
        let _ = file.close();
    }
}

impl File for OpenFile {
    fn size(&self) -> Result<u64> {
        self.0.size()
    }

    fn read(&self, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        self.0.read(offset, buffer).map(|count| count as usize)
    }
}

/// The files of all titles and of the user.
pub struct Files(Fs<Horizon>);

impl Files {
    pub const fn new(fs: Fs<Horizon>) -> Self {
        Self(fs)
    }

    #[doc(alias = "IFile_Open")]
    pub fn open_path(
        &self,
        archive: ArchiveId,
        archive_path: Path<'_>,
        path: Path<'_>,
    ) -> Result<OpenFile> {
        let flags = OpenFlags::READ;
        self.0
            .open_file_directly(archive, archive_path, path, flags, Attributes::empty())
            .map(|file| OpenFile(ManuallyDrop::new(file)))
    }

    pub fn open_ascii(&self, archive: ArchiveId, path: &CStr) -> Result<OpenFile> {
        self.open_path(archive, Path::EMPTY, Path::ascii(path))
    }

    /// Opens the code of a registered program.
    pub fn open_code(&self, program: u64) -> Result<OpenFile> {
        self.open_path(
            ArchiveId::SAVEDATA_AND_CONTENT2,
            Path::binary(&program.to_le_bytes()),
            Path::binary(&CODE_PATH),
        )
    }
}

impl System for Files {
    type File = OpenFile;

    fn open(&mut self, archive: ArchiveId, path: &CStr) -> Option<OpenFile> {
        self.open_ascii(archive, path).ok()
    }

    // Keeps its requests out of the stack of the patches, see `loader`.
    #[inline(never)]
    fn has_folder(&mut self, archive: ArchiveId, path: &CStr) -> bool {
        let Ok(archive) = self.0.open_archive(archive, Path::EMPTY) else {
            return false;
        };
        let folder = self.0.open_directory(archive.raw(), Path::ascii(path));
        // Whether the folder closes does not matter.
        folder.map(|folder| folder.close()).is_ok()
    }

    fn set_title_locale(&mut self, title: u64, locale: Locale) {
        let parameters = [locale.packed(), title as u32, (title >> 32) as u32];
        // SAFETY: this only takes values.
        let result = unsafe { luma_svc::set_kernel_state(KernelState::SetTitleLocale, parameters) };
        // Without it the title uses the settings of the console.
        let _ = result;
    }

    fn with_application_memory<T>(&mut self, work: impl FnOnce(&mut [u8]) -> T) -> T {
        memory::with_application_memory(work)
    }
}
