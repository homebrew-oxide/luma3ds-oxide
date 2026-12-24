// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Process9 of firmware from before the console was released.

use crate::code::Code;
use crate::{Prototype, Result};

/// `mov r0, #1`, `mov r1, #1` and `mov r3, #1`.
const R0_IS_1: u32 = 0xE3A0_0001;
const R1_IS_1: u32 = 0xE3A0_1001;
const R3_IS_1: u32 = 0xE3A0_3001;

/// Accepts every signature in the header of the NAND.
#[doc(alias = "patchProtoNandSignatureCheck")]
pub fn patch_prototype_nand_signature_check(process9: &mut [u8], prototype: Prototype) -> Result {
    let mut code = Code(process9);
    let function = code.find(match prototype {
        Prototype::V243 => &[0x08, 0x31, 0x9F, 0xE5],
        Prototype::V236 | Prototype::V238 => &[0x00, 0x11, 0x9F, 0xE5, 0x00, 0x51, 0x9F, 0xE5],
        Prototype::V1200 => &[0x4C, 0x10, 0x9F, 0xE5, 0x4C, 0x50, 0x9F, 0xE5],
    })?;
    // The check returns 0 or 1. Process9 stops at 0, so compare with 2 instead.
    code.write(function + 0x20, &[2])?;

    if prototype == Prototype::V1200 {
        // mov r1, #0x33
        let check = code.find(&[0x33, 0x10, 0xA0, 0xE3])?;
        let failure = code.seek(check, |word| word == 0xD8E0_03FF)?;
        code.set_word(failure, 0)?;
    }
    Ok(())
}

/// Makes a console for developers out of a retail one, for [`Prototype::V1200`].
///
/// `section` is the whole section of the ARM9, and `process9` the offset and the size of the code
/// in there.
#[doc(alias = "patchProtoUnitinfo1200")]
pub fn patch_prototype_unitinfo(section: &mut [u8], process9: core::ops::Range<usize>) -> Result {
    let mut code = Code(section.get_mut(process9).ok_or(crate::PatchError)?);

    // Each pattern ends with the instruction to replace, which reads UNITINFO.
    let mut replace = |start: usize, pattern: [u32; 2], instruction: u32| {
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&pattern[0].to_le_bytes());
        bytes[4..].copy_from_slice(&pattern[1].to_le_bytes());
        let offset = code.find_from(start, &bytes)?;
        code.set_word(offset + 4, instruction)?;
        Ok(offset + 8)
    };
    replace(0, [0xE59F_1064, 0xE5D1_3010], R3_IS_1)?;
    // There are two of these.
    let next = replace(0, [0xE59F_0010, 0xE5D0_0010], R0_IS_1)?;
    replace(next, [0xE59F_0010, 0xE5D0_0010], R0_IS_1)?;
    replace(0, [0xE59F_00B8, 0xE5D0_0010], R0_IS_1)?;
    replace(0, [0xE204_5003, 0xE5D0_1010], R1_IS_1)?;
    replace(0, [0x1A00_0097, 0xE5D0_0010], R0_IS_1)?;
    replace(0, [0x159F_0120, 0x15D0_0010], R0_IS_1)?;
    replace(0, [0xE92D_4010, 0xE5D1_0010], R0_IS_1)?;
    replace(0, [0xE24D_D024, 0xE5D0_0010], R0_IS_1)?;
    // This one is a call of svcBreak, which becomes a nop.
    replace(0, [0xE150_0001, 0x1BFF_A4B8], 0xE320_F000)?;

    // The kernel tells the ARM11 the value when both start.
    let mut code = Code(section);
    let start = code.find(&[
        0x09, 0x00, 0x00, 0x1A, 0x10, 0x30, 0xDC, 0xE5, 0x01, 0x00, 0x53, 0xE3,
    ])?;
    code.set_word(start + 4, R3_IS_1)
}
