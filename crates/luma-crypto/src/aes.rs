// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Driver of the AES engine.

use crate::{AesRegisters, Block, Registers};

const CONTROL: usize = 0x00;
const BLOCK_COUNT: usize = 0x04;
const INPUT: usize = 0x08;
const OUTPUT: usize = 0x0C;
const KEY_SELECT: usize = 0x10;
const KEY_CONTROL: usize = 0x11;
const COUNTER: usize = 0x20;
const TWL_KEYS: usize = 0x40;
const KEY_INPUT: usize = 0x100;

const FLUSH_INPUT: u32 = 1 << 10;
const FLUSH_OUTPUT: u32 = 1 << 11;
const OUTPUT_BIG_ENDIAN: u32 = 1 << 22;
const INPUT_BIG_ENDIAN: u32 = 1 << 23;
/// The first word is the highest one.
const OUTPUT_IN_ORDER: u32 = 1 << 24;
const INPUT_IN_ORDER: u32 = 1 << 25;
/// Takes over the selected key.
const UPDATE_KEY: u32 = 1 << 26;
const START: u32 = 1 << 31;

/// Form of all data and of all keys outside of the DSi slots.
const INPUT_FORM: u32 = INPUT_BIG_ENDIAN | INPUT_IN_ORDER;
const KEY_CONTROL_WRITE: u8 = 1 << 7;
/// The engine counts blocks with 16 bits.
const MAX_BLOCKS: usize = 0xFFFF;

/// One of the 64 places for a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeySlot(u8);

impl KeySlot {
    /// Key of the CTRNAND. The boot ROM sets it to a value that only this console has.
    pub const CTRNAND: Self = Self::new(0x04);
    /// Key of the CTRNAND on the New 3DS.
    pub const NEW_CTRNAND: Self = Self::new(0x05);
    /// For keys that are used only once.
    pub const TEMPORARY: Self = Self::new(0x11);
    /// First key of NCCH files.
    pub const NCCH: Self = Self::new(0x2C);
    /// Decrypts the title keys in tickets.
    pub const COMMON: Self = Self::new(0x3D);

    /// # Panics
    ///
    /// If there is no such slot, or if it is one of the four for the DSi.
    pub const fn new(index: u8) -> Self {
        assert!(index >= 4 && index < 0x40);
        Self(index)
    }

    pub const fn index(self) -> u8 {
        self.0
    }
}

/// One of the four places for a DSi key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TwlSlot {
    Slot0 = 0,
    Slot1 = 1,
    Slot2 = 2,
    Slot3 = 3,
}

/// The engine makes the normal key from X and Y as soon as it gets Y.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum KeyKind {
    #[doc(alias = "AES_KEYNORMAL")]
    Normal = 0,
    #[doc(alias = "AES_KEYX")]
    X = 1,
    #[doc(alias = "AES_KEYY")]
    Y = 2,
}

/// What the engine does with the data.
///
/// Counters and initialization vectors change, so that the next call goes on behind the data.
#[derive(Debug)]
pub enum Mode<'a> {
    #[doc(alias = "AES_CTR_MODE")]
    Ctr(&'a mut Block),
    #[doc(alias = "AES_CBC_DECRYPT_MODE")]
    CbcDecrypt(&'a mut Block),
    #[doc(alias = "AES_CBC_ENCRYPT_MODE")]
    CbcEncrypt(&'a mut Block),
    #[doc(alias = "AES_ECB_DECRYPT_MODE")]
    EcbDecrypt,
    #[doc(alias = "AES_ECB_ENCRYPT_MODE")]
    EcbEncrypt,
}

impl Mode<'_> {
    const fn bits(&self) -> u32 {
        let number = match self {
            Self::Ctr(_) => 2,
            Self::CbcDecrypt(_) => 4,
            Self::CbcEncrypt(_) => 5,
            Self::EcbDecrypt => 6,
            Self::EcbEncrypt => 7,
        };
        number << 27
    }

    fn vector(&mut self) -> Option<&mut Block> {
        match self {
            Self::Ctr(vector) | Self::CbcDecrypt(vector) | Self::CbcEncrypt(vector) => Some(vector),
            Self::EcbDecrypt | Self::EcbEncrypt => None,
        }
    }
}

/// Moves a counter forward.
#[doc(alias = "aes_advctr")]
pub(crate) fn advance(counter: &mut Block, blocks: u128) {
    *counter = u128::from_be_bytes(*counter)
        .wrapping_add(blocks)
        .to_be_bytes();
}

fn words(block: &Block) -> [u32; 4] {
    bytemuck::pod_read_unaligned(block)
}

/// A block in memory, with or without the alignment of a word.
trait Data {
    fn load(&self) -> [u32; 4];
    fn store(&mut self, words: [u32; 4]);
}

impl Data for [u32; 4] {
    #[inline(always)]
    fn load(&self) -> [u32; 4] {
        *self
    }
    #[inline(always)]
    fn store(&mut self, words: [u32; 4]) {
        *self = words;
    }
}

impl Data for Block {
    #[inline(always)]
    fn load(&self) -> [u32; 4] {
        words(self)
    }
    #[inline(always)]
    fn store(&mut self, words: [u32; 4]) {
        *self = bytemuck::cast(words);
    }
}

/// The AES engine.
#[derive(Debug)]
pub struct Aes<R = AesRegisters>(R);

impl Aes {
    pub const fn new() -> Self {
        Self(AesRegisters)
    }
}

impl Default for Aes {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: Registers> Aes<R> {
    pub const fn with_registers(registers: R) -> Self {
        Self(registers)
    }

    fn set_input_form(&mut self, form: u32) {
        let control = self.0.read_u32(CONTROL) & !INPUT_FORM;
        self.0.write_u32(CONTROL, control | form);
    }

    #[doc(alias = "aes_setkey")]
    pub fn set_key(&mut self, slot: KeySlot, kind: KeyKind, key: &Block) {
        self.set_input_form(INPUT_FORM);
        let control = self.0.read_u8(KEY_CONTROL) & 0xC0;
        self.0
            .write_u8(KEY_CONTROL, control | slot.0 | KEY_CONTROL_WRITE);
        for word in words(key) {
            self.0.write_u32(KEY_INPUT + 4 * kind as usize, word);
        }
    }

    /// Sets a key in the byte order of the DSi.
    #[doc(alias = "aes_setkey")]
    pub fn set_twl_key(&mut self, slot: TwlSlot, kind: KeyKind, key: &Block) {
        self.set_input_form(0);
        for (index, word) in words(key).into_iter().enumerate() {
            self.set_twl_key_word(slot, kind, index, word);
        }
    }

    /// Sets a quarter of a DSi key.
    #[doc(alias = "REGs_AESTWLKEYS")]
    pub fn set_twl_key_word(&mut self, slot: TwlSlot, kind: KeyKind, index: usize, word: u32) {
        assert!(index < 4);
        let offset = TWL_KEYS + 0x30 * slot as usize + 0x10 * kind as usize + 4 * index;
        self.0.write_u32(offset, word);
    }

    /// Forgets all settings, but no keys.
    pub(crate) fn reset(&mut self) {
        self.0.write_u32(CONTROL, 0);
    }

    /// Chooses the key for all following data.
    #[doc(alias = "aes_use_keyslot")]
    pub fn select_key(&mut self, slot: KeySlot) {
        self.0.write_u8(KEY_SELECT, slot.0);
        let control = self.0.read_u32(CONTROL);
        self.0.write_u32(CONTROL, control | UPDATE_KEY);
    }

    #[doc(alias = "aes_setiv")]
    fn set_vector(&mut self, vector: &Block) {
        self.set_input_form(INPUT_FORM);
        // The order of these words does not depend on the settings.
        for (index, word) in words(vector).into_iter().rev().enumerate() {
            self.0.write_u32(COUNTER + 4 * index, word);
        }
    }

    /// Encrypts or decrypts all whole blocks in `data` with the selected key.
    ///
    /// This is faster if the data has the alignment of a word.
    #[doc(alias = "aes")]
    pub fn crypt(&mut self, mut mode: Mode<'_>, data: &mut [u8]) {
        let control = mode.bits()
            | INPUT_FORM
            | OUTPUT_BIG_ENDIAN
            | OUTPUT_IN_ORDER
            | FLUSH_INPUT
            | FLUSH_OUTPUT;
        self.0.write_u32(CONTROL, control);

        let blocks = data.as_chunks_mut::<16>().0;
        for batch in blocks.chunks_mut(MAX_BLOCKS) {
            if let Some(vector) = mode.vector() {
                self.set_vector(vector);
            }
            let last = batch.len() - 1;
            if let Mode::CbcDecrypt(vector) = &mut mode {
                **vector = batch[last];
            }
            match bytemuck::try_cast_slice_mut::<Block, [u32; 4]>(batch) {
                Ok(aligned) => self.run(aligned),
                Err(_) => self.run(batch),
            }
            match &mut mode {
                Mode::CbcEncrypt(vector) => **vector = batch[last],
                Mode::Ctr(counter) => advance(counter, batch.len() as u128),
                _ => {}
            }
        }
    }

    #[doc(alias = "aes_batch")]
    fn run(&mut self, blocks: &mut [impl Data]) {
        self.0.write_u32(BLOCK_COUNT, (blocks.len() as u32) << 16);
        let control = self.0.read_u32(CONTROL);
        self.0.write_u32(CONTROL, control | START);

        let (mut written, mut read) = (0, 0);
        while read < blocks.len() {
            // Both queues hold 16 words.
            if written < blocks.len() && self.0.read_u32(CONTROL) & 0x1F <= 12 {
                for word in blocks[written].load() {
                    self.0.write_u32(INPUT, word);
                }
                written += 1;
            }
            if self.0.read_u32(CONTROL) >> 5 & 0x1F >= 4 {
                let words = core::array::from_fn(|_| self.0.read_u32(OUTPUT));
                blocks[read].store(words);
                read += 1;
            }
        }
    }
}
