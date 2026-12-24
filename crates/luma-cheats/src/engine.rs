// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH
//! Runs the codes of a cheat.
//!
//! Each code is a line with two numbers. The highest digit of the first one is the type.

use crate::list::Storage;

/// Memory that the cheats of a title share. The game does not have it.
#[doc(alias = "cheatPage")]
const SCRATCH: u32 = 0x01E8_1000;
pub(crate) const SCRATCH_SIZE: usize = 0x1000;

/// The running game and the input of the player.
pub trait Game {
    /// Fills `data` from the memory at `address`. Returns whether that worked.
    fn read(&mut self, address: u32, data: &mut [u8]) -> bool;
    /// Returns whether the memory at `address` now holds `data`.
    fn write(&mut self, address: u32, data: &[u8]) -> bool;
    /// The pressed buttons, one per bit.
    fn buttons(&mut self) -> u32;
    fn touch(&mut self) -> (u16, u16);
}

/// Random numbers for cheats.
#[derive(Clone, Copy, Debug)]
pub struct Random(u64);

impl Random {
    #[doc(alias = "Cheat_SeedRng")]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    #[doc(alias = "Cheat_GetRandomNumber")]
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(0x5D58_8B65_6C07_8965)
            .wrapping_add(0x26_9EC3);
        (self.0 >> 32) as u32
    }
}

/// A code failed: a bad address, or a type that does not exist. The cheat ends there.
struct Invalid;

type Result<T = ()> = core::result::Result<T, Invalid>;

/// What conditions compare.
#[doc(alias = "conditionalMode")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Operands {
    MemoryAndArgument,
    MemoryAndData,
    DataAndArgument,
    StorageAndArgument,
    DataAndStorage,
}

/// The line that starts a loop and how often it still runs.
#[derive(Clone, Copy)]
struct Loop {
    line: Option<usize>,
    count: u32,
}

impl Loop {
    const NONE: Self = Self {
        line: None,
        count: 0,
    };
}

/// The conditions that are open: a bit for each that says whether to skip the codes in it.
#[derive(Clone, Copy)]
struct Conditions {
    #[doc(alias = "ifStack")]
    skips: u32,
    #[doc(alias = "ifCount")]
    count: u8,
}

impl Conditions {
    const NONE: Self = Self { skips: 0, count: 0 };

    const fn is_skipping(self) -> bool {
        self.skips & 1 != 0
    }

    fn open(&mut self, is_met: bool) {
        let skips = !is_met || self.is_skipping();
        self.skips = self.skips << 1 | u32::from(skips);
        self.count = self.count.wrapping_add(1);
    }

    fn close(&mut self) {
        self.skips >>= 1;
        self.count -= 1;
    }
}

#[doc(alias = "CheatState")]
struct Machine<'a, G> {
    codes: &'a [u64],
    /// The codes and what lies behind them. Codes that write bytes may go on there.
    memory: &'a [u64],
    storage: &'a mut Storage,
    scratch: &'a mut [u8; SCRATCH_SIZE],
    game: &'a mut G,
    random: &'a mut Random,
    line: usize,
    offsets: [u32; 2],
    data: [u32; 2],
    active_offset: usize,
    active_data: usize,
    /// Whether F4 and F5 take the data as `f32`. Only the first one has an effect, for both.
    is_float_data: [bool; 2],
    /// Whether F1 to F3 take the memory as `f32`.
    is_float_memory: bool,
    operands: Operands,
    conditions: Conditions,
    repeat: Loop,
    /// The conditions that were open at the start of the loop.
    outside_loop: Conditions,
}

/// Runs the first `count` codes of `memory`. Returns whether all of them worked.
pub(crate) fn run(
    memory: &[u64],
    count: usize,
    storage: &mut Storage,
    scratch: &mut [u8; SCRATCH_SIZE],
    game: &mut impl Game,
    random: &mut Random,
) -> bool {
    let codes = &memory[..count];
    let mut machine = Machine {
        codes,
        memory,
        storage,
        scratch,
        game,
        random,
        line: 0,
        offsets: [0; 2],
        data: [0; 2],
        active_offset: 0,
        active_data: 0,
        is_float_data: [false; 2],
        is_float_memory: false,
        operands: Operands::MemoryAndArgument,
        conditions: Conditions::NONE,
        repeat: Loop::NONE,
        outside_loop: Conditions::NONE,
    };
    while let Some(&code) = codes.get(machine.line) {
        if code == 0 || machine.step((code >> 32) as u32, code as u32).is_err() {
            return false;
        }
        machine.line = machine.line.saturating_add(1);
    }
    true
}

impl<G: Game> Machine<'_, G> {
    const fn offset(&mut self) -> &mut u32 {
        &mut self.offsets[self.active_offset]
    }

    const fn data(&mut self) -> &mut u32 {
        &mut self.data[self.active_data]
    }

    fn address(&self, offset: u32) -> u32 {
        self.offsets[self.active_offset].wrapping_add(offset)
    }

    fn read<const SIZE: usize>(&mut self, offset: u32) -> Result<[u8; SIZE]> {
        let address = self.address(offset);
        let mut bytes = [0; SIZE];
        let is_read = if let Some(range) = scratch_range(address, SIZE) {
            bytes.copy_from_slice(&self.scratch[range]);
            true
        } else {
            self.game.read(address, &mut bytes)
        };
        if is_read { Ok(bytes) } else { Err(Invalid) }
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result {
        let address = self.address(offset);
        let is_written = if let Some(range) = scratch_range(address, bytes.len()) {
            self.scratch[range].copy_from_slice(bytes);
            true
        } else {
            self.game.write(address, bytes)
        };
        if is_written { Ok(()) } else { Err(Invalid) }
    }

    fn read_word(&mut self, offset: u32) -> Result<u32> {
        self.read(offset).map(u32::from_le_bytes)
    }

    fn read_half(&mut self, offset: u32) -> Result<u32> {
        self.read(offset).map(u16::from_le_bytes).map(u32::from)
    }

    fn read_byte(&mut self, offset: u32) -> Result<u32> {
        self.read::<1>(offset).map(|[byte]| byte.into())
    }

    fn step(&mut self, code: u32, argument: u32) -> Result {
        let runs = !self.conditions.is_skipping();
        let offset = code & 0x0FFF_FFFF;
        match code >> 28 {
            0x0 if runs => self.write(offset, &argument.to_le_bytes())?,
            0x1 if runs => self.write(offset, &(argument as u16).to_le_bytes())?,
            0x2 if runs => self.write(offset, &[argument as u8])?,
            0x0..=0x2 => {}
            kind @ 0x3..=0x6 => self.condition(kind - 0x3, offset, argument, None)?,
            kind @ 0x7..=0xA => {
                let ignored = argument >> 16;
                self.condition(kind - 0x7, offset, argument & 0xFFFF, Some(ignored))?;
            }
            0xB => {
                if runs {
                    *self.offset() = self.read_word(offset)?;
                }
            }
            0xC => self.start_loop(code >> 24 & 0xF, argument),
            0xD => self.step_d(code, argument)?,
            0xE => self.write_bytes(offset, argument)?,
            _ => self.step_f(code, argument)?,
        }
        Ok(())
    }

    /// Types 3 to 6 compare 32 bits, types 7 to A compare 16 bits without the `ignored` ones.
    /// Only the bits of the memory are cut to 16, the other values keep theirs.
    fn condition(
        &mut self,
        comparison: u32,
        offset: u32,
        argument: u32,
        ignored: Option<u32>,
    ) -> Result {
        let mask = !ignored.unwrap_or(0);
        let memory = match self.operands {
            Operands::MemoryAndArgument | Operands::MemoryAndData => {
                if ignored.is_some() {
                    self.read_half(offset)?
                } else {
                    self.read_word(offset)?
                }
            }
            _ => 0,
        };
        let data = *self.data();
        let storage = self.storage.values[self.storage.active as usize];
        let (left, right) = match self.operands {
            Operands::MemoryAndArgument => (memory & mask, argument),
            Operands::MemoryAndData => (memory & mask, data & mask),
            Operands::DataAndArgument => (data & mask, argument),
            Operands::StorageAndArgument => (storage & mask, argument),
            Operands::DataAndStorage => (data & mask, storage & mask),
        };
        self.conditions.open(match comparison {
            0 => left < right,
            1 => left > right,
            2 => left == right,
            _ => left != right,
        });
        Ok(())
    }

    fn start_loop(&mut self, kind: u32, argument: u32) {
        let count = match kind {
            0 => argument,
            1 => self.data[0],
            2 => self.data[1],
            _ => return,
        };
        // The original keeps the line in a signed byte. So a loop at the lines 128 to 254 ends the
        // cheat instead of going back, and one at line 255 runs once. Loops after that would never
        // end there.
        let line = match self.line {
            128..=254 => Some(usize::MAX),
            255 => None,
            line => Some(line),
        };
        self.repeat = Loop { line, count };
        self.outside_loop = self.conditions;
    }

    /// Goes back to the start of the loop or ends it. Returns whether it has ended.
    fn repeat(&mut self) -> bool {
        self.repeat.count -= 1;
        if self.repeat.count == 0 {
            self.repeat.line = None;
            return true;
        }
        if let Some(line) = self.repeat.line {
            self.line = line;
        }
        false
    }

    fn step_d(&mut self, code: u32, argument: u32) -> Result {
        let runs = !self.conditions.is_skipping();
        let selection = code & 0xF;
        // Most of these take the active data or one of both.
        let selected = match selection {
            0 => Some(self.active_data),
            1 | 2 => Some(selection as usize - 1),
            _ => None,
        };
        match code >> 24 & 0xF {
            0x0 if argument == 0 => self.end_condition(),
            0x0 if runs && argument == 1 => self.leave_loop(),
            0x0 => {}
            0x1 => {
                if self.repeat.count > 0 {
                    self.conditions = self.outside_loop;
                    self.repeat();
                }
            }
            0x2 if argument == 0 => {
                if self.repeat.count == 0 || self.repeat() {
                    *self.data() = 0;
                    *self.offset() = 0;
                    self.conditions = Conditions::NONE;
                }
            }
            0x2 if runs && argument == 1 => self.line = self.codes.len(),
            0x2 => {}
            0x3 => {
                if runs && let Some(offset) = self.offsets.get_mut(selection as usize) {
                    *offset = argument;
                }
            }
            0x4 => {
                if runs && let Some(index) = selected {
                    // With a number, the other data is added too.
                    let other = if selection == 0 {
                        0
                    } else {
                        self.data[1 - index]
                    };
                    let sum = argument.wrapping_add(other);
                    self.data[index] = self.data[index].wrapping_add(sum);
                }
            }
            0x5 => {
                if runs && let Some(index) = selected {
                    self.data[index] = argument;
                }
            }
            kind @ 0x6..=0x8 => {
                if runs && let Some(index) = selected {
                    let size = 4 >> (kind - 0x6);
                    let bytes = self.data[index].to_le_bytes();
                    self.write(argument, &bytes[..size])?;
                    *self.offset() = self.address(size as u32);
                }
            }
            kind @ 0x9..=0xB => {
                if runs && let Some(index) = selected {
                    self.data[index] = match kind {
                        0x9 => self.read_word(argument)?,
                        0xA => self.read_half(argument)?,
                        _ => self.read_byte(argument)?,
                    };
                }
            }
            0xC => {
                if runs {
                    *self.offset() = self.address(argument);
                }
            }
            0xD => {
                let is_met = argument == 0 || self.game.buttons() & argument == argument;
                self.conditions.open(is_met);
            }
            0xE => {
                let (x, y) = self.game.touch();
                let position = match selection {
                    0 => x,
                    1 => y,
                    _ => return Err(Invalid),
                };
                let range = argument & 0xFFFF..=argument >> 16;
                self.conditions.open(range.contains(&position.into()));
            }
            // These also run where codes are skipped.
            _ => match selection {
                0x0 => self.move_offset(argument),
                0x1 => self.move_data(argument),
                0x2 => self.move_storage(argument),
                0xE => self.set_data_type(argument)?,
                0xF => {
                    self.operands = match argument {
                        0 => Operands::MemoryAndArgument,
                        1 => Operands::MemoryAndData,
                        2 => Operands::DataAndArgument,
                        3 => Operands::StorageAndArgument,
                        4 => Operands::DataAndStorage,
                        _ => return Err(Invalid),
                    }
                }
                _ => return Err(Invalid),
            },
        }
        Ok(())
    }

    /// Ends the last condition. Without one in the loop, it ends the round of the loop.
    fn end_condition(&mut self) {
        let is_in_loop = self.repeat.line.is_some();
        let outside = if is_in_loop {
            self.outside_loop.count
        } else {
            0
        };
        if self.conditions.count > outside {
            self.conditions.close();
        } else if is_in_loop && self.repeat.count > 0 {
            self.repeat();
        }
    }

    /// Goes on after the end of the loop, without the first line there.
    fn leave_loop(&mut self) {
        const ENDS: [u64; 2] = [0xD100_0000_0000_0000, 0xD200_0000_0000_0000];

        self.repeat = Loop::NONE;
        let rest = self.codes.iter().skip(self.line + 1);
        let until_end = rest.take_while(|code| !ENDS.contains(code)).count();
        self.line = (self.line + 1 + until_end + 1).min(self.codes.len());
    }

    fn move_offset(&mut self, argument: u32) {
        let second = argument as usize & 1;
        if argument & 0x1_0000 != 0 {
            self.offsets[second] = self.offsets[1 - second];
        } else if argument & 0x2_0000 != 0 {
            self.data[second] = self.offsets[second];
        } else {
            self.active_offset = second;
        }
    }

    fn move_data(&mut self, argument: u32) {
        let second = argument as usize & 1;
        if argument & 0x1_0000 != 0 {
            self.data[second] = self.data[1 - second];
        } else if argument & 0x2_0000 != 0 {
            self.offsets[second] = self.data[second];
        } else {
            self.active_data = second;
        }
    }

    fn move_storage(&mut self, argument: u32) {
        let second = argument as usize & 1;
        if argument & 0x1_0000 != 0 {
            self.data[second] = self.storage.values[second];
        } else if argument & 0x2_0000 != 0 {
            self.storage.values[second] = self.data[second];
        } else {
            self.storage.active = second as u32;
        }
    }

    fn set_data_type(&mut self, argument: u32) -> Result {
        let data = *self.data();
        match argument {
            0x00 | 0x01 => {}
            0x10 => *self.data() = f32::from_bits(data) as u32,
            0x11 => *self.data() = (data as f32).to_bits(),
            _ => return Err(Invalid),
        }
        self.is_float_data[self.active_data] = argument & 1 != 0;
        Ok(())
    }

    /// Writes the bytes that the next lines hold.
    #[doc(alias = "Cheat_GetNextTypeE")]
    fn write_bytes(&mut self, offset: u32, count: u32) -> Result {
        let first = self.line + 1;
        self.line += count.div_ceil(8) as usize;
        if self.conditions.is_skipping() {
            return Ok(());
        }
        let memory = self.memory;
        for index in 0..count {
            let code = memory.get(first + index as usize / 8).ok_or(Invalid)?;
            // The first number of a line comes first.
            let bytes = code.rotate_left(32).to_le_bytes();
            self.write(offset.wrapping_add(index), &[bytes[index as usize % 8]])?;
        }
        Ok(())
    }

    fn step_f(&mut self, code: u32, argument: u32) -> Result {
        // Codes that change the program are not possible.
        if code == 0xF0F0_0000 {
            return Err(Invalid);
        }
        let runs = !self.conditions.is_skipping();
        let kind = code >> 24 & 0xF;
        match kind {
            0xD => return Err(Invalid),
            0xE => return self.search(code & 0xFFFF, argument),
            _ if !runs => {}
            0x0 => self.is_float_memory = argument & 1 != 0,
            0x1..=0x3 => {
                let offset = code & 0x00FF_FFFF;
                let value = self.read_word(offset)?;
                let value = calculate(kind, value, argument, self.is_float_memory);
                self.write(offset, &value.to_le_bytes())?;
            }
            0x4 | 0x5 => {
                let value = *self.data();
                *self.data() = calculate(kind - 2, value, argument, self.is_float_data[0]);
            }
            0x6 => *self.data() &= argument,
            0x7 => *self.data() |= argument,
            0x8 => *self.data() ^= argument,
            0x9 => *self.data() = !*self.data(),
            // The processor takes the lowest byte of the distance.
            0xA => *self.data() = self.data().checked_shl(argument & 0xFF).unwrap_or(0),
            0xB => *self.data() = self.data().checked_shr(argument & 0xFF).unwrap_or(0),
            0xC => {
                // Always the same byte.
                for _ in 0..argument {
                    let active = self.active_offset;
                    self.active_offset = 1;
                    let byte = self.read::<1>(0)?;
                    self.active_offset = 0;
                    self.write(0, &byte)?;
                    self.active_offset = active;
                }
            }
            _ => {
                let first = code & 0x00FF_FFFF;
                let number = self.random.next();
                let range = argument.wrapping_sub(first);
                let number = number.checked_rem(range).unwrap_or(0);
                *self.data() = first.wrapping_add(number);
            }
        }
        Ok(())
    }

    /// A condition that is met if the memory holds the `size` bytes of the next lines. When codes
    /// are skipped, the lines count as codes.
    fn search(&mut self, size: u32, range: u32) -> Result {
        if size > range || self.line + size as usize >= self.codes.len() {
            return Err(Invalid);
        }
        let mut is_found = false;
        if !self.conditions.is_skipping() {
            let codes = self.codes;
            let pattern: &[u8] = bytemuck::cast_slice(&codes[self.line + 1..]);
            let pattern = &pattern[..size as usize];
            self.line += size.div_ceil(8) as usize;
            for start in 0..range - size {
                is_found = true;
                for (offset, &byte) in (start..).zip(pattern) {
                    if self.read_byte(offset)? != byte.into() {
                        is_found = false;
                        break;
                    }
                }
                if is_found {
                    break;
                }
            }
        }
        self.conditions.open(is_found);
        Ok(())
    }
}

fn scratch_range(address: u32, size: usize) -> Option<core::ops::Range<usize>> {
    let start = address.checked_sub(SCRATCH)? as usize;
    let end = start.checked_add(size)?;
    (end <= SCRATCH_SIZE).then_some(start..end)
}

/// Adds (1), multiplies (2) or divides (3).
fn calculate(kind: u32, value: u32, argument: u32, is_float: bool) -> u32 {
    if is_float {
        let (value, argument) = (f32::from_bits(value), f32::from_bits(argument));
        let result = match kind {
            1 => value + argument,
            2 => value * argument,
            _ => value / argument,
        };
        return result.to_bits();
    }
    match kind {
        1 => value.wrapping_add(argument),
        2 => value.wrapping_mul(argument),
        // The result that the division of the original has for zero.
        _ => value
            .checked_div(argument)
            .unwrap_or(if value == 0 { 0 } else { u32::MAX }),
    }
}
