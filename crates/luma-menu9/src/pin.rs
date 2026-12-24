// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The PIN lock, after code by reworks.

use bytemuck::Zeroable;
use luma_abi::arm11::SCREEN_BOTTOM_SIZE;
use luma_config::PinData;
use luma_screen9::{Formatted, Panel, SPACING_X, SPACING_Y, Screen, Screens, color};

use crate::{Buttons, Error, Files, Input, PinHasher, PowerOff, Result};

#[doc(alias = "PIN_FILE")]
pub const FILE_NAME: &str = "pin.bin";
#[doc(alias = "PIN_VERSIONMAJOR")]
pub const VERSION_MAJOR: u16 = 1;
#[doc(alias = "PIN_VERSIONMINOR")]
pub const VERSION_MINOR: u16 = 3;
const MAGIC: [u8; 4] = *b"PINF";

/// Line where the digits show up.
const DIGITS_Y: u32 = 10 + 3 * SPACING_Y;

/// Buttons of a PIN, which the option stores as 1, 2 or 3.
pub const fn length(mode: u32) -> u8 {
    (4 + 2 * (mode - 1)) as u8
}

/// The letter of the highest button that is down, which is what the hash is made of.
fn letter(buttons: Buttons) -> u8 {
    b"AB--RLUD--XY"[buttons.bits().ilog2() as usize]
}

/// The length with zeros behind it, whose hash ties the file to the console and to the length.
fn length_block(length: u8) -> [u8; 16] {
    let mut block = [0; 16];
    block[0] = length;
    block
}

fn draw_digit(screens: &mut Screens<impl Panel>, index: u8, color: u32, character: u8) {
    let x = 10 + (16 + 2 * u32::from(index)) * SPACING_X;
    screens.draw_character(Screen::Top, x, DIGITS_Y, color, character);
}

fn draw_prompt(screens: &mut Screens<impl Panel>, lines: [&str; 2], length: u8) {
    for (y, line) in [10, 10 + SPACING_Y].into_iter().zip(lines) {
        screens.draw_string(Screen::Top, 10, y, color::TITLE, line.as_bytes());
    }
    let text = Formatted::new(format_args!("PIN ({length} digits): "));
    screens.draw_string(Screen::Top, 10, DIGITS_Y, color::WHITE, text.as_bytes());
}

/// Waits until a button of a PIN is down.
fn wait_for_button(input: &mut impl Input) -> core::result::Result<Buttons, PowerOff> {
    loop {
        let buttons = input.wait()?;
        if buttons.intersects(Buttons::PIN) {
            return Ok(buttons);
        }
    }
}

/// Asks for a new PIN and writes `pin.bin`. `mode` is the value of the option, not zero. With
/// `allow_skipping`, START keeps the old file.
#[doc(alias = "newPin")]
pub fn create<S: Files + Input + PinHasher>(
    screens: &mut Screens<impl Panel>,
    system: &mut S,
    allow_skipping: bool,
    mode: u32,
) -> Result {
    screens.clear(false);
    let length = length(mode);
    let help = if allow_skipping {
        "Press START to skip, SELECT to reset"
    } else {
        "Press SELECT to reset"
    };
    let title = "Enter a new PIN using ABXY and the DPad";
    draw_prompt(screens, [title, help], length);

    let mut entered = [0; 16];
    let mut count = 0;
    while count < length {
        let mut buttons = wait_for_button(system)? & Buttons::PIN;
        if !allow_skipping {
            buttons -= Buttons::START;
        }
        if buttons.contains(Buttons::START) {
            return Ok(());
        }
        if buttons.contains(Buttons::SELECT) {
            for index in 0..count {
                draw_digit(screens, index, color::BLACK, entered[usize::from(index)]);
            }
            count = 0;
            continue;
        }
        if buttons.is_empty() {
            continue;
        }
        entered[usize::from(count)] = letter(buttons);
        draw_digit(screens, count, color::WHITE, entered[usize::from(count)]);
        count += 1;
    }

    let data = PinData {
        magic: MAGIC,
        format_version_major: VERSION_MAJOR,
        format_version_minor: VERSION_MINOR,
        length_hash: system.hash(&length_block(length)),
        hash: system.hash(&entered),
    };
    if !system.write(FILE_NAME, bytemuck::bytes_of(&data)) {
        return Err(Error::WritePin);
    }
    Ok(())
}

/// Asks for the PIN until it is right. START turns the console off.
///
/// Returns `false` without asking if there is no usable PIN: the file is missing or damaged, is
/// from another console, or is for another length.
#[doc(alias = "verifyPin")]
pub fn verify<S: Files + Input + PinHasher>(
    screens: &mut Screens<impl Panel>,
    system: &mut S,
    mode: u32,
) -> Result<bool> {
    let mut data = PinData::zeroed();
    if system.read(FILE_NAME, bytemuck::bytes_of_mut(&mut data)) != size_of::<PinData>()
        || data.magic != MAGIC
        || data.format_version_major != VERSION_MAJOR
        || data.format_version_minor != VERSION_MINOR
    {
        return Ok(false);
    }
    let length = length(mode);
    if data.length_hash != system.hash(&length_block(length)) {
        return Ok(false);
    }

    screens.init();
    screens.swap(true);
    let title = "Enter the PIN using ABXY and the DPad to proceed";
    let help = "Press START to shutdown, SELECT to clear";
    draw_prompt(screens, [title, help], length);
    draw_message(screens, system);
    screens.swap(false);

    let mut entered = [0; 16];
    let mut count = 0;
    loop {
        let buttons = wait_for_button(system)?;
        if buttons.contains(Buttons::START) {
            return Err(Error::PowerOff);
        }
        let buttons = buttons & Buttons::PIN;
        if !buttons.contains(Buttons::SELECT) {
            entered[usize::from(count)] = letter(buttons);
            draw_digit(screens, count, color::WHITE, b'*');
            count += 1;
            if count < length {
                continue;
            }
            if data.hash == system.hash(&entered) {
                return Ok(true);
            }
            let y = 10 + 5 * SPACING_Y;
            screens.draw_string(Screen::Top, 10, y, color::RED, b"Wrong PIN, try again");
        }
        for index in 0..count {
            draw_digit(screens, index, color::BLACK, b'*');
        }
        count = 0;
    }
}

/// The picture of `splashpin.bin` or else the text of `pinmessage.txt`, on the bottom screen.
fn draw_message(screens: &mut Screens<impl Panel>, files: &mut impl Files) {
    const PICTURE: &str = "splashpin.bin";
    if files.size(PICTURE) == SCREEN_BOTTOM_SIZE as usize {
        files.read(PICTURE, screens.image(Screen::Bottom, false));
    } else {
        let mut message = [0; 800];
        let length = files.read("pinmessage.txt", &mut message);
        screens.draw_string(Screen::Bottom, 10, 10, color::WHITE, &message[..length]);
    }
}
