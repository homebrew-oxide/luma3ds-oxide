// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.

use core::fmt;

/// What went wrong. The numbers are those of FatFs.
#[doc(alias = "FRESULT")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Error {
    /// The drive could not read or write a sector.
    #[doc(alias = "FR_DISK_ERR")]
    Disk = 1,
    /// The file system is damaged.
    #[doc(alias = "FR_INT_ERR")]
    Damaged = 2,
    /// The drive did not start.
    #[doc(alias = "FR_NOT_READY")]
    NotReady = 3,
    /// Nothing has this name.
    #[doc(alias = "FR_NO_FILE")]
    NoFile = 4,
    /// A directory on the way does not exist.
    #[doc(alias = "FR_NO_PATH")]
    NoPath = 5,
    #[doc(alias = "FR_INVALID_NAME")]
    InvalidName = 6,
    /// The file is read-only or not open for this, the directory is not empty, or the volume is full.
    #[doc(alias = "FR_DENIED")]
    Denied = 7,
    #[doc(alias = "FR_EXIST")]
    Exists = 8,
    /// The volume was unmounted after the file was opened.
    #[doc(alias = "FR_INVALID_OBJECT")]
    Stale = 9,
    /// The path starts with a drive that does not exist.
    #[doc(alias = "FR_INVALID_DRIVE")]
    InvalidDrive = 11,
    #[doc(alias = "FR_NOT_ENABLED")]
    NotMounted = 12,
    /// The drive has no FAT volume.
    #[doc(alias = "FR_NO_FILESYSTEM")]
    NoFileSystem = 13,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Disk => "the drive failed",
            Self::Damaged => "the file system is damaged",
            Self::NotReady => "the drive is not ready",
            Self::NoFile => "the file does not exist",
            Self::NoPath => "the directory does not exist",
            Self::InvalidName => "the name is not valid",
            Self::Denied => "access denied or volume full",
            Self::Exists => "the name is in use",
            Self::Stale => "the volume of the file was unmounted",
            Self::InvalidDrive => "the drive does not exist",
            Self::NotMounted => "the volume is not mounted",
            Self::NoFileSystem => "the drive has no FAT volume",
        })
    }
}

impl core::error::Error for Error {}

pub type Result<T = ()> = core::result::Result<T, Error>;
