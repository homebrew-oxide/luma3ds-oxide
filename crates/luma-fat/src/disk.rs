// SPDX-License-Identifier: LicenseRef-FatFs
// Copyright (C) 2022, ChaN, all right reserved.

use crate::Error;

type DiskResult = Result<(), DiskError>;

pub const SECTOR_SIZE: usize = 512;
pub type Sector = [u8; SECTOR_SIZE];

/// The two drives. Each has one volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Drive {
    #[doc(alias = "SDCARD")]
    SdCard = 0,
    /// The encrypted partition of the internal storage.
    #[doc(alias = "CTRNAND")]
    CtrNand = 1,
}

impl Drive {
    pub const ALL: [Self; 2] = [Self::SdCard, Self::CtrNand];

    /// Name in front of the colon in paths.
    #[doc(alias = "FF_VOLUME_STRS")]
    pub const fn name(self) -> &'static str {
        match self {
            Self::SdCard => "sdmc",
            Self::CtrNand => "nand",
        }
    }
}

/// A drive did not do what it should.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskError;

impl From<DiskError> for Error {
    fn from(_: DiskError) -> Self {
        Self::Disk
    }
}

/// Date and time as directory entries store them: year since 1980, month, day, hour, minute and
/// half seconds from the highest bit down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Timestamp(pub u32);

/// The drives below the file systems.
pub trait Disks {
    /// Runs before a volume is mounted.
    #[doc(alias = "disk_initialize")]
    fn initialize(&mut self, drive: Drive) -> DiskResult;

    #[doc(alias = "disk_read")]
    fn read(&mut self, drive: Drive, first: u32, sectors: &mut [Sector]) -> DiskResult;

    #[doc(alias = "disk_write")]
    fn write(&mut self, drive: Drive, first: u32, sectors: &[Sector]) -> DiskResult;

    /// The current time for new and changed files.
    #[doc(alias = "get_fattime")]
    fn now(&mut self) -> Timestamp;
}

impl<D: Disks + ?Sized> Disks for &mut D {
    fn initialize(&mut self, drive: Drive) -> DiskResult {
        D::initialize(self, drive)
    }

    fn read(&mut self, drive: Drive, first: u32, sectors: &mut [Sector]) -> DiskResult {
        D::read(self, drive, first, sectors)
    }

    fn write(&mut self, drive: Drive, first: u32, sectors: &[Sector]) -> DiskResult {
        D::write(self, drive, first, sectors)
    }

    fn now(&mut self) -> Timestamp {
        D::now(self)
    }
}

/// Splits the bytes of a direct transfer. The caller has cut them to whole sectors.
pub(crate) fn sectors_mut(bytes: &mut [u8]) -> &mut [Sector] {
    bytes.as_chunks_mut().0
}

pub(crate) fn sectors(bytes: &[u8]) -> &[Sector] {
    bytes.as_chunks().0
}
