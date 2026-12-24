// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Registers of the threads.

use ctru_sys::svc::ThreadContextFlags;

use crate::Errno;
use crate::context::Session;
use crate::packet::Reply;
use crate::platform::{Platform, Registers};
use crate::request::Request;

const REGISTER_BYTES: usize = size_of::<Registers>();

/// Indices of single registers in [`Registers`].
pub(crate) const R0: usize = 0;
pub(crate) const R12: usize = 12;
pub(crate) const PC: usize = 15;
pub(crate) const CPSR: usize = 16;
const D0: usize = 17;
const FPSCR: usize = 49;

/// The bit in CPSR of threads that execute Thumb instructions.
pub(crate) const IS_THUMB: u32 = 1 << 5;

/// Where a register is.
struct Location {
    flags: ThreadContextFlags,
    index: usize,
    /// In words.
    size: usize,
}

impl Location {
    /// Finds a register by the number that the client uses for it.
    #[doc(alias = "GDB_ConvertRegisterNumber")]
    fn of(number: u32) -> Option<Self> {
        let number = number as usize;
        let (flags, index, size) = match number {
            0..=12 => (ThreadContextFlags::CPU_GPRS, number, 1),
            13..=15 => (ThreadContextFlags::CPU_SPRS, number, 1),
            25 => (ThreadContextFlags::CPU_SPRS, CPSR, 1),
            26..=41 => (ThreadContextFlags::FPU_GPRS, D0 + 2 * (number - 26), 2),
            42..=43 => (ThreadContextFlags::FPU_SPRS, FPSCR + number - 42, 1),
            _ => return None,
        };
        Some(Self { flags, index, size })
    }
}

/// The registers as they are in memory, with the numbers that stop replies have for them.
pub(crate) fn numbered(registers: &Registers) -> impl Iterator<Item = (usize, [u8; 8], usize)> {
    let numbers = (0..=15).chain([0x19]).chain(0x1a..=0x2b);
    numbers.scan(0, |index, number| {
        let size = if (0x1a..=0x29).contains(&number) {
            2
        } else {
            1
        };
        let words = &registers[*index..][..size];
        *index += size;
        let mut bytes = [0; 8];
        for (bytes, word) in bytes.as_chunks_mut().0.iter_mut().zip(words) {
            *bytes = word.to_le_bytes();
        }
        Some((number, bytes, 4 * size))
    })
}

impl<P: Platform> Session<'_, P> {
    pub fn registers(&self, thread: u32, flags: ThreadContextFlags) -> Result<Registers, Errno> {
        self.debug()
            .and_then(|debug| self.platform.thread_registers(debug, thread, flags))
            .map_err(|_| Errno::NotPermitted)
    }

    pub fn set_registers(
        &self,
        thread: u32,
        registers: &Registers,
        flags: ThreadContextFlags,
    ) -> Result<(), Errno> {
        self.debug()
            .and_then(|debug| {
                self.platform
                    .set_thread_registers(debug, thread, registers, flags)
            })
            .map_err(|_| Errno::NotPermitted)
    }

    /// `g` asks for all registers.
    #[doc(alias = "GDB_HandleReadRegisters")]
    pub fn read_registers(&mut self) -> Reply {
        let thread = self.select_thread();
        match self.registers(thread, ThreadContextFlags::ALL) {
            Ok(registers) => self.reply_with(|packet| {
                let mut words = registers.iter();
                words.try_for_each(|word| packet.push_hex(&word.to_le_bytes()))
            }),
            Err(error) => self.reply_error(error),
        }
    }

    /// `G` sets all registers.
    #[doc(alias = "GDB_HandleWriteRegisters")]
    pub fn write_registers(&mut self, request: Request<'_>) -> Reply {
        let thread = self.select_thread();
        let mut bytes = [0; REGISTER_BYTES];
        if request.decode_hex(&mut bytes) != REGISTER_BYTES {
            return self.reply_error(Errno::NotPermitted);
        }
        let mut registers: Registers = [0; _];
        for (register, bytes) in registers.iter_mut().zip(bytes.as_chunks().0) {
            *register = u32::from_le_bytes(*bytes);
        }
        let result = self.set_registers(thread, &registers, ThreadContextFlags::ALL);
        self.reply_result(result)
    }

    /// `p` asks for one register.
    #[doc(alias = "GDB_HandleReadRegister")]
    pub fn read_register(&mut self, request: Request<'_>) -> Reply {
        let thread = self.select_thread();
        let Some(([number], _)) = request.hex(0) else {
            return self.reply_error(Errno::Malformed);
        };
        let Some(Location { flags, index, size }) = Location::of(number) else {
            return self.reply_error(Errno::Invalid);
        };
        match self.registers(thread, flags) {
            Ok(registers) => self.reply_with(|packet| {
                let mut words = registers[index..][..size].iter();
                words.try_for_each(|word| packet.push_hex(&word.to_le_bytes()))
            }),
            Err(error) => self.reply_error(error),
        }
    }

    /// `P` sets one register.
    #[doc(alias = "GDB_HandleWriteRegister")]
    pub fn write_register(&mut self, request: Request<'_>) -> Reply {
        let thread = self.select_thread();
        let result = match request.hex(b'=') {
            Some(([number], rest)) if rest.at(0) == b'=' => {
                self.set_register(thread, number, rest.skip(1))
            }
            _ => Err(Errno::Malformed),
        };
        self.reply_result(result)
    }

    fn set_register(&self, thread: u32, number: u32, value: Request<'_>) -> Result<(), Errno> {
        let Location { flags, index, size } = Location::of(number).ok_or(Errno::Invalid)?;
        let mut bytes = [0; 8];
        let bytes = &mut bytes[..4 * size];
        if value.decode_hex(bytes) != bytes.len() || value.at(2 * bytes.len()) != 0 {
            return Err(Errno::Invalid);
        }
        let mut registers = self.registers(thread, flags)?;
        for (register, bytes) in registers[index..].iter_mut().zip(bytes.as_chunks().0) {
            *register = u32::from_le_bytes(*bytes);
        }
        self.set_registers(thread, &registers, flags)
    }
}
