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

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    const HOOKS: Hooks = Hooks {
        released: 0x100,
        v243: 0x200,
        v238: 0x300,
        v1200: 0x400,
        identification: 0x500,
        identification_v1200: 0x600,
    };

    fn patcher(new_3ds: bool, identification: Option<[u8; 16]>) -> Patcher {
        let mut table = [0; 512];
        table[0x1C6..0x1CA].copy_from_slice(&0x200_0000u32.to_le_bytes());
        table[0x100..0x104].copy_from_slice(b"NCSD");
        let (_, emunand) = super::super::locate(0, 0x1D_7800, new_3ds, |_| Some(table)).unwrap();
        Patcher::new(emunand, new_3ds, identification)
    }

    fn put(process9: &mut [u8], offset: usize, bytes: &[u8]) {
        process9[offset..offset + bytes.len()].copy_from_slice(bytes);
    }

    fn words(process9: &[u8], offset: usize, count: usize) -> Vec<u32> {
        let words = process9[offset..].as_chunks().0.iter();
        words
            .map(|word| u32::from_le_bytes(*word))
            .take(count)
            .collect()
    }

    #[test]
    fn patches_released_firmware() {
        let mut process9 = [0xFF; 0x400];
        put(&mut process9, 0x23, &[0x21, 0x20, 0x18, 0x20]);
        put(&mut process9, 0x2C, &0x080C_0000u32.to_le_bytes());
        put(&mut process9, 0x30, &0x1234u32.to_le_bytes());
        for function in [0x106, 0x186] {
            put(&mut process9, function, &[0x1E, 0x00, 0xC8, 0x05]);
        }
        let mut expected = process9;
        for function in [0x100, 0x180] {
            put(
                &mut expected,
                function,
                &[0x00, 0x4C, 0xA0, 0x47, 0x00, 0x01, 0, 0],
            );
        }
        let mut patched = process9;
        let (variables, failed) =
            patcher(true, None).prepare(&mut patched, FirmVersion(0x10), &HOOKS);
        assert_eq!(failed, 0);
        assert_eq!(patched, expected);
        let expected = Variables {
            driver: 0x080C_1234,
            offset: 1,
            header: 0,
            identification: [0; 16],
        };
        assert_eq!(variables, expected);

        // Old firmware of the old models has the address in another form.
        for (version, driver, failures) in [
            (0x18, 0x080D_91D8, 0),
            (0x1D, 0x080D_8CD0, 0),
            (0x1F, 0x080D_8CD0, 0),
            (0x20, 0, 1),
            (0x25, 0x080C_1234, 0),
        ] {
            let mut patched = process9;
            let version = FirmVersion(version);
            let (variables, failed) = patcher(false, None).prepare(&mut patched, version, &HOOKS);
            assert_eq!(
                (variables.driver, failed),
                (driver, failures),
                "{version:?}"
            );
        }
        let (_, failed) = patcher(true, None).prepare(&mut [0; 0x400], FirmVersion(0x49), &HOOKS);
        assert_eq!(failed, 2);
        // The function that writes is too far away.
        process9[0x186] = 0;
        let before = process9;
        let (_, failed) = patcher(true, None).prepare(&mut process9, FirmVersion(0x49), &HOOKS);
        assert_eq!((failed, process9), (1, before));
    }

    #[test]
    fn patches_prototypes() {
        const ID: [u8; 16] = *b"number of a NAND";
        for (prototype, driver, device, transfer, identification) in [
            (Prototype::V243, 0x080A_AF08, 0xE3A0_2000, HOOKS.v243, 0x500),
            (Prototype::V236, 0x080C_F3C0, 0x300, HOOKS.v238, 0x500),
            (Prototype::V238, 0x080B_F100, 0x300, HOOKS.v238, 0x500),
            (Prototype::V1200, 0x080C_72DC, 0x100, HOOKS.v1200, 0x600),
        ] {
            let code = prototype_code(prototype);
            let mut process9 = [0xFF; 0x800];
            for function in [0x100, 0x200] {
                put(&mut process9, function, &code.transfer);
            }
            // So that the changed word is aligned.
            let setup = 0x400 - code.device.0;
            put(&mut process9, setup, code.setup);
            put(&mut process9, 0x500, &code.identification);
            let before = process9;

            let result = patcher(true, None).prepare_prototype(&mut process9, prototype, &HOOKS);
            assert_eq!((result.1, process9), (Err(PatchError), before));
            let (variables, result) =
                patcher(true, Some(ID)).prepare_prototype(&mut process9, prototype, &HOOKS);
            assert_eq!(result, Ok(()));
            assert_eq!((variables.driver, variables.identification), (driver, ID));
            let mut hook = std::vec![0xE59F_C000, 0xE12F_FF3C, transfer];
            if prototype == Prototype::V243 {
                hook.insert(0, 0xE52D_E004);
            }
            for function in [0x100, 0x200] {
                assert_eq!(words(&process9, function, hook.len()), hook);
            }
            assert_eq!(words(&process9, 0x400, 1), [device]);
            let hook = [0xE59F_C000, 0xE12F_FF3C, identification];
            assert_eq!(words(&process9, 0x500 - 20, 3), hook);
            let changed = process9.iter().zip(&before).filter(|(a, b)| a != b).count();
            assert!(changed <= 4 * (2 * 4 + 1 + 3));

            let result = patcher(true, Some(ID)).prepare_prototype(&mut [0; 64], prototype, &HOOKS);
            assert_eq!(result.1, Err(PatchError));
        }
    }
}
