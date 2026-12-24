// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use luma_arm9_hw::soc::Model;
use luma_crypto::{Aes, Block, CtrNand, Sectors, Sha};
use luma_fat::{DiskError, Disks, Drive, SECTOR_SIZE, Sector, Timestamp};
use luma_sdmmc::{CtrPartition, Sdmmc};

use crate::Storage;
use crate::emunand::{self, EmuNand, Patcher};

/// What the storage needs from the console. [`Console`](crate::Console) is the real one.
pub trait Hardware {
    type Sdmmc: luma_sdmmc::Registers;
    type Aes: luma_crypto::Registers;
    type Sha: luma_crypto::Registers;

    fn sdmmc(&mut self) -> Self::Sdmmc;
    fn aes(&mut self) -> Self::Aes;
    fn sha(&mut self) -> Self::Sha;
    fn model(&self) -> Model;
    /// Second, minute, hour, day of the week, day, month, year and leap years, in BCD.
    fn clock(&mut self) -> [u8; 8];

    /// Number of the console, from the start of the secrets that boot9 decrypts.
    fn device_id(&mut self) -> u32;
    /// The secrets of the console, still encrypted.
    fn otp(&mut self) -> [u8; 0x100];
    /// Reads the calibration data of a console for developers.
    fn read_eeprom(&mut self, output: &mut [u8]);
    /// The copies of the boot ROMs of the ARM9 and the ARM11, if boot9strap made some. Otherwise
    /// any other data.
    fn boot_roms() -> [&'static [u8]; 2];
}

/// Where the CTRNAND drive is.
enum Location {
    Nand(CtrPartition),
    SdCard(EmuNand),
}

/// The hardware after its first use.
struct Started<H: Hardware> {
    sdmmc: Sdmmc<H::Sdmmc>,
    aes: Aes<H::Aes>,
    sha: Sha<H::Sha>,
}

impl<H: Hardware> Started<H> {
    fn new(hardware: &mut H) -> Self {
        Self {
            sdmmc: Sdmmc::with_registers(hardware.sdmmc()),
            aes: Aes::with_registers(hardware.aes()),
            sha: Sha::with_registers(hardware.sha()),
        }
    }
}

/// Size of the parts in which data for the CTRNAND is encrypted.
const ENCRYPTED: usize = 0x4000;

/// The SD card and the CTRNAND of the NAND or of an EmuNAND.
pub struct Drives<H: Hardware> {
    pub(crate) hardware: H,
    started: Option<Started<H>>,
    emunand: Option<EmuNand>,
    ctrnand: Option<(CtrNand, Location)>,
    encrypted: [u8; ENCRYPTED],
}

impl<H: Hardware> Drives<H> {
    pub const fn new(hardware: H) -> Self {
        Self {
            hardware,
            started: None,
            emunand: None,
            ctrnand: None,
            encrypted: [0; ENCRYPTED],
        }
    }

    /// Starts both devices with the first call, as this takes some time.
    fn start(&mut self) -> &mut Started<H> {
        let Self {
            hardware, started, ..
        } = self;
        started.get_or_insert_with(|| Started::new(hardware))
    }

    /// The controller of both devices.
    pub fn sdmmc(&mut self) -> &mut Sdmmc<H::Sdmmc> {
        &mut self.start().sdmmc
    }

    pub(crate) fn sha256(&mut self, data: &[u8]) -> [u8; 0x20] {
        self.start().sha.sha256(data)
    }

    /// The EmuNAND that the drive is on, if any.
    pub const fn emunand(&self) -> Option<EmuNand> {
        self.emunand
    }

    /// Finds the EmuNAND `index`. If there is none with this index, takes the first one. Returns the
    /// index and the place, or [`None`] if the SD card has no EmuNAND.
    #[doc(alias = "locateEmuNand")]
    pub fn locate_emunand(&mut self, index: u32) -> Option<(u32, EmuNand)> {
        let new_3ds = self.hardware.model().new_3ds;
        let sdmmc = self.sdmmc();
        let nand_sectors = sdmmc.nand_sectors();
        emunand::locate(index, nand_sectors, new_3ds, |sector| {
            let mut content = [[0; SECTOR_SIZE]];
            sdmmc.read_sd(sector, &mut content).ok()?;
            Some(content[0])
        })
    }

    fn open_ctrnand(&mut self) -> Result<(), DiskError> {
        self.ctrnand = None;
        let model = self.hardware.model();
        let emunand = self.emunand;
        let Started { sdmmc, aes, sha } = self.start();
        let id = sdmmc.nand_identification().map_err(|_| DiskError)?;
        let (location, table) = match emunand {
            None => {
                let partition = sdmmc.ctr_partition().map_err(|_| DiskError)?;
                (Location::Nand(partition), 0)
            }
            Some(emunand) => (Location::SdCard(emunand), emunand.header()),
        };
        let mut device = Device {
            sdmmc,
            location: &location,
        };
        let ctrnand =
            CtrNand::open(aes, sha, model, &id, &mut device, table).map_err(|_| DiskError)?;
        self.ctrnand = Some((ctrnand, location));
        Ok(())
    }
}

/// The NAND or an EmuNAND, with the sectors that it has for the firmware.
struct Device<'a, R> {
    sdmmc: &'a mut Sdmmc<R>,
    location: &'a Location,
}

impl<R: luma_sdmmc::Registers> Sectors for Device<'_, R> {
    type Error = DiskError;

    fn read(&mut self, first: u32, data: &mut [u8]) -> Result<(), DiskError> {
        let (sectors, []) = data.as_chunks_mut() else {
            return Err(DiskError);
        };
        match self.location {
            Location::Nand(_) => self.sdmmc.read_nand(first, sectors),
            Location::SdCard(emunand) => {
                let first = emunand.offset().checked_add(first).ok_or(DiskError)?;
                self.sdmmc.read_sd(first, sectors)
            }
        }
        .map_err(|_| DiskError)
    }

    fn write(&mut self, first: u32, data: &[u8]) -> Result<(), DiskError> {
        let Location::Nand(partition) = self.location else {
            return Err(DiskError);
        };
        let start = partition.sectors().start;
        let first = first.checked_sub(start).ok_or(DiskError)?;
        let (sectors, []) = data.as_chunks() else {
            return Err(DiskError);
        };
        self.sdmmc
            .write_ctr_partition(partition, first, sectors)
            .map_err(|_| DiskError)
    }
}

impl<H: Hardware> Disks for Drives<H> {
    fn initialize(&mut self, drive: Drive) -> Result<(), DiskError> {
        let sdmmc = self.sdmmc();
        match drive {
            Drive::SdCard if sdmmc.has_sd() => Ok(()),
            Drive::CtrNand if sdmmc.has_nand() => self.open_ctrnand(),
            _ => Err(DiskError),
        }
    }

    fn read(&mut self, drive: Drive, first: u32, sectors: &mut [Sector]) -> Result<(), DiskError> {
        let started = self.started.as_mut().ok_or(DiskError)?;
        let sdmmc = &mut started.sdmmc;
        match drive {
            Drive::SdCard => sdmmc.read_sd(first, sectors).map_err(|_| DiskError),
            Drive::CtrNand => {
                let (ctrnand, location) = self.ctrnand.as_ref().ok_or(DiskError)?;
                let mut device = Device { sdmmc, location };
                let data = sectors.as_flattened_mut();
                ctrnand.read(&mut started.aes, &mut device, first, data)
            }
        }
    }

    fn write(&mut self, drive: Drive, first: u32, sectors: &[Sector]) -> Result<(), DiskError> {
        let started = self.started.as_mut().ok_or(DiskError)?;
        let sdmmc = &mut started.sdmmc;
        match drive {
            Drive::SdCard if !sdmmc.sd_is_writable() => Err(DiskError),
            Drive::SdCard => sdmmc.write_sd(first, sectors).map_err(|_| DiskError),
            Drive::CtrNand => {
                let (ctrnand, location) = self.ctrnand.as_ref().ok_or(DiskError)?;
                let mut device = Device { sdmmc, location };
                let data = sectors.as_flattened();
                let buffer = &mut self.encrypted;
                ctrnand.write(&mut started.aes, &mut device, first, data, buffer)
            }
        }
    }

    fn now(&mut self) -> Timestamp {
        timestamp(self.hardware.clock())
    }
}

impl<H: Hardware> Storage<Drives<H>> {
    /// Moves the CTRNAND drive to an EmuNAND, or back to the NAND of the console. If the drive is
    /// mounted, this mounts it again.
    #[doc(alias = "ctrNandLocation")]
    pub fn use_emunand(&mut self, emunand: Option<EmuNand>) {
        if self.drives().emunand != emunand {
            self.drives().emunand = emunand;
            self.remount_ctrnand();
        }
    }

    /// Patches for the EmuNAND that the drive is on, if any.
    pub fn emunand_patcher(&mut self) -> Option<Patcher> {
        let drives = self.drives();
        let emunand = drives.emunand?;
        let new_3ds = drives.hardware.model().new_3ds;
        let identification = drives.sdmmc().nand_identification().ok();
        Some(Patcher::new(emunand, new_3ds, identification))
    }

    /// Identifies the NAND. Hashes for the PIN depend on it.
    #[doc(alias = "sdmmc_get_cid")]
    pub fn nand_identification(&mut self) -> Result<Block, luma_sdmmc::Error> {
        self.drives().sdmmc().nand_identification()
    }
}

/// Converts what the clock says into the time of a file.
#[doc(alias = "get_fattime")]
fn timestamp(clock: [u8; 8]) -> Timestamp {
    let number = |index: usize| {
        let (high, low) = (clock[index] >> 4, clock[index] & 0xF);
        if high <= 9 && low <= 9 {
            u32::from(high * 10 + low)
        } else {
            0xFF
        }
    };
    const YEARS_SINCE_1980: u32 = 2000 - 1980;
    Timestamp(
        (number(0) & 0x3F) >> 1
            | (number(1) & 0x3F) << 5
            | (number(2) & 0x3F) << 11
            | (number(4) & 0x1F) << 16
            | (number(5) & 0xF) << 21
            | ((number(6) + YEARS_SINCE_1980) & 0x7F) << 25,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_the_clock() {
        let clock = [0x58, 0x59, 0x23, 0x04, 0x24, 0x12, 0x26, 0];
        let date = (46 << 9 | 12 << 5 | 24) << 16;
        assert_eq!(timestamp(clock).0, date | 23 << 11 | 59 << 5 | 29);
        // Digits above 9 give 255, cut to the size of the field.
        assert_eq!(
            timestamp([0xFF; 8]).0,
            0x13 << 25 | 0x1FF_FFFF & !0x1000 & !(1 << 15 | 1 << 10) | 0x1000 | 1 << 15 | 1 << 10
        );
    }
}
