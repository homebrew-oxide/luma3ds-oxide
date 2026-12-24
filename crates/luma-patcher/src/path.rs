// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use core::ffi::CStr;

/// Bits that only tell the titles of the New 3DS apart. Files of system modules do without them.
const PLATFORM_BITS: u64 = 0xF000_0000;

/// `title` without the bits that mark it as a title for the New 3DS or for safe mode.
pub(crate) const fn without_platform(title: u64) -> u64 {
    title & !PLATFORM_BITS
}

/// Path of a file or folder that belongs to one title.
#[derive(Clone, Copy, Debug)]
pub struct TitlePath {
    bytes: [u8; Self::CAPACITY],
    len: usize,
}

impl TitlePath {
    /// Enough for the longest one, `/luma/titles/<title ID>/exheader.bin`.
    const CAPACITY: usize = 44;

    /// `/luma/titles/<title ID>/<name>`
    pub fn in_title_folder(title: u64, name: &str) -> Self {
        Self::new("/luma/titles/", title, "/", name)
    }

    /// `/luma/sysmodules/<title ID>.<extension>`
    pub fn system_module(title: u64, extension: &str) -> Self {
        Self::new("/luma/sysmodules/", without_platform(title), ".", extension)
    }

    /// The file with patches for the code of a program.
    pub(crate) fn code_patch(title: u64, extension: &str) -> Self {
        if is_system_module(title) {
            Self::system_module(title, extension)
        } else {
            Self::new("/luma/titles/", title, "/code.", extension)
        }
    }

    #[doc(alias = "progIdToStr")]
    fn new(folder: &str, title: u64, separator: &str, name: &str) -> Self {
        let mut path = Self {
            bytes: [0; Self::CAPACITY],
            len: 0,
        };
        path.push(folder);
        for shift in (0..64).step_by(4).rev() {
            let digit = b"0123456789ABCDEF"[(title >> shift & 0xF) as usize];
            path.bytes[path.len] = digit;
            path.len += 1;
        }
        path.push(separator);
        path.push(name);
        path
    }

    fn push(&mut self, part: &str) {
        self.bytes[self.len..][..part.len()].copy_from_slice(part.as_bytes());
        self.len += part.len();
    }

    pub fn as_c_str(&self) -> &CStr {
        CStr::from_bytes_until_nul(&self.bytes).unwrap_or_default()
    }
}

pub const fn is_system_module(title: u64) -> bool {
    title >> 32 == 0x0004_0130
}

/// Whether a title is an application, an application of the system or a demo.
pub const fn is_application(title: u64) -> bool {
    title >> 32 & !0x12 == 0x0004_0000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        let title = 0x0004_0000_0003_0A00;
        assert_eq!(
            TitlePath::in_title_folder(title, "exheader.bin").as_c_str(),
            c"/luma/titles/0004000000030A00/exheader.bin"
        );
        assert_eq!(
            TitlePath::code_patch(title, "ips").as_c_str(),
            c"/luma/titles/0004000000030A00/code.ips"
        );
    }

    #[test]
    fn system_modules_share_a_file_on_both_consoles() {
        for title in [0x0004_0130_0000_1702, 0x0004_0130_2000_1702] {
            let path = TitlePath::code_patch(title, "bps");
            assert_eq!(path.as_c_str(), c"/luma/sysmodules/0004013000001702.bps");
        }
    }
}
