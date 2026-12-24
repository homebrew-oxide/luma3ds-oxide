// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Messages and menus on the bottom screen.

use core::fmt::Display;

use ctru_services::hid::Keys;
use ctru_sys::ResultCode;
use luma_menu::canvas::Color;
use luma_menu::overlay::{Overlay, Screen};
use luma_menu::system;

use crate::buffer::Buffer;

/// Shows a text until B is pressed.
#[doc(alias = "DispMessage")]
pub fn show_message(title: impl Display, message: impl Display) {
    show(title, |screen| {
        screen.print(30, 30, Color::WHITE, message);
    });
}

#[doc(alias = "DispErrMessage")]
pub fn show_error(title: impl Display, message: impl Display, code: ResultCode) {
    show(title, |screen| {
        let y = screen.print(30, 30, Color::WHITE, message);
        let text = format_args!("Error code: 0x{:08X}", code.0);
        screen.print(30, y + 20, Color::RED, text);
    });
}

fn show(title: impl Display, draw: impl FnOnce(&mut Screen<'_>)) {
    let Some(overlay) = Overlay::open() else {
        return;
    };
    // Nothing else may draw over the message.
    let mut screen = overlay.lock();
    screen.clear();
    screen.print(10, 10, Color::TITLE, title);
    draw(&mut screen);
    screen.print(200, 220, Color::TITLE, "Press [B] to close");
    screen.flush();
    while !system::is_terminating() {
        if screen.wait_combo_timeout(1000).contains(Keys::B) {
            break;
        }
    }
}

/// A list of options that belongs to a plugin.
#[derive(Clone, Copy, Debug)]
pub struct PluginMenu {
    pub count: u32,
    /// One byte for each option, not zero if it is on.
    pub states: Buffer,
    pub title: Buffer,
    /// Names of the options and more about them, 50 bytes each.
    pub items: Buffer,
    pub hints: Buffer,
}

impl PluginMenu {
    const TEXT_SIZE: u32 = 50;

    /// Shows the list until B is pressed.
    #[doc(alias = "DisplayPluginMenu")]
    pub fn show(&self) {
        let Some(overlay) = Overlay::open() else {
            return;
        };
        let mut screen = overlay.lock();
        let mut cursor = 0;
        loop {
            self.draw(&mut screen, cursor);
            screen.flush();

            let pressed = screen.wait();
            if pressed.contains(Keys::A) {
                self.states.write(cursor, (!self.is_on(cursor)).into());
            }
            if pressed.contains(Keys::B) {
                return;
            }
            if pressed.intersects(Keys::DOWN) {
                cursor = if cursor + 1 < self.count {
                    cursor + 1
                } else {
                    0
                };
            }
            if pressed.intersects(Keys::UP) {
                cursor = cursor
                    .checked_sub(1)
                    .unwrap_or(self.count.saturating_sub(1));
            }
        }
    }

    fn is_on(&self, index: u32) -> bool {
        self.states.read(index).is_some_and(|state| state != 0)
    }

    fn draw(&self, screen: &mut Screen<'_>, cursor: u32) {
        /// Lines on the screen, and how many of them stay above the cursor.
        const LINES: u32 = 16;
        const LINES_ABOVE: u32 = 7;

        screen.clear();
        screen.print(10, 10, Color::TITLE, self.title);
        let first = cursor.saturating_sub(LINES_ABOVE);
        let last = self.count.min(first + LINES);
        for (index, y) in (first..last).zip((30..).step_by(10)) {
            let name = self.items.skip(index * Self::TEXT_SIZE);
            screen.print(30, y, Color::WHITE, format_args!("[ ] {name:.55}"));
            if index == cursor {
                screen.character(10, y, Color::TITLE, b'>');
            }
            if self.is_on(index) {
                screen.character(36, y, Color::LIME, b'x');
            }
        }
        let hint = self.hints.skip(cursor * Self::TEXT_SIZE);
        screen.print(10, 200, Color::TITLE, hint);
    }
}
