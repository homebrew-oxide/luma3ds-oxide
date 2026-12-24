// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Characters in a frame, after code by mid-kid.
//!
//! A frame is the top image followed by the bottom one. Each image is stored column by column from
//! the bottom up, three bytes per pixel.

use core::fmt;

use luma_abi::arm11::{
    SCREEN_BOTTOM_SIZE, SCREEN_BOTTOM_WIDTH, SCREEN_HEIGHT, SCREEN_TOP_SIZE, SCREEN_TOP_WIDTH,
};

use crate::font::FONT;

/// Bytes of both images of a frame.
pub const FRAME_SIZE: usize = (SCREEN_TOP_SIZE + SCREEN_BOTTOM_SIZE) as usize;

/// Distance between two characters of a line.
pub const SPACING_X: u32 = 8;
/// Distance between two lines.
pub const SPACING_Y: u32 = 10;

/// Colors as blue, green and red from the highest byte down, the order of the frame.
pub mod color {
    #[doc(alias = "COLOR_TITLE")]
    pub const TITLE: u32 = 0xFF9900;
    #[doc(alias = "COLOR_WHITE")]
    pub const WHITE: u32 = 0xFFFFFF;
    #[doc(alias = "COLOR_RED")]
    pub const RED: u32 = 0x0000FF;
    #[doc(alias = "COLOR_GREEN")]
    pub const GREEN: u32 = 0x00FF00;
    #[doc(alias = "COLOR_BLACK")]
    pub const BLACK: u32 = 0x000000;
    #[doc(alias = "COLOR_YELLOW")]
    pub const YELLOW: u32 = 0x00FFFF;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Top,
    Bottom,
}

impl Screen {
    pub const fn width(self) -> u32 {
        match self {
            Self::Top => SCREEN_TOP_WIDTH,
            Self::Bottom => SCREEN_BOTTOM_WIDTH,
        }
    }

    /// Where its image is in a frame.
    pub(crate) const fn range(self) -> core::ops::Range<usize> {
        match self {
            Self::Top => 0..SCREEN_TOP_SIZE as usize,
            Self::Bottom => SCREEN_TOP_SIZE as usize..FRAME_SIZE,
        }
    }
}

/// Draws the set pixels of a character, with its top left corner at `x` and `y`.
///
/// Pixels below the screen end up in the column before, as with Luma3DS. Those outside the frame are
/// dropped.
#[doc(alias = "drawCharacter")]
pub fn draw_character(
    frame: &mut [u8; FRAME_SIZE],
    screen: Screen,
    x: u32,
    y: u32,
    color: u32,
    character: u8,
) {
    let start = screen.range().start as u32;
    let [_, blue, green, red] = color.to_be_bytes();
    for (row, bits) in (0..).zip(FONT[usize::from(character)]) {
        for column in 0..8 {
            if bits & 0x80 >> column == 0 {
                continue;
            }
            // Wraps for positions above the start of the image, like the arithmetic of upstream.
            let offset = x
                .wrapping_add(column)
                .wrapping_mul(SCREEN_HEIGHT * 3)
                .wrapping_add(
                    (SCREEN_HEIGHT - 1)
                        .wrapping_sub(row)
                        .wrapping_sub(y)
                        .wrapping_mul(3),
                );
            let offset = start.wrapping_add(offset) as usize;
            if let Some(pixel) = frame.get_mut(offset..offset.saturating_add(3)) {
                pixel.copy_from_slice(&[blue, green, red]);
            }
        }
    }
}

/// Draws text in code page 437 up to its end or a zero, and returns the height of its last line.
///
/// `\n` starts a line, `\t` leaves two places free, and long lines go on in the next one.
#[doc(alias = "drawString")]
pub fn draw_string(
    frame: &mut [u8; FRAME_SIZE],
    screen: Screen,
    x: u32,
    mut y: u32,
    color: u32,
    text: &[u8],
) -> u32 {
    let places = screen.width().wrapping_sub(x) / SPACING_X;
    let mut place = 0;
    for &character in text.iter().take_while(|&&character| character != 0) {
        match character {
            b'\n' => {
                y = y.wrapping_add(SPACING_Y);
                place = 0;
            }
            b'\t' => place += 2,
            _ => {
                if place >= places {
                    y = y.wrapping_add(SPACING_Y);
                    // One place in, so that it is clear that the line goes on.
                    place = 1;
                    if character == b' ' {
                        continue;
                    }
                }
                let left = x.wrapping_add(place * SPACING_X);
                draw_character(frame, screen, left, y, color, character);
                place += 1;
            }
        }
    }
    y
}

/// Formatted text of at most 512 bytes. What does not fit is cut off.
#[derive(Clone, Copy)]
pub struct Formatted {
    bytes: [u8; 512],
    length: usize,
}

impl Formatted {
    #[doc(alias("drawFormattedString", "vsprintf"))]
    pub fn new(arguments: fmt::Arguments<'_>) -> Self {
        let mut text = Self {
            bytes: [0; 512],
            length: 0,
        };
        // Nothing but a full buffer can fail, and the text is cut there.
        let _ = fmt::write(&mut text, arguments);
        text
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

impl fmt::Write for Formatted {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let free = &mut self.bytes[self.length..];
        let length = text.len().min(free.len());
        free[..length].copy_from_slice(&text.as_bytes()[..length]);
        self.length += length;
        if length == text.len() {
            Ok(())
        } else {
            Err(fmt::Error)
        }
    }
}
