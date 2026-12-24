// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH
//! Drawing into the image of the bottom screen.

use core::fmt::{self, Display, Write};

use crate::font::{self, GLYPHS};

#[doc(alias = "SCREEN_BOT_WIDTH")]
pub const WIDTH: u32 = 320;
#[doc(alias = "SCREEN_BOT_HEIGHT")]
pub const HEIGHT: u32 = 240;
/// Distance between two characters.
pub const SPACING_X: u32 = 6;
/// Distance between two lines.
pub const SPACING_Y: u32 = 11;

/// A color in the RGB565 format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Color(pub u16);

impl Color {
    #[doc(alias = "COLOR_TITLE")]
    pub const TITLE: Self = Self::new(0, 0x26, 0x1F);
    #[doc(alias = "COLOR_WHITE")]
    pub const WHITE: Self = Self::new(0x1F, 0x3F, 0x1F);
    #[doc(alias = "COLOR_RED")]
    pub const RED: Self = Self::new(0x1F, 0, 0);
    #[doc(alias = "COLOR_GREEN")]
    pub const GREEN: Self = Self::new(0, 0x1F, 0);
    #[doc(alias = "COLOR_LIME")]
    pub const LIME: Self = Self::new(0, 0x3F, 0);
    #[doc(alias = "COLOR_BLACK")]
    pub const BLACK: Self = Self::new(0, 0, 0);

    /// Red and blue have five bits, green has six.
    pub const fn new(red: u16, green: u16, blue: u16) -> Self {
        Self((red & 0x1F) << 11 | (green & 0x3F) << 5 | blue & 0x1F)
    }
}

const PIXELS: usize = (WIDTH * HEIGHT) as usize;

/// The image, in the order of the frame buffer: columns from left to right, each from the bottom
/// up.
#[derive(Clone, Debug)]
#[repr(transparent)]
pub struct Canvas([u16; PIXELS]);

impl Canvas {
    pub const fn new() -> Self {
        Self([0; PIXELS])
    }

    pub const fn pixels(&self) -> &[u16; PIXELS] {
        &self.0
    }

    pub(crate) const fn pixels_mut(&mut self) -> &mut [u16; PIXELS] {
        &mut self.0
    }

    #[doc(alias("Draw_ClearFramebuffer", "Draw_FillFramebuffer"))]
    pub fn clear(&mut self) {
        self.0.fill(0);
    }

    /// Draws a glyph of code page 437 on black, from the column left of `x` on. What does not fit
    /// at the bottom goes on at the top of the column before.
    #[doc(alias = "Draw_DrawCharacter")]
    pub fn character(&mut self, x: u32, y: u32, color: Color, character: u8) {
        for (row, bits) in (y..).zip(GLYPHS[usize::from(character)]) {
            for column in 0..font::WIDTH {
                // The end of the column left of `x + column`.
                let end = (x + column) as usize * HEIGHT as usize;
                let pixel = end
                    .checked_sub(row as usize + 1)
                    .and_then(|position| self.0.get_mut(position));
                if let Some(pixel) = pixel {
                    let is_set = bits >> (font::WIDTH - column) & 1 != 0;
                    *pixel = if is_set { color.0 } else { Color::BLACK.0 };
                }
            }
        }
    }

    /// Draws text that may have several lines. Returns the height of the last one.
    ///
    /// A `char` is the number of its glyph in code page 437, so the degree sign is `'\u{F8}'`.
    /// Text that reaches the right border goes on in the next line.
    #[doc(alias("Draw_DrawString", "Draw_DrawFormattedString"))]
    pub fn print(&mut self, x: u32, y: u32, color: Color, text: impl Display) -> u32 {
        let mut cursor = Cursor::new(self, x, y, color);
        // The cursor takes everything.
        let _ = write!(cursor, "{text}");
        cursor.y
    }

    /// [`Self::print`] for text in code page 437, up to the first zero byte.
    pub fn print_bytes(&mut self, x: u32, y: u32, color: Color, text: &[u8]) -> u32 {
        let mut cursor = Cursor::new(self, x, y, color);
        text.iter()
            .take_while(|&&byte| byte != 0)
            .for_each(|&byte| cursor.put(byte));
        cursor.y
    }
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

struct Cursor<'a> {
    canvas: &'a mut Canvas,
    x: u32,
    y: u32,
    color: Color,
    column: u32,
}

impl<'a> Cursor<'a> {
    fn new(canvas: &'a mut Canvas, x: u32, y: u32, color: Color) -> Self {
        Self {
            canvas,
            x,
            y,
            color,
            column: 0,
        }
    }

    fn put(&mut self, character: u8) {
        match character {
            b'\n' => {
                self.y += SPACING_Y;
                self.column = 0;
            }
            b'\t' => self.column += 2,
            _ => {
                if self.column >= WIDTH.saturating_sub(self.x) / SPACING_X {
                    self.y += SPACING_Y;
                    // The offset shows that the text goes on.
                    self.column = 1;
                    if character == b' ' {
                        return;
                    }
                }
                let x = self.x + self.column * SPACING_X;
                self.canvas.character(x, self.y, self.color, character);
                self.column += 1;
            }
        }
    }
}

impl Write for Cursor<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for character in text.chars() {
            self.put(u8::try_from(character).unwrap_or(b'?'));
        }
        Ok(())
    }
}
