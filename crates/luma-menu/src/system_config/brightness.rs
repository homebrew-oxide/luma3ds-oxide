// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Sets the brightness of the screens to values that the system does not offer.

use bytemuck::{Pod, Zeroable};
use ctru_services::cfgu::Cfg;
use ctru_services::gsplcd::{GspLcd, Screens};
use ctru_services::hid::Keys;
use luma_abi::svc::RosalinaState;

use crate::canvas::{Canvas, Color, SPACING_Y};
use crate::display::BOTTOM;
use crate::overlay::Overlay;
use crate::{input, system};

/// How the screens of this console turn brightness into light.
#[doc(alias = "BlPwmData")]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
struct Calibration {
    /// Polynomials of degree two that make a brightness out of a luminance: for the bottom screen
    /// and for the top screen in 2D and 3D.
    #[doc(alias = "coeffs")]
    polynomials: [[f32; 3]; 3],
    level_count: u8,
    unknown: u8,
    /// The levels in the menu of the system, and two for a console with a charger.
    #[doc(alias = "luminanceLevels")]
    levels: [u16; 7],
    max_brightness: u16,
    min_brightness: u16,
}

const _: () = assert!(size_of::<Calibration>() == 0x38);

impl Calibration {
    /// For consoles without own values.
    const DEFAULT: Self = Self {
        polynomials: [
            [0.00111639, 1.41412, 0.07178809],
            [0.000418169, 0.66567, 0.06098654],
            [0.00208543, 1.55639, 0.0385939],
        ],
        level_count: 5,
        unknown: 0,
        levels: [20, 43, 73, 95, 117, 172, 172],
        max_brightness: 512,
        min_brightness: 13,
    };

    #[doc(alias = "readCalibration")]
    fn read() -> Self {
        const BLOCK: u32 = 0x5_0002;

        let mut this = Self::DEFAULT;
        let bytes = bytemuck::bytes_of_mut(&mut this);
        let result =
            Cfg::open(&system::get().srv).and_then(|cfg| cfg.config_info_blk8(BLOCK, bytes));
        result.map_or(Self::DEFAULT, |()| this)
    }

    /// The luminance of the bottom screen with these values in its registers.
    #[doc(alias("getCurrentLuminance", "brightnessToLuminance", "getPwmRatio"))]
    fn luminance(&self, brightness: u32, backlight: u32) -> u32 {
        const IS_BACKLIGHT_DIMMED: u32 = 1 << 16;

        let duty = if backlight & IS_BACKLIGHT_DIMMED != 0 {
            backlight & 0x3FF
        } else {
            511
        };
        let ratio = f32::from(self.max_brightness) / (duty + 1) as f32;
        // The positive root of ax² + bx + c = brightness.
        let [a, b, c] = self.polynomials[0];
        let c = c - brightness as f32 * ratio;
        let root = (-b + libm::sqrtf(b * b - 4.0 * a * c)) / (a + a);
        (root + 0.5) as u32
    }

    #[doc(alias = "getMinLuminancePreset")]
    fn min_luminance(&self) -> u32 {
        self.levels[0].into()
    }

    /// The highest level that `gsp` takes, also without a charger.
    #[doc(alias = "getMaxLuminancePreset")]
    fn max_luminance(&self) -> u32 {
        self.levels[6].into()
    }
}

#[doc(alias = "SysConfigMenu_ChangeScreenBrightness")]
pub(super) fn change(overlay: &Overlay) {
    let calibration = Calibration::read();
    // `gsp` cannot tell it on an Old 3DS. The top screen should have the same value.
    let luminance = calibration.luminance(BOTTOM.brightness.read(), BOTTOM.backlight.read());
    if !confirm(overlay, luminance, &calibration) {
        return;
    }
    overlay.lock().with_program_image(|state| {
        // `gsp` has to run to do its part.
        system::toggle_state(RosalinaState::LOCK_GSP);
        let lcd = GspLcd::open(&system::get().srv);
        let mut luminance = luminance;
        while !system::should_close() {
            let pressed = input::wait_locked(state, 1000);
            if let Some(new) = calibration.step(luminance, pressed) {
                luminance = new;
                // Without the service the brightness just stays the same.
                let _ = lcd
                    .as_ref()
                    .map(|lcd| lcd.set_brightness_raw(Screens::BOTH.bits(), luminance));
            }
            if pressed.contains(Keys::B) {
                break;
            }
        }
        drop(lcd);
        system::toggle_state(RosalinaState::LOCK_GSP);
    });
}

impl Calibration {
    /// The luminance after a key, or `None` for keys that do not change it.
    fn step(&self, luminance: u32, pressed: Keys) -> Option<u32> {
        let new = if pressed.intersects(Keys::UP) {
            luminance.saturating_add(1)
        } else if pressed.intersects(Keys::DOWN) {
            luminance.saturating_sub(1)
        } else if pressed.intersects(Keys::RIGHT) {
            luminance.saturating_add(10)
        } else if pressed.intersects(Keys::LEFT) {
            luminance.saturating_sub(10)
        } else {
            return None;
        };
        Some(new.max(self.min_luminance()).min(self.max_luminance()))
    }
}

/// Explains what happens. Returns whether the user goes on.
fn confirm(overlay: &Overlay, luminance: u32, calibration: &Calibration) -> bool {
    while !system::should_close() {
        overlay.draw(|canvas| draw(canvas, luminance, calibration));
        let pressed = input::wait_timeout(1000);
        if pressed.contains(Keys::A) {
            return true;
        }
        if pressed.contains(Keys::B) {
            return false;
        }
    }
    false
}

fn draw(canvas: &mut Canvas, luminance: u32, calibration: &Calibration) {
    canvas.print(10, 10, Color::TITLE, "Screen brightness");
    let text = format_args!(
        "Current luminance: {luminance} (min. {}, max. {})\n\n\
         Controls: Up/Down for +-1, Right/Left for +-10.\n\
         Press A to start, B to exit.\n\n",
        calibration.min_luminance(),
        calibration.max_luminance(),
    );
    let y = canvas.print(10, 30, Color::WHITE, text);
    canvas.print(10, y, Color::RED, "WARNING: \n");
    let text = "  * value will be limited by calibration.\n  \
                  * bottom framebuffer will be restored until\nyou exit.";
    canvas.print(10, y + SPACING_Y, Color::WHITE, text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Hash, assert_page};

    #[test]
    fn page_looks_like_the_original() {
        assert_page("brightness", |overlay| {
            let luminance = Calibration::DEFAULT.luminance(60, 0x1_01FF);
            confirm(overlay, luminance, &Calibration::DEFAULT);
        });
    }

    #[test]
    fn calculates_the_luminance_like_the_original() {
        let mut hash = Hash::default();
        for brightness in 0..1024 {
            for backlight in [0, 0x3FF, 0x1_0000, 0x1_003F, 0x1_01FF, 0x1_02A5, 0x1_03FF] {
                hash.add(Calibration::DEFAULT.luminance(brightness, backlight));
            }
        }
        assert_eq!(hash.0, 0xC70B_4FA4);
    }

    #[test]
    fn stays_between_the_limits() {
        let step = |luminance, key| Calibration::DEFAULT.step(luminance, key);
        assert_eq!(step(43, Keys::DUP), Some(44));
        assert_eq!(step(25, Keys::DLEFT), Some(20));
        assert_eq!(step(165, Keys::CPAD_RIGHT), Some(172));
        assert_eq!(step(43, Keys::A), None);
    }
}
