// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Registers of the threads.

use ctru_sys::svc::ThreadContextFlags;

use crate::Errno;
use crate::context::Session;
use crate::packet::{Packet, Reply};
use crate::platform::{Platform, Registers};
use crate::request::Request;

const REGISTER_BYTES: usize = size_of::<Registers>();
pub(crate) const NO_REGISTERS: Registers = [0; _];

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

/// Writes the registers as stop replies have them, with a number for each.
pub(crate) fn push_numbered<'a>(
    mut packet: &'a mut Packet,
    registers: &Registers,
) -> &'a mut Packet {
    let mut words = &registers[..];
    for number in 0..=0x2b {
        let size = match number {
            0x10..=0x18 => continue,
            0x1a..=0x29 => 2,
            _ => 1,
        };
        let register;
        (register, words) = words.split_at(size);
        packet = packet.format(format_args!("{number:x}:"));
        packet = push_words(packet, register).push(b";");
    }
    packet
}

fn push_words<'a>(mut packet: &'a mut Packet, words: &[u32]) -> &'a mut Packet {
    for word in words {
        packet = packet.push_hex(&word.to_le_bytes());
    }
    packet
}

/// Takes registers from their bytes.
fn set_words(words: &mut [u32], bytes: &[u8]) {
    for (word, bytes) in words.iter_mut().zip(bytes.as_chunks().0) {
        *word = u32::from_le_bytes(*bytes);
    }
}

impl<P: Platform> Session<'_, P> {
    #[inline(never)]
    pub fn read_thread(
        &self,
        thread: u32,
        flags: ThreadContextFlags,
        registers: &mut Registers,
    ) -> Reply {
        self.debug()
            .and_then(|debug| {
                self.platform
                    .thread_registers(debug, thread, flags, registers)
            })
            .map_err(|_| Errno::NotPermitted)
    }

    #[inline(never)]
    pub fn write_thread(
        &self,
        thread: u32,
        flags: ThreadContextFlags,
        registers: &Registers,
    ) -> Reply {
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
        let mut registers = NO_REGISTERS;
        self.read_thread(thread, ThreadContextFlags::ALL, &mut registers)?;
        push_words(self.packet.start(), &registers);
        self.send_packet()
    }

    /// `G` sets all registers.
    #[doc(alias = "GDB_HandleWriteRegisters")]
    pub fn write_registers(&mut self, request: Request<'_>) -> Reply {
        let thread = self.select_thread();
        let mut bytes = [0; REGISTER_BYTES];
        if request.decode_hex(&mut bytes) != REGISTER_BYTES {
            return Err(Errno::NotPermitted);
        }
        let mut registers = NO_REGISTERS;
        set_words(&mut registers, &bytes);
        self.write_thread(thread, ThreadContextFlags::ALL, &registers)?;
        self.reply_ok()
    }

    /// `p` asks for one register.
    #[doc(alias = "GDB_HandleReadRegister")]
    pub fn read_register(&mut self, request: Request<'_>) -> Reply {
        let thread = self.select_thread();
        let ([number], _) = request.hex(b"\0")?;
        let Location { flags, index, size } = Location::of(number).ok_or(Errno::Invalid)?;
        let mut registers = NO_REGISTERS;
        self.read_thread(thread, flags, &mut registers)?;
        push_words(self.packet.start(), &registers[index..][..size]);
        self.send_packet()
    }

    /// `P` sets one register.
    #[doc(alias = "GDB_HandleWriteRegister")]
    pub fn write_register(&mut self, request: Request<'_>) -> Reply {
        let thread = self.select_thread();
        let ([number], rest) = request.hex(b"=")?;
        if rest.at(0) != b'=' {
            return Err(Errno::Malformed);
        }
        let value = rest.skip(1);
        let Location { flags, index, size } = Location::of(number).ok_or(Errno::Invalid)?;
        let mut bytes = [0; 8];
        let bytes = &mut bytes[..4 * size];
        if value.decode_hex(bytes) != bytes.len() || value.at(2 * bytes.len()) != 0 {
            return Err(Errno::Invalid);
        }
        let mut registers = NO_REGISTERS;
        self.read_thread(thread, flags, &mut registers)?;
        set_words(&mut registers[index..], bytes);
        self.write_thread(thread, flags, &registers)?;
        self.reply_ok()
    }
}
