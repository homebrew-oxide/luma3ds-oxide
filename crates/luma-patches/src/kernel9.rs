// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Kernel of the ARM9.

use crate::Result;
use crate::code::{Code, back};

/// Keeps the kernel from replacing our exception handlers.
///
/// The kernel writes two words for each vector to 0x08000000. Only those for interrupts and system
/// calls stay.
#[doc(alias = "patchArm9ExceptionHandlersInstall")]
pub fn patch_exception_handlers(kernel: &mut [u8]) -> Result {
    let mut code = Code(kernel);
    let pattern = back(code.find(&[0x80, 0xE5, 0x40, 0x1C])?, 2)?;
    // Until str r1, [r0].
    let mut offset = code.seek_back(pattern, 0xE580_1000)?;
    let mut base = 0x0800_0000u32;
    loop {
        let instruction = code.word(offset)?;
        // mov r1, #0x40
        if instruction == 0xE3A0_1040 {
            return Ok(());
        }
        // str rX, [r0, #distance] in all its forms.
        if instruction & 0xFE5F_0000 == 0xE400_0000 {
            let bit = |index: u32| instruction >> index & 1 != 0;
            let (pre_indexed, up, writeback) = (bit(24), bit(23), bit(21));
            let distance = instruction & 0xFFF;
            let distance = if up {
                distance
            } else {
                distance.wrapping_neg()
            };
            let indexed = base.wrapping_add(distance);
            let address = if pre_indexed || !writeback {
                indexed
            } else {
                base
            };
            let is_kept = address & 7 == 0 || matches!(address, 0x0800_0004 | 0x0800_0014);
            code.set_word(
                offset,
                if is_kept {
                    0xE580_0000 | instruction & 0xF000 | address & 0xFFF
                } else {
                    0xE1A0_0000
                },
            )?;
            if writeback {
                base = if pre_indexed {
                    address
                } else {
                    address.wrapping_add(distance)
                };
            }
        }
        offset += 4;
    }
}

/// Makes `svcBreak` stop at a breakpoint, so that the exception handlers see it. Returns the
/// address of the breakpoint, by which they recognize it.
///
/// `address` is where the kernel runs.
#[doc(alias = "patchSvcBreak9")]
pub fn patch_supervisor_break(kernel: &mut [u8], address: u32) -> Result<u32> {
    let mut code = Code(kernel);
    // mrs lr, spsr
    let handler = code.find(&[0x00, 0xE0, 0x4F, 0xE1])?;
    // The table follows the handler and starts with zero, as there is no system call 0.
    let system_calls = code.seek(handler, |word| word == 0)?;
    let function = code.word(system_calls + 4 * 0x3C)?;
    let offset = function.wrapping_sub(address) as usize;
    // mov r8, sp and bkpt 0xFFFF
    code.set_word(offset, 0xE1A0_800D)?;
    code.set_word(offset + 4, 0xE12F_FF7F)?;
    Ok(function)
}

/// Makes a panic stop at a breakpoint, so that the exception handlers see it.
#[doc(alias = "patchKernel9Panic")]
pub fn patch_panic(kernel: &mut [u8]) -> Result {
    let mut code = Code(kernel);
    let panic = back(code.find(&[0x00, 0x20, 0x92, 0x15])?, 0x34)?;
    // bkpt 0xFFFE
    code.set_word(panic, 0xE12F_FF7E)
}

/// Makes the ARM11 see a console of the other kind, for developers or not.
#[doc(alias = "patchUnitInfoValueSet")]
pub fn patch_unitinfo_value(kernel: &mut [u8], developer_unit: bool) -> Result {
    let mut code = Code(kernel);
    // The instruction becomes mov r1, #value without a condition.
    let value = code.find(&[0x01, 0x10, 0xA0, 0x13])?;
    code.write(value, &[u8::from(!developer_unit)])?;
    code.write(value + 3, &[0xE3])
}
