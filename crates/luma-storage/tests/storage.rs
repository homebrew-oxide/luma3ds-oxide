// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The storage on models of the SD card, the NAND, AES and SHA.

use std::collections::BTreeMap;
use std::ops::Range;

use luma_abi::boot::FirmwareType;
use luma_arm9_hw::soc::Model;
use luma_crypto::model::{AesModel, ShaModel};
use luma_crypto::{Aes, KeyKind, KeySlot, Mode, Sha};
use luma_fat::{Error as FatError, Sector};
use luma_patches::FirmVersion;
use luma_sdmmc::model::{NAND, NAND_SECTORS, SD, SdmmcModel};
use luma_storage::{Drive, Drives, Error, Hardware, Storage};

/// Made up.
const KEY: [u8; 16] = *b"key of this test";
const IDENTIFICATION: [u8; 16] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];

const FILES: u32 = 0x40_0000;
const PARTITION: Range<u32> = 0x5C980..0x5C980 + 0x2000;
const VOLUME: u32 = 0x65;

const FAT_SECTORS: u32 = 17;
const ROOT_SECTORS: u32 = 4;
const CLUSTERS: u32 = 4200;

type Sectors = BTreeMap<u32, Sector>;

/// An empty FAT16 volume behind a partition table.
fn volume(start: u32) -> Sectors {
    let total = 1 + 2 * FAT_SECTORS + ROOT_SECTORS + CLUSTERS;
    let mut table = [0; 512];
    table[0x1C2] = 6;
    table[0x1C6..0x1CA].copy_from_slice(&start.to_le_bytes());
    table[0x1CA..0x1CE].copy_from_slice(&total.to_le_bytes());
    table[510..].copy_from_slice(&[0x55, 0xAA]);

    let mut boot = [0; 512];
    boot[..3].copy_from_slice(&[0xEB, 0x3C, 0x90]);
    boot[11..13].copy_from_slice(&512u16.to_le_bytes());
    boot[13] = 1;
    boot[14] = 1;
    boot[16] = 2;
    boot[17] = (ROOT_SECTORS * 16) as u8;
    boot[19..21].copy_from_slice(&(total as u16).to_le_bytes());
    boot[21] = 0xF8;
    boot[22] = FAT_SECTORS as u8;
    boot[510..].copy_from_slice(&[0x55, 0xAA]);

    let mut fat = [0; 512];
    fat[..4].copy_from_slice(&[0xF8, 0xFF, 0xFF, 0xFF]);
    let fats = [start + 1, start + 1 + FAT_SECTORS];
    BTreeMap::from([(0, table), (start, boot), (fats[0], fat), (fats[1], fat)])
}

fn cipher() -> Aes<AesModel> {
    let mut aes = Aes::with_registers(AesModel::default());
    aes.set_key(KeySlot::CTRNAND, KeyKind::Normal, &KEY);
    aes
}

/// Encrypts or decrypts a sector of the NAND.
fn crypt(sector: u32, content: &mut Sector) {
    let hash = Sha::with_registers(ShaModel::default()).sha256(&IDENTIFICATION);
    let start = u128::from_be_bytes(*hash.first_chunk().unwrap());
    let mut counter = start.wrapping_add(u128::from(sector) * 32).to_be_bytes();
    let mut aes = cipher();
    aes.select_key(KeySlot::CTRNAND);
    aes.crypt(Mode::Ctr(&mut counter), content);
}

fn nand() -> Sectors {
    let mut header = [0; 512];
    header[0x100..0x104].copy_from_slice(b"NCSD");
    header[0x110..0x115].copy_from_slice(&[1, 4, 3, 3, 1]);
    let extents = [
        0..0x5_8800,
        0x5_8800..0x5_8980,
        0x5_8980..0x5_A980,
        0x5_A980..0x5_C980,
        PARTITION,
    ];
    for (entry, extent) in header[0x120..]
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(extents)
    {
        entry[..4].copy_from_slice(&extent.start.to_le_bytes());
        entry[4..].copy_from_slice(&(extent.end - extent.start).to_le_bytes());
    }
    let mut nand = Sectors::from([
        (0, header),
        (0x5_8980, [0xF0; 512]),
        (0x5_A980, [0xF1; 512]),
    ]);
    // Everything on the partition is encrypted, also what is empty.
    let plain = volume(VOLUME);
    for sector in PARTITION {
        let mut content = *plain.get(&(sector - PARTITION.start)).unwrap_or(&[0; 512]);
        crypt(sector, &mut content);
        nand.insert(sector, content);
    }
    nand
}

/// Data that the SHA engine of the test takes for a boot ROM.
static BOOT_ROMS: [[u8; 0x1_0000]; 2] = [[0x09; 0x1_0000], [0x11; 0x1_0000]];
const BOOT_ROM_HASHES: [[u8; 32]; 2] = [
    [
        0x2F, 0x88, 0x74, 0x4F, 0xEE, 0xD7, 0x17, 0x85, 0x63, 0x86, 0x40, 0x0A, 0x44, 0xBB, 0xA4,
        0xB9, 0xCA, 0x62, 0xE7, 0x6A, 0x32, 0xC7, 0x15, 0xD4, 0xF3, 0x09, 0xC3, 0x99, 0xBF, 0x28,
        0x16, 0x6F,
    ],
    [
        0x74, 0xDA, 0xAC, 0xE1, 0xF8, 0x06, 0x7B, 0x66, 0xCC, 0x81, 0xFC, 0x30, 0x7A, 0x3F, 0xDB,
        0x50, 0x9C, 0xBE, 0xDC, 0x32, 0xF9, 0x03, 0xAE, 0xBE, 0x90, 0x61, 0x44, 0xDE, 0xA7, 0xA0,
        0x75, 0x12,
    ],
];

/// The SHA engine, but it knows the hashes of [`BOOT_ROMS`].
#[derive(Default)]
struct KnowingSha {
    model: ShaModel,
    known: Option<usize>,
}

impl luma_crypto::Registers for KnowingSha {
    fn read_u8(&mut self, offset: usize) -> u8 {
        self.model.read_u8(offset)
    }
    fn read_u32(&mut self, offset: usize) -> u32 {
        match self.known {
            Some(index) if (0x40..0x60).contains(&offset) => {
                let hash = &BOOT_ROM_HASHES[index][offset - 0x40..][..4];
                u32::from_le_bytes(hash.try_into().unwrap())
            }
            _ => self.model.read_u32(offset),
        }
    }
    fn write_u8(&mut self, offset: usize, value: u8) {
        self.model.write_u8(offset, value);
    }
    fn write_u16(&mut self, offset: usize, value: u16) {
        self.model.write_u16(offset, value);
    }
    fn write_u32(&mut self, offset: usize, value: u32) {
        if offset >= 0x80 {
            self.known = [0x0909_0909, 0x1111_1111]
                .iter()
                .position(|&word| word == value);
        }
        self.model.write_u32(offset, value);
    }
}

struct TestConsole {
    sdmmc: Option<SdmmcModel>,
}

impl Hardware for TestConsole {
    type Sdmmc = SdmmcModel;
    type Aes = AesModel;
    type Sha = KnowingSha;

    fn sdmmc(&mut self) -> SdmmcModel {
        self.sdmmc.take().unwrap()
    }
    fn aes(&mut self) -> AesModel {
        let mut model = AesModel::default();
        Aes::with_registers(&mut model).set_key(KeySlot::CTRNAND, KeyKind::Normal, &KEY);
        model
    }
    fn sha(&mut self) -> KnowingSha {
        KnowingSha::default()
    }
    fn model(&self) -> Model {
        Model {
            new_3ds: false,
            developer: false,
        }
    }
    fn clock(&mut self) -> [u8; 8] {
        [0x30, 0x15, 0x12, 0x04, 0x24, 0x12, 0x26, 0]
    }
    fn device_id(&mut self) -> u32 {
        0x0ABC_DEF1
    }
    fn otp(&mut self) -> [u8; 0x100] {
        std::array::from_fn(|index| index as u8)
    }
    fn read_eeprom(&mut self, output: &mut [u8]) {
        output.fill(0xEE);
    }
    fn boot_roms() -> [&'static [u8]; 2] {
        [&BOOT_ROMS[0], &BOOT_ROMS[1]]
    }
}

type TestStorage = Storage<Drives<TestConsole>>;

fn storage(change: impl FnOnce(&mut SdmmcModel)) -> TestStorage {
    let mut sdmmc = SdmmcModel::default();
    sdmmc.devices[SD].sectors = volume(FILES);
    sdmmc.devices[NAND].sectors = nand();
    change(&mut sdmmc);
    let console = TestConsole { sdmmc: Some(sdmmc) };
    Storage::with_hardware(console, Box::leak(Box::default()))
}

fn model(storage: &mut TestStorage) -> &mut SdmmcModel {
    storage.drives().sdmmc().registers()
}

fn load(storage: &mut TestStorage, path: &str) -> Vec<u8> {
    let mut content = vec![
        0;
        storage
            .size(path)
            .unwrap_or_else(|error| panic!("{path}: {error}")) as usize
    ];
    assert_eq!(storage.read(path, &mut content), Ok(content.len()));
    content
}

/// Creates the usual directories on the CTRNAND.
fn fill_nand(storage: &mut TestStorage) {
    storage.mount(Drive::CtrNand).unwrap();
    for directory in ["nand:/rw", "nand:/rw/sys", "nand:/ro", "nand:/ro/sys"] {
        storage.create_directory(directory).unwrap();
    }
}

#[test]
fn enters_the_main_directory() {
    let mut storage = storage(|_| ());
    assert_eq!(storage.main_drive(), None);
    assert_eq!(storage.enter(Drive::CtrNand), Err(Error::NoMainDirectory));
    assert_eq!(storage.main_drive(), None);
    storage.create_directory("nand:/rw").unwrap();
    storage.enter(Drive::CtrNand).unwrap();
    storage.write("config.ini", b"nand").unwrap();
    storage.enter(Drive::SdCard).unwrap();
    assert_eq!(storage.main_drive(), Some(Drive::SdCard));
    storage.write("config.ini", b"sd").unwrap();
    assert_eq!(load(&mut storage, "nand:/rw/luma/config.ini"), b"nand");
    assert_eq!(load(&mut storage, "sdmc:/luma/config.ini"), b"sd");

    storage.unmount();
    assert_eq!(
        storage.size("sdmc:/luma/config.ini"),
        Err(Error::Fat(FatError::NotMounted))
    );
    storage.enter(Drive::SdCard).unwrap();
    assert_eq!(load(&mut storage, "config.ini"), b"sd");
}

#[test]
fn reads_and_writes_files() {
    let mut storage = storage(|_| ());
    storage.enter(Drive::SdCard).unwrap();
    let content: Vec<u8> = (0..70_000u32)
        .map(|index| ((index * 7) >> 3) as u8)
        .collect();
    storage.write("a/b", &content).unwrap();
    assert_eq!(load(&mut storage, "sdmc:/luma/a/b"), content);
    storage.write("a/b", b"short").unwrap();
    assert_eq!(load(&mut storage, "a/b"), b"short");
    // All directories are missing, also the drive in front does no harm.
    storage.write("sdmc:/x/y/z/file", b"deep").unwrap();
    assert_eq!(load(&mut storage, "/x/y/z/file"), b"deep");

    let mut small = [0; 4];
    assert_eq!(storage.read("a/b", &mut small), Err(Error::TooLarge));
    assert_eq!(small, [0; 4]);
    let missing = Error::Fat(FatError::NoFile);
    assert_eq!(storage.read("none", &mut small), Err(missing));
    assert_eq!(storage.size("none"), Err(missing));
    storage.remove("a/b").unwrap();
    assert_eq!(storage.remove("a/b"), Err(missing));

    let too_much = vec![0; (CLUSTERS as usize + 1) * 512];
    assert_eq!(storage.write("large", &too_much), Err(Error::Full));
}

#[test]
fn lists_and_finds_files() {
    let mut storage = storage(|_| ());
    storage.enter(Drive::SdCard).unwrap();
    assert!(storage.for_each("payloads", |_| true).is_err());
    assert!(storage.find("payloads", "*").is_err());
    for name in ["left_one.firm", "x_two.firm", "x_three.firm"] {
        storage.write(&format!("payloads/{name}"), b"").unwrap();
    }
    let mut names = Vec::new();
    storage
        .for_each("payloads", |name| {
            names.push(name.to_owned());
            names.len() < 2
        })
        .unwrap();
    assert_eq!(names, ["left_one.firm", "x_two.firm"]);
    let found = storage.find("payloads", "x_*.firm").unwrap();
    assert_eq!(found.unwrap().name.as_str(), "x_two.firm");
    assert!(storage.find("payloads", "y_*.firm").unwrap().is_none());
}

#[test]
fn names_crash_dumps() {
    let mut storage = storage(|_| ());
    storage.enter(Drive::SdCard).unwrap();
    assert_eq!(
        storage.dump_name("dumps/arm9").as_str(),
        "crash_dump_00000000.dmp"
    );
    for number in ["0", "1", "3"] {
        storage
            .write(&format!("dumps/arm9/crash_dump_0000000{number}.dmp"), b"")
            .unwrap();
    }
    assert_eq!(
        storage.dump_name("dumps/arm9").as_str(),
        "crash_dump_00000002.dmp"
    );
}

#[test]
fn copies_files() {
    let mut storage = storage(|_| ());
    storage.enter(Drive::SdCard).unwrap();
    let content: Vec<u8> = (0..0x2_1234u32).map(|index| (index >> 5) as u8).collect();
    storage.write("from", &content).unwrap();
    storage.copy("from", "to/file", false).unwrap();
    assert_eq!(load(&mut storage, "to/file"), content);
    storage.write("from", b"new").unwrap();
    storage.copy("from", "to/file", false).unwrap();
    assert_eq!(
        load(&mut storage, "to/file"),
        content,
        "what is there stays"
    );
    storage.copy("from", "to/file", true).unwrap();
    assert_eq!(load(&mut storage, "to/file"), b"new");
    storage.copy("missing", "to/other", true).unwrap();
    assert!(storage.size("to/other").is_err());
    let no_path = Err(Error::Fat(FatError::NoPath));
    assert_eq!(storage.copy("from", "two/missing/file", true), no_path);

    storage.write("large", &vec![1; 3000 * 512]).unwrap();
    assert_eq!(storage.copy("large", "half", true), Err(Error::Full));
    assert_eq!(storage.size("half"), Err(Error::Fat(FatError::NoFile)));
}

#[test]
fn writes_to_the_nand_only_inside_of_the_partition() {
    let mut storage = storage(|_| ());
    let before = nand();
    fill_nand(&mut storage);
    storage.write("nand:/file", &vec![0x5A; 100 * 512]).unwrap();
    let after = model(&mut storage).devices[NAND].sectors.clone();
    let changed: Vec<u32> = after
        .iter()
        .filter(|&(sector, content)| before.get(sector) != Some(content))
        .map(|(&sector, _)| sector)
        .collect();
    let inside = PARTITION.start + VOLUME + 1..PARTITION.end;
    assert!(changed.len() > 100);
    assert!(changed.iter().all(|sector| inside.contains(sector)));

    // The sectors are encrypted, each with its own counter.
    let decrypted = changed.iter().filter(|&&sector| {
        let mut content = after[&sector];
        crypt(sector, &mut content);
        content == [0x5A; 512]
    });
    assert_eq!(decrypted.count(), 100);
    let writes = &model(&mut storage).commands;
    assert!(
        writes
            .iter()
            .all(|command| command.0 == NAND || command.1 != 25)
    );
}

#[test]
fn needs_a_partition_table() {
    let mut storage = storage(|sdmmc| {
        sdmmc.devices[NAND].sectors.get_mut(&0).unwrap()[0x100] = 0;
    });
    assert_eq!(
        storage.mount(Drive::CtrNand),
        Err(Error::Fat(FatError::NotReady))
    );
    assert_eq!(storage.mount(Drive::SdCard), Ok(()));
}

#[test]
fn keeps_a_locked_card() {
    let mut storage = storage(|sdmmc| sdmmc.writable = false);
    storage.mount(Drive::SdCard).unwrap();
    assert_eq!(
        storage.write("sdmc:/file", b"x"),
        Err(Error::Fat(FatError::Disk))
    );
    assert_eq!(model(&mut storage).devices[SD].sectors, volume(FILES));
}

#[test]
fn works_without_a_card() {
    let mut storage = storage(|sdmmc| sdmmc.devices[SD].present = false);
    assert_eq!(
        storage.enter(Drive::SdCard),
        Err(Error::Fat(FatError::NotReady))
    );
    assert_eq!(storage.drives().locate_emunand(0), None);
    fill_nand(&mut storage);
    storage.enter(Drive::CtrNand).unwrap();
}

/// Puts a copy of the NAND on the SD card, with another file in it.
fn with_emunand(offset: u32, header: u32) -> TestStorage {
    let mut other = storage(|_| ());
    fill_nand(&mut other);
    other.write("nand:/which", b"emunand").unwrap();
    let copy = model(&mut other).devices[NAND].sectors.clone();
    let mut storage = storage(|sdmmc| {
        let sd = &mut sdmmc.devices[SD].sectors;
        for (sector, content) in copy {
            sd.insert(offset + if sector == 0 { header } else { sector }, content);
        }
    });
    fill_nand(&mut storage);
    storage.write("nand:/which", b"sysnand").unwrap();
    storage
}

#[test]
fn uses_an_emunand() {
    for (offset, header, index) in [(1, 0, 0), (0, NAND_SECTORS, 0), (0x20_0001, 0, 1)] {
        let mut storage = with_emunand(offset, header);
        let (found, emunand) = storage.drives().locate_emunand(index).unwrap();
        assert_eq!(
            (found, emunand.offset(), emunand.header()),
            (index, offset, header)
        );
        assert_eq!(load(&mut storage, "nand:/which"), b"sysnand");
        assert!(storage.emunand_patcher().is_none());

        storage.use_emunand(Some(emunand));
        assert!(storage.emunand_patcher().is_some());
        assert_eq!(load(&mut storage, "nand:/which"), b"emunand");
        let before = model(&mut storage)
            .devices
            .each_ref()
            .map(|device| device.sectors.clone());
        assert_eq!(
            storage.write("nand:/which", b"x"),
            Err(Error::Fat(FatError::Disk))
        );
        assert!(storage.remove("nand:/which").is_err());
        let after = model(&mut storage)
            .devices
            .each_ref()
            .map(|device| device.sectors.clone());
        assert!(before == after, "an EmuNAND is never written");

        storage.use_emunand(None);
        assert_eq!(load(&mut storage, "nand:/which"), b"sysnand");
    }
}

#[test]
fn stays_in_the_main_directory_on_another_nand() {
    let mut storage = with_emunand(1, 0);
    storage.enter(Drive::CtrNand).unwrap();
    storage.write("file", b"sysnand").unwrap();
    let (_, emunand) = storage.drives().locate_emunand(0).unwrap();
    storage.use_emunand(Some(emunand));
    // The copy has no such directory, and it cannot be created.
    assert!(storage.size("file").is_err());
    storage.use_emunand(None);
    assert_eq!(load(&mut storage, "file"), b"sysnand");
}

#[test]
fn reads_firmware() {
    let mut storage = storage(|_| ());
    fill_nand(&mut storage);
    let mut output = vec![0; 0x50_0000];
    let mut read =
        |storage: &mut TestStorage, kind, new| storage.read_firmware(kind, new, &mut output);
    let missing = Err(Error::Fat(FatError::NoPath));
    assert_eq!(read(&mut storage, FirmwareType::Native, false), missing);

    let content = "nand:/title/00040138/00000002/content";
    for (name, size) in [
        ("0000004c.app", 0x2000),
        ("00000049.app", 0x3000),
        ("00000001.tmd", 0x2000),
        ("readme.app", 0x2000),
    ] {
        storage
            .write(&format!("{content}/{name}"), &vec![1; size])
            .unwrap();
    }
    assert_eq!(
        read(&mut storage, FirmwareType::Native, false),
        Ok(FirmVersion(0x49))
    );
    assert_eq!(read(&mut storage, FirmwareType::Native, true), missing);
    storage
        .write(&format!("{content}/00000012.app"), &[1; 0xE00])
        .unwrap();
    assert_eq!(
        read(&mut storage, FirmwareType::Native, false),
        Err(Error::NoFirmware)
    );

    storage
        .write(
            "nand:/title/00040138/20000102/content/0000000a.app",
            &[1; 0xE01],
        )
        .unwrap();
    assert_eq!(
        read(&mut storage, FirmwareType::Twl, true),
        Ok(FirmVersion(0xA))
    );
    assert_eq!(
        read(&mut storage, FirmwareType::NativePrototype, false),
        Err(Error::NoFirmware)
    );
}

const ESSENTIAL: [(&str, &str); 6] = [
    ("ro/sys", "HWCAL0.dat"),
    ("ro/sys", "HWCAL1.dat"),
    ("rw/sys", "LocalFriendCodeSeed_A"),
    ("rw/sys", "LocalFriendCodeSeed_B"),
    ("rw/sys", "SecureInfo_A"),
    ("rw/sys", "SecureInfo_B"),
];

#[test]
fn updates_after_a_new_version() {
    let mut storage = storage(|_| ());
    fill_nand(&mut storage);
    storage.enter(Drive::SdCard).unwrap();
    for (directory, name) in ESSENTIAL {
        if name != "SecureInfo_B" {
            storage
                .write(&format!("nand:/{directory}/{name}"), name.as_bytes())
                .unwrap();
        }
    }
    storage.write("sdmc:/boot.firm", &[0xB0; 0x1_8000]).unwrap();
    storage.write("sdmc:/luma/config.bin", b"old").unwrap();
    storage.write("nand:/boot.firm", b"old").unwrap();
    storage.create_directory("nand:/rw/luma").unwrap();
    storage.write("nand:/rw/luma/config.bin", b"old").unwrap();
    storage.write("nand:/rw/luma/config.ini", b"stays").unwrap();

    storage.upgrade("sdmc:/boot.firm", 2).unwrap();
    assert_eq!(load(&mut storage, "nand:/boot.firm"), [0xB0; 0x1_8000]);
    let backups = "sdmc:/luma/backups/0ABCDEF1";
    for (_, name) in ESSENTIAL {
        let path = format!("{backups}/{name}");
        if name == "SecureInfo_B" {
            assert!(storage.size(&path).is_err());
        } else {
            assert_eq!(load(&mut storage, &path), name.as_bytes());
        }
    }
    let otp: Vec<u8> = (0..=255).collect();
    assert_eq!(load(&mut storage, &format!("{backups}/otp.bin")), otp);
    assert_eq!(
        load(&mut storage, &format!("{backups}/HWCAL_01_EEPROM.dat")),
        [0xEE; 0x1000]
    );
    assert!(load(&mut storage, &format!("{backups}/boot9.bin")) == BOOT_ROMS[0]);
    assert!(load(&mut storage, &format!("{backups}/boot11.bin")) == BOOT_ROMS[1]);
    assert!(storage.size("sdmc:/luma/config.bin").is_err());
    assert!(storage.size("nand:/rw/luma/config.bin").is_err());
    assert_eq!(load(&mut storage, "nand:/rw/luma/config.ini"), b"stays");
    assert!(storage.for_each("sdmc:/luma/payloads", |_| true).is_ok());
    assert!(storage.for_each("nand:/rw/luma/payloads", |_| true).is_ok());

    // Backups with the right size stay, others are made again.
    storage
        .write(&format!("{backups}/otp.bin"), &[7; 0x100])
        .unwrap();
    storage
        .write(&format!("{backups}/boot9.bin"), &[7; 0x100])
        .unwrap();
    storage.upgrade("sdmc:/boot.firm", 1).unwrap();
    assert_eq!(
        load(&mut storage, &format!("{backups}/otp.bin")),
        [7; 0x100]
    );
    assert!(load(&mut storage, &format!("{backups}/boot9.bin")) == BOOT_ROMS[0]);
}

#[test]
fn updates_without_the_nand() {
    let mut storage = storage(|_| ());
    fill_nand(&mut storage);
    storage.enter(Drive::SdCard).unwrap();
    storage.write("sdmc:/boot.firm", b"new").unwrap();
    storage.write("nand:/rw/luma/config.bin", b"old").unwrap();
    storage
        .write("sdmc:/luma/.i_am_fine_with_outdated_luma_on_nand", b"")
        .unwrap();
    let before = model(&mut storage).devices[NAND].sectors.clone();
    storage.upgrade("sdmc:/boot.firm", 1).unwrap();
    assert!(model(&mut storage).devices[NAND].sectors == before);
    assert_eq!(storage.size("backups/0ABCDEF1/otp.bin"), Ok(0x100));
    assert!(
        storage
            .size("backups/0ABCDEF1/HWCAL_01_EEPROM.dat")
            .is_err()
    );
}

#[test]
fn updates_when_it_runs_from_the_nand() {
    let mut storage = storage(|_| ());
    fill_nand(&mut storage);
    storage.enter(Drive::CtrNand).unwrap();
    storage.write("nand:/boot.firm", b"running").unwrap();
    storage.upgrade("nand:/boot.firm", 1).unwrap();
    assert_eq!(load(&mut storage, "nand:/boot.firm"), b"running");
    assert_eq!(
        storage.size("nand:/rw/luma/backups/0ABCDEF1/otp.bin"),
        Ok(0x100)
    );
}
