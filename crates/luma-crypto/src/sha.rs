// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Driver of the SHA engine.

use crate::{Registers, ShaRegisters};

const CONTROL: usize = 0x00;
const HASH: usize = 0x40;
const INPUT: usize = 0x80;

/// Starts a hash, and stays set while the engine is busy.
const NORMAL_ROUND: u32 = 1 << 0;
const FINAL_ROUND: u32 = 1 << 1;
const BIG_ENDIAN: u32 = 1 << 3;
#[doc(alias = "SHA_256_MODE")]
const SHA_256: u32 = 0 << 4;
#[doc(alias = "SHA_224_MODE")]
const SHA_224: u32 = 1 << 4;
#[doc(alias = "SHA_1_MODE")]
const SHA_1: u32 = 2 << 4;

/// The SHA engine.
#[derive(Debug)]
pub struct Sha<R = ShaRegisters>(R);

impl Sha {
    pub const fn new() -> Self {
        Self(ShaRegisters)
    }
}

impl Default for Sha {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: Registers> Sha<R> {
    pub const fn with_registers(registers: R) -> Self {
        Self(registers)
    }

    pub fn sha256(&mut self, data: &[u8]) -> [u8; 0x20] {
        self.hash(SHA_256, data)
    }

    pub fn sha224(&mut self, data: &[u8]) -> [u8; 0x1C] {
        self.hash(SHA_224, data)
    }

    pub fn sha1(&mut self, data: &[u8]) -> [u8; 0x14] {
        self.hash(SHA_1, data)
    }

    #[doc(alias = "sha_wait_idle")]
    fn wait(&mut self) {
        while self.0.read_u32(CONTROL) & NORMAL_ROUND != 0 {}
    }

    #[doc(alias = "sha")]
    fn hash<const SIZE: usize>(&mut self, mode: u32, data: &[u8]) -> [u8; SIZE] {
        self.wait();
        self.0.write_u32(CONTROL, mode | BIG_ENDIAN | NORMAL_ROUND);

        let (blocks, rest) = data.as_chunks::<0x40>();
        // Only for speed.
        match bytemuck::try_cast_slice::<[u8; 0x40], [u32; 0x10]>(blocks) {
            Ok(aligned) => aligned.iter().for_each(|block| self.write(block)),
            Err(_) => {
                for block in blocks {
                    self.write(&bytemuck::pod_read_unaligned(block));
                }
            }
        }
        self.wait();
        self.write_rest(rest);

        let control = self.0.read_u32(CONTROL) & !NORMAL_ROUND;
        self.0.write_u32(CONTROL, control | FINAL_ROUND);
        while self.0.read_u32(CONTROL) & FINAL_ROUND != 0 {}
        self.wait();

        let mut hash = [0; SIZE];
        for (index, word) in hash.as_chunks_mut().0.iter_mut().enumerate() {
            *word = self.0.read_u32(HASH + 4 * index).to_le_bytes();
        }
        hash
    }

    fn write(&mut self, block: &[u32; 0x10]) {
        self.wait();
        for (index, &word) in block.iter().enumerate() {
            self.0.write_u32(INPUT + 4 * index, word);
        }
    }

    /// Writes the last data in the largest possible pieces.
    fn write_rest(&mut self, rest: &[u8]) {
        let (words, rest) = rest.as_chunks();
        for (index, &word) in words.iter().enumerate() {
            self.0
                .write_u32(INPUT + 4 * index, u32::from_le_bytes(word));
        }
        let offset = INPUT + 4 * words.len();
        let (halves, rest) = rest.as_chunks();
        for &half in halves {
            self.0.write_u16(offset, u16::from_le_bytes(half));
        }
        for &byte in rest {
            self.0.write_u8(offset + 2 * halves.len(), byte);
        }
    }
}
