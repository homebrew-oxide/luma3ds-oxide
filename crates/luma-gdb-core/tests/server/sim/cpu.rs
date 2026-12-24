// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
//! Executes the ARM instructions that the programs of the tests are made of.

use luma_gdb_core::Registers;

use super::process::Memory;

const SP: usize = 13;
const LR: usize = 14;
const PC: usize = 15;
const CPSR: usize = 16;

const NEGATIVE: u32 = 1 << 31;
const ZERO: u32 = 1 << 30;
const CARRY: u32 = 1 << 29;
const OVERFLOW: u32 = 1 << 28;

/// Why a thread does not go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trap {
    /// The program counter is already behind the instruction.
    Syscall(u32),
    Undefined,
    NoInstruction,
    NoData(u32),
}

/// Executes one instruction. Nothing changes if that is not possible.
pub fn step(registers: &mut Registers, memory: &mut Memory) -> Result<(), Trap> {
    let address = registers[PC];
    let instruction = memory.word(address).ok_or(Trap::NoInstruction)?;
    let mut next = *registers;
    next[PC] = address.wrapping_add(4);
    if holds(instruction >> 28, registers[CPSR]) {
        // Instructions see the address of the one after the next.
        let mut read = *registers;
        read[PC] = address.wrapping_add(8);
        execute(instruction, &read, &mut next, memory)?;
    }
    *registers = next;
    Ok(())
}

fn holds(condition: u32, flags: u32) -> bool {
    let has = |flag| flags & flag != 0;
    let is_less = has(NEGATIVE) != has(OVERFLOW);
    let result = match condition >> 1 {
        0 => has(ZERO),
        1 => has(CARRY),
        2 => has(NEGATIVE),
        3 => has(OVERFLOW),
        4 => has(CARRY) && !has(ZERO),
        5 => !is_less,
        6 => !is_less && !has(ZERO),
        _ => return true,
    };
    result == (condition & 1 == 0)
}

fn execute(
    instruction: u32,
    read: &Registers,
    next: &mut Registers,
    memory: &mut Memory,
) -> Result<(), Trap> {
    let field = |shift: u32| (instruction >> shift & 0xf) as usize;
    let bit = |shift: u32| instruction >> shift & 1 != 0;
    match instruction >> 25 & 7 {
        3 if bit(4) => return Err(Trap::Undefined),
        0 if instruction & 0x0fff_ffd0 == 0x012f_ff10 => {
            if bit(5) {
                next[LR] = next[PC];
            }
            next[PC] = read[field(0)] & !1;
        }
        0 if instruction & 0x0fc0_00f0 == 0x0000_0090 => {
            let product = read[field(0)].wrapping_mul(read[field(8)]);
            let sum = if bit(21) { read[field(12)] } else { 0 };
            next[field(16)] = product.wrapping_add(sum);
        }
        0 if bit(4) && bit(7) => {
            let offset = if bit(22) {
                instruction >> 4 & 0xf0 | instruction & 0xf
            } else {
                read[field(0)]
            };
            let (address, base) = address(instruction, read[field(16)], offset);
            match (bit(20), instruction >> 5 & 3) {
                (false, 1) => memory.store(address, &(read[field(12)] as u16).to_le_bytes())?,
                (true, 1) => next[field(12)] = u16::from_le_bytes(memory.load(address)?).into(),
                (true, 2) => next[field(12)] = i8::from_le_bytes(memory.load(address)?) as u32,
                (true, 3) => next[field(12)] = i16::from_le_bytes(memory.load(address)?) as u32,
                _ => return Err(Trap::Undefined),
            }
            if let Some(base) = base.filter(|_| !bit(20) || field(12) != field(16)) {
                next[field(16)] = base;
            }
        }
        0 | 1 => process_data(instruction, read, next)?,
        2 | 3 => {
            let offset = if bit(25) {
                shift(instruction, read).0
            } else {
                instruction & 0xfff
            };
            let (address, base) = address(instruction, read[field(16)], offset);
            if let Some(base) = base {
                next[field(16)] = base;
            }
            match (bit(20), bit(22)) {
                (true, false) => next[field(12)] = u32::from_le_bytes(memory.load(address)?),
                (true, true) => next[field(12)] = u8::from_le_bytes(memory.load(address)?).into(),
                (false, false) => memory.store(address, &read[field(12)].to_le_bytes())?,
                (false, true) => memory.store(address, &[read[field(12)] as u8])?,
            }
        }
        4 => {
            let size = 4 * (instruction as u16).count_ones();
            let base = read[field(16)];
            let end = if bit(23) {
                base.wrapping_add(size)
            } else {
                base.wrapping_sub(size)
            };
            let mut address = if bit(23) { base } else { end };
            if bit(24) == bit(23) {
                address = address.wrapping_add(4);
            }
            if bit(21) {
                next[field(16)] = end;
            }
            for register in (0..16).filter(|&register| bit(register as u32)) {
                if bit(20) {
                    next[register] = u32::from_le_bytes(memory.load(address)?);
                } else {
                    memory.store(address, &read[register].to_le_bytes())?;
                }
                address = address.wrapping_add(4);
            }
        }
        5 => {
            if bit(24) {
                next[LR] = next[PC];
            }
            let offset = (instruction << 8) as i32 >> 6;
            next[PC] = read[PC].wrapping_add_signed(offset);
        }
        7 if bit(24) => return Err(Trap::Syscall(instruction & 0xff_ffff)),
        _ => return Err(Trap::Undefined),
    }
    Ok(())
}

/// The address of an access, and the new value of its base register.
fn address(instruction: u32, base: u32, offset: u32) -> (u32, Option<u32>) {
    let bit = |shift: u32| instruction >> shift & 1 != 0;
    let moved = if bit(23) {
        base.wrapping_add(offset)
    } else {
        base.wrapping_sub(offset)
    };
    if bit(24) {
        (moved, bit(21).then_some(moved))
    } else {
        (base, Some(moved))
    }
}

/// The second operand and the carry flag that comes with it.
fn shift(instruction: u32, read: &Registers) -> (u32, bool) {
    let value = read[(instruction & 0xf) as usize];
    let is_immediate = instruction & 1 << 4 == 0;
    let amount = if is_immediate {
        instruction >> 7 & 0x1f
    } else {
        read[(instruction >> 8 & 0xf) as usize] & 0xff
    };
    let carry = read[CPSR] & CARRY != 0;
    let wide = u64::from(value);
    match (instruction >> 5 & 3, amount) {
        (0, 0) => (value, carry),
        (_, 0) if !is_immediate => (value, carry),
        (0, 1..=32) => ((wide << amount) as u32, wide << amount >> 32 & 1 != 0),
        (1, 0) => (0, value >> 31 != 0),
        (1, 1..=32) => ((wide >> amount) as u32, wide >> (amount - 1) & 1 != 0),
        (2, _) => {
            let amount = if amount == 0 { 32 } else { amount.min(32) };
            let value = i64::from(value as i32);
            ((value >> amount) as u32, value >> (amount - 1) & 1 != 0)
        }
        (3, 0) => (u32::from(carry) << 31 | value >> 1, value & 1 != 0),
        (3, _) => {
            let value = value.rotate_right(amount);
            (value, value >> 31 != 0)
        }
        _ => (0, false),
    }
}

fn process_data(instruction: u32, read: &Registers, next: &mut Registers) -> Result<(), Trap> {
    let field = |shift: u32| (instruction >> shift & 0xf) as usize;
    let sets_flags = instruction & 1 << 20 != 0;
    let (right, mut carry) = if instruction & 1 << 25 != 0 {
        let amount = 2 * (instruction >> 8 & 0xf);
        let value = (instruction & 0xff).rotate_right(amount);
        let carry = if amount == 0 {
            read[CPSR] & CARRY != 0
        } else {
            value >> 31 != 0
        };
        (value, carry)
    } else {
        shift(instruction, read)
    };
    let left = read[field(16)];
    let carry_in = u32::from(read[CPSR] & CARRY != 0);
    let mut overflow = read[CPSR] & OVERFLOW != 0;
    let mut add = |left: u32, right: u32, carry_in: u32| {
        let sum = u64::from(left) + u64::from(right) + u64::from(carry_in);
        let value = sum as u32;
        carry = sum >> 32 != 0;
        overflow = (left ^ value) & (right ^ value) >> 31 << 31 != 0;
        value
    };
    let operation = instruction >> 21 & 0xf;
    let value = match operation {
        0 | 8 => left & right,
        1 | 9 => left ^ right,
        2 | 10 => add(left, !right, 1),
        3 => add(right, !left, 1),
        4 | 11 => add(left, right, 0),
        5 => add(left, right, carry_in),
        6 => add(left, !right, carry_in),
        7 => add(right, !left, carry_in),
        12 => left | right,
        13 => right,
        14 => left & !right,
        _ => !right,
    };
    let has_result = !matches!(operation, 8..=11);
    if !has_result && !sets_flags {
        // These are other instructions, like access to the status register.
        return Err(Trap::Undefined);
    }
    if sets_flags {
        let flags = value & NEGATIVE
            | if value == 0 { ZERO } else { 0 }
            | if carry { CARRY } else { 0 }
            | if overflow { OVERFLOW } else { 0 };
        next[CPSR] = read[CPSR] & 0x0fff_ffff | flags;
    }
    if has_result {
        next[field(12)] = value;
    }
    Ok(())
}

/// A thread that starts at `entry`.
pub fn registers(entry: u32, argument: u32, stack: u32) -> Registers {
    let mut registers = [0; 51];
    registers[0] = argument;
    registers[SP] = stack;
    registers[PC] = entry & !1;
    registers[CPSR] = 0x10 | (entry & 1) << 5;
    registers
}
