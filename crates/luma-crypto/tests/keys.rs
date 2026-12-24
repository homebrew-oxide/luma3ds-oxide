// SPDX-License-Identifier: GPL-3.0-or-later
//! Everything that uses keys, with made-up ones. The expected values come from another AES.

use aes::Aes128;
use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use luma_arm9_hw::soc::Model;
use luma_crypto::model::{AesModel, ShaModel};
use luma_crypto::*;
use luma_headers::{Arm9Bin, Ncch, Ticket};
use sha2::{Digest, Sha256};

const RETAIL: Model = Model {
    new_3ds: false,
    developer: false,
};
const DEVELOPER: Model = Model {
    new_3ds: true,
    developer: true,
};

fn encrypt(key: Block, block: Block) -> Block {
    let mut block = block.into();
    Aes128::new(&key.into()).encrypt_block(&mut block);
    block.into()
}

fn decrypt(key: Block, block: Block) -> Block {
    let mut block = block.into();
    Aes128::new(&key.into()).decrypt_block(&mut block);
    block.into()
}

fn xor(a: Block, b: Block) -> Block {
    core::array::from_fn(|at| a[at] ^ b[at])
}

fn ctr(key: Block, counter: u128, data: &mut [u8]) {
    for (index, block) in (0..).zip(data.as_chunks_mut().0) {
        let counter = counter.wrapping_add(index).to_be_bytes();
        *block = xor(*block, encrypt(key, counter));
    }
}

fn cbc_encrypt(key: Block, mut vector: Block, data: &mut [u8]) {
    for block in data.as_chunks_mut().0 {
        *block = encrypt(key, xor(*block, vector));
        vector = *block;
    }
}

/// Another value for every name.
fn made_up<const SIZE: usize>(key: &mut Key<SIZE>) -> [u8; SIZE] {
    let hash = Sha256::digest(key.name);
    let value = core::array::from_fn(|at| hash[at]);
    key.value = Some(value);
    value
}

fn hash_of(name: &str) -> Block {
    *Sha256::digest(name).first_chunk().unwrap()
}

fn sources() -> TwlSources {
    TwlSources {
        console_id: 0x0123_4567_89AB_CDEF,
        key_x_2: [0x12; 16],
        key_y_2: [0x22; 16],
        key_x_3: [0x13; 8],
        key_y_3: [0x23; 12],
    }
}

fn words(low: u32, second: u32, third: u32, high: u32) -> Block {
    let value = [low, second, third, high].map(u128::from);
    (value[3] << 96 | value[2] << 64 | value[1] << 32 | value[0]).to_be_bytes()
}

fn reversed(mut block: Block) -> Block {
    block.reverse();
    block
}

#[test]
fn slots_of_a_retail_console() {
    let mut keys = Keys::NONE;
    let key_y_0x24 = made_up(&mut keys.key_y_0x24);
    let key_x_0x25 = made_up(&mut keys.key_x_0x25_retail);
    let key_y_0x2f = made_up(&mut keys.key_y_0x2f_retail);
    let secret_1 = made_up(&mut keys.secret_key_1_retail);
    let secret_2 = made_up(&mut keys.secret_key_2_retail);
    let source_0x18 = made_up(&mut keys.key_x_0x18_source);
    let mut source_0x19 = made_up(&mut keys.key_x_0x19_source);
    let end = u32::from_le_bytes(made_up(&mut keys.twl_key_y_3_retail_end));
    let mask = u64::from_le_bytes(made_up(&mut keys.twl_console_id_mask));

    let mut aes = AesModel::default();
    let id = set_up_key_slots(
        &mut Aes::with_registers(&mut aes),
        &keys,
        RETAIL,
        &sources(),
    )
    .unwrap();
    assert_eq!(id, 0x0123_4567_89AB_CDEF ^ mask | 0x8000_0000);

    assert_eq!(aes.key(0x24)[2], key_y_0x24);
    assert_eq!(aes.key(0x25)[1], key_x_0x25);
    assert_eq!(aes.key(0x2F)[2], key_y_0x2f);
    // Only the New 3DS has this one.
    assert_eq!(aes.key(0x05), [[0; 16]; 3]);
    assert_eq!(aes.key(0x18)[1], decrypt(secret_1, source_0x18));
    for slot in 0x19..=0x1F {
        assert_eq!(aes.key(slot)[1], decrypt(secret_2, source_0x19));
        source_0x19[15] = source_0x19[15].wrapping_add(1);
    }

    let (low, high) = (id as u32, (id >> 32) as u32);
    assert_eq!(aes.key(1)[1], words(0, 0, high, low));
    assert_eq!(aes.key(2)[1..], [[0x12; 16], [0x22; 16]]);
    assert_eq!(aes.key(3)[1], words(low, 0x1313_1313, 0x1313_1313, high));
    let word = 0x2323_2323;
    assert_eq!(aes.key(3)[2], words(word, word, word, end));
}

#[test]
fn slots_of_a_new_console_for_developers() {
    let mut keys = Keys::NONE;
    made_up(&mut keys.key_y_0x24);
    let key_x_0x25 = made_up(&mut keys.key_x_0x25_dev);
    let key_y_0x2f = made_up(&mut keys.key_y_0x2f_dev);
    let key_y_0x05 = made_up(&mut keys.key_y_0x05);
    let secret_1 = made_up(&mut keys.secret_key_1_dev);
    let secret_2 = made_up(&mut keys.secret_key_2_dev);
    let source_0x18 = made_up(&mut keys.key_x_0x18_source);
    let source_0x19 = made_up(&mut keys.key_x_0x19_source);
    let twl_y_2 = made_up(&mut keys.twl_key_y_2_dev);
    let twl_y_3 = made_up(&mut keys.twl_key_y_3_dev);
    let twl_x_3 = made_up(&mut keys.twl_key_x_3_dev);

    let mut aes = AesModel::default();
    let id = set_up_key_slots(
        &mut Aes::with_registers(&mut aes),
        &keys,
        DEVELOPER,
        &sources(),
    )
    .unwrap();
    assert_eq!(id, 0x0123_4567_89AB_CDEF);
    assert_eq!(aes.key(0x25)[1], key_x_0x25);
    assert_eq!(aes.key(0x2F)[2], key_y_0x2f);
    assert_eq!(aes.key(0x05)[2], key_y_0x05);
    assert_eq!(aes.key(0x18)[1], decrypt(secret_1, source_0x18));
    assert_eq!(aes.key(0x19)[1], decrypt(secret_2, source_0x19));
    assert_eq!(aes.key(2)[2], reversed(twl_y_2));
    assert_eq!(aes.key(3)[2], reversed(twl_y_3));
    let middle = u64::from_le_bytes(twl_x_3);
    let middle = (middle as u32, (middle >> 32) as u32);
    assert_eq!(
        aes.key(3)[1],
        words(0x89AB_CDEF, middle.0, middle.1, 0x0123_4567)
    );
}

#[test]
fn missing_keys_have_names() {
    let mut aes = Aes::with_registers(AesModel::default());
    let result = set_up_key_slots(&mut aes, &Keys::NONE, RETAIL, &sources());
    assert_eq!(result, Err(MissingKey("key_y_0x24")));
    assert_eq!(
        MissingKey("key_y_0x24").to_string(),
        "This build of Luma3DS has no key\nkey_y_0x24."
    );
}

const SECTION_SIZE: usize = 0x340;

/// A section whose decrypted code starts with `start`.
fn arm9_section(version: u8, secret: Block, start: u32) -> (Vec<u8>, Vec<u8>) {
    let key_x = hash_of("key x");
    let mut header: Arm9Bin = bytemuck::Zeroable::zeroed();
    let encrypted = encrypt(secret, key_x);
    if version == 0xFF {
        header.key_x = encrypted;
        header.magic = [0xFF; 4];
    } else {
        header.slot_0x16_key_x = encrypted;
        header.magic = [b'K', b'9', b'L', version];
    }
    header.key_y = hash_of("key y");
    header.counter = hash_of("counter");
    header.size[..3].copy_from_slice(b"832");

    let mut code: Vec<u8> = (0..SECTION_SIZE as u32 + 0x20)
        .map(|at| (at * 3) as u8)
        .collect();
    code[..4].copy_from_slice(&start.to_le_bytes());
    let mut section = vec![0; 0x800];
    section[..size_of::<Arm9Bin>()].copy_from_slice(bytemuck::bytes_of(&header));
    let plain = [&section[..], &code].concat();

    let key = AesModel::mix(key_x, header.key_y);
    let counter = u128::from_be_bytes(header.counter);
    ctr(key, counter, &mut code[..SECTION_SIZE]);
    section.extend(code);
    (section, plain)
}

#[test]
fn arm9_sections_of_all_loaders() {
    let mut keys = Keys::NONE;
    let retail_1 = made_up(&mut keys.secret_key_1_retail);
    let retail_2 = made_up(&mut keys.secret_key_2_retail);
    let dev_1 = made_up(&mut keys.secret_key_1_dev);
    let dev_2 = made_up(&mut keys.secret_key_2_dev);
    for (version, retail, developer) in [
        (0xFF, retail_1, dev_1),
        (b'1', retail_1, dev_1),
        (b'2', retail_2, dev_2),
    ] {
        for (secret, model) in [(retail, RETAIL), (developer, DEVELOPER)] {
            for start in [0x4770_4770, 0xB086_2000] {
                let mut aes = Aes::with_registers(AesModel::default());
                let (mut section, plain) = arm9_section(version, secret, start);
                decrypt_arm9_section(&mut aes, &keys, model, &mut section).unwrap();
                assert!(section == plain);
                // There is nothing left to do now.
                decrypt_arm9_section(&mut aes, &Keys::NONE, model, &mut section).unwrap();
                assert!(section == plain);
            }
            let mut aes = Aes::with_registers(AesModel::default());
            let (mut section, _) = arm9_section(version, secret, 0);
            assert_eq!(
                decrypt_arm9_section(&mut aes, &keys, model, &mut section),
                Err(Arm9SectionError::Decryption)
            );
        }
    }
}

#[test]
fn damaged_arm9_sections() {
    let mut keys = Keys::NONE;
    let secret = made_up(&mut keys.secret_key_2_retail);
    let mut aes = Aes::with_registers(AesModel::default());
    let mut decrypt = |keys: &Keys, section: &mut [u8]| {
        decrypt_arm9_section(&mut aes, keys, RETAIL, section).unwrap_err()
    };
    let (mut section, _) = arm9_section(b'2', secret, 0xB086_2000);
    assert_eq!(
        decrypt(&Keys::NONE, &mut section.clone()),
        MissingKey("secret_key_2_retail").into()
    );
    let error = decrypt(&keys, &mut section[..0xA00]);
    assert_eq!(error, Arm9SectionError::Decryption);
    assert_eq!(error.to_string(), "Failed to decrypt the Arm9 binary.");
    assert_eq!(
        decrypt(&keys, &mut section[..0x7FF]),
        Arm9SectionError::Decryption
    );
}

const NCCH_KEY_X: Block = [0x2C; 16];
const FIRM_SIZE: usize = 0x600;

/// An NCCH with a FIRM. Also returns that FIRM.
fn ncch() -> (Vec<u8>, Vec<u8>) {
    let mut header: Ncch = bytemuck::Zeroable::zeroed();
    header.signature[..16].copy_from_slice(&hash_of("signature"));
    header.magic = *b"NCCH";
    header.partition_id = *b"\x02\x00\x00\x00\x38\x01\x04\x00";
    header.exefs_offset = 5;
    header.exefs_size = 1 + FIRM_SIZE as u32 / 0x200;
    let mut firm: Vec<u8> = (0..FIRM_SIZE as u32).map(|at| (at * 5) as u8).collect();
    firm[..4].copy_from_slice(b"FIRM");

    let mut data = bytemuck::bytes_of(&header).to_vec();
    data.resize(0xC00, 0);
    let key = AesModel::mix(NCCH_KEY_X, hash_of("signature"));
    let mut encrypted = firm.clone();
    let counter = 0x0004_0138_0000_0002_0200_0000_0000_0000 + 0x20;
    ctr(key, counter, &mut encrypted);
    data.extend(encrypted);
    data.extend([0x77; 0x200]);
    (data, firm)
}

fn aes_with_ncch_key() -> Aes<AesModel> {
    let mut aes = Aes::with_registers(AesModel::default());
    aes.set_key(KeySlot::NCCH, KeyKind::X, &NCCH_KEY_X);
    aes
}

#[test]
fn firm_in_ncch() {
    let (data, firm) = ncch();
    let mut decrypted = data.clone();
    assert_eq!(
        decrypt_exefs(&mut aes_with_ncch_key(), &mut decrypted),
        Some(FIRM_SIZE)
    );
    assert!(decrypted[..FIRM_SIZE] == firm);

    let change = |offset: usize, value: u8| {
        let mut data = data.clone();
        data[offset] = value;
        decrypt_exefs(&mut aes_with_ncch_key(), &mut data)
    };
    // Magic, ExeFS offset, ExeFS size in two ways, and the key.
    assert_eq!(change(0x100, 0), None);
    assert_eq!(change(0x1A0, 6), None);
    assert_eq!(change(0x1A5, 0x21), None);
    assert_eq!(change(0x1A4, 0), None);
    assert_eq!(change(0, 0), None);
    let short = &mut data.clone()[..0xD00];
    assert_eq!(decrypt_exefs(&mut aes_with_ncch_key(), short), None);
}

#[test]
fn title_from_the_update_servers() {
    let mut keys = Keys::NONE;
    let common = made_up(&mut keys.common_key_y_1);
    let common_x = [0x3D; 16];
    let title_key = hash_of("title key");
    let (mut data, firm) = ncch();
    cbc_encrypt(title_key, [0; 16], &mut data);

    let mut ticket: Ticket = bytemuck::Zeroable::zeroed();
    ticket.issuer[..4].copy_from_slice(b"Root");
    ticket.title_id = *b"\x00\x04\x01\x38\x00\x00\x00\x02";
    ticket.title_key = title_key;
    let mut vector = [0; 16];
    vector[..8].copy_from_slice(&ticket.title_id);
    cbc_encrypt(
        AesModel::mix(common_x, common),
        vector,
        &mut ticket.title_key,
    );

    let mut aes = aes_with_ncch_key();
    aes.set_key(KeySlot::COMMON, KeyKind::X, &common_x);
    let mut decrypted = data.clone();
    let size = data.len();
    assert_eq!(
        decrypt_title(&mut aes, &keys, &ticket, &mut decrypted, size),
        Ok(Some(FIRM_SIZE))
    );
    assert!(decrypted[..FIRM_SIZE] == firm);
    assert_eq!(
        decrypt_title(&mut aes, &Keys::NONE, &ticket, &mut data, size),
        Err(MissingKey("common_key_y_1"))
    );
    ticket.issuer[0] = b'r';
    assert_eq!(
        decrypt_title(&mut aes, &keys, &ticket, &mut data, size),
        Ok(None)
    );
}

struct Disk(Vec<u8>);

impl Sectors for Disk {
    type Error = ();

    fn read(&mut self, first: u32, data: &mut [u8]) -> Result<(), ()> {
        let start = first as usize * 0x200;
        data.copy_from_slice(self.0.get(start..start + data.len()).ok_or(())?);
        Ok(())
    }

    fn write(&mut self, first: u32, data: &[u8]) -> Result<(), ()> {
        let start = first as usize * 0x200;
        let target = self.0.get_mut(start..start + data.len()).ok_or(())?;
        target.copy_from_slice(data);
        Ok(())
    }
}

#[test]
fn ctrnand() {
    const CID: Block = [0x5C; 16];
    let counter = u128::from_be_bytes(*Sha256::digest(CID).first_chunk().unwrap());
    for (new_3ds, slot, table) in [(false, 0x04, 0), (true, 0x05, 0), (true, 0x05, 0x27)] {
        let model = Model {
            new_3ds,
            developer: false,
        };
        let key = hash_of("ctrnand");
        // The partition starts at sector 9, its file system 3 sectors later.
        let mut plain: Vec<u8> = (0..0x5000_u32).map(|at| ((at * 11) >> 4) as u8).collect();
        plain[9 * 0x200 + 0x1C6..][..4].copy_from_slice(&3_u32.to_le_bytes());
        let mut disk = plain.clone();
        ctr(key, counter, &mut disk);
        let mut header = [0; 0x200];
        // Another type, the DSi partition with the same type, and the one that counts.
        header[0x110..0x114].copy_from_slice(&[1, 4, 1, 1]);
        for (index, start) in [2_u8, 3, 9, 4].into_iter().enumerate() {
            header[0x120 + 8 * index] = start;
        }
        disk[table as usize * 0x200..][..0x200].copy_from_slice(&header);
        let mut disk = Disk(disk);

        let aes = &mut Aes::with_registers(AesModel::default());
        aes.set_key(KeySlot::new(slot), KeyKind::Normal, &key);
        let sha = &mut Sha::with_registers(ShaModel::default());
        let nand = CtrNand::open(aes, sha, model, &CID, &mut disk, table).unwrap();

        let start = 12 * 0x200;
        let mut data = [0; 0x600];
        nand.read(aes, &mut disk, 2, &mut data).unwrap();
        assert!(data == plain[start + 0x400..][..0x600]);

        let new: Vec<u8> = (0..0x600_u32).map(|at| (at * 13) as u8).collect();
        nand.write(aes, &mut disk, 1, &new, &mut [0; 0x4FF])
            .unwrap();
        plain[start + 0x200..][..0x600].copy_from_slice(&new);
        let mut decrypted = disk.0[0x1200..0x4E00].to_vec();
        ctr(key, counter + 0x120, &mut decrypted);
        assert!(decrypted == plain[0x1200..0x4E00]);
        assert_eq!(nand.read(aes, &mut disk, 0x100, &mut data), Err(()));

        disk.0[table as usize * 0x200..][..0x200].fill(0);
        let result = CtrNand::open(aes, sha, model, &CID, &mut disk, table);
        assert_eq!(result, Err(NandError::NoPartition));
        let result = CtrNand::open(aes, sha, model, &CID, &mut disk, 0x1000);
        assert_eq!(result, Err(NandError::Device(())));
    }
}

#[test]
fn pin() {
    let key = hash_of("ctrnand");
    let mut aes = Aes::with_registers(AesModel::default());
    aes.set_key(KeySlot::CTRNAND, KeyKind::Normal, &key);
    let mut sha = Sha::with_registers(ShaModel::default());
    let expected = Sha256::digest(encrypt(key, xor([0x5C; 16], *b"a pin and zeroes")));
    let hash = pin_hash(&mut aes, &mut sha, [0x5C; 16], b"a pin and zeroes");
    assert_eq!(hash[..], expected[..]);
}
