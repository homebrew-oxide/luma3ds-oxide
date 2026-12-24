// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Keys that boot9strap sets up before it starts a payload. Without it, we have to do it.

use luma_arm9_hw::soc::{self, Model};

use crate::{Aes, Block, KeyKind, KeySlot, Keys, MissingKey, Mode, Registers, TwlSlot};

/// What the hardware and the boot ROM know about the DSi keys.
#[derive(Clone, Copy)]
pub struct TwlSources {
    /// From the memory of the boot ROM, or from the fuses of a console for developers.
    pub console_id: u64,
    pub key_x_2: Block,
    pub key_y_2: Block,
    /// The two words in the middle.
    pub key_x_3: [u8; 8],
    /// The first three words.
    pub key_y_3: [u8; 12],
}

impl TwlSources {
    /// Reads what the boot ROM left in the ITCM. Nothing may have used its upper half since.
    pub fn read(model: Model) -> Self {
        Self {
            console_id: if model.developer {
                soc::device_console_id()
            } else {
                u64::from_le_bytes(itcm(0x01FF_B808))
            },
            key_x_2: itcm(0x01FF_D398),
            key_y_2: itcm(0x01FF_D220),
            key_x_3: itcm(0x01FF_D3A8),
            key_y_3: itcm(0x01FF_D3C8),
        }
    }
}

fn itcm<const SIZE: usize>(address: usize) -> [u8; SIZE] {
    let data = core::ptr::with_exposed_provenance::<[u8; SIZE]>(address);
    // SAFETY: only called with the addresses above. They are always readable on the console, and
    // no variable of the program is there.
    #[allow(unsafe_code)]
    unsafe {
        data.read_volatile()
    }
}

/// Does everything that a start by the boot ROM needs on the console that runs this code.
pub fn set_up_boot_rom_key_slots(keys: &Keys, model: Model) -> Result<(), MissingKey> {
    let sources = TwlSources::read(model);
    let console_id = set_up_key_slots(&mut Aes::new(), keys, model, &sources)?;
    soc::set_twl_developer_unit(model.developer.into());
    soc::set_twl_console_id(console_id);
    Ok(())
}

/// Sets the keys that the boot ROM does not set. Returns the console ID for DSi titles.
#[doc(alias = "setupKeyslots")]
pub fn set_up_key_slots(
    aes: &mut Aes<impl Registers>,
    keys: &Keys,
    model: Model,
    sources: &TwlSources,
) -> Result<u64, MissingKey> {
    let (key_x_0x25, key_y_0x2f, secret_1, secret_2) = if model.developer {
        (
            &keys.key_x_0x25_dev,
            &keys.key_y_0x2f_dev,
            &keys.secret_key_1_dev,
            &keys.secret_key_2_dev,
        )
    } else {
        (
            &keys.key_x_0x25_retail,
            &keys.key_y_0x2f_retail,
            &keys.secret_key_1_retail,
            &keys.secret_key_2_retail,
        )
    };
    aes.set_key(KeySlot::new(0x24), KeyKind::Y, keys.key_y_0x24.get()?);
    aes.set_key(KeySlot::new(0x25), KeyKind::X, key_x_0x25.get()?);
    aes.set_key(KeySlot::new(0x2F), KeyKind::Y, key_y_0x2f.get()?);
    if model.new_3ds {
        aes.set_key(KeySlot::NEW_CTRNAND, KeyKind::Y, keys.key_y_0x05.get()?);
    }

    let console_id = set_up_twl_slots(aes, keys, model, sources)?;

    aes.set_key(KeySlot::TEMPORARY, KeyKind::Normal, secret_1.get()?);
    aes.select_key(KeySlot::TEMPORARY);
    derive_key_x(aes, 0x18, *keys.key_x_0x18_source.get()?);

    aes.set_key(KeySlot::TEMPORARY, KeyKind::Normal, secret_2.get()?);
    aes.select_key(KeySlot::TEMPORARY);
    let mut source = *keys.key_x_0x19_source.get()?;
    for slot in 0x19..0x20 {
        derive_key_x(aes, slot, source);
        source[15] = source[15].wrapping_add(1);
    }
    Ok(console_id)
}

/// Decrypts `source` with the selected key and makes it the key X of `slot`.
fn derive_key_x(aes: &mut Aes<impl Registers>, slot: u8, mut source: Block) {
    aes.crypt(Mode::EcbDecrypt, &mut source);
    aes.set_key(KeySlot::new(slot), KeyKind::X, &source);
}

#[doc(alias = "twlConsoleInfoInit")]
fn set_up_twl_slots(
    aes: &mut Aes<impl Registers>,
    keys: &Keys,
    model: Model,
    sources: &TwlSources,
) -> Result<u64, MissingKey> {
    let console_id = if model.developer {
        sources.console_id
    } else {
        let mask = u64::from_le_bytes(*keys.twl_console_id_mask.get()?);
        0x8000_0000 | sources.console_id ^ mask
    };
    let (low, high) = (console_id as u32, (console_id >> 32) as u32);

    aes.reset();
    aes.set_twl_key_word(TwlSlot::Slot3, KeyKind::X, 0, low);
    aes.set_twl_key_word(TwlSlot::Slot3, KeyKind::X, 3, high);
    aes.set_twl_key_word(TwlSlot::Slot1, KeyKind::X, 2, high);
    aes.set_twl_key_word(TwlSlot::Slot1, KeyKind::X, 3, low);
    aes.set_twl_key(TwlSlot::Slot2, KeyKind::X, &sources.key_x_2);

    let (key_x_3, key_y_2, key_y_3) = if model.developer {
        (
            *keys.twl_key_x_3_dev.get()?,
            *keys.twl_key_y_2_dev.get()?,
            *keys.twl_key_y_3_dev.get()?,
        )
    } else {
        let mut key_y_3 = [0; 16];
        key_y_3[..12].copy_from_slice(&sources.key_y_3);
        key_y_3[12..].copy_from_slice(keys.twl_key_y_3_retail_end.get()?);
        (sources.key_x_3, sources.key_y_2, key_y_3)
    };
    for (index, word) in (1..).zip(key_x_3.as_chunks().0) {
        aes.set_twl_key_word(TwlSlot::Slot3, KeyKind::X, index, u32::from_le_bytes(*word));
    }
    aes.set_twl_key(TwlSlot::Slot2, KeyKind::Y, &key_y_2);
    aes.set_twl_key(TwlSlot::Slot3, KeyKind::Y, &key_y_3);
    Ok(console_id)
}
