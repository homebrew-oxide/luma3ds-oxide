// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Firmware that runs DSi, DS and GBA titles.

use crate::code::{Code, back};
use crate::process9::{RETURN, RETURN_0, RETURN_1};
use crate::{FirmVersion, Result};

/// Tells the kernel the size of its only system module, TwlBg or AgbBg.
#[doc(alias = "patchK11ModuleLoadingLgy")]
pub fn patch_legacy_module_loading(kernel: &mut [u8], new_size: u32) -> Result {
    let mut code = Code(kernel);
    // The function that copies the module from the VRAM to the FCRAM. Its size comes behind.
    let size = code.seek_halves(0, [0x06C9, 0x0600])? + 14;
    let old_size = code.word(size)?;
    code.set_word(size, new_size)?;
    let size = code.seek(size + 4, |word| word == old_size)?;
    code.set_word(size, new_size)
}

/// Accepts every signature.
#[doc(alias = "patchLgySignatureChecks")]
pub fn patch_legacy_signature_checks(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    let end = code.find(&[0x47, 0xC1, 0x17, 0x49])? + 1;
    code.set_half(end, RETURN_0)?;
    // Give back the stack and return.
    code.set_half(end + 2, 0xB04E)?;
    code.set_half(end + 4, 0xBD70)
}

/// Accepts DSi titles with a broken signature.
#[doc(alias = "patchTwlInvalidSignatureChecks")]
pub fn patch_twl_signature_checks(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    let check = back(code.find(&[0x20, 0xF6, 0xE7, 0x7F])?, 1)?;
    code.set_half(check, RETURN_1)
}

/// Accepts DS cartridges with any logo in the header.
#[doc(alias = "patchTwlNintendoLogoChecks")]
pub fn patch_twl_logo_checks(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    let check = code.find(&[0xC0, 0x30, 0x06, 0xF0])?;
    code.set_half(check + 2, RETURN_0)?;
    code.set_half(check + 4, 0)
}

/// Accepts DS cartridges that are not on the list of known ones.
#[doc(alias = "patchTwlWhitelistChecks")]
pub fn patch_twl_whitelist_checks(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    let check = code.find(&[0x22, 0x00, 0x20, 0x30])?;
    code.set_half(check + 4, RETURN_0)?;
    code.set_half(check + 6, 0)
}

/// Replaces calls of checks by the result 1.
fn skip_calls(code: &mut Code<'_>, start: usize, calls: &[usize]) -> Result {
    for call in calls {
        code.set_half(start + call, RETURN_1)?;
        code.set_half(start + call + 2, 0)?;
    }
    Ok(())
}

/// Accepts DS flash cartridges.
#[doc(alias = "patchTwlFlashcartChecks")]
pub fn patch_twl_flashcart_checks(process9: &mut [u8], version: FirmVersion) -> Result {
    let mut code = Code(process9);
    match code.find(&[0x25, 0x20, 0x00, 0x0E]) {
        Ok(checks) => skip_calls(&mut code, checks + 3, &[0, 12, 24]),
        Err(_) if version == FirmVersion::UNKNOWN => patch_old_twl_flashcart_checks(process9),
        Err(error) => Err(error),
    }
}

/// [`patch_twl_flashcart_checks`] for version 0x11 on the old models.
#[doc(alias = "patchOldTwlFlashcartChecks")]
pub fn patch_old_twl_flashcart_checks(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    let checks = code.find(&[0x06, 0xF0, 0xA0, 0xFD])?;
    skip_calls(&mut code, checks, &[0, 12])
}

/// Accepts DSi titles with wrong hashes.
#[doc(alias = "patchTwlShaHashChecks")]
pub fn patch_twl_sha_checks(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    let function = code.find(&[0x10, 0xB5, 0x14, 0x22])?;
    code.set_half(function, RETURN_1)?;
    code.set_half(function + 2, RETURN)
}

/// Shows the start screen of the GBA.
#[doc(alias = "patchAgbBootSplash")]
pub fn patch_agb_boot_splash(process9: &mut [u8]) -> Result {
    let mut code = Code(process9);
    // RegisterRamReset of the BIOS becomes HardReset.
    let call = code.find(&[0x00, 0x00, 0x01, 0xEF])?;
    code.write(call + 2, &[0x26])
}

/// Size of the filter that scales the picture of DS and DSi titles, 30 halfwords.
pub const TWL_FILTER_SIZE: usize = 5 * 6 * 2;

/// Replaces the filter that scales the picture of DS and DSi titles, in the code of TwlBg.
#[doc(alias = "patchTwlBg")]
pub fn patch_twl_filter(code: &mut [u8], filter: &[u8; TWL_FILTER_SIZE]) -> Result {
    #[rustfmt::skip]
    const ORIGINAL: [u16; 30] = [
        0x0000, 0x004E, 0x011D, 0x01E3, 0x01C1,
        0x0000, 0xFCA5, 0xF8D0, 0xF69D, 0xF873,
        0x0000, 0x0D47, 0x1E35, 0x2F08, 0x3B6F,
        0x4000, 0x3B6F, 0x2F08, 0x1E35, 0x0D47,
        0x0000, 0xF873, 0xF69D, 0xF8D0, 0xFCA5,
        0x0000, 0x01C1, 0x01E3, 0x011D, 0x004E,
    ];
    let mut original = [0; TWL_FILTER_SIZE];
    for (bytes, value) in original.as_chunks_mut().0.iter_mut().zip(ORIGINAL) {
        *bytes = value.to_le_bytes();
    }
    let mut code = Code(code);
    let offset = code.find(&original)?;
    code.write(offset, filter)
}

/// Fixes mistakes in the kernel of the ARM11 that hurt programs with exception handlers.
///
/// The kernel consists of two sections of the firmware.
#[doc(alias = "patchLgyK11")]
pub fn patch_legacy_kernel11(section1: &mut [u8], section2: &mut [u8]) -> Result {
    let mut first = Code(section1);
    let mut second = Code(section2);

    // The memory for thread local storage is not accessible for the program. Map it with all
    // rights, like the other memory of the program.
    let attributes = first.seek(0, |word| word == 0xE010_0000)? + 4;
    let value = first.word(attributes)?;
    first.set_word(attributes, value & !0x231 | 0x30)?;

    // Two pointers to flags that allow exception handlers in programs. Nothing ever sets the
    // flags, so let the pointers go to bytes that are not zero.
    let flags = second.seek(0, |word| word == 0x0100_021F)?;
    second.set_word(flags + 4, 0xFFFF_0F00)?;
    second.set_word(flags + 8, 0xFFFF_0F04)?;

    // Before it calls such a handler, the kernel looks at the kind of its memory. This kernel does
    // not manage memory, so that always fails. Jump over it.
    let checks = second.seek_halves(0, [0xDB1F, 0x4915])?;
    second.set_half(checks, 0xE01A)?;

    // A panic always fills the screens with a color, not only on consoles for developers.
    let panic = first.seek_halves(0, [0x481D, 0xB570])?;
    first.set_half(panic + 4, RETURN_1)?;

    // The two pages of the configuration memory are taken from the small heap of the kernel, which
    // then has no space for two of its twelve threads. This firmware does not need the pages.
    let pages = first.seek_halves(0, [0xB570, 0x2200])?;
    first.set_half(pages, RETURN)
}
