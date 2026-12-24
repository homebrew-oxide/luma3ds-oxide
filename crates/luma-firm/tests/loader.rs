// SPDX-License-Identifier: GPL-3.0-or-later
//! Loading and patching with made-up firmware.

use std::collections::HashMap;

use luma_abi::boot::{FirmwareType, LAUNCHED_PATH_LEN, NandType};
use luma_arm9_hw::soc::Model;
use luma_boot::Choice;
use luma_config::{Config, Options};
use luma_crypto::model::{AesModel, ShaModel};
use luma_crypto::{Aes, KeyKind, KeySlot, Keys, Mode, Sha};
use luma_firm::{EmuNandPatch, Error, Firmware, FirmwareFiles, Loader, Memory, Start};
use luma_patches::{FirmVersion, LaunchPatch, Prototype};

const OLD_3DS: Model = Model {
    new_3ds: false,
    developer: false,
};

#[derive(Default)]
struct Files {
    files: HashMap<&'static str, Vec<u8>>,
    title: Option<(u32, Vec<u8>)>,
    has_ctrnand: bool,
}

impl FirmwareFiles for Files {
    fn size(&mut self, path: &str) -> usize {
        self.files.get(path).map_or(0, Vec::len)
    }
    fn read(&mut self, path: &str, buffer: &mut [u8]) -> usize {
        match self.files.get(path) {
            Some(data) if data.len() <= buffer.len() => {
                buffer[..data.len()].copy_from_slice(data);
                data.len()
            }
            _ => 0,
        }
    }
    fn mount_ctrnand(&mut self) -> bool {
        self.has_ctrnand
    }
    fn read_firmware(&mut self, _: FirmwareType, buffer: &mut [u8]) -> Option<u32> {
        let (version, data) = self.title.as_ref()?;
        buffer[..data.len()].copy_from_slice(data);
        Some(*version)
    }
}

struct NoEmuNand;

impl EmuNandPatch for NoEmuNand {
    fn patch(&mut self, _: &mut [u8], _: FirmVersion) -> u32 {
        panic!("no EmuNAND here");
    }
    fn patch_prototype(&mut self, _: &mut [u8], _: Prototype) -> u32 {
        panic!("no EmuNAND here");
    }
}

fn firm(sections: &[(u32, Vec<u8>)], arm9_entry: u32) -> Vec<u8> {
    let mut sha = Sha::with_registers(ShaModel::default());
    let mut firm = vec![0; 0x200];
    firm[..4].copy_from_slice(b"FIRM");
    firm[0xC..0x10].copy_from_slice(&arm9_entry.to_le_bytes());
    for (index, (address, data)) in sections.iter().enumerate() {
        let header = [firm.len() as u32, *address, data.len() as u32, 2];
        let entry = 0x40 + 0x30 * index;
        firm[entry..entry + 0x10].copy_from_slice(bytemuck::bytes_of(&header));
        firm[entry + 0x10..entry + 0x30].copy_from_slice(&sha.sha256(data));
        firm.extend(data);
    }
    firm
}

/// Firmware without anything that patches look for, except for the header of Process9.
fn plain_firm(first_address: u32, arm9_address: u32, legacy: bool) -> Vec<u8> {
    let mut arm9 = vec![0x11; 0x2000];
    arm9[0x500..0x504].copy_from_slice(b"NCCH");
    arm9[0x5A0..0x5A8].copy_from_slice(&[5, 0, 0, 0, 5, 0, 0, 0]);
    let mut sections = vec![
        (first_address, vec![0x22; 0x200]),
        (0x1FFA_0000, vec![0x33; 0x200]),
    ];
    if legacy {
        sections.push((0x1FFB_0000, vec![0x44; 0x200]));
    }
    sections.push((arm9_address, arm9));
    firm(&sections, arm9_address)
}

struct Test {
    model: Model,
    files: Files,
    aes: AesModel,
    config: Config,
    choice: Choice,
    firm: Vec<u8>,
}

impl Test {
    fn new(kind: FirmwareType) -> Self {
        Self {
            model: OLD_3DS,
            files: Files::default(),
            aes: AesModel::default(),
            config: Config::default(),
            choice: Choice {
                firmware: kind,
                ..Choice::default()
            },
            firm: vec![0; 0x41_0000],
        }
    }

    /// Puts an encrypted title with this firmware on the CTRNAND.
    fn set_title(&mut self, version: u32, firm: &[u8]) {
        let mut ncch = vec![0; 0xC00];
        ncch[0x100..0x104].copy_from_slice(b"NCCH");
        ncch[0x1A0] = 5;
        ncch[0x1A4] = (firm.len() / 0x200 + 1) as u8;
        ncch.extend(firm);
        let mut aes = Aes::with_registers(&mut self.aes);
        aes.set_key(KeySlot::NCCH, KeyKind::Y, &[0; 16]);
        aes.select_key(KeySlot::NCCH);
        let mut counter = *b"\0\0\0\0\0\0\0\0\x02\0\0\0\0\0\0\x20";
        aes.crypt(Mode::Ctr(&mut counter), &mut ncch[0xC00..]);
        self.files.has_ctrnand = true;
        self.files.title = Some((version, ncch));
    }

    fn run<T>(
        &mut self,
        run: impl FnOnce(&mut Loader<'_, Files, &mut AesModel, ShaModel>, &Start<'_>) -> T,
    ) -> T {
        let start = Start {
            choice: &self.choice,
            config: &self.config,
            is_sd_mode: true,
            path: &[0; LAUNCHED_PATH_LEN],
            commit_hash: 0,
            is_release: false,
            launch_patch: LaunchPatch {
                code: &[],
                open_offset: 0,
                path_offset: 0,
            },
        };
        let mut loader = Loader {
            memory: Memory {
                firm: &mut self.firm,
                vram: &mut vec![0; 0x60_0000],
                axi_wram: &mut vec![0; 0x8_0000],
                boot_rom: &[0; 0x1_0000],
                device_id: 0x12_3456,
            },
            files: std::mem::take(&mut self.files),
            aes: Aes::with_registers(&mut self.aes),
            sha: Sha::with_registers(ShaModel::default()),
            keys: &Keys::NONE,
            model: self.model,
        };
        let result = run(&mut loader, &start);
        self.files = loader.files;
        result
    }

    fn load(&mut self) -> Result<Firmware, Error> {
        self.run(|loader, start| loader.load(start))
    }

    fn patch(&mut self) -> Result<(), Error> {
        self.run(|loader, start| {
            let firmware = loader.load(start)?;
            loader.patch(&firmware, start, &mut NoEmuNand).map(drop)
        })
    }
}

#[test]
fn payloads() {
    let mut test = Test::new(FirmwareType::Native);
    let load = |test: &mut Test, payload: &[u8]| {
        test.files.files.insert("payloads/a.firm", payload.to_vec());
        test.run(|loader, _| loader.load_payload("payloads/a.firm"))
    };
    let data = vec![0x55; 0x400];
    let good = firm(&[(0x0801_0000, data.clone())], 0x0801_0010);
    assert_eq!(load(&mut test, &good), Some(false));
    let mut with_screens = good.clone();
    with_screens[0x10] = 1;
    assert_eq!(load(&mut test, &with_screens), Some(true));

    let mut wrong_hash = good.clone();
    wrong_hash[0x250] ^= 1;
    assert_eq!(load(&mut test, &wrong_hash), None);
    assert_eq!(load(&mut test, &good[..0x500]), None);
    assert_eq!(load(&mut test, &good[..0x200]), None);
    // Entry point, alignment, the FIRM itself, other memory, and its end.
    for (address, entry) in [
        (0x0801_0000, 0x0801_0400),
        (0x0801_0002, 0x0801_0010),
        (0x2000_0C00, 0x2000_0C00),
        (0x2000_1600, 0x2000_1600),
        (0x1000_0000, 0x1000_0000),
        (0x080F_FE00, 0x080F_FE00),
    ] {
        let bad = firm(&[(address, data.clone())], entry);
        assert_eq!(load(&mut test, &bad), None, "{address:#x}");
    }
    assert_eq!(
        load(&mut test, &firm(&[(0x080F_FC00, data)], 0x080F_FC00)),
        Some(false)
    );
}

#[test]
fn ctrnand_and_files_replace_each_other() {
    let from_title = plain_firm(0x1FF0_0000, 0x0800_6800, false);
    let mut from_file = from_title.clone();
    from_file[0x10] = 1;

    let mut test = Test::new(FirmwareType::Native);
    assert_eq!(test.load(), Err(Error::NoFirm));
    test.files.files.insert("native.firm", from_file.clone());
    let unknown = Firmware {
        kind: FirmwareType::Native,
        version: FirmVersion::UNKNOWN,
        prototype: None,
    };
    assert_eq!(test.load(), Ok(unknown));

    test.set_title(0x52, &from_title);
    let known = Firmware {
        version: FirmVersion(0x52),
        ..unknown
    };
    assert_eq!(test.load(), Ok(known));
    assert!(test.firm.starts_with(&from_title));
    // Firmware for developers has other version numbers.
    test.model.developer = true;
    assert_eq!(test.load(), Ok(unknown));
    test.model.developer = false;

    test.config.options |= Options::EXTERNAL_FIRMWARE_AND_MODULES;
    assert_eq!(test.load(), Ok(unknown));
    assert!(test.firm.starts_with(&from_file));
    test.files.files.clear();
    assert_eq!(test.load(), Ok(known));
}

#[test]
fn bad_files() {
    let mut test = Test::new(FirmwareType::Twl);
    let mut load = |data: Vec<u8>| {
        test.files.files.insert("twl.firm", data);
        test.load()
    };
    let good = plain_firm(0x1800_0000, 0x0800_6800, true);
    assert_eq!(load(vec![0; 0xC00]), Err(Error::InvalidExternalFirm));
    assert_eq!(load(vec![0; 0xE00]), Err(Error::InvalidExternalFirm));
    assert_eq!(load(vec![0; 0xE01]), Err(Error::Cetk));
    let mut damaged = good.clone();
    damaged[0x300] ^= 1;
    assert_eq!(load(damaged), Err(Error::CorruptedExternalFirm));
    assert_eq!(
        load(plain_firm(0x1800_0000, 0x0800_6000, true)),
        Err(Error::WrongConsole { external: true })
    );
    assert_eq!(load(good).map(|firm| firm.kind), Ok(FirmwareType::Twl));
}

#[test]
fn versions_1_and_2() {
    let mut test = Test::new(FirmwareType::Native);
    let firm = plain_firm(0x1FF8_0000, 0x0800_6800, false);
    test.set_title(0x18, &firm);
    assert_eq!(
        test.load().map(|firm| firm.kind),
        Ok(FirmwareType::Native1x2x)
    );
    test.choice.safe_mode = true;
    assert_eq!(test.load(), Err(Error::OldSafeMode));
    test.choice.nand = NandType::EmuNand;
    assert_eq!(test.load(), Err(Error::OldEmuNand));
}

#[test]
fn failed_patches_are_counted() {
    let firm = plain_firm(0x1800_0000, 0x0800_6800, true);
    let mut test = Test::new(FirmwareType::Agb);
    test.set_title(0, &firm);
    assert_eq!(test.patch(), Err(Error::FailedPatches(2)));
    test.config.options |= Options::SHOW_GBA_BOOT_SCREEN | Options::PATCH_UNITINFO;
    assert_eq!(test.patch(), Err(Error::FailedPatches(4)));

    let mut test = Test::new(FirmwareType::Native);
    let firm = plain_firm(0x1FF8_0000, 0x0800_6800, false);
    test.set_title(0x18, &firm);
    assert_eq!(test.patch(), Err(Error::FailedPatches(4)));
}

#[test]
fn oldest_dsi_firmware_stays() {
    let firm = plain_firm(0x1800_0000, 0x0800_6800, true);
    let mut test = Test::new(FirmwareType::Twl);
    test.set_title(0xB, &firm);
    assert_eq!(test.patch(), Ok(()));
    assert!(test.firm.starts_with(&firm));
    test.set_title(0xC, &firm);
    assert!(matches!(test.patch(), Err(Error::ModuleLayout)));
}

#[test]
fn texts() {
    let text = |error: Error| error.to_string();
    assert_eq!(
        text(Error::NoBootRom {
            device_id: 0x12_3456
        }),
        "No valid boot9 backup was found in memory or in\n\
         luma/backups/00123456/boot9.bin. Please make\n\
         sure you have a valid backup to use this FIRM."
    );
    assert_eq!(
        text(Error::WrongConsole { external: false }),
        "The CTRNAND FIRM is not for this console."
    );
    assert_eq!(
        text(Error::FailedPatches(2)),
        "Failed to apply 2 FIRM patch(es)."
    );
}
