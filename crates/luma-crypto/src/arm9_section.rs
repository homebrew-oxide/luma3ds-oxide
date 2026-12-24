// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The encrypted section of the ARM9 in firmware for the New 3DS.

use core::fmt;

use luma_arm9_hw::soc::Model;
use luma_headers::Arm9Bin;

use crate::{Aes, Block, KeyKind, KeySlot, Keys, MissingKey, Mode, Registers};

/// Size of the header, with the loader that the console runs itself without Luma3DS.
const HEADER_SIZE: usize = 0x800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arm9SectionError {
    MissingKey(MissingKey),
    /// The section is damaged, or it is for another kind of console.
    Decryption,
}

impl From<MissingKey> for Arm9SectionError {
    fn from(key: MissingKey) -> Self {
        Self::MissingKey(key)
    }
}

impl fmt::Display for Arm9SectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingKey(key) => key.fmt(f),
            Self::Decryption => f.write_str("Failed to decrypt the Arm9 binary."),
        }
    }
}

impl core::error::Error for Arm9SectionError {}

/// The first instructions of the kernel, in the firmware of 3DS titles and in that of others.
fn is_decrypted(data: &[u8]) -> bool {
    let start = data.first_chunk().map(|word| u32::from_le_bytes(*word));
    matches!(start, Some(0x4770_4770 | 0xB086_2000))
}

/// The number in the first digits of `text`.
#[doc(alias = "decAtoi")]
fn number(text: &[u8]) -> usize {
    let digits = text.iter().take_while(|&&digit| digit != 0);
    digits.fold(0u32, |number, digit| {
        let digit = u32::from(*digit).wrapping_sub(b'0'.into());
        number.wrapping_mul(10).wrapping_add(digit)
    }) as usize
}

/// Decrypts the section, unless that has already happened.
#[doc(alias = "kernel9Loader")]
pub fn decrypt_arm9_section(
    aes: &mut Aes<impl Registers>,
    keys: &Keys,
    model: Model,
    section: &mut [u8],
) -> Result<(), Arm9SectionError> {
    let (header, data) = section
        .split_at_mut_checked(HEADER_SIZE)
        .ok_or(Arm9SectionError::Decryption)?;
    if is_decrypted(data) {
        return Ok(());
    }
    let header: Arm9Bin = bytemuck::pod_read_unaligned(&header[..size_of::<Arm9Bin>()]);

    let key_1 = if model.developer {
        &keys.secret_key_1_dev
    } else {
        &keys.secret_key_1_retail
    };
    let key_2 = if model.developer {
        &keys.secret_key_2_dev
    } else {
        &keys.secret_key_2_retail
    };
    // The versions of the loader differ in keys only.
    let (secret, slot, mut key_x) = match header.magic[3] {
        0xFF => (key_1, KeySlot::new(0x15), header.key_x),
        b'1' => (key_1, KeySlot::new(0x16), header.slot_0x16_key_x),
        _ => (key_2, KeySlot::new(0x16), header.slot_0x16_key_x),
    };
    let size = number(&header.size);
    let mut counter: Block = header.counter;

    aes.set_key(KeySlot::TEMPORARY, KeyKind::Normal, secret.get()?);
    aes.select_key(KeySlot::TEMPORARY);
    aes.crypt(Mode::EcbDecrypt, &mut key_x);
    aes.set_key(slot, KeyKind::X, &key_x);
    aes.set_key(slot, KeyKind::Y, &header.key_y);
    aes.select_key(slot);
    let encrypted = data.get_mut(..size).ok_or(Arm9SectionError::Decryption)?;
    aes.crypt(Mode::Ctr(&mut counter), encrypted);

    if is_decrypted(data) {
        Ok(())
    } else {
        Err(Arm9SectionError::Decryption)
    }
}
