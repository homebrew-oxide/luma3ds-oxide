// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Details of the crash dump.

use luma_abi::crash::ExceptionType;

/// Registers in the dump: r0 to r15, CPSR, DFSR, IFSR, FAR, FPEXC, FPINST and FPINST2.
pub const REGISTER_COUNT: usize = 23;
pub const REGISTER_DUMP_SIZE: usize = 4 * REGISTER_COUNT;
/// Bytes of code, up to the instruction that failed.
pub const CODE_DUMP_SIZE: u32 = 96;

/// Bit of the CPSR that says that Thumb code runs.
pub const THUMB: u32 = 1 << 5;

/// Address of the instruction that failed, from the link register of the exception.
pub const fn faulting_address(link: u32, cpsr: u32, exception: u32) -> u32 {
    let is_thumb = cpsr & THUMB != 0;
    let distance = if exception >= ExceptionType::DataAbort as u32 {
        8
    } else if is_thumb && exception == ExceptionType::UndefinedInstruction as u32 {
        2
    } else {
        4
    };
    link.wrapping_sub(distance)
}

/// Where the dump of the code starts, if `address` is aligned for its instruction set. A Thumb
/// instruction counts as two bytes, so half of a long one can be missing.
pub const fn code_dump_start(address: u32, cpsr: u32) -> Option<u32> {
    let size = if cpsr & THUMB != 0 { 2 } else { 4 };
    let start = address.wrapping_add(size).wrapping_sub(CODE_DUMP_SIZE);
    if start & (size - 1) == 0 {
        Some(start)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_instruction() {
        assert_eq!(faulting_address(0x100, 0x10, 1), 0xFC);
        assert_eq!(faulting_address(0x100, 0x30, 1), 0xFE);
        assert_eq!(faulting_address(0x100, 0x30, 2), 0xFC);
        assert_eq!(faulting_address(0x100, 0x30, 3), 0xF8);
        assert_eq!(code_dump_start(0x1000, 0x10), Some(0xFA4));
        assert_eq!(code_dump_start(0x1002, 0x30), Some(0xFA4));
        assert_eq!(code_dump_start(0x1002, 0x10), None);
        assert_eq!(code_dump_start(0x1001, 0x30), None);
    }
}
