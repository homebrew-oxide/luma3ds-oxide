// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Firmware titles, which are NCCH files with a FIRM in their ExeFS.

use luma_headers::{ExeFsHeader, Firm, MEDIA_UNIT, Ncch, Ticket};

use crate::aes::advance;
use crate::{Aes, Block, KeyKind, KeySlot, Keys, MissingKey, Mode, Registers};

/// Where the ExeFS of all firmware titles starts, in media units.
const EXEFS_OFFSET: u32 = 5;
const MAX_SIZE: u32 = 0x40_0000;

/// Decrypts the FIRM in an NCCH and moves it to the start of `data`. Returns its size.
///
/// `None` if the data is not a firmware title.
#[doc(alias = "decryptExeFs")]
pub fn decrypt_exefs(aes: &mut Aes<impl Registers>, data: &mut [u8]) -> Option<usize> {
    let ncch: Ncch = bytemuck::pod_read_unaligned(data.get(..size_of::<Ncch>())?);
    if ncch.magic != Ncch::MAGIC || ncch.exefs_offset != EXEFS_OFFSET {
        return None;
    }
    let size = ncch.exefs_size.wrapping_sub(1).wrapping_mul(MEDIA_UNIT);
    if size > MAX_SIZE {
        return None;
    }
    let start = (EXEFS_OFFSET * MEDIA_UNIT) as usize + size_of::<ExeFsHeader>();
    let firm = start..start + size as usize;

    let mut counter: Block = [0; 16];
    counter[..8].copy_from_slice(&ncch.partition_id);
    counter[..8].reverse();
    // The ExeFS is the second part of an NCCH.
    counter[8] = 2;
    advance(&mut counter, size_of::<ExeFsHeader>() as u128 / 16);

    let (key_y, _) = ncch.signature.split_first_chunk().unwrap();
    aes.set_key(KeySlot::NCCH, KeyKind::Y, key_y);
    aes.select_key(KeySlot::NCCH);
    aes.crypt(Mode::Ctr(&mut counter), data.get_mut(firm.clone())?);
    data.copy_within(firm, 0);
    data.starts_with(&Firm::MAGIC).then_some(size as usize)
}

/// Decrypts a firmware title as the update servers have it, and then its FIRM as
/// [`decrypt_exefs`] does.
///
/// `data` starts with the file of `size` bytes.
#[doc(alias = "decryptNusFirm")]
pub fn decrypt_title(
    aes: &mut Aes<impl Registers>,
    keys: &Keys,
    ticket: &Ticket,
    data: &mut [u8],
    size: usize,
) -> Result<Option<usize>, MissingKey> {
    if !ticket.issuer.starts_with(b"Root") {
        return Ok(None);
    }
    let mut title_key = ticket.title_key;
    let mut vector: Block = [0; 16];
    vector[..8].copy_from_slice(&ticket.title_id);
    aes.set_key(KeySlot::COMMON, KeyKind::Y, keys.common_key_y_1.get()?);
    aes.select_key(KeySlot::COMMON);
    aes.crypt(Mode::CbcDecrypt(&mut vector), &mut title_key);

    let slot = KeySlot::new(0x16);
    aes.set_key(slot, KeyKind::Normal, &title_key);
    aes.select_key(slot);
    aes.crypt(Mode::CbcDecrypt(&mut [0; 16]), &mut data[..size]);
    Ok(decrypt_exefs(aes, data))
}
