// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH

use bytemuck::{Pod, Zeroable};

use crate::layout;

/// Ticket behind its signature. Numbers are big endian.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct Ticket {
    /// Padded with zero bytes.
    #[doc(alias = "sigIssuer")]
    pub issuer: [u8; 0x40],
    pub ecc_public_key: [u8; 0x3C],
    pub version: u8,
    pub ca_crl_version: u8,
    pub signer_crl_version: u8,
    pub title_key: [u8; 0x10],
    pub reserved: u8,
    pub ticket_id: [u8; 8],
    pub console_id: [u8; 4],
    pub title_id: [u8; 8],
    pub reserved2: [u8; 2],
    #[doc(alias = "ticketTitleVersion")]
    pub title_version: u16,
    pub reserved3: [u8; 8],
    pub license_type: u8,
    /// Which common key encrypts the title key. System titles of retail consoles have 1.
    #[doc(alias = "ticketCommonKeyYIndex")]
    pub common_key_index: u8,
    pub reserved4: [u8; 0x2A],
    #[doc(alias = "unk")]
    pub account_id: [u8; 4],
    pub reserved5: u8,
    pub audit: u8,
    pub reserved6: [u8; 0x42],
    pub limits: [u8; 0x40],
    pub content_index: [u8; 0xAC],
}
layout!(Ticket, 0x210, {
    issuer: 0x0, ecc_public_key: 0x40, version: 0x7C, ca_crl_version: 0x7D,
    signer_crl_version: 0x7E, title_key: 0x7F, reserved: 0x8F, ticket_id: 0x90, console_id: 0x98,
    title_id: 0x9C, reserved2: 0xA4, title_version: 0xA6, reserved3: 0xA8, license_type: 0xB0,
    common_key_index: 0xB1, reserved4: 0xB2, account_id: 0xDC, reserved5: 0xE0, audit: 0xE1,
    reserved6: 0xE2, limits: 0x124, content_index: 0x164,
});
