// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Process9, the program of the ARM9 behind its kernel.

use core::mem::offset_of;
use core::ops::Range;

use luma_headers::{CodeSetInfo, Cxi, ExHeader, MEDIA_UNIT, Ncch, SystemControlInfo};

use crate::code::{Code, back, word};
use crate::{FirmVersion, PatchError, Prototype, Result, find};

/// `mov r0, #0` and `mov r0, #1` for Thumb.
pub(crate) const RETURN_0: u16 = 0x2000;
pub(crate) const RETURN_1: u16 = 0x2001;
/// `bx lr` for Thumb.
pub(crate) const RETURN: u16 = 0x4770;

/// Where the code of Process9 is in the section of the ARM9.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process9 {
    pub code: Range<usize>,
    /// Address that the code runs at.
    pub address: u32,
}

impl Process9 {
    #[doc(alias = "getProcess9Info")]
    pub fn find(section: &[u8], prototype: Option<Prototype>) -> Result<Self> {
        let magic = find(section, &Ncch::MAGIC).ok_or(PatchError)?;
        let start = back(magic, offset_of!(Ncch, magic))?;
        let code_set = offset_of!(Cxi, extended_header)
            + offset_of!(ExHeader, system_control_info)
            + offset_of!(SystemControlInfo, text);
        let address = word(section, start + code_set + offset_of!(CodeSetInfo, address))?;
        let offset = word(section, start + offset_of!(Ncch, exefs_offset))?;
        let size = word(section, start + offset_of!(Ncch, exefs_size))?;
        let (offset, size) = match prototype {
            // Their NCCH counts in bytes and has no header in front of the code.
            Some(Prototype::V236 | Prototype::V238 | Prototype::V243) => (offset, size),
            Some(Prototype::V1200) | None => (
                offset.wrapping_add(1).wrapping_mul(MEDIA_UNIT),
                size.wrapping_sub(1).wrapping_mul(MEDIA_UNIT),
            ),
        };
        let start = start.checked_add(offset as usize).ok_or(PatchError)?;
        let end = start.saturating_add(size as usize).min(section.len());
        if start > end {
            return Err(PatchError);
        }
        Ok(Self {
            code: start..end,
            address,
        })
    }
}

/// Accepts every signature.
#[doc(alias = "patchSignatureChecks")]
pub fn patch_signature_checks(process9: &mut [u8]) -> Result {
    signature_checks(process9, [0xC0, 0x1C, 0x76, 0xE7], [0xB5, 0x22, 0x4D, 0x0C])
}

/// [`patch_signature_checks`] for the firmware versions 1.x and 2.x and the safe mode.
#[doc(alias = "patchOldSignatureChecks")]
pub fn patch_old_signature_checks(process9: &mut [u8]) -> Result {
    signature_checks(process9, [0xC0, 0x1C, 0xBD, 0xE7], [0xB5, 0x23, 0x4E, 0x0C])
}

fn signature_checks(process9: &mut [u8], result: [u8; 4], function: [u8; 4]) -> Result {
    let mut code = Code(process9);
    let result = code.find(&result)?;
    let function = code.find(&function)?;
    let function = back(function, 1)?;
    code.set_half(result, RETURN_0)?;
    code.set_half(function, RETURN_0)?;
    code.set_half(function + 2, RETURN)
}

/// Code that takes the place of the firmware launch in Process9.
#[derive(Clone, Copy, Debug)]
pub struct LaunchPatch<'a> {
    pub code: &'a [u8],
    /// Offset of the word for the address of the function that opens files.
    pub open_offset: usize,
    /// Offset of the path of the file to start, in UTF-16.
    pub path_offset: usize,
}

/// Makes Process9 start Luma3DS again instead of other firmware.
///
/// `path` ends with a zero. `address` is where Process9 runs.
#[doc(alias = "patchFirmlaunches")]
pub fn patch_firmware_launches(
    process9: &mut [u8],
    address: u32,
    patch: &LaunchPatch<'_>,
    path: &[u16],
) -> Result {
    let length = path.iter().position(|&unit| unit == 0).ok_or(PatchError)?;
    let mut code = Code(process9);
    let launch = back(code.find(&[0xE2, 0x20, 0x20, 0x90])?, 0x13)?;

    // There is a blx to the function that opens files. Its distance starts eight bytes further,
    // and the function is Thumb code.
    let distance = ((code.word(launch)? & 0xFF_FFFF) << 2).wrapping_neg() & 0xFF_FFFF << 2;
    let open = (launch as u32 + 9)
        .wrapping_sub(distance)
        .wrapping_add(address);

    code.write(launch, patch.code)?;
    code.set_word(launch + patch.open_offset, open)?;
    let start = launch + patch.path_offset;
    for (index, &unit) in path[..=length].iter().enumerate() {
        code.set_half(start + 2 * index, unit)?;
    }
    Ok(())
}

/// Ignores writes to the FIRM partitions of the NAND.
#[doc(alias = "patchFirmWrites")]
pub fn patch_firm_writes(process9: &mut [u8]) -> Result {
    let end = find(process9, b"exe:").ok_or(PatchError)?;
    let start = end.saturating_sub(0x100);
    let mut code = Code(&mut process9[start..end]);
    let check = code.find(&[0x00, 0x28, 0x01, 0xDA])?;
    code.set_half(check, RETURN_0)?;
    code.set_half(check + 2, 0x46C0)
}

/// [`patch_firm_writes`] for the firmware versions 1.x and 2.x and the safe mode.
#[doc(alias = "patchOldFirmWrites")]
pub fn patch_old_firm_writes(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    let check = code.find(&[0x04, 0x1E, 0x1D, 0xDB])?;
    code.set_half(check, 0x2400)?;
    code.set_half(check + 2, 0xE01D)
}

/// Allows old versions of titles. The list of least versions exists from system version 11.0 on.
#[doc(alias = "patchTitleInstallMinVersionChecks")]
pub fn patch_title_version_checks(process9: &mut [u8], version: FirmVersion) -> Result {
    let mut code = Code(process9);
    match code.find(&[0xFF, 0x00, 0x00, 0x02]) {
        // No title has the ID zero.
        Ok(list) => code.write(list + 1, &[0; 8]),
        Err(_) if version == FirmVersion::UNKNOWN => Ok(()),
        Err(error) => Err(error),
    }
}

/// Allows content that is encrypted with the key zero, as on consoles for developers.
#[doc(alias = "patchZeroKeyNcchEncryptionCheck")]
pub fn patch_zero_key_ncch_check(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    let check = back(code.find(&[0x28, 0x2A, 0xD0, 0x08])?, 1)?;
    code.set_half(check, RETURN_1)
}

/// Allows content on the NAND that is not encrypted, as on consoles for developers.
#[doc(alias = "patchNandNcchEncryptionCheck")]
pub fn patch_nand_ncch_check(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    let check = back(code.find(&[0x07, 0xD1, 0x28, 0x7A])?, 2)?;
    code.set_half(check, RETURN_1)
}

/// Passes the check for the common key of consoles for developers.
#[doc(alias = "patchCheckForDevCommonKey")]
pub fn patch_developer_common_key_check(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    let check = code.find(&[0x03, 0x7C, 0x28, 0x00])?;
    // mov r3, #1
    code.set_half(check, 0x2301)
}

/// Gives every program access to all functions of Process9.
#[doc(alias = "patchP9AccessChecks")]
pub fn patch_access_checks(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    let function = back(code.find(&[0x00, 0x08, 0x49, 0x68])?, 3)?;
    code.set_half(function, RETURN_1)?;
    code.set_half(function + 2, RETURN)
}

/// Wraps tickets with a key and a counter of zero, from system version 11.8 on.
///
/// This is for a console that claims to be of the other kind, so that NIM does not send usable ones.
#[doc(alias = "patchP9AMTicketWrapperZeroKeyIV")]
pub fn patch_ticket_wrapper(process9: &mut [u8], version: FirmVersion) -> Result {
    let mut code = Code(process9);
    let clear = code.find(&[
        0x00, 0x20, 0xA0, 0xE3, 0x04, 0x00, 0x51, 0xE3, 0x07, 0x00, 0x00, 0x3A,
    ]);
    let call = code.find(&[0x20, 0x21, 0xA6, 0xA8]);
    let (Ok(clear), Ok(call)) = (clear, call) else {
        return if version == FirmVersion::UNKNOWN {
            Ok(())
        } else {
            Err(PatchError)
        };
    };
    // A bl follows, and r0 and r1 already fit __rt_memclr. That is ARM code, so call it with blx.
    let call = call + 4;
    let distance = (clear as i32 - (call as i32 + 2)) / 2;
    if distance.abs() > 0x1F_FFFF {
        return Err(PatchError);
    }
    let distance = distance as u32;
    let sign = distance >> 21 & 0x400;
    code.set_half(call, (0xF000 | distance >> 11 & 0x3FF | sign) as u16)?;
    code.set_half(call + 2, (0xE800 | distance & 0x7FE) as u16)
}
