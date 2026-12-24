// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use core::ffi::CStr;
use std::ffi::CString;
use std::rc::Rc;
use std::vec;
use std::vec::Vec;

use bytemuck::Zeroable;
use ctru_services::Result;
use ctru_services::exheader::CodeSetInfo;
use ctru_services::fs::ArchiveId;

use crate::{File, Locale, System};

/// A file that gives out at most 700 bytes at once.
#[derive(Clone)]
pub struct MemoryFile(Rc<[u8]>);

impl MemoryFile {
    pub fn new(bytes: &[u8]) -> Self {
        Self(bytes.into())
    }
}

impl File for MemoryFile {
    fn size(&self) -> Result<u64> {
        Ok(self.0.len() as u64)
    }

    fn read(&self, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        let bytes = self.0.get(offset as usize..).unwrap_or_default();
        let count = bytes.len().min(buffer.len()).min(700);
        buffer[..count].copy_from_slice(&bytes[..count]);
        Ok(count)
    }
}

#[derive(Default)]
pub struct MockSystem {
    files: Vec<(ArchiveId, CString, MemoryFile)>,
    folders: Vec<(ArchiveId, CString)>,
    pub locale: Option<(u64, Locale)>,
    pub free_memory: usize,
}

impl MockSystem {
    pub fn add_file(&mut self, archive: ArchiveId, path: &CStr, bytes: &[u8]) {
        let file = MemoryFile::new(bytes);
        self.files.push((archive, path.into(), file));
    }

    pub fn add_folder(&mut self, archive: ArchiveId, path: &CStr) {
        self.folders.push((archive, path.into()));
    }
}

impl System for MockSystem {
    type File = MemoryFile;

    fn open(&mut self, archive: ArchiveId, path: &CStr) -> Option<MemoryFile> {
        let (.., file) = self
            .files
            .iter()
            .find(|(at, name, _)| *at == archive && name.as_c_str() == path)?;
        Some(file.clone())
    }

    fn has_folder(&mut self, archive: ArchiveId, path: &CStr) -> bool {
        self.folders
            .iter()
            .any(|(at, name)| *at == archive && name.as_c_str() == path)
    }

    fn set_title_locale(&mut self, title: u64, locale: Locale) {
        self.locale = Some((title, locale));
    }

    fn with_application_memory<T>(&mut self, work: impl FnOnce(&mut [u8]) -> T) -> T {
        work(&mut vec![0; self.free_memory])
    }
}

/// Section sizes of a program that starts at the usual address.
pub fn sections(text: u32, rodata: u32, data: u32) -> CodeSetInfo {
    let mut info = CodeSetInfo::zeroed();
    let mut address = 0x10_0000;
    for (section, size) in [
        (&mut info.text, text),
        (&mut info.rodata, rodata),
        (&mut info.data, data),
    ] {
        section.address = address;
        section.size = size;
        section.num_pages = size.div_ceil(0x1000);
        address = address.wrapping_add(section.num_pages.wrapping_mul(0x1000));
    }
    info
}
