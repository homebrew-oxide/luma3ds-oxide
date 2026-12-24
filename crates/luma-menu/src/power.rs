// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Ends the running program or the system.

use ctru_services::apt::AptService;
use ctru_services::hid::Keys;
use ctru_services::srv::{PublishFlags, Srv};
use ctru_sys::Horizon;

use crate::canvas::Color;
use crate::menu::Item;
use crate::overlay::{self, Overlay};
use crate::{input, system};

pub const HOME_ITEM: Item = Item::run("Return To HOME Menu", return_to_home_menu);
pub const POWER_ITEM: Item = Item::run("Power off / reboot", power_off_or_reboot);

/// Notifications that the buttons of the console send.
pub mod notification {
    pub const POWER_PRESSED: u32 = 0x202;
    pub const POWER_HELD: u32 = 0x203;
    pub const HOME_PRESSED: u32 = 0x204;
    pub const HOME_RELEASED: u32 = 0x205;
}

pub(crate) fn publish(notification: u32) {
    // There is nobody to tell about a failure, and the user can try again.
    let _ = system::get()
        .srv
        .publish(notification, PublishFlags::empty());
}

/// Shows a question until one of `keys` or B is pressed. Returns the first of `keys` that is.
fn ask(overlay: &Overlay, title: &str, text: &str, keys: &[Keys]) -> Option<Keys> {
    overlay.clear();
    while !system::should_close() {
        {
            let mut screen = overlay.lock();
            screen.print(10, 10, Color::TITLE, title);
            screen.print(10, 30, Color::WHITE, text);
            screen.flush();
        }
        let pressed = input::wait_timeout(1000);
        let key = keys.iter().copied().find(|&key| pressed.contains(key));
        if key.is_some() || pressed.contains(Keys::B) {
            return key;
        }
    }
    None
}

#[doc(alias = "RosalinaMenu_ReturnToHomeMenu")]
fn return_to_home_menu(overlay: &Overlay) {
    let text = "Press A to confirm.\nPress B to go back.";
    if ask(overlay, "Return to HOME Menu", text, &[Keys::A]).is_some() {
        publish(notification::HOME_PRESSED);
        overlay::request_close();
    }
}

#[doc(alias = "RosalinaMenu_PowerOffOrReboot")]
fn power_off_or_reboot(overlay: &Overlay) {
    let text = "Press A to power off.\nPress Y to reboot.\nPress B to go back.";
    match ask(overlay, "Power Off / Reboot", text, &[Keys::Y, Keys::A]) {
        Some(Keys::Y) => {
            // The program has to run again so that it can end.
            overlay.close();
            let _ =
                Srv::connect(Horizon).and_then(|srv| AptService::new(srv).hardware_reset_async());
        }
        Some(_) => {
            overlay.close();
            publish(notification::POWER_HELD);
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assert_page;

    #[test]
    fn pages_look_like_the_original() {
        assert_page("home", return_to_home_menu);
        assert_page("power", power_off_or_reboot);
    }
}
