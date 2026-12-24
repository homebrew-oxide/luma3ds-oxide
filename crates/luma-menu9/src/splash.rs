// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The pictures of `splash.bin` and `splashbottom.bin`.
//!
//! Each file holds one image of its screen as the frames do, see [`luma_screen9::draw_character`].

use luma_abi::arm11::{SCREEN_BOTTOM_SIZE, SCREEN_TOP_SIZE};
use luma_screen9::{Panel, Screen, Screens};

use crate::Files;

/// Shows the splash screen for `duration` milliseconds, if there is one. The screens stay off
/// without a file of the right size.
#[doc(alias = "loadSplash")]
pub fn show(screens: &mut Screens<impl Panel>, files: &mut impl Files, duration: u32) -> bool {
    let mut parts = [
        (Screen::Top, "splash.bin", SCREEN_TOP_SIZE as usize),
        (
            Screen::Bottom,
            "splashbottom.bin",
            SCREEN_BOTTOM_SIZE as usize,
        ),
    ]
    .map(|(screen, path, size)| (screen, path, size, files.size(path) == size));
    if parts.iter().all(|part| !part.3) {
        return false;
    }

    screens.init();
    for (screen, path, size, valid) in &mut parts {
        if *valid {
            *valid = files.read(path, screens.image(*screen, true)) == *size;
        }
    }
    if parts.iter().all(|part| !part.3) {
        return false;
    }
    screens.swap(true);
    screens.panel().wait(duration);
    true
}
