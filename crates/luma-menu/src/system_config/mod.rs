// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Settings of the system that have no page in its own menu.

mod audio;
mod brightness;
mod wireless;

use ctru_services::hid::Keys;
use ctru_sys::{Result, svc};
use luma_abi::svc::KernelState;
use luma_config::{AudioRouting, PercentOverride};

use crate::canvas::{Canvas, Color, SPACING_X, SPACING_Y};
use crate::menu::{Item, Menu};
use crate::overlay::Overlay;
use crate::status::open_mcu;
use crate::{input, settings, system};

pub use wireless::disconnect;

pub const ITEM: Item = Item::open("System configuration...", &MENU);

const TITLE: &str = "System configuration menu";

#[doc(alias = "sysconfigMenu")]
static MENU: Menu = Menu {
    title: TITLE,
    items: &[
        Item::run("Set volume slider override...", audio::adjust_volume),
        wireless::CONNECTION_ITEM,
        Item::run("Set LED master brightness override...", adjust_led),
        Item::open("Set audio routing...", &audio::ROUTING_MENU),
        Item::run("Toggle Wireless", wireless::toggle),
        Item::run("Toggle Power Button", toggle_power_button),
        Item::run("Toggle power to card slot", toggle_card_slot),
        Item::run("Change screen brightness", brightness::change),
    ],
};

/// Sets again what the system resets while the console is closed.
#[doc(alias = "SysConfigMenu_RestoreSettings")]
pub fn restore() {
    let system = system::get();
    let settings = settings::mcu();
    if system.has_service("cdc:CHK") {
        if settings.volume_override.active().is_some() {
            let _ = audio::apply_volume(settings.volume_override, settings.volume_balance);
        }
        let routing = settings.flags.audio_routing().unwrap_or_default();
        if routing != AudioRouting::Auto {
            // `csnd` sets it as well when the console opens.
            svc::sleep_thread(20_000_000);
            let _ = audio::apply_routing(routing);
        }
    }
    if settings.led_brightness_override.active().is_some() && system.has_service("mcu::HWC") {
        let _ = apply_led_brightness(settings.led_brightness_override);
    }
}

/// Position of a character on the pages for overrides.
#[doc(alias("SYSCONFIG_COL", "SYSCONFIG_ROW"))]
const fn grid(column: u32, row: u32) -> (u32, u32) {
    (10 + column * SPACING_X, 10 + row * SPACING_Y)
}

fn print(canvas: &mut Canvas, (x, y): (u32, u32), text: impl core::fmt::Display) {
    canvas.print(x, y, Color::WHITE, text);
}

#[doc(alias = "SysConfigMenu_DrawOverrideStatus")]
fn draw_override(canvas: &mut Canvas, value: PercentOverride) {
    print(canvas, grid(0, 2), "Override status:    ");
    let (color, text) = if value.is_enabled() {
        (Color::GREEN, "ENABLED ")
    } else {
        (Color::RED, "DISABLED")
    };
    let (x, y) = grid(20, 2);
    canvas.print(x, y, color, text);
    let text = match value.percentage() {
        Some(_) => "  (set)    ",
        None => "  (not set)    ",
    };
    print(canvas, grid(28, 2), text);
}

/// Turns the override on or off. One without a value gets the `current` one.
fn toggled(value: PercentOverride, current: u8) -> PercentOverride {
    let toggled = value.with_enabled(!value.is_enabled());
    if toggled.is_enabled() {
        toggled.with_percentage(current)
    } else {
        toggled
    }
}

/// An override that is on gets the value `system`. One that is off loses its value.
fn cleared(value: PercentOverride, system: impl FnOnce() -> u8) -> PercentOverride {
    if value.is_enabled() {
        value.with_percentage(system())
    } else {
        PercentOverride::UNSET
    }
}

#[doc(alias = "SysConfigMenu_ApplyLedMasterBrightnessOverride")]
fn apply_led_brightness(value: PercentOverride) -> Result {
    const LED_BRIGHTNESS: u8 = 0x28;

    // The red LED for low battery ignores this.
    let brightness = value.active().map_or(255, |percentage| {
        ((255 * u32::from(percentage) + 50) / 100) as u8
    });
    open_mcu()?.write_register(LED_BRIGHTNESS, &[brightness])
}

#[doc(alias = "SysConfigMenu_SetLedMasterBrightnessOverride")]
fn adjust_led(overlay: &Overlay) {
    adjust_led_with(overlay, settings::mcu().led_brightness_override, |value| {
        // The kernel has to know, so that `ptm` cannot turn the LED on again.
        // SAFETY: the parameter is a number.
        #[allow(unsafe_code)]
        let _ = unsafe {
            luma_svc::set_kernel_state(
                KernelState::SetLedBrightnessOverride,
                [u32::from(value.0), 0, 0],
            )
        };
        let _ = apply_led_brightness(value);
        let _ = settings::update_mcu(|settings| settings.led_brightness_override = value);
    });
}

/// `set` gets each new value.
fn adjust_led_with(overlay: &Overlay, mut value: PercentOverride, set: impl Fn(PercentOverride)) {
    const HELP: &str = "Press A to toggle override.\n\
                        Press Right/Left to +/- the value by 10 points.\n\
                        Press Up/Down to +/- the value by 1 point.\n\
                        Press X to clear or refresh the override.\n\
                        Press B to go back.\n";

    while !system::should_close() {
        // The system never changes it.
        let current = value.percentage().unwrap_or(100);
        overlay.draw(|canvas| {
            canvas.print(10, 10, Color::TITLE, TITLE);
            draw_override(canvas, value);
            let text = format_args!("Override value:     {current}%  ");
            print(canvas, grid(0, 3), text);
            print(canvas, grid(0, 5), HELP);
        });

        let pressed = input::wait_timeout(15);
        let step = |step| value.with_percentage(current.saturating_add_signed(step));
        let new = if pressed.contains(Keys::B) {
            return;
        } else if pressed.contains(Keys::A) {
            toggled(value, current)
        } else if pressed.intersects(Keys::LEFT) {
            step(-10)
        } else if pressed.intersects(Keys::RIGHT) {
            step(10)
        } else if pressed.intersects(Keys::DOWN) {
            step(-1)
        } else if pressed.intersects(Keys::UP) {
            step(1)
        } else if pressed.contains(Keys::X) {
            cleared(value, || 100)
        } else {
            continue;
        };
        if new != value {
            value = new;
            set(value);
        }
    }
}

/// Shows a switch until B is pressed. `draw` gets its state, and `set` the new one.
fn show_switch(
    overlay: &Overlay,
    is_on: impl Fn() -> bool,
    draw: impl Fn(&mut Canvas, bool),
    set: impl Fn(bool),
) {
    while !system::should_close() {
        let is_on = is_on();
        overlay.draw(|canvas| {
            canvas.print(10, 10, Color::TITLE, TITLE);
            let help = "Press A to toggle, press B to go back.";
            canvas.print(10, 30, Color::WHITE, help);
            draw(canvas, is_on);
        });
        let pressed = input::wait_timeout(1000);
        if pressed.contains(Keys::A) {
            set(!is_on);
        } else if pressed.contains(Keys::B) {
            return;
        }
    }
}

fn draw_switch(canvas: &mut Canvas, y: u32, is_on: bool, [on, off]: [&str; 2]) {
    canvas.print(10, y, Color::WHITE, "Current status:");
    let (color, text) = if is_on {
        (Color::GREEN, on)
    } else {
        (Color::RED, off)
    };
    canvas.print(100, y, color, text);
}

const ENABLED_OR_DISABLED: [&str; 2] = [" ENABLED ", " DISABLED"];

fn draw_power_button(canvas: &mut Canvas, is_on: bool) {
    draw_switch(canvas, 50, is_on, ENABLED_OR_DISABLED);
}

#[doc(alias = "SysConfigMenu_TogglePowerButton")]
fn toggle_power_button(overlay: &Overlay) {
    /// Events that the MCU does not report. The first one is the power button.
    const HIDDEN_EVENTS: u8 = 0x18;

    let read = || {
        let mut events = [0; 4];
        open_mcu()?.read_register(HIDDEN_EVENTS, &mut events)?;
        Ok(events)
    };
    let is_on = || read().is_ok_and(|events: [u8; 4]| events[0] & 1 == 0);
    show_switch(overlay, is_on, draw_power_button, |is_on| {
        let _ = read().and_then(|mut events| {
            events[0] = events[0] & !1 | u8::from(!is_on);
            open_mcu()?.write_register(HIDDEN_EVENTS, &events)
        });
    });
}

fn draw_card_slot(canvas: &mut Canvas, is_on: bool) {
    let help = "Inserting or removing a card will reset the status,\n\
                and you'll need to reinsert the cart if you want to\n\
                play it.\n\n";
    let y = canvas.print(10, 30 + 2 * SPACING_Y, Color::WHITE, help);
    draw_switch(canvas, y, is_on, ENABLED_OR_DISABLED);
}

#[doc(alias = "SysConfigMenu_ToggleCardIfPower")]
fn toggle_card_slot(overlay: &Overlay) {
    let fs = &system::get().fs;
    let is_on = || fs.card_slot_get_card_if_power_status().unwrap_or(false);
    show_switch(overlay, is_on, draw_card_slot, |is_on| {
        let _ = if is_on {
            fs.card_slot_power_on()
        } else {
            fs.card_slot_power_off()
        };
    });
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;

    use super::*;
    use crate::testing::assert_page;

    #[test]
    fn led_page_looks_like_the_original() {
        assert_page("led", |overlay| {
            adjust_led_with(overlay, PercentOverride::UNSET, |_| {});
        });
    }

    #[test]
    fn switches_look_like_the_original() {
        let check = |name, draw: fn(&mut Canvas, bool)| {
            let state = Cell::new(false);
            assert_page(name, |overlay| {
                show_switch(overlay, || state.get(), draw, |is_on| state.set(is_on));
            });
        };
        check("power_button", draw_power_button);
        check("card_slot", draw_card_slot);
        check("wireless", |canvas, is_on| {
            wireless::draw_switch(canvas, true, is_on);
        });
        check("no_wireless", |canvas, is_on| {
            wireless::draw_switch(canvas, false, is_on);
        });
    }
}
