// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Text and pictures on the screens before the system runs.
//!
//! [`Screens`] drives the screens through a [`Panel`]. On the console that is [`Console`], which
//! asks the helper on the ARM11 and the I2C chips.
#![no_std]
#![deny(unsafe_code)]

#[cfg(target_os = "none")]
mod console;
mod font;
mod screens;
mod text;

#[cfg(target_os = "none")]
pub use console::Console;
pub use screens::{Chip, Panel, Request, Screens};
pub use text::{
    FRAME_SIZE, Formatted, SPACING_X, SPACING_Y, Screen, color, draw_character, draw_string,
};
