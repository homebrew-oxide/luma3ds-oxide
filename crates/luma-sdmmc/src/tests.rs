// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The driver against a model of the controller with both devices.

extern crate std;

use std::collections::{BTreeMap, VecDeque};
use std::vec::Vec;

use crate::{CtrPartition, Error, Register, Registers, Sdmmc, Sector, find_ctr_partition};

const ANSWERED: u16 = 1 << 0;
const DATA_END: u16 = 1 << 2;
const INSERTED: u16 = 1 << 5;
const WRITABLE: u16 = 1 << 7;
const COMMAND_TIMEOUT: u16 = 1 << 6;
const BUSY: u16 = 1 << 14;
const FIFO_FULL: u16 = 1 << 8;
const FIFO_NOT_EMPTY: u16 = 1 << 9;

const NAND: usize = 1;
const SD: usize = 0;
const NAND_SECTORS: u32 = 0x1D_7800;

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Idle,
    Ready,
    Identified,
    Standby,
    Transfer,
}

struct Device {
    state: State,
    present: bool,
    /// Whether the card knows sectors and the command that asks for them.
    high_capacity: bool,
    address: u16,
    specific_data: [u32; 4],
    /// Requests for the operating conditions until the device is ready.
    starts_after: u32,
    /// Sectors with content, all others are zero.
    sectors: BTreeMap<u32, Sector>,
}

enum Transfer {
    None,
    Read(VecDeque<u32>),
    Write {
        device: usize,
        sector: u32,
        words: Vec<u32>,
        count: usize,
    },
}

struct Model {
    registers: [u16; 0x85],
    devices: [Device; 2],
    transfer: Transfer,
    application: bool,
    /// Reads of the status until the controller is done with a command.
    busy: u32,
    fail: Option<u16>,
    commands: Vec<(usize, u16, u32)>,
    waits: Vec<u32>,
    power: Vec<u32>,
}

impl Model {
    fn new() -> Self {
        let device = |present, high_capacity, address, specific_data| Device {
            state: State::Idle,
            present,
            high_capacity,
            address,
            specific_data,
            starts_after: 3,
            sectors: Default::default(),
        };
        // 16 GB with the second format, and 0x1D7800 sectors with the first.
        let sd = device(true, true, 0xB368, [0, 0x0073_A759, 0, 0x0040_0000]);
        let nand = device(true, false, 0, nand_specific_data());
        Self {
            registers: [0; 0x85],
            devices: [sd, nand],
            transfer: Transfer::None,
            application: false,
            busy: 0,
            fail: None,
            commands: Vec::new(),
            waits: Vec::new(),
            power: Vec::new(),
        }
    }

    fn get(&mut self, register: Register) -> &mut u16 {
        &mut self.registers[register as usize / 2]
    }

    fn respond(&mut self, response: [u32; 4]) {
        for (index, word) in response.into_iter().enumerate() {
            let first = Register::Response0 as usize / 2 + index * 2;
            self.registers[first] = word as u16;
            self.registers[first + 1] = (word >> 16) as u16;
        }
        *self.get(Register::Status0) |= ANSWERED;
    }

    fn execute(&mut self, command: u16) {
        let low = *self.get(Register::ArgumentLow);
        let argument = u32::from(low) | u32::from(*self.get(Register::ArgumentHigh)) << 16;
        let index = usize::from(*self.get(Register::Port) & 3);
        self.commands.push((index, command & 0x3F, argument));
        self.busy = 2;
        let application = std::mem::take(&mut self.application);
        let count = usize::from(*self.get(Register::BlockCount));
        assert_ne!(*self.get(Register::Clock) & 0x100, 0, "the clock runs");
        let device = &self.devices[index];
        let unknown = command & 0x3F == 8 && !device.high_capacity;
        if self.fail == Some(command & 0x3F) || !device.present || unknown {
            *self.get(Register::Status1) |= COMMAND_TIMEOUT;
            return;
        }

        let device = &mut self.devices[index];
        let addressed = argument >> 16 == u32::from(device.address);
        let status = [0x900, 0, 0, 0];
        let response = match (command & 0x3F, device.state) {
            (0, _) => {
                device.state = State::Idle;
                return;
            }
            (1, State::Idle) if index == NAND => device.conditions(0x80FF_8080),
            (8, State::Idle) if index == SD => [argument, 0, 0, 0],
            (55, _) if index == SD => {
                self.application = true;
                [0x120, 0, 0, 0]
            }
            (41, State::Idle) if application => {
                let capacity = if device.high_capacity {
                    argument & 1 << 30
                } else {
                    0
                };
                device.conditions(0x80FF_8000 | capacity)
            }
            (2, State::Ready) => {
                device.state = State::Identified;
                [1, 2, 3, 4]
            }
            (3, State::Identified) => {
                device.state = State::Standby;
                if index == NAND {
                    device.address = (argument >> 16) as u16;
                }
                [u32::from(device.address) << 16 | 0x500, 0, 0, 0]
            }
            (9, State::Standby) if addressed => device.specific_data,
            (10, State::Standby) if addressed => {
                [0x0403_0201, 0x0807_0605, 0x0C0B_0A09, 0x100F_0E0D]
            }
            (7, State::Standby) if addressed => {
                device.state = State::Transfer;
                status
            }
            (7, State::Transfer) if !addressed => {
                device.state = State::Standby;
                *self.get(Register::Status1) |= COMMAND_TIMEOUT;
                return;
            }
            (6, State::Transfer) if index == NAND || application => status,
            (13, State::Transfer) if addressed => status,
            (16, State::Transfer) if argument == 512 => status,
            (18 | 25, State::Transfer) => {
                let sector = if device.high_capacity {
                    argument
                } else {
                    argument / 512
                };
                assert!(device.high_capacity || argument % 512 == 0);
                if command & 0x3F == 18 {
                    let words = (sector..).take(count).flat_map(|sector| {
                        let content = device.sectors.get(&sector).unwrap_or(&[0; 512]);
                        let words = content.as_chunks::<4>().0.iter();
                        words
                            .map(|&word| u32::from_le_bytes(word))
                            .collect::<Vec<_>>()
                    });
                    self.transfer = Transfer::Read(words.collect());
                    *self.get(Register::DataControl32) |= FIFO_FULL;
                } else {
                    let words = Vec::new();
                    self.transfer = Transfer::Write {
                        device: index,
                        sector,
                        words,
                        count,
                    };
                    *self.get(Register::DataControl32) &= !FIFO_NOT_EMPTY;
                }
                status
            }
            (other, state) => panic!("command {other} with {argument:#X} in state {state:?}"),
        };
        self.respond(response);
    }

    fn finish_transfer(&mut self) {
        self.transfer = Transfer::None;
        *self.get(Register::DataControl32) &= !FIFO_FULL;
        *self.get(Register::DataControl32) |= FIFO_NOT_EMPTY;
        *self.get(Register::Status0) |= DATA_END;
    }
}

impl Device {
    fn conditions(&mut self, ready: u32) -> [u32; 4] {
        self.starts_after = self.starts_after.saturating_sub(1);
        if self.starts_after != 0 {
            return [ready & !(1 << 31), 0, 0, 0];
        }
        self.state = State::Ready;
        [ready, 0, 0, 0]
    }
}

impl Registers for Model {
    fn read(&mut self, register: Register) -> u16 {
        if register == Register::Status1 && self.busy > 0 {
            self.busy -= 1;
            return BUSY;
        }
        let card = if self.devices[SD].present {
            INSERTED | WRITABLE
        } else {
            0
        };
        *self.get(register)
            | if register == Register::Status0 {
                card
            } else {
                0
            }
    }

    fn write(&mut self, register: Register, value: u16) {
        match register {
            // Writing to the status can only clear bits.
            Register::Status0 | Register::Status1 => *self.get(register) &= value,
            _ => *self.get(register) = value,
        }
        if register == Register::Command {
            self.execute(value);
        }
    }

    fn read_fifo(&mut self) -> u32 {
        let Transfer::Read(words) = &mut self.transfer else {
            panic!("nothing to read")
        };
        let word = words.pop_front().unwrap();
        if words.is_empty() {
            self.finish_transfer();
        }
        word
    }

    fn write_fifo(&mut self, value: u32) {
        let Transfer::Write {
            device,
            sector,
            words,
            count,
        } = &mut self.transfer
        else {
            panic!("nothing to write")
        };
        words.push(value);
        if words.len() < 128 {
            return;
        }
        let mut content = [0; 512];
        for (to, word) in content.as_chunks_mut().0.iter_mut().zip(words.drain(..)) {
            *to = word.to_le_bytes();
        }
        self.devices[*device].sectors.insert(*sector, content);
        *sector += 1;
        *count -= 1;
        if *count == 0 {
            self.finish_transfer();
        }
    }

    fn write_power(&mut self, value: u32) {
        self.power.push(value);
    }

    fn wait(&mut self, count: u32) {
        self.waits.push(count);
    }
}

/// First format: (0xEBB + 1) * 512 blocks of 512 bytes.
fn nand_specific_data() -> [u32; 4] {
    let blocks: u32 = NAND_SECTORS / 512 - 1;
    let mut data = [0u8; 16];
    data[4] = 1 << 7;
    data[5] = 3;
    data[6] = (blocks << 6) as u8;
    data[7] = (blocks >> 2) as u8;
    data[8] = (blocks >> 10) as u8;
    data[9] = 9;
    let words = data.as_chunks::<4>().0;
    [0, 1, 2, 3].map(|index| u32::from_le_bytes(words[index]))
}

fn header(partitions: &[(u8, u32, u32)]) -> Sector {
    let mut header = [0; 512];
    header[0x100..0x104].copy_from_slice(b"NCSD");
    for (index, &(kind, first, size)) in partitions.iter().enumerate() {
        header[0x110 + index] = kind;
        header[0x120 + index * 8..][..4].copy_from_slice(&first.to_le_bytes());
        header[0x124 + index * 8..][..4].copy_from_slice(&size.to_le_bytes());
    }
    header
}

/// A table with the order of a real one.
fn usual_header() -> Sector {
    header(&[
        (1, 0, 0x5000),
        (4, 0x5000, 0x80),
        (3, 0x5080, 0x100),
        (3, 0x5180, 0x100),
        (1, 0x5280, 100),
    ])
}

fn started(model: Model) -> Sdmmc<Model> {
    let mut sdmmc = Sdmmc::with_registers(model);
    sdmmc.registers().commands.clear();
    sdmmc
}

fn content(seed: u8) -> Sector {
    std::array::from_fn(|index| (index as u8).wrapping_mul(7) ^ seed)
}

#[test]
fn starts_both_devices() {
    let mut sdmmc = Sdmmc::with_registers(Model::new());
    assert!(sdmmc.has_nand() && sdmmc.has_sd() && sdmmc.sd_is_writable());
    assert_eq!(sdmmc.nand_sectors(), NAND_SECTORS);
    assert_eq!(sdmmc.sd_sectors(), (0x73A7 + 1) * 1024);
    let model = sdmmc.registers();
    assert_eq!(model.power, [0, 0x200]);
    assert_eq!(model.waits, [0xF000, 1 << 22]);
    let commands = |device| {
        let of_device = model
            .commands
            .iter()
            .filter(move |command| command.0 == device);
        of_device
            .map(|command| (command.1, command.2))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        commands(NAND),
        [
            (0, 0),
            (1, 0x10_0000),
            (1, 0x10_0000),
            (1, 0x10_0000),
            (2, 0),
            (3, 0x1_0000),
            (9, 0x1_0000),
            (7, 0x1_0000),
            (6, 0x3B7_0100),
            (6, 0x3B9_0100),
            (13, 0x1_0000),
            (16, 512),
        ]
    );
    let sd = commands(SD);
    assert_eq!(sd[..2], [(0, 0), (8, 0x1AA)]);
    assert_eq!(sd[2..8], [(55, 0), (41, 0x40FF_8000)].repeat(3));
    let address = 0xB368_0000;
    let rest = [
        (2, 0),
        (3, 0),
        (9, address),
        (7, address),
        (55, address),
        (6, 2),
        (13, address),
        (16, 512),
    ];
    assert_eq!(sd[8..], rest);
}

#[test]
fn works_without_a_card() {
    let mut model = Model::new();
    model.devices[SD].present = false;
    let mut sdmmc = started(model);
    assert!(sdmmc.has_nand() && !sdmmc.has_sd());
    assert_eq!(sdmmc.read_sd(0, &mut [[0; 512]]), Err(Error));
    assert_eq!(sdmmc.write_sd(0, &[[0; 512]]), Err(Error));
    assert!(sdmmc.registers().commands.is_empty());
    assert_eq!(sdmmc.read_nand(0, &mut [[0; 512]]), Ok(()));
}

#[test]
fn moves_sectors() {
    for high_capacity in [true, false] {
        let mut model = Model::new();
        model.devices[SD].high_capacity = high_capacity;
        model.devices[SD].specific_data = nand_specific_data();
        model.devices[NAND].sectors.insert(9, content(9));
        let mut sdmmc = started(model);
        let data = [content(1), content(2), content(3)];
        assert_eq!(sdmmc.write_sd(1000, &data), Ok(()));
        let mut read = [[0xEE; 512]; 5];
        assert_eq!(sdmmc.read_sd(999, &mut read), Ok(()));
        assert_eq!(read, [[0; 512], data[0], data[1], data[2], [0; 512]]);
        assert_eq!(sdmmc.read_nand(9, &mut read[..1]), Ok(()));
        assert_eq!(read[0], content(9));

        let scale = if high_capacity { 1 } else { 512 };
        let commands = [
            (SD, 25, 1000 * scale),
            (SD, 18, 999 * scale),
            (NAND, 18, 9 * 512),
        ];
        assert_eq!(sdmmc.registers().commands, commands);
        assert_eq!(*sdmmc.registers().get(Register::Port) & 3, SD as u16);
    }
}

#[test]
fn refuses_sectors_that_do_not_fit_into_commands() {
    let mut model = Model::new();
    model.devices[SD].high_capacity = false;
    model.devices[SD].specific_data = nand_specific_data();
    let mut sdmmc = started(model);
    // In bytes this position would wrap around to sector 0.
    assert_eq!(sdmmc.write_sd(1 << 23, &[content(0)]), Err(Error));
    assert_eq!(sdmmc.read_nand(1 << 23, &mut [[0; 512]]), Err(Error));
    assert!(sdmmc.registers().commands.is_empty());
}

#[test]
fn reports_errors_of_devices() {
    let mut sdmmc = started(Model::new());
    sdmmc.registers().fail = Some(18);
    assert_eq!(sdmmc.read_sd(0, &mut [[0; 512]]), Err(Error));
    assert_eq!(sdmmc.read_nand(0, &mut [[0; 512]]), Err(Error));
    assert_eq!(sdmmc.ctr_partition(), Err(Error));
    for command in [2, 3, 9, 7, 6, 13, 16] {
        let mut model = Model::new();
        model.fail = Some(command);
        let sdmmc = Sdmmc::with_registers(model);
        assert!(!sdmmc.has_nand() && !sdmmc.has_sd(), "command {command}");
    }
}

#[test]
fn identifies_the_nand() {
    let mut sdmmc = started(Model::new());
    let expected = Ok(std::array::from_fn(|index| index as u8 + 1));
    assert_eq!(sdmmc.nand_identification(), expected);
    assert_eq!(
        sdmmc.read_nand(0, &mut [[0; 512]]),
        Ok(()),
        "it is selected again"
    );
    sdmmc.registers().fail = Some(10);
    assert_eq!(sdmmc.nand_identification(), Err(Error));
}

#[test]
fn writes_only_inside_the_partition() {
    let mut model = Model::new();
    model.devices[NAND].sectors.insert(0, usual_header());
    let mut sdmmc = started(model);
    let partition = sdmmc.ctr_partition().unwrap();
    assert_eq!(partition.sectors(), 0x5280..0x5280 + 100);

    let data = [content(4), content(5)];
    assert_eq!(sdmmc.write_ctr_partition(&partition, 0, &data[..1]), Ok(()));
    assert_eq!(sdmmc.write_ctr_partition(&partition, 98, &data), Ok(()));
    sdmmc.registers().commands.clear();
    for first in [
        99,
        100,
        0x5280,
        u32::MAX - 0x5280 + 1,
        u32::MAX - 1,
        u32::MAX,
    ] {
        assert_eq!(
            sdmmc.write_ctr_partition(&partition, first, &data),
            Err(Error)
        );
    }
    let model = sdmmc.registers();
    assert!(model.commands.is_empty());
    let written: Vec<_> = model.devices[NAND].sectors.keys().copied().collect();
    assert_eq!(written, [0, 0x5280, 0x5280 + 98, 0x5280 + 99]);
}

#[test]
fn finds_the_partition() {
    assert_eq!(find_ctr_partition(&usual_header()), Some(0x5280..0x52E4));
    let mut other = usual_header();
    other[0x100] = 0;
    assert_eq!(find_ctr_partition(&other), None);
    for (partitions, expected) in [
        (&[(1, 1, 1)][..], None),
        (&[(1, 1, 1), (3, 2, 2)], None),
        (&[(1, 1, 1), (1, 7, 2)], Some(7..9)),
        (&[(1, 1, 1), (1, 0, 2)], None),
        (&[(1, 1, 1), (1, 5, 0)], None),
        (&[(1, 1, 1), (1, u32::MAX, 2)], None),
        (
            &[
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
                (1, 3, 4),
            ],
            Some(3..7),
        ),
    ] {
        assert_eq!(find_ctr_partition(&header(partitions)), expected);
        assert_eq!(
            CtrPartition::from_header(&header(partitions)).map(|p| p.sectors()),
            expected
        );
    }
}
