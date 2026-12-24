// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Writes the crash dump.

use core::ptr;

use luma_abi::crash::DumpHeader;

/// r0 to pc, then the CPSR.
pub const REGISTER_COUNT: usize = 17;
const SP: usize = 13;
const PC: usize = 15;
const CPSR: usize = 16;
/// Set in the CPSR while the processor runs Thumb code.
const THUMB: u32 = 1 << 5;
const CODE_SIZE: u32 = 48;

/// Copies bytes until one cannot be read. Returns how many it copied.
pub type Copy = unsafe extern "C" fn(*mut u8, *const u8, u32) -> u32;

/// Writes the dump to `memory`, from the registers that the handlers saved. Only calls `copy`,
/// because the rest of the program is gone.
///
/// # Safety
///
/// `memory` must have room for the dump, which is as large as the memory of the ARM9 and two pages.
/// `copy` must be safe for any source.
#[inline(always)]
pub unsafe fn write(
    memory: *mut u8,
    registers: &mut [u32; REGISTER_COUNT],
    exception: u32,
    copy: Copy,
) {
    let is_thumb = registers[CPSR] & THUMB != 0;
    // How far the processor was ahead of the instruction.
    registers[PC] = registers[PC].wrapping_sub(match exception {
        1 if is_thumb => 2,
        0..3 => 4,
        _ => 8,
    });
    let instruction_size = if is_thumb { 2 } else { 4 };
    let code = registers[PC]
        .wrapping_add(instruction_size)
        .wrapping_sub(CODE_SIZE);
    let source = |address: u32| ptr::with_exposed_provenance::<u8>(address as usize);

    // SAFETY: the parts follow each other in `memory`, which has room for all of them.
    unsafe {
        let mut end = memory.add(size_of::<DumpHeader>());
        let register_size = copy(end, registers.as_ptr().cast(), 4 * REGISTER_COUNT as u32);
        end = end.add(register_size as usize);

        let code_size = if code % instruction_size == 0 {
            copy(end, source(code), CODE_SIZE)
        } else {
            0
        };
        end = end.add(code_size as usize);
        // These breakpoints ask for the whole memory.
        let wants_memory = if is_thumb {
            code_size >= 2 && end.sub(2).cast::<u16>().read_unaligned() == 0xBEFD
        } else {
            code_size >= 4 && end.sub(4).cast::<u32>().read_unaligned() == 0xE12F_FF7D
        };

        // To the end of the page, because the size of the stack is not known.
        let sp = registers[SP];
        let stack_size = copy(end, source(sp), 0x1000 - sp % 0x1000);
        end = end.add(stack_size as usize);

        let additional_size = if wants_memory {
            // The New 3DS has more memory if this bit is set. The register does not exist on the
            // Old 3DS.
            let mut control = 0u8;
            copy(&raw mut control, source(0x1000_0200), 1);
            let size = if control & 1 != 0 {
                0x18_0000
            } else {
                0x10_0000
            };
            copy(end, source(0x0800_0000), size)
        } else {
            0
        };

        let header = memory.cast::<DumpHeader>();
        (&raw mut (*header).magic[0]).write_volatile(DumpHeader::MAGIC[0]);
        (&raw mut (*header).magic[1]).write_volatile(DumpHeader::MAGIC[1]);
        (&raw mut (*header).version_minor).write_volatile(DumpHeader::VERSION_MINOR);
        (&raw mut (*header).version_major).write_volatile(DumpHeader::VERSION_MAJOR);
        (&raw mut (*header).processor).write_volatile(9);
        (&raw mut (*header).core).write_volatile(0);
        (&raw mut (*header).exception).write_volatile(exception);
        (&raw mut (*header).total_size).write_volatile(
            size_of::<DumpHeader>() as u32
                + register_size
                + code_size
                + stack_size
                + additional_size,
        );
        (&raw mut (*header).register_dump_size).write_volatile(register_size);
        (&raw mut (*header).code_dump_size).write_volatile(code_size);
        (&raw mut (*header).stack_dump_size).write_volatile(stack_size);
        (&raw mut (*header).additional_data_size).write_volatile(additional_size);
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    /// Everything at 0x1000 to 0x1FFF is readable and holds the low byte of its address.
    unsafe extern "C" fn copy(target: *mut u8, source: *const u8, size: u32) -> u32 {
        for offset in 0..size as usize {
            let value = match source.addr() + offset {
                0x1000_0200 => 1,
                0x0800_0000..0x0818_0000 => 0x99,
                address @ 0x1000..0x2000 => address as u8,
                address @ 0..0x1_0000_0000 => {
                    assert!(address < 0x1000 || address == 0x2000);
                    return offset as u32;
                }
                // SAFETY: a real address, which the function under test passes.
                _ => unsafe { source.add(offset).read() },
            };
            // SAFETY: the buffer of `run` is large enough.
            unsafe { target.add(offset).write(value) };
        }
        size
    }

    fn run(pc: u32, sp: u32, cpsr: u32, exception: u32) -> (DumpHeader, Vec<u8>) {
        let mut registers = [7; REGISTER_COUNT];
        (registers[SP], registers[PC], registers[CPSR]) = (sp, pc, cpsr);
        let mut memory = std::vec![0u32; 0x20_0000 / 4];
        // SAFETY: the buffer is larger than the largest dump and `copy` checks its source.
        unsafe { write(memory.as_mut_ptr().cast(), &mut registers, exception, copy) };
        let bytes: &[u8] = bytemuck::cast_slice(&memory);
        let header: DumpHeader = bytemuck::pod_read_unaligned(&bytes[..0x28]);
        (header, bytes[0x28..header.total_size as usize].to_vec())
    }

    #[test]
    fn dumps_registers_code_and_stack() {
        let (header, data) = run(0x1108, 0x1FF0, 0x1F, 3);
        assert_eq!(header.magic, DumpHeader::MAGIC);
        assert_eq!((header.version_major, header.version_minor), (1, 3));
        assert_eq!((header.processor, header.core, header.exception), (9, 0, 3));
        assert_eq!(header.register_dump_size, 68);
        assert_eq!((header.code_dump_size, header.stack_dump_size), (48, 0x10));
        assert_eq!(header.additional_data_size, 0);
        assert_eq!(data.len(), 68 + 48 + 0x10);
        assert_eq!(data[60..64], 0x1100_u32.to_le_bytes());
        // The code ends with the instruction that failed.
        assert_eq!((data[68], data[68 + 47]), (0xD4, 0x03));
        assert_eq!(data[68 + 48..][..2], [0xF0, 0xF1]);
    }

    #[test]
    fn leaves_out_what_cannot_be_read() {
        let (header, _) = run(0x5, 0x2000, 0x1F, 2);
        assert_eq!((header.code_dump_size, header.stack_dump_size), (0, 0));
        // The first half of the code is not mapped, so there is nothing to start from.
        let (header, _) = run(0x1014, 0x2000, 0x1F, 2);
        assert_eq!(header.code_dump_size, 0);
    }

    #[test]
    fn program_counter_depends_on_the_state() {
        let pc = |cpsr, exception| {
            let (_, data) = run(0x1100, 0x1000, cpsr, exception);
            u32::from_le_bytes(data[60..64].try_into().unwrap())
        };
        assert_eq!(pc(0x1F, 1), 0x10FC);
        assert_eq!(pc(0x3F, 1), 0x10FE);
        assert_eq!(pc(0x3F, 2), 0x10FC);
        assert_eq!(pc(0x3F, 3), 0x10F8);
    }
}
