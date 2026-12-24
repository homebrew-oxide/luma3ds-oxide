// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The encrypted CTRNAND partition.

use luma_arm9_hw::soc::Model;

use crate::aes::advance;
use crate::{Aes, Block, KeySlot, Mode, Registers, Sha};

const SECTOR: usize = 0x200;

/// The NAND or its copy on the SD card. Numbers of sectors start at the partition table.
pub trait Sectors {
    type Error;

    /// Reads from the sector `first` on. The size of `data` is a multiple of 0x200.
    fn read(&mut self, first: u32, data: &mut [u8]) -> Result<(), Self::Error>;
    /// Writes from the sector `first` on. The size of `data` is a multiple of 0x200.
    fn write(&mut self, first: u32, data: &[u8]) -> Result<(), Self::Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NandError<E> {
    Device(E),
    /// The partition table has no CTRNAND.
    NoPartition,
}

/// Where the file system of the CTRNAND is and how it is encrypted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CtrNand {
    /// Counter of the first sector of the NAND.
    counter: Block,
    slot: KeySlot,
    start: u32,
}

impl CtrNand {
    /// Looks for the file system.
    ///
    /// `cid` identifies the chip of the NAND, also for a copy on the SD card. The partition table
    /// of such a copy can be at another `table_sector`.
    #[doc(alias = "ctrNandInit")]
    pub fn open<D: Sectors>(
        aes: &mut Aes<impl Registers>,
        sha: &mut Sha<impl Registers>,
        model: Model,
        cid: &Block,
        device: &mut D,
        table_sector: u32,
    ) -> Result<Self, NandError<D::Error>> {
        let hash = sha.sha256(cid);
        let mut nand = Self {
            counter: *hash.first_chunk().unwrap(),
            slot: if model.new_3ds {
                KeySlot::NEW_CTRNAND
            } else {
                KeySlot::CTRNAND
            },
            start: 0,
        };
        let mut sector = [0; SECTOR];
        let word = |sector: &[u8; SECTOR], offset: usize| {
            u32::from_le_bytes(sector[offset..offset + 4].try_into().unwrap())
        };
        let device_error = NandError::Device;
        device
            .read(table_sector, &mut sector)
            .map_err(device_error)?;

        // The first partition is always for the DSi and has the same type. This is a partition
        // table in the NCSD format, with one byte for the type and two words for the place.
        let index = (1..8).find(|index| sector[0x110 + index] == 1);
        let partition = word(&sector, 0x120 + 8 * index.ok_or(NandError::NoPartition)?);
        nand.read(aes, device, partition, &mut sector)
            .map_err(NandError::Device)?;
        nand.start = partition.wrapping_add(word(&sector, 0x1C6));
        Ok(nand)
    }

    fn counter(&self, sector: u32) -> Block {
        let mut counter = self.counter;
        advance(&mut counter, u128::from(sector) * (SECTOR as u128 / 16));
        counter
    }

    /// Reads from the sector `first` of the file system on.
    #[doc(alias = "ctrNandRead")]
    pub fn read<D: Sectors>(
        &self,
        aes: &mut Aes<impl Registers>,
        device: &mut D,
        first: u32,
        data: &mut [u8],
    ) -> Result<(), D::Error> {
        let first = self.start.wrapping_add(first);
        device.read(first, data)?;
        aes.select_key(self.slot);
        aes.crypt(Mode::Ctr(&mut self.counter(first)), data);
        Ok(())
    }

    /// Writes from the sector `first` of the file system on.
    ///
    /// The encrypted data goes through `buffer`, which holds at least one sector.
    #[doc(alias = "ctrNandWrite")]
    pub fn write<D: Sectors>(
        &self,
        aes: &mut Aes<impl Registers>,
        device: &mut D,
        first: u32,
        data: &[u8],
        buffer: &mut [u8],
    ) -> Result<(), D::Error> {
        let mut first = self.start.wrapping_add(first);
        let mut counter = self.counter(first);
        aes.select_key(self.slot);
        let size = buffer.len() / SECTOR * SECTOR;
        for part in data.chunks(size) {
            let buffer = &mut buffer[..part.len()];
            buffer.copy_from_slice(part);
            aes.crypt(Mode::Ctr(&mut counter), buffer);
            device.write(first, buffer)?;
            first += (part.len() / SECTOR) as u32;
        }
        Ok(())
    }
}
