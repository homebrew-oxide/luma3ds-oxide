// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Reads and writes config.ini.
//!
//! [`parse`] accepts and refuses exactly what Luma3DS does, and [`write()`] produces the same
//! bytes, comments included.
#![no_std]
#![forbid(unsafe_code)]

mod parse;
mod write;

pub use parse::parse;
pub use write::{Build, FloatFilter, write, write_with_float_filters};

/// Largest file that counts. A longer one reads like a missing one.
pub const MAX_FILE_SIZE: usize = 0x2000 + 0x400 - 1;

/// Buttons of [`luma_config::Config::menu_combo`], by bit. `?` marks bits without a name.
#[doc(alias = "keyNames")]
pub const KEY_NAMES: [&str; 32] = [
    "A",
    "B",
    "Select",
    "Start",
    "Right",
    "Left",
    "Up",
    "Down",
    "R",
    "L",
    "X",
    "Y",
    "?",
    "?",
    "ZL",
    "ZR",
    "?",
    "?",
    "?",
    "?",
    "Touch",
    "?",
    "?",
    "?",
    "CStick Right",
    "CStick Left",
    "CStick Up",
    "CStick Down",
    "CPad Right",
    "CPad Left",
    "CPad Up",
    "CPad Down",
];
