// SPDX-License-Identifier: GPL-3.0-or-later
//! Software that behaves like the AES and SHA engines, as far as the drivers use them.

extern crate alloc;

use alloc::collections::VecDeque;

use ::aes::Aes128;
use ::aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use sha2::Digest;

use crate::{Block, Registers};

const BIG_ENDIAN_INPUT: u32 = 1 << 23;
const BIG_ENDIAN_OUTPUT: u32 = 1 << 22;
const ORDERED_INPUT: u32 = 1 << 25;
const ORDERED_OUTPUT: u32 = 1 << 24;

/// Changes between four words of a register and the order of the AES standard.
fn convert(mut words: [u32; 4], big_endian: bool, ordered: bool) -> Block {
    if !ordered {
        words.reverse();
    }
    let mut block = [0; 16];
    for (bytes, word) in block.as_chunks_mut().0.iter_mut().zip(words) {
        *bytes = if big_endian {
            word.to_le_bytes()
        } else {
            word.to_be_bytes()
        };
    }
    block
}

fn convert_back(block: Block, big_endian: bool, ordered: bool) -> [u32; 4] {
    let mut words = [0; 4];
    for (word, bytes) in words.iter_mut().zip(block.as_chunks().0) {
        *word = if big_endian {
            u32::from_le_bytes(*bytes)
        } else {
            u32::from_be_bytes(*bytes)
        };
    }
    if !ordered {
        words.reverse();
    }
    words
}

/// The AES engine.
///
/// It makes normal keys out of X and Y in another way than the console, whose way needs a secret
/// constant.
#[derive(Clone, Debug)]
pub struct AesModel {
    control: u32,
    block_count: u32,
    key_select: u8,
    key_control: u8,
    /// Normal key, X and Y of each slot, in the order of the AES standard.
    keys: [[Block; 3]; 0x40],
    key_words: [VecDeque<u32>; 3],
    twl_words: [[[u32; 4]; 3]; 4],
    active_key: Block,
    counter_words: [u32; 4],
    vector: Block,
    blocks_left: u32,
    input: VecDeque<u32>,
    output: VecDeque<u32>,
}

impl Default for AesModel {
    fn default() -> Self {
        Self {
            control: 0,
            block_count: 0,
            key_select: 0,
            key_control: 0,
            keys: [[[0; 16]; 3]; 0x40],
            key_words: [const { VecDeque::new() }; 3],
            twl_words: [[[0; 4]; 3]; 4],
            active_key: [0; 16],
            counter_words: [0; 4],
            vector: [0; 16],
            blocks_left: 0,
            input: VecDeque::new(),
            output: VecDeque::new(),
        }
    }
}

impl AesModel {
    /// Normal key, X and Y of a slot.
    pub fn key(&self, slot: u8) -> [Block; 3] {
        self.keys[usize::from(slot)]
    }

    /// The normal key that this model makes from X and Y.
    pub fn mix(x: Block, y: Block) -> Block {
        let (x, y) = (u128::from_be_bytes(x), u128::from_be_bytes(y));
        let mixed = (x.rotate_left(3) ^ y).wrapping_mul(0x1_0000_0001_0000_0001_0000_0001);
        mixed.rotate_left(41).to_be_bytes()
    }

    fn set_key(&mut self, slot: usize, kind: usize, key: Block) {
        let keys = &mut self.keys[slot];
        keys[kind] = key;
        if kind == 2 {
            keys[0] = Self::mix(keys[1], key);
        }
    }

    fn flag(&self, bit: u32) -> bool {
        self.control & bit != 0
    }

    fn process(&mut self) {
        while self.blocks_left != 0 && self.input.len() >= 4 && self.output.len() <= 12 {
            let words = core::array::from_fn(|_| self.input.pop_front().unwrap());
            let input = convert(words, self.flag(BIG_ENDIAN_INPUT), self.flag(ORDERED_INPUT));
            let output = self.crypt(input);
            self.output.extend(convert_back(
                output,
                self.flag(BIG_ENDIAN_OUTPUT),
                self.flag(ORDERED_OUTPUT),
            ));
            self.blocks_left -= 1;
        }
    }

    fn crypt(&mut self, input: Block) -> Block {
        let cipher = Aes128::new(&self.active_key.into());
        let encrypt = |block: Block| {
            let mut block = block.into();
            cipher.encrypt_block(&mut block);
            Block::from(block)
        };
        let decrypt = |block: Block| {
            let mut block = block.into();
            cipher.decrypt_block(&mut block);
            Block::from(block)
        };
        let xor = |a: Block, b: Block| core::array::from_fn(|index| a[index] ^ b[index]);
        match self.control >> 27 & 7 {
            2 => {
                let stream = encrypt(self.vector);
                let counter = u128::from_be_bytes(self.vector).wrapping_add(1);
                self.vector = counter.to_be_bytes();
                xor(input, stream)
            }
            4 => {
                let output = xor(decrypt(input), self.vector);
                self.vector = input;
                output
            }
            5 => {
                self.vector = encrypt(xor(input, self.vector));
                self.vector
            }
            6 => decrypt(input),
            7 => encrypt(input),
            _ => panic!("the model has no CCM"),
        }
    }
}

impl Registers for AesModel {
    fn read_u8(&mut self, offset: usize) -> u8 {
        match offset {
            0x10 => self.key_select,
            0x11 => self.key_control,
            _ => panic!("byte read from register {offset:#x}"),
        }
    }

    fn read_u32(&mut self, offset: usize) -> u32 {
        match offset {
            0x00 => {
                let queues = self.input.len() as u32 | (self.output.len() as u32) << 5;
                let busy = u32::from(self.blocks_left != 0) << 31;
                self.control & 0x7BFF_FC00 | queues | busy
            }
            0x0C => {
                let word = self.output.pop_front().expect("empty output queue");
                self.process();
                word
            }
            _ => panic!("read from register {offset:#x}"),
        }
    }

    fn write_u8(&mut self, offset: usize, value: u8) {
        match offset {
            0x10 => self.key_select = value & 0x3F,
            0x11 => {
                self.key_control = value & 0x7F;
                if value & 0x80 != 0 {
                    self.key_words.iter_mut().for_each(VecDeque::clear);
                }
            }
            _ => panic!("byte write to register {offset:#x}"),
        }
    }

    fn write_u16(&mut self, offset: usize, _: u16) {
        panic!("halfword write to register {offset:#x}");
    }

    fn write_u32(&mut self, offset: usize, value: u32) {
        match offset {
            0x00 => {
                self.control = value;
                if value & 1 << 10 != 0 {
                    self.input.clear();
                }
                if value & 1 << 11 != 0 {
                    self.output.clear();
                }
                if value & 1 << 26 != 0 {
                    self.active_key = self.keys[usize::from(self.key_select)][0];
                }
                if value & 1 << 31 != 0 {
                    self.blocks_left = self.block_count >> 16;
                    // The lowest word is always the first one here.
                    let big_endian = self.flag(BIG_ENDIAN_INPUT);
                    self.vector = convert(self.counter_words, big_endian, false);
                }
            }
            0x04 => self.block_count = value,
            0x08 => {
                assert!(self.input.len() < 16, "full input queue");
                self.input.push_back(value);
                self.process();
            }
            0x20..0x30 => self.counter_words[(offset - 0x20) / 4] = value,
            0x40..0x100 => {
                let index = (offset - 0x40) / 4;
                let (slot, kind, word) = (index / 12, index / 4 % 3, index % 4);
                self.twl_words[slot][kind][word] = value;
                if kind != 2 || word == 3 {
                    let key = convert(self.twl_words[slot][kind], false, false);
                    self.set_key(slot, kind, key);
                }
            }
            0x100 | 0x104 | 0x108 => {
                let kind = (offset - 0x100) / 4;
                self.key_words[kind].push_back(value);
                if self.key_words[kind].len() == 4 {
                    let queue = &mut self.key_words[kind];
                    let words = core::array::from_fn(|_| queue.pop_front().unwrap());
                    let ordered = self.flag(ORDERED_INPUT);
                    let key = convert(words, self.flag(BIG_ENDIAN_INPUT), ordered);
                    self.set_key(usize::from(self.key_control & 0x3F), kind, key);
                }
            }
            _ => panic!("write to register {offset:#x}"),
        }
    }
}

#[derive(Clone, Debug, Default)]
enum Hasher {
    #[default]
    None,
    Sha256(sha2::Sha256),
    Sha224(sha2::Sha224),
    Sha1(sha1::Sha1),
}

/// The SHA engine.
#[derive(Clone, Debug, Default)]
pub struct ShaModel {
    control: u32,
    hasher: Hasher,
    hash: [u8; 0x20],
}

impl ShaModel {
    fn update(&mut self, offset: usize, data: &[u8]) {
        assert!((0x80..0xC0).contains(&offset), "write to {offset:#x}");
        match &mut self.hasher {
            Hasher::None => panic!("data without a start"),
            Hasher::Sha256(hasher) => hasher.update(data),
            Hasher::Sha224(hasher) => hasher.update(data),
            Hasher::Sha1(hasher) => hasher.update(data),
        }
    }
}

impl Registers for ShaModel {
    fn read_u8(&mut self, offset: usize) -> u8 {
        panic!("byte read from register {offset:#x}");
    }

    fn read_u32(&mut self, offset: usize) -> u32 {
        match offset {
            // Never busy.
            0x00 => self.control & !3,
            0x40..0x60 => {
                assert!(
                    self.control & 1 << 3 != 0,
                    "the model only has big endian hashes"
                );
                u32::from_le_bytes(self.hash.as_chunks().0[(offset - 0x40) / 4])
            }
            _ => panic!("read from register {offset:#x}"),
        }
    }

    fn write_u8(&mut self, offset: usize, value: u8) {
        self.update(offset, &[value]);
    }

    fn write_u16(&mut self, offset: usize, value: u16) {
        self.update(offset, &value.to_le_bytes());
    }

    fn write_u32(&mut self, offset: usize, value: u32) {
        if offset != 0 {
            return self.update(offset, &value.to_le_bytes());
        }
        self.control = value;
        if value & 1 != 0 {
            self.hasher = match value >> 4 & 3 {
                0 => Hasher::Sha256(Default::default()),
                1 => Hasher::Sha224(Default::default()),
                _ => Hasher::Sha1(Default::default()),
            };
        }
        if value & 2 != 0 {
            let mut set = |hash: &[u8]| self.hash[..hash.len()].copy_from_slice(hash);
            match core::mem::take(&mut self.hasher) {
                Hasher::None => panic!("end without a start"),
                Hasher::Sha256(hasher) => set(&hasher.finalize()),
                Hasher::Sha224(hasher) => set(&hasher.finalize()),
                Hasher::Sha1(hasher) => set(&hasher.finalize()),
            }
        }
    }
}
