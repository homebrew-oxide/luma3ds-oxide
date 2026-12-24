// SPDX-License-Identifier: GPL-3.0-or-later
//! The drivers on the model, against the examples of the standards.

use luma_crypto::model::{AesModel, ShaModel};
use luma_crypto::{Aes, Block, KeyKind, KeySlot, Mode, Sha};

const SLOT: KeySlot = KeySlot::new(0x2A);

fn hex<const SIZE: usize>(text: &str) -> [u8; SIZE] {
    assert_eq!(text.len(), 2 * SIZE);
    core::array::from_fn(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).unwrap())
}

fn aes(key: &Block) -> Aes<AesModel> {
    let mut aes = Aes::with_registers(AesModel::default());
    aes.set_key(SLOT, KeyKind::Normal, key);
    aes.select_key(SLOT);
    aes
}

/// NIST SP 800-38A, appendix F.
const KEY: &str = "2b7e151628aed2a6abf7158809cf4f3c";
const TEXT: &str = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51\
                    30c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710";

fn check_mode(mode: fn(&mut Block) -> Mode<'_>, vector: &str, input: &str, output: &str) {
    let expected: [u8; 0x40] = hex(output);
    // With and without the alignment of a word.
    for shift in 0..4 {
        let mut buffer = [0; 0x44];
        let data = &mut buffer[shift..][..0x40];
        data.copy_from_slice(&hex::<0x40>(input));
        aes(&hex(KEY)).crypt(mode(&mut hex(vector)), data);
        assert_eq!(data, expected);
    }
    // In two parts.
    let mut data: [u8; 0x40] = hex(input);
    let mut vector = hex(vector);
    let mut aes = aes(&hex(KEY));
    let (first, second) = data.split_at_mut(0x10);
    aes.crypt(mode(&mut vector), first);
    aes.crypt(mode(&mut vector), second);
    assert_eq!(data, expected);
}

#[test]
fn ecb() {
    let encrypted = "3ad77bb40d7a3660a89ecaf32466ef97f5d3d58503b9699de785895a96fdbaaf\
                     43b1cd7f598ece23881b00e3ed0306887b0c785e27e8ad3f8223207104725dd4";
    let unused = "00000000000000000000000000000000";
    check_mode(|_| Mode::EcbEncrypt, unused, TEXT, encrypted);
    check_mode(|_| Mode::EcbDecrypt, unused, encrypted, TEXT);
}

#[test]
fn cbc() {
    let vector = "000102030405060708090a0b0c0d0e0f";
    let encrypted = "7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b2\
                     73bed6b8e3c1743b7116e69e222295163ff1caa1681fac09120eca307586e1a7";
    check_mode(|vector| Mode::CbcEncrypt(vector), vector, TEXT, encrypted);
    check_mode(|vector| Mode::CbcDecrypt(vector), vector, encrypted, TEXT);
}

#[test]
fn ctr() {
    let counter = "f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff";
    let encrypted = "874d6191b620e3261bef6864990db6ce9806f66b7970fdff8617187bb9fffdff\
                     5ae4df3edbd5d35e5b4f09020db03eab1e031dda2fbe03d1792170a0f3009cee";
    check_mode(|counter| Mode::Ctr(counter), counter, TEXT, encrypted);
    check_mode(|counter| Mode::Ctr(counter), counter, encrypted, TEXT);
}

#[test]
fn ctr_carries_into_all_words() {
    let mut counter = [0xFF; 16];
    let mut data = [0; 0x20];
    aes(&hex(KEY)).crypt(Mode::Ctr(&mut counter), &mut data);
    assert_eq!(counter[..15], [0; 15]);
    assert_eq!(counter[15], 1);
    let mut second = [0; 0x10];
    aes(&hex(KEY)).crypt(Mode::EcbEncrypt, &mut second);
    assert_eq!(data[0x10..], second);
}

#[test]
fn more_blocks_than_the_engine_counts() {
    let data: Vec<u8> = (0..0x2_0001_u32)
        .flat_map(|block| u128::from(block.wrapping_mul(0x9E37_79B9)).to_le_bytes())
        .collect();
    for mode in [
        |vector| Mode::Ctr(vector),
        |vector| Mode::CbcDecrypt(vector),
        |vector| Mode::CbcEncrypt(vector),
    ] as [fn(&mut Block) -> Mode<'_>; 3]
    {
        let mut whole = data.clone();
        let mut whole_vector = [0x55; 16];
        aes(&hex(KEY)).crypt(mode(&mut whole_vector), &mut whole);

        let mut parts = data.clone();
        let mut vector = [0x55; 16];
        let mut aes = aes(&hex(KEY));
        for part in parts.chunks_mut(0x1_2340) {
            aes.crypt(mode(&mut vector), part);
        }
        assert!(whole == parts);
        assert_eq!(whole_vector, vector);
    }
}

#[test]
fn incomplete_blocks_stay() {
    let mut data = [0x11; 0x1F];
    aes(&hex(KEY)).crypt(Mode::EcbEncrypt, &mut data);
    assert_ne!(data[..0x10], [0x11; 0x10]);
    assert_eq!(data[0x10..], [0x11; 0xF]);
    aes(&hex(KEY)).crypt(Mode::EcbEncrypt, &mut []);
}

/// FIPS 180-4, examples of NIST.
#[test]
fn hashes() {
    let mut sha = Sha::with_registers(ShaModel::default());
    let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    assert_eq!(
        sha.sha256(b"abc"),
        hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    );
    assert_eq!(
        sha.sha256(long),
        hex("248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1")
    );
    assert_eq!(
        sha.sha224(b"abc"),
        hex("23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7")
    );
    assert_eq!(
        sha.sha224(long),
        hex("75388b16512776cc5dba5da1fd890150b0c6455cb4f58b1952522525")
    );
    assert_eq!(
        sha.sha1(b"abc"),
        hex("a9993e364706816aba3e25717850c26c9cd0d89d")
    );
    assert_eq!(
        sha.sha1(long),
        hex("84983e441c3bd26ebaae4aa1f95129e5e54670f1")
    );
}

#[test]
fn hashes_of_all_sizes_and_alignments() {
    use sha2::Digest;

    let data: Vec<u8> = (0..0x110_u32)
        .map(|at| ((at * 7) ^ (at >> 3)) as u8)
        .collect();
    let mut sha = Sha::with_registers(ShaModel::default());
    for start in 0..4 {
        for size in 0..=0x100 {
            let data = &data[start..start + size];
            assert_eq!(sha.sha256(data)[..], sha2::Sha256::digest(data)[..]);
        }
    }
}
