// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH
//! System modules of the user, which are whole NCCH files without encryption.

use bytemuck::{Zeroable, bytes_of_mut};
use ctru_services::exheader::Info;
use luma_headers::{ExeFsHeader, Ncch};

use crate::File;

const HEADER_SIZE: u32 = size_of::<Ncch>() as u32;

/// The parts of the header of a module that the loader needs again for its code.
#[derive(Clone, Copy, Debug)]
pub struct Header {
    extended_header_size: u32,
    exefs_offset: u32,
    exefs_size: u32,
}

// The stack of the loader has 4 KiB, so only one of the two headers must be on it at a time.
impl Header {
    #[doc(alias = "readSysmoduleCxiNcchHeader")]
    #[inline(never)]
    pub fn read(file: &impl File) -> Option<Self> {
        let mut ncch = Ncch::zeroed();
        file.read_exact(0, bytes_of_mut(&mut ncch))?;
        // Offsets are in units whose size is in the flags.
        let shift = 9 + u32::from(ncch.flags[6]);
        let bytes = |units: u32| units.checked_shl(shift).unwrap_or(0);
        Some(Self {
            extended_header_size: ncch.extended_header_size,
            exefs_offset: bytes(ncch.exefs_offset),
            exefs_size: bytes(ncch.exefs_size),
        })
    }

    /// Reads the part of the extended header that programs get to see.
    #[doc(alias = "readSysmoduleCxiExHeaderInfo")]
    pub fn read_info(&self, file: &impl File, info: &mut Info) -> Option<()> {
        if self.extended_header_size < size_of::<Info>() as u32 {
            return None;
        }
        file.read_exact(HEADER_SIZE.into(), bytes_of_mut(info))
    }

    /// Reads the code into `image` and returns its size.
    #[doc(alias = "readSysmoduleCxiCode")]
    #[inline(never)]
    pub fn read_code(&self, file: &impl File, image: &mut [u8]) -> Option<usize> {
        const EXEFS_HEADER_SIZE: u32 = size_of::<ExeFsHeader>() as u32;

        if self.exefs_size < EXEFS_HEADER_SIZE
            || self.exefs_offset < HEADER_SIZE.checked_add(self.extended_header_size)?
        {
            return None;
        }
        let mut exefs = ExeFsHeader::zeroed();
        file.read_exact(self.exefs_offset.into(), bytes_of_mut(&mut exefs))?;
        let files = exefs.files.first_chunk::<8>()?;
        let code = files
            .iter()
            .rfind(|entry| entry.name.starts_with(b".code\0"))?;
        let image = image.get_mut(..code.size as usize)?;
        let offset = self
            .exefs_offset
            .checked_add(EXEFS_HEADER_SIZE)?
            .checked_add(code.offset)?;
        file.read_exact(offset.into(), image)?;
        Some(image.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::MemoryFile;
    use bytemuck::bytes_of;
    use luma_headers::ExeFsFile;
    use std::vec;
    use std::vec::Vec;

    fn module() -> Vec<u8> {
        let mut ncch = Ncch::zeroed();
        ncch.extended_header_size = 0x400;
        ncch.exefs_offset = 5;
        ncch.exefs_size = 2;
        let mut exefs = ExeFsHeader::zeroed();
        exefs.files[1] = ExeFsFile {
            name: *b".code\0\0\0",
            offset: 0x10,
            size: 0x20,
        };
        let mut bytes = bytes_of(&ncch).to_vec();
        bytes.resize(0x600, 7);
        bytes.resize(0xA00, 0);
        bytes.extend(bytes_of(&exefs));
        bytes.resize(0xC10, 0);
        bytes.resize(0xC30, 9);
        bytes
    }

    fn code(bytes: &[u8], space: usize) -> Option<Vec<u8>> {
        let file = MemoryFile::new(bytes);
        let mut image = vec![0; space];
        let size = Header::read(&file)?.read_code(&file, &mut image)?;
        image.truncate(size);
        Some(image)
    }

    #[test]
    fn reads_header_and_code() {
        let bytes = module();
        let file = MemoryFile::new(&bytes);
        let mut info = Info::zeroed();
        let header = Header::read(&file).unwrap();
        assert_eq!(header.read_info(&file, &mut info), Some(()));
        assert_eq!(bytes_of(&info), [7; 0x400]);
        assert_eq!(code(&bytes, 0x1000), Some(vec![9; 0x20]));
    }

    #[test]
    fn damaged_files() {
        let bytes = module();
        assert_eq!(code(&bytes, 0x1F), None);
        assert_eq!(code(&bytes[..0xC2F], 0x1000), None);
        assert_eq!(code(&bytes[..0x1FF], 0x1000), None);
        // Offsets of the unit size, and of size and place of the ExeFS.
        for (offset, value) in [(0x18E, 1), (0x18E, 0xFF), (0x1A4, 0), (0x1A0, 2)] {
            let mut bad = bytes.clone();
            bad[offset] = value;
            assert_eq!(code(&bad, 0x1000), None);
        }
        for (size, expected) in [(0x3FF_u32, None), (0x401, Some(()))] {
            let mut bad = bytes.clone();
            bad[0x180..0x184].copy_from_slice(&size.to_le_bytes());
            let file = MemoryFile::new(&bad);
            let header = Header::read(&file).unwrap();
            assert_eq!(header.read_info(&file, &mut Info::zeroed()), expected);
        }
    }
}
