// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! AES and SHA hardware of the ARM9 and the order of key derivation.
//!
//! [`Aes`] and [`Sha`] drive the hardware. With the feature `model`, they also run on the software
//! in `model`, for tests on other computers.
//!
//! # Keys
//!
//! The repository has no keys. If the environment variable `LUMA_KEYS` has the absolute path of a
//! text file when the crate is built, [`Keys::BUILT_IN`] takes them from there. Every line has a
//! name and hexadecimal digits, and `#` starts a comment:
//!
//! ```text
//! # Made up.
//! key_y_0x24 = 000102030405060708090a0b0c0d0e0f
//! ```
//!
//! The names are the fields of [`Keys`]. Without a key, only the functions that need it fail, with
//! [`MissingKey`].
//!
//! - Old 3DS, started by boot9strap: needs no keys.
//! - New 3DS, started by boot9strap: key 1 and key 2 of the secret sector, for the section of the
//!   ARM9 in the firmware.
//! - Started by the boot ROM itself: all keys for the kind of console, for [`set_up_key_slots`].
//! - Encrypted firmware from the SD card with a `cetk`: `common_key_y_1`.
//!
//! The crypto code is based on <https://github.com/b1l1s/ctr>, the code for the ARM9 section on
//! ReiNand by Reisyukaku, the code for encrypted firmware on CakesForeveryWan by mid-kid, and the
//! code that writes to the CTRNAND on GodMode9 by d0k3.
#![no_std]
#![deny(unsafe_code)]

mod aes;
mod arm9_section;
mod keys;
#[cfg(feature = "model")]
pub mod model;
mod nand;
mod ncch;
mod pin;
mod registers;
mod sha;
mod slots;

pub use aes::{Aes, KeyKind, KeySlot, Mode, TwlSlot};
pub use arm9_section::{Arm9SectionError, decrypt_arm9_section};
pub use keys::{Key, Keys, MissingKey};
pub use nand::{CtrNand, NandError, Sectors};
pub use ncch::{decrypt_exefs, decrypt_title};
pub use pin::pin_hash;
pub use registers::{AesRegisters, Registers, ShaRegisters};
pub use sha::Sha;
pub use slots::{TwlSources, set_up_boot_rom_key_slots, set_up_key_slots};

/// Unit that AES works on. Keys and counters have this size too.
#[doc(alias = "AES_BLOCK_SIZE")]
pub type Block = [u8; 16];
