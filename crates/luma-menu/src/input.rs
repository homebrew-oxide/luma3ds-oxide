// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! Waits for buttons.
//!
//! All functions return no keys as soon as menus have to close, see [`system::should_close`].
//! Times are in milliseconds, and `None` waits forever.

use ctru_services::hid::{Hid, Keys};
use ctru_sys::svc;
use luma_mmio::Reg;

use crate::display::PHYSICAL;
use crate::overlay::{self, Screen, State};
use crate::system;

/// Only these repeat while they are held.
const DIRECTIONS: Keys = Keys::UP
    .union(Keys::DOWN)
    .union(Keys::LEFT)
    .union(Keys::RIGHT);

const MILLISECOND: i64 = 1_000_000;

/// A cleared bit is a pressed button.
// SAFETY: a register that only reports the buttons, at the address where the kernel extension maps
// it.
#[allow(unsafe_code)]
const BUTTONS: Reg<u32> = unsafe { Reg::new(PHYSICAL | 0x1014_6000) };

#[doc(alias = "hidInit")]
pub(crate) fn start() {
    // The service exists by now.
    let hid = Hid::open(&system::get().srv, None).ok();
    overlay::state().hid = hid;
}

/// Closes the service. Nothing gets input any more.
#[doc(alias = "hidExit")]
pub fn stop() {
    overlay::state().hid = None;
}

/// Pressed and held keys, or `None` if there is no input.
fn scan(state: &mut State) -> Option<(Keys, Keys)> {
    if system::should_close() {
        return None;
    }
    let hid = state.hid.as_mut()?;
    hid.scan();
    let pressed = hid.keys_down() | hid.keys_down_repeat() & DIRECTIONS;
    Some((pressed, hid.keys_held()))
}

#[cfg(test)]
use crate::testing::wait_with;

/// Calls `scan` each millisecond until a key is pressed. Returns pressed and held keys.
#[cfg(not(test))]
fn wait_with(mut scan: impl FnMut() -> Option<(Keys, Keys)>, timeout: Option<u32>) -> (Keys, Keys) {
    let mut held = Keys::empty();
    let mut elapsed = 0;
    loop {
        svc::sleep_thread(MILLISECOND);
        let Some((pressed, now_held)) = scan() else {
            return (Keys::empty(), held);
        };
        held = now_held;
        elapsed += 1;
        if !pressed.is_empty() || timeout.is_some_and(|timeout| elapsed >= timeout) {
            return (pressed, held);
        }
    }
}

/// Waits until a key is pressed.
#[doc(alias = "waitInput")]
pub fn wait() -> Keys {
    wait_timeout(None)
}

#[doc(alias = "waitInputWithTimeout")]
pub fn wait_timeout(timeout: impl Into<Option<u32>>) -> Keys {
    wait_held_timeout(timeout).0
}

/// [`wait_timeout`] for a thread that has locked the screen.
pub(crate) fn wait_locked(state: &mut State, timeout: impl Into<Option<u32>>) -> Keys {
    wait_with(|| scan(state), timeout.into()).0
}

/// Returns pressed and held keys.
#[doc(alias = "waitInputWithTimeoutEx")]
pub fn wait_held_timeout(timeout: impl Into<Option<u32>>) -> (Keys, Keys) {
    wait_with(|| scan(&mut overlay::state()), timeout.into())
}

#[doc(alias = "scanHeldKeys")]
pub fn held() -> Keys {
    scan(&mut overlay::state()).map_or(Keys::empty(), |(_, held)| held)
}

/// Where the touch screen was touched when the keys were read last, or (0, 0).
#[doc(alias = "hidTouchRead")]
pub fn touch() -> (u16, u16) {
    let touch = overlay::state().hid.as_ref().map(Hid::touch);
    touch.map_or((0, 0), |touch| (touch.px, touch.py))
}

/// The buttons right now, in the order of [`Keys`]. Needs no service and knows neither the sticks
/// nor the additional buttons of the New 3DS.
#[doc(alias = "HID_PAD")]
pub fn buttons() -> u32 {
    BUTTONS.read() ^ 0xFFF
}

/// Waits until keys are held together, and returns them once they are released.
#[doc(alias("waitCombo", "waitComboWithTimeout"))]
pub fn wait_combo_timeout(timeout: impl Into<Option<u32>>) -> Keys {
    combo_with(held, timeout.into())
}

fn combo_with(mut held: impl FnMut() -> Keys, timeout: Option<u32>) -> Keys {
    /// Scans that have to agree. The buttons of a combination do not go down at once.
    const SCANS: u32 = 0x10000;

    let mut elapsed = 0;
    let mut tick = || {
        svc::sleep_thread(MILLISECOND);
        elapsed += 1;
        !system::should_close() && timeout.is_none_or(|timeout| elapsed < timeout)
    };
    while !held().is_empty() {
        if !tick() {
            return Keys::empty();
        }
    }
    let mut combo = Keys::empty();
    loop {
        let has_time = tick();
        let keys = held();
        if !keys.is_empty() && (0..SCANS).all(|_| held() == keys) {
            combo = keys;
        }
        if !has_time || !combo.is_empty() && held().is_empty() {
            return combo;
        }
    }
}

/// For threads that keep the screen locked, so that nothing else draws to it.
impl Screen<'_> {
    pub fn wait(&mut self) -> Keys {
        self.wait_timeout(None)
    }

    pub fn wait_timeout(&mut self, timeout: impl Into<Option<u32>>) -> Keys {
        wait_locked(&mut self.state, timeout)
    }

    pub fn wait_combo_timeout(&mut self, timeout: impl Into<Option<u32>>) -> Keys {
        let held = || scan(&mut self.state).map_or(Keys::empty(), |(_, held)| held);
        combo_with(held, timeout.into())
    }
}
