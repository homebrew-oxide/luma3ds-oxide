// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Lists with several pages.

use ctru_services::hid::Keys;

/// Most entries on a page.
#[doc(alias("PROCESSES_PER_MENU_PAGE", "CHEATS_PER_MENU_PAGE"))]
pub const PAGE: usize = 18;

/// The selected entry of a list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    pub selected: usize,
    pub count: usize,
}

impl Position {
    pub const fn page(self) -> usize {
        self.selected / PAGE
    }

    /// Moves to another entry, unless A is pressed as well.
    pub fn press(&mut self, pressed: Keys) {
        let last = self.count.saturating_sub(1);
        let selected = if pressed.contains(Keys::A) {
            self.selected
        } else if pressed.intersects(Keys::DOWN) {
            self.selected + 1
        } else if pressed.intersects(Keys::UP) {
            self.selected.checked_sub(1).unwrap_or(last)
        } else if pressed.intersects(Keys::LEFT) {
            self.selected.checked_sub(PAGE).unwrap_or(last)
        } else if pressed.intersects(Keys::RIGHT) {
            if self.selected + PAGE < self.count {
                self.selected + PAGE
            } else if last / PAGE == self.page() {
                self.selected % PAGE
            } else {
                last
            }
        } else {
            self.selected
        };
        self.selected = if selected < self.count { selected } else { 0 };
    }
}
