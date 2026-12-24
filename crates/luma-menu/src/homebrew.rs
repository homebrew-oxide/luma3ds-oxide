// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Which title the homebrew launcher replaces.

use core::mem::offset_of;

use luma_abi::shared_config::{ADDRESS, SharedConfig};
use luma_config::{DEFAULT_HOMEBREW_TITLE, DEFAULT_HOMEBREW_TITLE_NAME};
use luma_mmio::Reg;

use crate::menu::Item;
use crate::overlay::Overlay;
use crate::{miscellaneous, system};

/// The title that it replaces while this application runs.
#[allow(unsafe_code)]
const CURRENT: Reg<u64> = {
    const OFFSET: usize = offset_of!(SharedConfig, homebrew_title);
    // SAFETY: the kernel maps this page into the system modules of Luma3DS for writing. It holds
    // plain numbers.
    unsafe { Reg::new(ADDRESS as usize + OFFSET) }
};
/// The title that it replaces from the next application on.
#[allow(unsafe_code)]
const SELECTED: Reg<u64> = {
    const OFFSET: usize = offset_of!(SharedConfig, selected_homebrew_title);
    // SAFETY: like `CURRENT`.
    unsafe { Reg::new(ADDRESS as usize + OFFSET) }
};

pub(crate) const ITEM: Item = Item::run_with_state(
    |f| {
        if is_same_title(selected_title(), DEFAULT_HOMEBREW_TITLE) {
            f.write_str("Switch the hb. title to the current app.")
        } else {
            write!(f, "Switch the hb. title to {DEFAULT_HOMEBREW_TITLE_NAME}")
        }
    },
    switch,
);

/// The title for the settings file.
pub(crate) fn selected_title() -> u64 {
    SELECTED.read()
}

/// Ignores the bits that tell for which console a title is, like Process9.
#[doc(alias = "compareTids")]
const fn is_same_title(a: u64, b: u64) -> bool {
    (a ^ b) & !0xF000_0000 == 0
}

/// Changes to the running application, and from any other title back to the default. Returns `None`
/// if there is no application to change to.
fn next_title(selected: u64, application: Option<u64>) -> Option<u64> {
    if is_same_title(selected, DEFAULT_HOMEBREW_TITLE) {
        application
    } else {
        Some(DEFAULT_HOMEBREW_TITLE)
    }
}

#[doc(alias = "MiscellaneousMenu_SwitchBoot3dsxTargetTitle")]
fn switch(overlay: &Overlay) {
    let application = system::get().pm_dbg.current_app_info();
    let application = application.ok().map(|info| info.program_info.program_id);
    let next = next_title(SELECTED.read(), application);
    if let Some(title) = next {
        SELECTED.write(title);
    }
    // Otherwise the process manager does this once the application has ended. The dependencies of an
    // application have to stay the same as long as it runs.
    if application.is_none() {
        CURRENT.write(SELECTED.read());
    }
    miscellaneous::show_text(
        overlay,
        match next {
            Some(_) => "Operation succeeded.",
            None => "Operation failed (no suitable process found).",
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_between_the_default_and_the_application() {
        const APPLICATION: u64 = 0x0004_0000_1234_5600;
        let default_on_new_3ds = DEFAULT_HOMEBREW_TITLE | 0x2000_0000;
        assert_eq!(
            next_title(DEFAULT_HOMEBREW_TITLE, Some(APPLICATION)),
            Some(APPLICATION)
        );
        assert_eq!(
            next_title(default_on_new_3ds, Some(APPLICATION)),
            Some(APPLICATION)
        );
        assert_eq!(next_title(DEFAULT_HOMEBREW_TITLE, None), None);
        for application in [None, Some(APPLICATION)] {
            assert_eq!(
                next_title(APPLICATION, application),
                Some(DEFAULT_HOMEBREW_TITLE)
            );
        }
    }
}
