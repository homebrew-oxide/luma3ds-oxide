// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use crate::{Aes, Block, KeySlot, Mode, Registers, Sha};

/// Hash that only this console makes from `input`. `cid` identifies its NAND.
#[doc(alias = "computePinHash")]
pub fn pin_hash(
    aes: &mut Aes<impl Registers>,
    sha: &mut Sha<impl Registers>,
    mut cid: Block,
    input: &Block,
) -> [u8; 0x20] {
    let mut text = *input;
    aes.select_key(KeySlot::CTRNAND);
    aes.crypt(Mode::CbcEncrypt(&mut cid), &mut text);
    sha.sha256(&text)
}
