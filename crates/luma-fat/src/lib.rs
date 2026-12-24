// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.
//! FAT12, FAT16 and FAT32 file systems with long names, a port of FatFs R0.15.
//!
//! It is FatFs with the configuration of Luma3DS: code page 437, long names in UTF-8, one FAT
//! volume on each of two drives, a current drive, and a current directory per volume. It writes the
//! same sectors in the same order as the original.
//!
//! Paths start with `sdmc:` or `nand:`, or belong to the current drive without that. A leading `/`
//! starts at the root of the volume, everything else at its current directory.
//!
//! There are no sectors of another size than 512 bytes, no exFAT, and no partition tables with
//! GUIDs.
//!
//! ```
//! # use luma_fat::{Disks, FileSystem, OpenFlags, Result};
//! fn write<D: Disks>(files: &mut FileSystem<D>, content: &[u8]) -> Result<usize> {
//!     let mut file = files.open("sdmc:/luma/config.ini", OpenFlags::WRITE | OpenFlags::CREATE)?;
//!     let written = files.write(&mut file, content)?;
//!     files.truncate(&mut file)?;
//!     files.close(file)?;
//!     Ok(written)
//! }
//! ```
#![no_std]
#![forbid(unsafe_code)]

mod directory;
mod disk;
mod entry;
mod error;
mod file;
mod name;
mod path;
mod pattern;
mod system;
mod table;
mod unicode;
mod volume;

pub use disk::{DiskError, Disks, Drive, SECTOR_SIZE, Sector, Timestamp};
pub use entry::{Attributes, Entry, Text};
pub use error::{Error, Result};
pub use file::{File, OpenFlags};
pub use system::{Directory, FileSystem};

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn double_word(bytes: &[u8], offset: usize) -> u32 {
    u32::from(word(bytes, offset)) | u32::from(word(bytes, offset + 2)) << 16
}

fn set_word(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn set_double_word(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
