// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH
//! Turns the wireless hardware on and off, and connects to an access point.

use ctru_services::ac::Ac;
use ctru_services::hid::Keys;
use ctru_services::nwmext::NwmExt;
use ctru_sys::svc::{self, ResetType, WAIT_FOREVER};
use ctru_sys::sync::Mutex;
use ctru_sys::{Horizon, Result};
use luma_mmio::Reg;

use super::TITLE;
use crate::canvas::{Canvas, Color, SPACING_Y};
use crate::display::PHYSICAL;
use crate::format::Name;
use crate::menu::Item;
use crate::overlay::Overlay;
use crate::{input, system};

/// Connects to an access point, or ends that connection.
#[doc(alias = "SysConfigMenu_UpdateStatus")]
pub(super) const CONNECTION_ITEM: Item = Item::run_with_state(
    |f| {
        f.write_str(if is_connected() {
            "Disable forced wireless connection"
        } else {
            "Control Wireless connection"
        })
    },
    |overlay| {
        if is_connected() {
            disconnect();
            show_disconnected(overlay);
        } else {
            choose(overlay, &network_names(), connect_to);
        }
    },
);

/// Not zero while the wireless hardware has power.
// SAFETY: this module only reads the register.
#[allow(unsafe_code)]
const POWER: Reg<u8> = unsafe { Reg::new(PHYSICAL | 0x1014_0180) };

#[doc(alias = "SysConfigMenu_ToggleWireless")]
pub(super) fn toggle(overlay: &Overlay) {
    let system = system::get();
    let is_running = system.has_service("nwm::EXT");
    super::show_switch(
        overlay,
        || POWER.read() != 0,
        |canvas, is_on| draw_switch(canvas, is_running, is_on),
        |is_on| {
            if is_running {
                let _ =
                    NwmExt::open(&system.srv).and_then(|nwm| nwm.control_wireless_enabled(is_on));
            }
        },
    );
}

pub(super) fn draw_switch(canvas: &mut Canvas, is_running: bool, is_on: bool) {
    if is_running {
        super::draw_switch(canvas, 50, is_on, [" ON ", " OFF"]);
        return;
    }
    let lines = [
        "NWM isn't running.",
        "If you're currently on Test Menu,",
        "exit then press R+RIGHT to toggle the WiFi.",
        "Otherwise, simply exit and wait a few seconds.",
    ];
    for (line, y) in lines.iter().zip((50..).step_by(10)) {
        canvas.print(10, y, Color::RED, line);
    }
}

/// The connection lasts as long as this session.
#[doc(alias = "isConnectionForced")]
static CONNECTION: Mutex<Option<Ac<Horizon>>> = Mutex::new(None);

fn is_connected() -> bool {
    CONNECTION.lock().is_some()
}

/// Ends the connection that the menu has made, if there is one.
pub fn disconnect() {
    *CONNECTION.lock() = None;
}

/// Up to 32 bytes, with a zero after shorter names.
type NetworkName = [u8; 0x20];

const SLOTS: u32 = 3;

fn network_names() -> [NetworkName; SLOTS as usize] {
    const NOT_CONFIGURED: &[u8] = b"(not configured)";

    let mut names = [[0; 0x20]; SLOTS as usize];
    let ac = Ac::open(&system::get().srv);
    for (name, slot) in names.iter_mut().zip(0..) {
        match &ac {
            Ok(ac) if ac.load_network_setting(slot).is_ok() => {
                let _ = ac.network_wireless_essid_security_ssid(name);
            }
            _ => name[..NOT_CONFIGURED.len()].copy_from_slice(NOT_CONFIGURED),
        }
    }
    names
}

/// Returns the name of the network.
#[doc(alias = "SysConfigMenu_ForceWifiConnection")]
fn connect_to(slot: u32) -> Result<NetworkName> {
    const AREA: u8 = 2;

    let ac = Ac::open(&system::get().srv)?;
    let mut config = ac.create_default_config()?;
    // The connection may work without some of these.
    let _ = ac.set_network_area(&mut config, AREA);
    let _ = ac.set_allow_ap_type(&mut config, 1 << slot);
    let _ = ac.set_request_eula_version(&mut config);
    let event = svc::create_event(ResetType::OneShot)?;
    ac.connect_async(&config, event.raw())?;
    svc::wait_synchronization(event.raw(), WAIT_FOREVER).ok()?;
    let mut name = [0; 0x20];
    ac.ssid(&mut name)?;
    *CONNECTION.lock() = Some(ac);
    Ok(name)
}

/// `connect` gets the chosen slot, counted from 0.
#[doc(alias = "SysConfigMenu_ControlWifi")]
fn choose(
    overlay: &Overlay,
    names: &[NetworkName; SLOTS as usize],
    connect: impl Fn(u32) -> Result<NetworkName>,
) {
    let mut selected = 0;
    while !system::should_close() {
        overlay.draw(|canvas| {
            canvas.print(10, 10, Color::TITLE, TITLE);
            let help = "Press A to force a connection to slot, B to go back\n\n";
            let y = canvas.print(10, 30, Color::WHITE, help);
            for (name, slot) in names.iter().zip(0..) {
                let y = y + SPACING_Y * slot;
                let mark = if slot == selected { b'>' } else { b' ' };
                canvas.character(10, y, Color::TITLE, mark);
                let text = format_args!("[{}] {}", slot + 1, Name(name));
                canvas.print(30, y, Color::WHITE, text);
            }
        });
        let pressed = input::wait_timeout(1000);
        if pressed.contains(Keys::A) {
            let result = connect(selected);
            overlay.clear();
            show_result(overlay, selected, &result);
            if result.is_ok() {
                return;
            }
            overlay.clear();
        } else if pressed.intersects(Keys::DOWN) {
            selected = (selected + 1) % SLOTS;
        } else if pressed.intersects(Keys::UP) {
            selected = (selected + SLOTS - 1) % SLOTS;
        } else if pressed.contains(Keys::B) {
            return;
        }
    }
}

fn show_result(overlay: &Overlay, slot: u32, result: &Result<NetworkName>) {
    overlay.show(|canvas| {
        canvas.print(10, 10, Color::TITLE, TITLE);
        match result {
            Ok(name) => {
                let text = format_args!("Succesfully forced a connection to: {}", Name(name));
                canvas.print(10, 30, Color::GREEN, text);
            }
            Err(_) => {
                let text = format_args!("Failed to connect to slot {}", slot + 1);
                canvas.print(10, 30, Color::RED, text);
            }
        }
        canvas.print(10, 40, Color::WHITE, "Press B to go back.");
    });
}

#[doc(alias = "SysConfigMenu_DisableForcedWifiConnection")]
fn show_disconnected(overlay: &Overlay) {
    overlay.show(|canvas| {
        canvas.print(10, 10, Color::TITLE, TITLE);
        let text = "Forced connection successfully disabled.\n\
                    Note: auto-connection may remain broken.";
        canvas.print(10, 30, Color::WHITE, text);
    });
}

#[cfg(test)]
mod tests {
    use ctru_sys::ResultCode;

    use super::*;
    use crate::testing::assert_page;

    #[test]
    fn looks_like_the_original() {
        let mut names = [[0; 0x20]; 3];
        names[0][..4].copy_from_slice(b"Home");
        names[1][..16].copy_from_slice(b"(not configured)");
        names[2][..31].copy_from_slice(b"A name of 31 bytes is no issue!");
        assert_page("connection", |overlay| {
            choose(overlay, &names, |slot| match slot {
                1 => Err(ResultCode(-1)),
                slot => Ok(names[slot as usize]),
            });
        });
        assert_page("disconnected", show_disconnected);
    }
}
