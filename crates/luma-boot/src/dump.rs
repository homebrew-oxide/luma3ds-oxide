// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! What the screens show about a crash dump.

use core::fmt;

use luma_abi::crash::DumpHeader;

const CPSR: usize = 16;
/// Set in the CPSR while the processor runs Thumb code.
const THUMB: u32 = 1 << 5;

const REGISTER_NAMES: [&str; 18] = [
    "R0", "R1", "R2", "R3", "R4", "R5", "R6", "R7", "R8", "R9", "R10", "R11", "R12", "SP", "LR",
    "PC", "CPSR", "FPEXC",
];

/// Lines of the bottom screen that show the stack, with [`STACK_COLUMNS`] bytes each.
const STACK_LINES: usize = 19;
const STACK_COLUMNS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    White,
    Red,
    Yellow,
}

/// Text at a place on a screen, counted in characters from the margin.
#[derive(Clone, Copy, Debug)]
pub struct Line<'a> {
    pub screen: Screen,
    pub column: u32,
    pub row: u32,
    pub color: Color,
    pub text: fmt::Arguments<'a>,
}

/// A crash dump in memory.
#[doc(alias = "detectAndProcessExceptionDumps")]
#[derive(Clone, Copy, Debug)]
pub struct Dump<'a> {
    header: DumpHeader,
    bytes: &'a [u8],
    registers: &'a [u8],
    code: &'a [u8],
    stack: &'a [u8],
    additional: &'a [u8],
}

impl<'a> Dump<'a> {
    /// `None` if there is no dump at the start of `memory`.
    pub fn parse(memory: &'a [u8]) -> Option<Self> {
        let (header, rest) = memory.split_at_checked(size_of::<DumpHeader>())?;
        let header: DumpHeader = bytemuck::pod_read_unaligned(header);
        if header.magic != DumpHeader::MAGIC || !matches!(header.processor, 9 | 11) {
            return None;
        }
        let split = |bytes: &'a [u8], size: u32| bytes.split_at_checked(size as usize);
        let (registers, rest) = split(rest, header.register_dump_size)?;
        let (code, rest) = split(rest, header.code_dump_size)?;
        let (stack, rest) = split(rest, header.stack_dump_size)?;
        let (additional, _) = split(rest, header.additional_data_size)?;
        Some(Self {
            header,
            bytes: memory.get(..header.total_size as usize)?,
            registers,
            code,
            stack,
            additional,
        })
    }

    /// Everything that belongs into the file.
    pub const fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// 9 or 11.
    pub const fn processor(&self) -> u16 {
        self.header.processor
    }

    fn register(&self, index: usize) -> u32 {
        self.registers
            .get(index * 4..index * 4 + 4)
            .map_or(0, bytemuck::pod_read_unaligned)
    }

    fn is_arm11(&self) -> bool {
        self.header.processor == 11
    }

    /// Passes all lines to `draw` and returns the last row of the top screen that they use.
    pub fn describe(&self, draw: &mut impl FnMut(Line<'_>)) -> u32 {
        let mut page = Page { draw, row: 0 };
        page.text(Color::Red, 0, format_args!("An exception occurred"));
        page.row = 2;
        if self.is_arm11() {
            let core = self.header.core;
            page.white(0, format_args!("Processor:       Arm11 (core {core})"));
        } else {
            page.white(0, format_args!("Processor:       Arm9"));
        }
        page.row += 1;
        let (name, note) = (self.exception_name(), self.note());
        page.white(0, format_args!("Exception type:  {name}{note}"));
        if let Some(status) = self.fault_status() {
            page.row += 1;
            page.white(0, format_args!("Fault status:    {status}"));
        }
        if !self.additional.is_empty() {
            page.row += 1;
            self.describe_additional(&mut page);
        }
        page.row += 1;

        for index in (0..17).step_by(2) {
            page.row += 1;
            self.describe_register(&mut page, 0, index, index);
            if index < CPSR {
                self.describe_register(&mut page, 22, index + 1, index + 1);
            } else if self.is_arm11() {
                self.describe_register(&mut page, 22, index + 1, 20);
            }
        }
        if self.is_arm11() && self.header.exception == 3 {
            page.row += 1;
            let access = if self.register(17) & 1 << 11 != 0 {
                "Write"
            } else {
                "Read"
            };
            let address = self.register(19);
            page.white(
                0,
                format_args!("FAR    {address:08X}       Access type: {access}"),
            );
        }
        page.row += 1;
        if self.header.exception == 3 && matches!(self.register(CPSR) & 0xF, 7 | 11) {
            page.row += 1;
            page.text(
                Color::Yellow,
                0,
                format_args!("Incorrect dump: failed to dump code and/or stack"),
            );
            page.row += 1;
        }
        let last_row = page.row;
        self.describe_stack(draw);
        last_row
    }

    fn exception_name(&self) -> &'static str {
        match self.header.exception {
            0 => "FIQ",
            1 => "undefined instruction",
            2 => "prefetch abort",
            3 => "data abort",
            _ => "unknown",
        }
    }

    /// Breakpoints and `svcBreak` stop with a prefetch abort. The last instruction tells them apart.
    fn note(&self) -> &'static str {
        if self.header.exception != 2 {
            return "";
        }
        if self.register(CPSR) & THUMB == 0 {
            match self.code.last_chunk().copied().map(u32::from_le_bytes) {
                Some(0xE12F_FF7E) => " (kernel panic)",
                Some(0xEF00_003C) => " (svcBreak)",
                _ => "",
            }
        } else {
            match self.code.last_chunk().copied().map(u16::from_le_bytes) {
                // This is `svcBreak` too, but the screen has always shown it like this.
                Some(0xDF3C) => " (kernel panic)",
                _ => "",
            }
        }
    }

    fn fault_status(&self) -> Option<&'static str> {
        let status = match self.header.exception {
            _ if !self.is_arm11() => return None,
            0 | 1 => return None,
            2 => self.register(18),
            _ => self.register(17),
        };
        Some(match status & 0xF {
            0b0001 => "Alignment",
            0b0010 => "Debug event",
            0b0011 => "Access bit - Section",
            0b0100 => "Instr.cache maintenance op.",
            0b0101 => "Translation - Section",
            0b0110 => "Access bit - Page",
            0b0111 => "Translation - Page",
            0b1000 => "Precise External Abort",
            0b1001 => "Domain - Section",
            0b1011 => "Domain - Page",
            0b1100 => "Ext.Abort on translation - Lv1",
            0b1101 => "Permission - Section",
            0b1110 => "Ext.Abort on translation - Lv2",
            0b1111 => "Permission - Page",
            _ => return None,
        })
    }

    fn describe_additional(&self, page: &mut Page<'_, impl FnMut(Line<'_>)>) {
        if self.is_arm11() {
            let word = |offset| {
                let bytes: Option<&[u8]> = self.additional.get(offset..offset + 8);
                bytes.map_or([0; 8], bytemuck::pod_read_unaligned)
            };
            let name = Name(word(0));
            let title = u64::from_le_bytes(word(8));
            page.white(0, format_args!("Current process: {name} ({title:016X})"));
        } else {
            let size = self.additional.len();
            let offset =
                size_of::<DumpHeader>() + self.registers.len() + self.code.len() + self.stack.len();
            page.white(
                0,
                format_args!("Arm9 memory dump at offset {offset:X} size {size:X}"),
            );
        }
    }

    fn describe_register(
        &self,
        page: &mut Page<'_, impl FnMut(Line<'_>)>,
        column: u32,
        name: usize,
        index: usize,
    ) {
        let (name, value) = (REGISTER_NAMES[name], self.register(index));
        page.white(column, format_args!("{name:<7}{value:08X}"));
    }

    fn describe_stack(&self, draw: &mut impl FnMut(Line<'_>)) {
        let mut white = |column, row, text: fmt::Arguments<'_>| {
            draw(Line {
                screen: Screen::Bottom,
                column,
                row,
                color: Color::White,
                text,
            });
        };
        white(0, 0, format_args!("Stack dump:"));
        let address = self.register(13);
        let lines = self.stack.chunks(STACK_COLUMNS).take(STACK_LINES);
        for ((line, bytes), row) in lines.enumerate().zip(2..) {
            let address = address.wrapping_add((line * STACK_COLUMNS) as u32);
            white(0, row, format_args!("{address:08X}:"));
            for (byte, column) in bytes.iter().zip((10..).step_by(3)) {
                white(column, row, format_args!("{byte:02X}"));
            }
        }
    }
}

/// The top screen with the row that is written next.
struct Page<'a, D> {
    draw: &'a mut D,
    row: u32,
}

impl<D: FnMut(Line<'_>)> Page<'_, D> {
    fn text(&mut self, color: Color, column: u32, text: fmt::Arguments<'_>) {
        (self.draw)(Line {
            screen: Screen::Top,
            column,
            row: self.row,
            color,
            text,
        });
    }

    fn white(&mut self, column: u32, text: fmt::Arguments<'_>) {
        self.text(Color::White, column, text);
    }
}

/// Name of a process, with zero bytes at the end.
struct Name([u8; 8]);

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = self.0.iter().take_while(|&&byte| byte != 0);
        bytes
            .map(|&byte| char::from(byte))
            .try_for_each(|character| {
                use fmt::Write;
                f.write_char(character)
            })
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::{String, ToString};
    use std::vec::Vec;

    use super::*;

    fn dump(exception: u32, cpsr: u32, code: &[u8]) -> Vec<u8> {
        let mut registers = [0u32; 23];
        registers[13] = 0x0800_1000;
        registers[CPSR] = cpsr;
        registers[17] = 0x805;
        registers[19] = 0x1234;
        let stack = [0xAB; 9];
        let process = *b"menu\0\0\0\0\x02\x81\0\0\x30\0\x04\0";
        let header = DumpHeader {
            magic: DumpHeader::MAGIC,
            version_minor: DumpHeader::VERSION_MINOR,
            version_major: DumpHeader::VERSION_MAJOR,
            processor: 11,
            core: 1,
            exception,
            total_size: (40 + 92 + code.len() + 9 + 16) as u32,
            register_dump_size: 92,
            code_dump_size: code.len() as u32,
            stack_dump_size: 9,
            additional_data_size: 16,
        };
        let mut bytes = bytemuck::bytes_of(&header).to_vec();
        bytes.extend_from_slice(bytemuck::cast_slice(&registers));
        for part in [code, &stack, &process] {
            bytes.extend_from_slice(part);
        }
        bytes
    }

    fn lines(bytes: &[u8]) -> Vec<(u32, u32, String)> {
        let mut lines = Vec::new();
        let dump = Dump::parse(bytes).unwrap();
        dump.describe(&mut |line| lines.push((line.column, line.row, line.text.to_string())));
        lines
    }

    #[test]
    fn describes_a_data_abort() {
        let lines = lines(&dump(3, 0x10, &[]));
        let has = |column, row, text: &str| {
            assert!(
                lines.contains(&(column, row, text.into())),
                "{text}: {lines:?}"
            );
        };
        has(0, 2, "Processor:       Arm11 (core 1)");
        has(0, 3, "Exception type:  data abort");
        has(0, 4, "Fault status:    Translation - Section");
        has(0, 5, "Current process: menu (0004003000008102)");
        has(22, 13, "SP     08001000");
        has(0, 16, "FAR    00001234       Access type: Write");
        has(0, 3, "08001008:");
        has(10, 3, "AB");
    }

    #[test]
    fn names_breakpoints() {
        let name = |cpsr, code: &[u8]| lines(&dump(2, cpsr, code))[2].2.clone();
        let panic = 0xE12F_FF7E_u32.to_le_bytes();
        assert_eq!(
            name(0x13, &panic),
            "Exception type:  prefetch abort (kernel panic)"
        );
        let svc_break = 0xEF00_003C_u32.to_le_bytes();
        assert_eq!(
            name(0x10, &svc_break),
            "Exception type:  prefetch abort (svcBreak)"
        );
        assert_eq!(name(0x10, &[]), "Exception type:  prefetch abort");
    }

    #[test]
    fn refuses_what_is_no_dump() {
        let good = dump(0, 0, &[]);
        assert_eq!(Dump::parse(&good).unwrap().bytes(), good);
        assert!(Dump::parse(&good[..good.len() - 1]).is_none());
        assert!(Dump::parse(&good[..8]).is_none());
        let mut bad = good.clone();
        bad[4] = 0;
        assert!(Dump::parse(&bad).is_none());
        let mut bad = good;
        bad[0x1C..0x20].fill(0xFF);
        assert!(Dump::parse(&bad).is_none());
    }
}
