// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use luma_patches::{FirmVersion, PatchError, Prototype, Result, find};

use super::EmuNand;
use super::hook::{self, Hooks, Variables};

/// Has Process9 use an EmuNAND.
///
/// The patched firmware needs the hooks of this program, which stay in the ITCM.
#[derive(Clone, Copy, Debug)]
pub struct Patcher {
    emunand: EmuNand,
    new_3ds: bool,
    /// Number of the NAND, which prototypes would else get from the SD card.
    identification: Option<[u8; 16]>,
}

impl Patcher {
    pub(crate) const fn new(
        emunand: EmuNand,
        new_3ds: bool,
        identification: Option<[u8; 16]>,
    ) -> Self {
        Self {
            emunand,
            new_3ds,
            identification,
        }
    }

    /// Patches a released firmware and returns how many patches did not fit.
    #[doc(alias = "patchEmuNand")]
    pub fn patch(&self, process9: &mut [u8], version: FirmVersion) -> u32 {
        let (variables, failed) = self.prepare(process9, version, &Hooks::linked());
        variables.store();
        failed
    }

    /// Patches a firmware from before the release and returns how many patches did not fit.
    #[doc(alias = "patchProtoEmuNand")]
    pub fn patch_prototype(&self, process9: &mut [u8], prototype: Prototype) -> u32 {
        let (variables, result) = self.prepare_prototype(process9, prototype, &Hooks::linked());
        variables.store();
        // The boot ROM left the header of the NAND in the ITCM. Process9 has to read the one of the
        // EmuNAND instead, because prototypes do not know the partitions of a New 3DS.
        hook::clear_nand_header();
        result.is_err().into()
    }

    fn variables(&self, driver: Option<u32>) -> Variables {
        Variables {
            driver: driver.unwrap_or(0),
            offset: self.emunand.offset(),
            header: self.emunand.header(),
            identification: self.identification.unwrap_or_default(),
        }
    }

    pub(super) fn prepare(
        &self,
        process9: &mut [u8],
        version: FirmVersion,
        hooks: &Hooks,
    ) -> (Variables, u32) {
        let driver = if !self.new_3ds && version < FirmVersion(0x25) {
            old_driver(version)
        } else {
            find_driver(process9)
        };
        let hooked = hook_released(process9, hooks.released);
        let failed = u32::from(driver.is_err()) + u32::from(hooked.is_err());
        (self.variables(driver.ok()), failed)
    }

    pub(super) fn prepare_prototype(
        &self,
        process9: &mut [u8],
        prototype: Prototype,
        hooks: &Hooks,
    ) -> (Variables, Result) {
        let variables = self.variables(Some(prototype_driver(prototype)));
        let result = match self.identification {
            Some(_) => hook_prototype(process9, prototype, hooks),
            None => Err(PatchError),
        };
        (variables, result)
    }
}

/// Address of the object for the SD card in firmware that computes it in another way.
#[doc(alias = "getOldSdmmc")]
fn old_driver(version: FirmVersion) -> Result<u32> {
    match version.0 {
        0x18 => Ok(0x080D_91D8),
        0x1D | 0x1F => Ok(0x080D_8CD0),
        _ => Err(PatchError),
    }
}

#[doc(alias = "getProtoSdmmc")]
const fn prototype_driver(prototype: Prototype) -> u32 {
    match prototype {
        Prototype::V243 => 0x080A_AA28 + 0x4E0,
        Prototype::V236 => 0x080C_ED30 + 0x690,
        Prototype::V238 => 0x080B_EA70 + 0x690,
        Prototype::V1200 => 0x080C_6A00 + 0x8DC,
    }
}

/// Finds the address of the object for the SD card.
#[doc(alias = "getSdmmc")]
fn find_driver(process9: &[u8]) -> Result<u32> {
    // mov r1, #x; add r0, r4, r0, in Thumb and without the first byte. The words come soon after.
    let code = find(process9, &[0x21, 0x20, 0x18, 0x20]).ok_or(PatchError)?;
    let word = |offset: usize| {
        let bytes = process9.get(code + offset..)?.first_chunk()?;
        Some(u32::from_le_bytes(*bytes))
    };
    let (base, offset) = word(9).zip(word(13)).ok_or(PatchError)?;
    Ok(base.wrapping_add(offset))
}

fn find_after(process9: &[u8], start: usize, size: usize, pattern: &[u8]) -> Result<usize> {
    let end = process9.len().min(start.saturating_add(size));
    let area = process9.get(start..end).ok_or(PatchError)?;
    Ok(start + find(area, pattern).ok_or(PatchError)?)
}

/// Writes the same words to several places. If the places overlap, a word of a later place wins
/// over an earlier one of the same number.
fn write_words<const N: usize>(process9: &mut [u8], places: &[usize], words: [u32; N]) -> Result {
    let fits = |&place: &usize| process9.get(place..place + N * 4).is_some();
    if !places.iter().all(fits) {
        return Err(PatchError);
    }
    for (index, word) in words.into_iter().enumerate() {
        for place in places {
            process9[place + index * 4..][..4].copy_from_slice(&word.to_le_bytes());
        }
    }
    Ok(())
}

/// Hooks the functions that read and write sectors.
#[doc(alias = "patchNandRw")]
fn hook_released(process9: &mut [u8], hook: u32) -> Result {
    const CODE: [u8; 4] = [0x1E, 0x00, 0xC8, 0x05];
    const BEFORE: usize = 6;
    let read = find(process9, &CODE).ok_or(PatchError)?;
    let read = read.checked_sub(BEFORE).ok_or(PatchError)?;
    let write = find_after(process9, read + 10, 0x100, &CODE)? - BEFORE;
    // ldr r4, [pc]; blx r4, in Thumb
    write_words(process9, &[write, read], [0x47A0_4C00, hook])
}

const LOAD_HOOK: u32 = 0xE59F_C000; // ldr r12, [pc]
const CALL_HOOK: u32 = 0xE12F_FF3C; // blx r12

/// What to look for in a prototype, and what to put there.
struct PrototypeCode {
    /// Near the start of the functions that write and read sectors.
    transfer: [u8; 12],
    /// Whether the hook takes the place of a function that has not saved `lr` yet.
    saves_lr: bool,
    /// Where the object for the NAND is set up.
    setup: &'static [u8],
    /// Offset from there and new value, which make it an object for the SD card.
    device: (usize, u32),
    /// Behind the start of the function that reads the identification.
    identification: [u8; 12],
}

const fn code(words: [u32; 3]) -> [u8; 12] {
    let mut bytes = [0; 12];
    let mut index = 0;
    while index < bytes.len() {
        bytes[index] = words[index / 4].to_le_bytes()[index % 4];
        index += 1;
    }
    bytes
}

const IDENTIFICATION: [u8; 12] = code([
    0xE12F_FF31, // blx r1
    0xE59F_6020, // ldr r6, [pc, #0x20]
    0xE350_0000, // cmp r0, #0
]);

const fn prototype_code(prototype: Prototype) -> PrototypeCode {
    const EARLY_TRANSFER: [u8; 12] = code([
        0xE350_0003, // cmp r0, #3
        0x13A0_0000, // movne r0, #0
        0x03A0_0001, // moveq r0, #1
    ]);
    const SETUP_V243: [u8; 12] = code([
        0xE284_0020, // add r0, r4, #0x20
        0xE3A0_2001, // mov r2, #1
        0xE3A0_1000, // mov r1, #0
    ]);
    match prototype {
        Prototype::V243 => PrototypeCode {
            transfer: code([
                0xE351_0003, // cmp r1, #3
                0xE1A0_C002, // mov r12, r2
                0xE280_0004, // add r0, r0, #4
            ]),
            saves_lr: true,
            setup: &SETUP_V243,
            device: (4, 0xE3A0_2000), // mov r2, #0
            identification: IDENTIFICATION,
        },
        // The number of the controller port, with parts of the addresses around it.
        Prototype::V236 => PrototypeCode {
            transfer: EARLY_TRANSFER,
            saves_lr: false,
            setup: &[0x30, 0xED, 0x0C, 0x08, 0x01, 0x01, 0x00, 0x00],
            device: (4, 0x300),
            identification: IDENTIFICATION,
        },
        Prototype::V238 => PrototypeCode {
            transfer: EARLY_TRANSFER,
            saves_lr: false,
            setup: &[0x08, 0x01, 0x01, 0x00, 0x00],
            device: (1, 0x300),
            identification: IDENTIFICATION,
        },
        Prototype::V1200 => PrototypeCode {
            transfer: code([
                0xE350_0003, // cmp r0, #3
                0xE24D_D014, // sub sp, sp, #0x14
                0xE3A0_7000, // mov r7, #0
            ]),
            saves_lr: false,
            setup: &[0xE8, 0x01, 0x01, 0x00, 0x00, 0x5C],
            device: (1, 0x100),
            identification: code([
                0xE12F_FF31, // blx r1
                0xE350_0000, // cmp r0, #0
                0x059F_0034, // ldreq r0, [pc, #0x34]
            ]),
        },
    }
}

/// Hooks the functions that read and write sectors and the one that reads the identification.
#[doc(alias("patchProtoNandRw", "patchProtoNandRw236", "patchProtoNandRw238"))]
#[doc(alias = "patchProtoNandRw1200")]
fn hook_prototype(process9: &mut [u8], prototype: Prototype, hooks: &Hooks) -> Result {
    let code = prototype_code(prototype);
    let write = find(process9, &code.transfer).ok_or(PatchError)?;
    let read = find_after(process9, write + 12, 0x400, &code.transfer)?;
    let setup = find(process9, code.setup).ok_or(PatchError)?;
    let identification = find(process9, &code.identification).ok_or(PatchError)?;
    let identification = identification.checked_sub(5 * 4).ok_or(PatchError)?;

    let (transfer_hook, identification_hook) = match prototype {
        Prototype::V243 => (hooks.v243, hooks.identification),
        Prototype::V236 | Prototype::V238 => (hooks.v238, hooks.identification),
        Prototype::V1200 => (hooks.v1200, hooks.identification_v1200),
    };
    let (offset, device) = code.device;
    write_words(process9, &[setup + offset], [device])?;
    if code.saves_lr {
        const SAVE_LR: u32 = 0xE52D_E004; // push {lr}
        let words = [SAVE_LR, LOAD_HOOK, CALL_HOOK, transfer_hook];
        write_words(process9, &[write, read], words)?;
    } else {
        let words = [LOAD_HOOK, CALL_HOOK, transfer_hook];
        write_words(process9, &[write, read], words)?;
    }
    let words = [LOAD_HOOK, CALL_HOOK, identification_hook];
    write_words(process9, &[identification], words)
}
