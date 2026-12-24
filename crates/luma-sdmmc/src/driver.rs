// SPDX-License-Identifier: MPL-2.0 OR GPL-2.0-or-later
// Copyright (c) 2014-2015, Normmatt

use bitflags::bitflags;

use crate::{CtrPartition, Hardware, Register, Registers, SECTOR_SIZE, Sector};

/// The device is missing, reported an error, or has no such sector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error;

pub type Result<T = ()> = core::result::Result<T, Error>;

bitflags! {
    #[derive(Clone, Copy)]
    struct Status0: u16 {
        #[doc(alias = "TMIO_STAT0_CMDRESPEND")]
        const ANSWERED = 1 << 0;
        #[doc(alias = "TMIO_STAT0_DATAEND")]
        const DATA_END = 1 << 2;
        #[doc(alias = "TMIO_STAT0_SIGSTATE")]
        const INSERTED = 1 << 5;
        /// Set while the switch of the card allows writes.
        #[doc(alias = "TMIO_STAT0_WRPROTECT")]
        const WRITABLE = 1 << 7;
    }

    #[derive(Clone, Copy)]
    struct Status1: u16 {
        #[doc(alias = "TMIO_STAT1_CMD_IDX_ERR")]
        const WRONG_COMMAND = 1 << 0;
        #[doc(alias = "TMIO_STAT1_CRCFAIL")]
        const WRONG_CHECKSUM = 1 << 1;
        #[doc(alias = "TMIO_STAT1_STOPBIT_ERR")]
        const WRONG_STOP_BIT = 1 << 2;
        #[doc(alias = "TMIO_STAT1_DATATIMEOUT")]
        const DATA_TIMEOUT = 1 << 3;
        #[doc(alias = "TMIO_STAT1_RXOVERFLOW")]
        const OVERFLOW = 1 << 4;
        #[doc(alias = "TMIO_STAT1_TXUNDERRUN")]
        const UNDERRUN = 1 << 5;
        #[doc(alias = "TMIO_STAT1_CMDTIMEOUT")]
        const COMMAND_TIMEOUT = 1 << 6;
        #[doc(alias = "TMIO_STAT1_RXRDY")]
        const RECEIVED = 1 << 8;
        #[doc(alias = "TMIO_STAT1_TXRQ")]
        const WANTS_DATA = 1 << 9;
        #[doc(alias = "TMIO_STAT1_CMD_BUSY")]
        const BUSY = 1 << 14;
        #[doc(alias = "TMIO_STAT1_ILL_ACCESS")]
        const ILLEGAL_ACCESS = 1 << 15;

        #[doc(alias = "TMIO_MASK_GW")]
        const ERRORS = Self::WRONG_COMMAND.bits()
            | Self::WRONG_CHECKSUM.bits()
            | Self::WRONG_STOP_BIT.bits()
            | Self::DATA_TIMEOUT.bits()
            | Self::OVERFLOW.bits()
            | Self::UNDERRUN.bits()
            | Self::COMMAND_TIMEOUT.bits()
            | Self::ILLEGAL_ACCESS.bits();
    }

    #[derive(Clone, Copy)]
    struct DataControl32: u16 {
        const USE_FIFO_32 = 1 << 1;
        const FIFO_FULL = 1 << 8;
        const FIFO_NOT_EMPTY = 1 << 9;
        const CLEAR_FIFO = 1 << 10;
        const RECEIVE_IRQ = 1 << 11;
        const SEND_IRQ = 1 << 12;
    }
}

/// Every interrupt that the controller knows, for both mask registers.
#[doc(alias = "TMIO_MASK_ALL")]
const ALL_INTERRUPTS: u32 = 0x837F_031D;

const CLOCK_ENABLE: u16 = 1 << 8;
/// Slowest clock, for a device that is not set up yet.
const CLOCK_START: u16 = 0x80;
const CLOCK_FAST: u16 = 1;
/// Stops the clock while there is nothing to transfer.
const CLOCK_AUTOMATIC: u16 = 1 << 9;
const CLOCK_BITS: u16 = 0x2FF;
const ONE_DATA_LINE: u16 = 1 << 15;

/// The low half goes to the command register, the rest tells the driver what to wait for.
#[derive(Clone, Copy)]
struct Command(u32);

impl Command {
    const HAS_ANSWER: u32 = 1 << 16;
    const RESET: Self = Self(0);
    const OPERATING_CONDITIONS_MMC: Self = Self(0x10701);
    const ALL_IDENTIFICATIONS: Self = Self(0x10602);
    const ADDRESS: Self = Self(0x10403);
    const SWITCH: Self = Self(0x10506);
    const SELECT_MMC: Self = Self(0x10407);
    const SELECT: Self = Self(0x10507);
    const INTERFACE_CONDITIONS: Self = Self(0x10408);
    const SPECIFIC_DATA: Self = Self(0x10609);
    const IDENTIFICATION: Self = Self(0x1060A);
    const STATUS: Self = Self(0x1040D);
    const BLOCK_LENGTH: Self = Self(0x10410);
    const READ: Self = Self(0x33C12);
    const WRITE: Self = Self(0x52C19);
    /// The next command is one of those that only SD cards have.
    const APPLICATION: Self = Self(0x10437);
    const BUS_WIDTH: Self = Self(0x10446);
    const OPERATING_CONDITIONS_SD: Self = Self(0x10769);
}

enum Data<'a> {
    Read(&'a mut [Sector]),
    Write(&'a [Sector]),
}

struct Answer {
    answered: bool,
    failed: bool,
    response: [u32; 4],
}

impl Answer {
    fn check(self) -> Result<[u32; 4]> {
        if self.failed {
            Err(Error)
        } else {
            Ok(self.response)
        }
    }
}

/// How to talk to one device.
#[derive(Clone, Copy, Debug)]
struct Device {
    ready: bool,
    port: u16,
    clock: u16,
    four_data_lines: bool,
    /// Whether commands count in sectors and not in bytes.
    counts_sectors: bool,
    address: u16,
    sectors: u32,
}

impl Device {
    const fn new(port: u16, address: u16) -> Self {
        Self {
            ready: false,
            port,
            clock: 0,
            four_data_lines: false,
            counts_sectors: false,
            address,
            sectors: 0,
        }
    }

    const fn argument(&self) -> u32 {
        (self.address as u32) << 16
    }

    /// Turns a sector into the argument of a transfer.
    fn position(&self, sector: u32) -> Result<u32> {
        if self.counts_sectors {
            return Ok(sector);
        }
        sector.checked_mul(SECTOR_SIZE as u32).ok_or(Error)
    }
}

/// The controller with the SD card and the NAND.
#[derive(Debug)]
pub struct Sdmmc<R = Hardware> {
    registers: R,
    nand: Device,
    sd: Device,
}

impl Sdmmc {
    /// Sets up the controller, the NAND and the SD card of the console.
    #[doc(alias = "sdmmc_sdcard_init")]
    pub fn start() -> Self {
        Self::with_registers(Hardware)
    }
}

impl<R: Registers> Sdmmc<R> {
    /// Does what [`Self::start`] does on other registers.
    pub fn with_registers(registers: R) -> Self {
        let mut sdmmc = Self {
            registers,
            nand: Device::new(1, 1),
            sd: Device::new(0, 0),
        };
        sdmmc.reset();
        sdmmc.nand.ready = sdmmc.start_nand().is_ok();
        sdmmc.sd.ready = sdmmc.start_sd().is_ok();
        sdmmc
    }

    pub fn registers(&mut self) -> &mut R {
        &mut self.registers
    }

    /// Whether the NAND answered at the start.
    pub fn has_nand(&self) -> bool {
        self.nand.ready
    }

    /// Whether there was a working SD card at the start.
    pub fn has_sd(&self) -> bool {
        self.sd.ready
    }

    /// Size of the NAND, zero without one.
    #[doc(alias = "total_size")]
    pub fn nand_sectors(&self) -> u32 {
        self.nand.sectors
    }

    /// Size of the SD card, zero without one.
    pub fn sd_sectors(&self) -> u32 {
        self.sd.sectors
    }

    /// Whether the switch of the SD card allows writes. The driver itself writes in any case.
    pub fn sd_is_writable(&mut self) -> bool {
        self.status0().contains(Status0::WRITABLE)
    }

    #[doc(alias = "sdmmc_sdcard_readsectors")]
    pub fn read_sd(&mut self, first: u32, sectors: &mut [Sector]) -> Result {
        let sd = self.sd;
        in_transfers(first, sectors.chunks_mut(MAX_TRANSFER), |first, sectors| {
            self.transfer(&sd, first, Data::Read(sectors))
        })
    }

    #[doc(alias = "sdmmc_sdcard_writesectors")]
    pub fn write_sd(&mut self, first: u32, sectors: &[Sector]) -> Result {
        let sd = self.sd;
        in_transfers(first, sectors.chunks(MAX_TRANSFER), |first, sectors| {
            self.transfer(&sd, first, Data::Write(sectors))
        })
    }

    #[doc(alias = "sdmmc_nand_readsectors")]
    pub fn read_nand(&mut self, first: u32, sectors: &mut [Sector]) -> Result {
        let nand = self.nand;
        in_transfers(first, sectors.chunks_mut(MAX_TRANSFER), |first, sectors| {
            self.transfer(&nand, first, Data::Read(sectors))
        })
    }

    /// Looks up the CTR partition in the header of the NAND.
    pub fn ctr_partition(&mut self) -> Result<CtrPartition> {
        let mut header = [[0; SECTOR_SIZE]];
        self.read_nand(0, &mut header)?;
        CtrPartition::from_header(&header[0]).ok_or(Error)
    }

    /// Writes to the NAND. `first` counts from the start of the partition. If one of the sectors is
    /// not inside, this writes nothing and fails.
    #[doc(alias = "sdmmc_nand_writesectors")]
    pub fn write_ctr_partition(
        &mut self,
        partition: &CtrPartition,
        first: u32,
        sectors: &[Sector],
    ) -> Result {
        let nand = self.nand;
        let first = partition.locate(first, sectors.len())?;
        in_transfers(first, sectors.chunks(MAX_TRANSFER), |first, sectors| {
            self.transfer(&nand, first, Data::Write(sectors))
        })
    }

    /// Reads the number that identifies the NAND. Keys of the console depend on it.
    #[doc(alias = "sdmmc_get_cid")]
    pub fn nand_identification(&mut self) -> Result<[u8; 16]> {
        let nand = self.nand;
        if !nand.ready {
            return Err(Error);
        }
        self.select(&nand);
        // Deselects the device, so there is no answer to this. Only then it tells the number.
        self.command(Command::SELECT, 0);
        let answer = self.command(Command::IDENTIFICATION, nand.argument());
        self.command(Command::SELECT, nand.argument());
        Ok(bytes(answer.check()?))
    }

    fn status0(&mut self) -> Status0 {
        Status0::from_bits_retain(self.registers.read(Register::Status0))
    }

    fn status1(&mut self) -> Status1 {
        Status1::from_bits_retain(self.registers.read(Register::Status1))
    }

    fn update(&mut self, register: Register, clear: u16, set: u16) {
        let value = self.registers.read(register);
        self.registers.write(register, value & !clear | set);
    }

    #[doc(alias = "setckl")]
    fn set_clock(&mut self, clock: u16) {
        self.update(Register::Clock, CLOCK_ENABLE, 0);
        self.update(Register::Clock, CLOCK_BITS, clock & CLOCK_BITS);
        self.update(Register::Clock, 0, CLOCK_ENABLE);
    }

    /// Sends the following commands to `device`.
    #[doc(alias = "inittarget")]
    fn select(&mut self, device: &Device) {
        self.update(Register::Port, 3, device.port);
        self.set_clock(device.clock);
        if device.four_data_lines {
            self.update(Register::Options, ONE_DATA_LINE, 0);
        } else {
            self.update(Register::Options, 0, ONE_DATA_LINE);
        }
    }

    fn transfer(&mut self, device: &Device, first: u32, data: Data) -> Result {
        if !device.ready {
            return Err(Error);
        }
        let position = device.position(first)?;
        let (command, count) = match &data {
            Data::Read(sectors) => (Command::READ, sectors.len()),
            Data::Write(sectors) => (Command::WRITE, sectors.len()),
        };
        // `MAX_TRANSFER` keeps this in the range of the registers.
        let count = count as u16;
        self.select(device);
        self.registers.write(Register::Stop, 0x100);
        self.registers.write(Register::BlockCount32, count);
        self.registers
            .write(Register::BlockLength32, SECTOR_SIZE as u16);
        self.registers.write(Register::BlockCount, count);
        let answer = self.send(command, position, Some(data));
        if device.port == self.nand.port {
            let sd = self.sd;
            self.select(&sd);
        }
        answer.check().map(drop)
    }

    fn command(&mut self, command: Command, argument: u32) -> Answer {
        self.send(command, argument, None)
    }

    #[doc(alias = "sdmmc_send_command")]
    #[inline(never)]
    fn send(&mut self, Command(command): Command, argument: u32, mut data: Option<Data>) -> Answer {
        let has_answer = command & Command::HAS_ANSWER != 0;
        let mut end = Status0::empty();
        end.set(Status0::ANSWERED, has_answer);
        end.set(Status0::DATA_END, data.is_some());

        while self.status1().contains(Status1::BUSY) {}
        self.registers.write(Register::InterruptMask0, 0);
        self.registers.write(Register::InterruptMask1, 0);
        self.registers.write(Register::Status0, 0);
        self.registers.write(Register::Status1, 0);
        let interrupts = DataControl32::RECEIVE_IRQ | DataControl32::SEND_IRQ;
        self.update(Register::DataControl32, interrupts.bits(), 0);
        self.registers.write(Register::ArgumentLow, argument as u16);
        self.registers
            .write(Register::ArgumentHigh, (argument >> 16) as u16);
        self.registers.write(Register::Command, command as u16);

        let mut answer = Answer {
            answered: false,
            failed: false,
            response: [0; 4],
        };
        loop {
            let status1 = self.status1();
            let control =
                DataControl32::from_bits_retain(self.registers.read(Register::DataControl32));
            match &mut data {
                Some(Data::Read(sectors)) if control.contains(DataControl32::FIFO_FULL) => {
                    self.update(Register::Status1, Status1::RECEIVED.bits(), 0);
                    if let Some(sector) = sectors.split_off_first_mut() {
                        for word in sector.as_chunks_mut().0 {
                            *word = self.registers.read_fifo().to_le_bytes();
                        }
                    }
                    self.update(
                        Register::DataControl32,
                        DataControl32::RECEIVE_IRQ.bits(),
                        0,
                    );
                }
                Some(Data::Write(sectors)) if !control.contains(DataControl32::FIFO_NOT_EMPTY) => {
                    self.update(Register::Status1, Status1::WANTS_DATA.bits(), 0);
                    if let Some(sector) = sectors.split_off_first() {
                        for &word in sector.as_chunks().0 {
                            self.registers.write_fifo(u32::from_le_bytes(word));
                        }
                    }
                    self.update(Register::DataControl32, DataControl32::SEND_IRQ.bits(), 0);
                }
                _ => {}
            }
            if status1.intersects(Status1::ERRORS) {
                answer.failed = true;
                break;
            }
            if !status1.contains(Status1::BUSY) {
                let status0 = self.status0();
                answer.answered |= self.status0().contains(Status0::ANSWERED);
                if status0.contains(end) {
                    break;
                }
            }
        }
        self.registers.read(Register::Status0);
        self.registers.read(Register::Status1);
        self.registers.write(Register::Status0, 0);
        self.registers.write(Register::Status1, 0);

        if has_answer {
            use Register::*;
            answer.response = [
                [Response0, Response1],
                [Response2, Response3],
                [Response4, Response5],
                [Response6, Response7],
            ]
            .map(|half| half.map(|register| u32::from(self.registers.read(register))))
            .map(|[low, high]| low | high << 16);
        }
        answer
    }

    #[doc(alias = "InitSD")]
    fn reset(&mut self) {
        use Register::*;
        self.registers.write_power(0);
        self.registers.write_power(0x200);
        self.update(DataControl32, self::DataControl32::RECEIVE_IRQ.bits(), 0);
        self.update(DataControl32, self::DataControl32::SEND_IRQ.bits(), 0);
        let fifo = self::DataControl32::CLEAR_FIFO | self::DataControl32::USE_FIFO_32;
        self.update(DataControl32, 0, fifo.bits());
        self.update(DataControl, 0x22, 2);
        self.update(DataControl32, 0, 0);
        self.update(DataControl, 0x20, 0);
        self.registers.write(BlockLength32, SECTOR_SIZE as u16);
        self.registers.write(BlockCount32, 1);
        self.update(Reset, 1, 0);
        self.update(Reset, 0, 1);
        self.update(InterruptMask0, 0, ALL_INTERRUPTS as u16);
        self.update(InterruptMask1, 0, (ALL_INTERRUPTS >> 16) as u16);
        self.update(Reserved7, 0, 0xDB);
        self.update(Reserved8, 0, 0xDB);
        self.update(Port, 3, 0);
        self.registers.write(Clock, 0x20);
        self.registers.write(Options, 0x40EE);
        self.update(Port, 3, 0);
        self.registers.write(BlockLength, SECTOR_SIZE as u16);
        self.registers.write(Stop, 0);
    }

    #[doc(alias = "Nand_Init")]
    fn start_nand(&mut self) -> Result {
        self.nand.clock = CLOCK_START;
        let nand = self.nand;
        self.select(&nand);
        self.registers.wait(0xF000);

        self.command(Command::RESET, 0);
        loop {
            let answer = self.command(Command::OPERATING_CONDITIONS_MMC, 0x10_0000);
            if answer.answered && answer.response[0] & 1 << 31 != 0 {
                break;
            }
        }
        let address = nand.argument();
        self.command(Command::ALL_IDENTIFICATIONS, 0).check()?;
        self.command(Command::ADDRESS, address).check()?;
        let data = self.command(Command::SPECIFIC_DATA, address).check()?;
        self.nand.sectors = size_in_sectors(&bytes(data), Some(0));
        self.nand.clock = CLOCK_FAST;
        self.set_clock(CLOCK_FAST);
        self.command(Command::SELECT_MMC, address).check()?;

        self.nand.four_data_lines = true;
        const FOUR_DATA_LINES: u32 = 0x3B7_0100;
        const HIGH_SPEED: u32 = 0x3B9_0100;
        self.command(Command::SWITCH, FOUR_DATA_LINES).check()?;
        self.command(Command::SWITCH, HIGH_SPEED).check()?;
        self.command(Command::STATUS, address).check()?;
        self.command(Command::BLOCK_LENGTH, SECTOR_SIZE as u32)
            .check()?;
        self.nand.clock |= CLOCK_AUTOMATIC;

        let sd = self.sd;
        self.select(&sd);
        Ok(())
    }

    #[doc(alias = "SD_Init")]
    fn start_sd(&mut self) -> Result {
        self.sd.clock = CLOCK_START;
        let sd = self.sd;
        self.select(&sd);
        // The controller needs time to notice a card.
        self.registers.wait(1 << 22);
        if !self.status0().contains(Status0::INSERTED) {
            return Err(Error);
        }

        self.command(Command::RESET, 0);
        const HIGH_CAPACITY: u32 = 1 << 30;
        // Only cards that know this command can have a high capacity.
        let knows = self.command(Command::INTERFACE_CONDITIONS, 0x1AA).answered;
        let capacity = if knows { HIGH_CAPACITY } else { 0 };
        let conditions = loop {
            self.command(Command::APPLICATION, 0);
            let argument = 0xFF_8000 | capacity;
            let answer = self.command(Command::OPERATING_CONDITIONS_SD, argument);
            if answer.answered && answer.response[0] & 1 << 31 != 0 {
                break answer.response[0];
            }
        };
        self.sd.counts_sectors = conditions & capacity != 0;

        self.command(Command::ALL_IDENTIFICATIONS, 0).check()?;
        let [address, ..] = self.command(Command::ADDRESS, 0).check()?;
        self.sd.address = (address >> 16) as u16;
        let address = self.sd.argument();
        let data = self.command(Command::SPECIFIC_DATA, address).check()?;
        self.sd.sectors = size_in_sectors(&bytes(data), None);
        self.sd.clock = CLOCK_FAST;
        self.set_clock(CLOCK_FAST);
        self.command(Command::SELECT, address).check()?;

        self.command(Command::APPLICATION, address).check()?;
        self.sd.four_data_lines = true;
        const FOUR_DATA_LINES: u32 = 2;
        self.command(Command::BUS_WIDTH, FOUR_DATA_LINES).check()?;
        self.command(Command::STATUS, address).check()?;
        self.command(Command::BLOCK_LENGTH, SECTOR_SIZE as u32)
            .check()?;
        self.sd.clock |= CLOCK_AUTOMATIC;
        Ok(())
    }
}

/// Most sectors that the counters of the controller can hold.
const MAX_TRANSFER: usize = u16::MAX as usize;

/// Runs `transfer` for each part with its first sector.
fn in_transfers<T: AsRef<[Sector]>>(
    first: u32,
    parts: impl Iterator<Item = T>,
    mut transfer: impl FnMut(u32, T) -> Result,
) -> Result {
    let mut next = Some(first);
    for part in parts {
        let first = next.ok_or(Error)?;
        next = first.checked_add(part.as_ref().len() as u32);
        transfer(first, part)?;
    }
    Ok(())
}

fn bytes(response: [u32; 4]) -> [u8; 16] {
    let mut bytes = [0; 16];
    for (to, word) in bytes.as_chunks_mut().0.iter_mut().zip(response) {
        *to = word.to_le_bytes();
    }
    bytes
}

/// Computes the size from the specific data of a device. Without `version`, the data tells which
/// of the two formats it has.
#[doc(alias = "calcSDSize")]
fn size_in_sectors(data: &[u8; 16], version: Option<u8>) -> u32 {
    let byte = |index: usize| u32::from(data[index]);
    match version.unwrap_or(data[14] >> 6) {
        0 => {
            let block_length = 1u32 << (byte(9) & 0xF);
            let multiplier = 4u32 << (byte(4) >> 7 | (byte(5) & 3) << 1);
            let blocks = (byte(8) & 3) << 10 | byte(7) << 2 | byte(6) >> 6;
            // The product of a broken device may not fit. Any size is as good as another then.
            (blocks + 1)
                .wrapping_mul(multiplier)
                .wrapping_mul(block_length)
                / SECTOR_SIZE as u32
        }
        1 => (((byte(7) & 0x3F) << 16 | byte(6) << 8 | byte(5)) + 1).wrapping_mul(1024),
        _ => 0,
    }
}
