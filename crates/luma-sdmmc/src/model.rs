// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Software that behaves like the controller with an SD card and a NAND, as far as the driver uses
//! them.
//!
//! It panics if the driver sends a command that the device does not take in its state.

extern crate alloc;

use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

use crate::{Register, Registers, Sector};

const ANSWERED: u16 = 1 << 0;
const DATA_END: u16 = 1 << 2;
const INSERTED: u16 = 1 << 5;
const WRITABLE: u16 = 1 << 7;
const COMMAND_TIMEOUT: u16 = 1 << 6;
const BUSY: u16 = 1 << 14;
const FIFO_FULL: u16 = 1 << 8;
const FIFO_NOT_EMPTY: u16 = 1 << 9;

/// Index of the devices.
pub const SD: usize = 0;
pub const NAND: usize = 1;
/// Size of the NAND of an old 3DS.
pub const NAND_SECTORS: u32 = 0x1D_7800;

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Idle,
    Ready,
    Identified,
    Standby,
    Transfer,
}

#[derive(Debug)]
pub struct Device {
    state: State,
    pub present: bool,
    /// Whether the card knows sectors and the command that asks for them.
    pub high_capacity: bool,
    address: u16,
    pub specific_data: [u32; 4],
    /// Requests for the operating conditions until the device is ready.
    starts_after: u32,
    /// Sectors with content, all others are zero.
    pub sectors: BTreeMap<u32, Sector>,
}

#[derive(Debug)]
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

/// The controller.
#[derive(Debug)]
pub struct SdmmcModel {
    registers: [u16; 0x85],
    pub devices: [Device; 2],
    transfer: Transfer,
    application: bool,
    /// Reads of the status until the controller is done with a command.
    busy: u32,
    /// A command that no device answers.
    pub fail: Option<u16>,
    /// Device, number and argument of all commands.
    pub commands: Vec<(usize, u16, u32)>,
    pub waits: Vec<u32>,
    pub power: Vec<u32>,
    /// The switch of the SD card.
    pub writable: bool,
}

impl Default for SdmmcModel {
    fn default() -> Self {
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
            writable: true,
        }
    }
}

impl SdmmcModel {
    pub fn get(&mut self, register: Register) -> &mut u16 {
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
        let application = core::mem::take(&mut self.application);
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

impl Registers for SdmmcModel {
    fn read(&mut self, register: Register) -> u16 {
        if register == Register::Status1 && self.busy > 0 {
            self.busy -= 1;
            return BUSY;
        }
        let card = match (self.devices[SD].present, self.writable) {
            (true, true) => INSERTED | WRITABLE,
            (true, false) => INSERTED,
            (false, _) => 0,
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
pub fn nand_specific_data() -> [u32; 4] {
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
