// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Volume and output of sound, set past the system in the codec.
//!
//! The volume uses what the system has for the sound of the camera, which stays loud when the
//! slider is down. That sound gets the same volume, and ends the override when it plays.

use ctru_services::cdcchk::CdcChk;
use ctru_services::hid::Keys;
use ctru_sys::{Horizon, Result};
use luma_config::{AudioRouting, PercentOverride};
use luma_mmio::Reg;

use super::{TITLE, cleared, draw_override, grid, print, toggled};
use crate::canvas::{Canvas, Color};
use crate::display::PHYSICAL;
use crate::format::Text;
use crate::menu::{Item, Menu};
use crate::overlay::Overlay;
use crate::status::open_mcu;
use crate::{input, settings, system};

#[doc(alias = "audioRoutingMenu")]
pub(super) static ROUTING_MENU: Menu = Menu {
    title: "Audio routing menu",
    items: &[
        Item::run("Auto (default)", |_| set_routing(AudioRouting::Auto)),
        Item::run("Force headphones (reapply on HP ins./rem.)", |_| {
            set_routing(AudioRouting::Headphones);
        }),
        Item::run("Force speakers (reapply on HP ins./rem.)", |_| {
            set_routing(AudioRouting::Speakers);
        }),
    ],
};

/// Bit 0 is set while headphones are plugged in.
// SAFETY: a register that only reports the state of pins.
#[allow(unsafe_code)]
const HEADPHONES: Reg<u8> = unsafe { Reg::new(PHYSICAL | 0x1014_7010) };

/// A register of the codec: its page and its number.
type Register = (u8, u8);

const OUTPUT: Register = (100, 69);
/// Volumes of the first I2S line. Programs of all consoles use it.
#[doc(alias("CDC_REG_DAC_L_VOLUME_CTRL", "CDC_REG_DAC_R_VOLUME_CTRL"))]
const VOLUMES: [Register; 2] = [(0, 65), (0, 66)];
/// Bit 7 of this lets the slider set the volume of the first line.
const SLIDER: Register = (0, 116);
/// Volume of the second I2S line. Applets use it.
const SECOND_VOLUME: Register = (100, 123);
/// Bit 5 of this keeps the slider from setting the volume of the second line.
const SECOND_FIXED: Register = (100, 49);

#[doc(alias("SysConfigMenu_OpenCdcChkSession", "SysConfigMenu_CloseCdcChkSession"))]
fn open_codec() -> Result<CdcChk<Horizon>> {
    CdcChk::open(&system::get().srv)
        .or_else(|_| system::share_session(c"cdc:CHK").map(CdcChk::from_session))
}

fn read(codec: &CdcChk<Horizon>, (page, number): Register) -> Result<u8> {
    let mut value = [0];
    codec.read_registers2(page, number, &mut value)?;
    Ok(value[0])
}

/// Sends sound to one output, until headphones are plugged in or out the next time.
#[doc(alias = "SysConfigMenu_ApplyAudioRouting")]
pub(super) fn apply_routing(routing: AudioRouting) -> Result {
    let to_headphones = match routing {
        AudioRouting::Speakers => false,
        AudioRouting::Headphones => true,
        // The value that the system would have set.
        AudioRouting::Auto => HEADPHONES.read() & 1 != 0,
    };
    let codec = open_codec()?;
    let output = output_register(read(&codec, OUTPUT)?, to_headphones);
    codec.write_registers2(OUTPUT.0, OUTPUT.1, &[output])
}

/// Changes the value of the register [`OUTPUT`].
const fn output_register(value: u8, to_headphones: bool) -> u8 {
    /// Bit 4 chooses the headphones if bit 5 is set.
    const HEADPHONES_ON: u8 = 1 << 4;
    const IS_FIXED: u8 = 1 << 5;

    let headphones = if to_headphones { HEADPHONES_ON } else { 0 };
    value & !HEADPHONES_ON | IS_FIXED | headphones
}

#[doc(alias(
    "SysConfigMenu_SetAudioRouting",
    "SysConfigMenu_SetAudioRoutingAuto",
    "SysConfigMenu_SetAudioRoutingHeadphones",
    "SysConfigMenu_SetAudioRoutingSpeakers"
))]
fn set_routing(routing: AudioRouting) {
    let _ = settings::update_mcu(|settings| {
        settings.flags = settings.flags.with_audio_routing(routing);
    });
    let _ = apply_routing(routing);
}

/// -128 stands for no sound. Other volumes are in steps of half a decibel.
const MUTE: i8 = -128;

/// The volume for a position of the slider.
///
/// The MCU maps the slider to 127 down to 56 for a register of the codec. Below the middle, one
/// step of that register counts twice.
#[doc(alias = "SysConfigMenu_ConvertSliderPercentageToVolume")]
const fn slider_volume(percentage: u8) -> i8 {
    let pin_gain = 127 - (71 * percentage as i16 + 50) / 100;
    let volume = match pin_gain {
        ..=90 => 36 - pin_gain,
        91..=126 => 126 - 2 * pin_gain,
        _ => return MUTE,
    };
    volume as i8
}

/// How much quieter one side is for each percent of balance: `-40 * log10(1 - i / 100)`, rounded.
#[rustfmt::skip]
#[doc(alias = "stereoBalanceAttenuationLut")]
static ATTENUATION: [u8; 100] = [
     0,  0,  0,  1,  1,  1,  1,  1,  1,  2,
     2,  2,  2,  2,  3,  3,  3,  3,  3,  4,
     4,  4,  4,  5,  5,  5,  5,  5,  6,  6,
     6,  6,  7,  7,  7,  7,  8,  8,  8,  9,
     9,  9,  9, 10, 10, 10, 11, 11, 11, 12,
    12, 12, 13, 13, 13, 14, 14, 15, 15, 15,
    16, 16, 17, 17, 18, 18, 19, 19, 20, 20,
    21, 22, 22, 23, 23, 24, 25, 26, 26, 27,
    28, 29, 30, 31, 32, 33, 34, 35, 37, 38,
    40, 42, 44, 46, 49, 52, 56, 61, 68, 80,
];

/// The volume of the side that `balance` turns down, from 0 to 100.
#[doc(alias = "SysConfigMenu_AttenuateVolume")]
fn attenuate(volume: i8, balance: i8) -> i8 {
    match ATTENUATION.get(balance.unsigned_abs() as usize) {
        Some(&attenuation) if volume != MUTE => {
            (i16::from(volume) - i16::from(attenuation)).clamp(-127, 48) as i8
        }
        _ => MUTE,
    }
}

/// What to write to the codec, in this order. `slider` and `second_fixed` are the present values of
/// the registers [`SLIDER`] and [`SECOND_FIXED`].
fn volume_registers(
    volume: PercentOverride,
    balance: i8,
    slider: u8,
    second_fixed: u8,
) -> [(Register, u8); 5] {
    const SLIDER_ON: u8 = 1 << 7;
    const IS_FIXED: u8 = 1 << 5;

    let ([left, right, second], slider, second_fixed) = match volume.active() {
        Some(percentage) => {
            let volume = slider_volume(percentage);
            let left = attenuate(volume, balance.max(0));
            let right = attenuate(volume, balance.min(0));
            // The second line has the same volume on both sides.
            let volumes = [left, right, volume];
            (volumes, slider & !SLIDER_ON, second_fixed | IS_FIXED)
        }
        // The volumes for the sound of the camera are the same on all consoles.
        None => ([-3, -3, -20], slider | SLIDER_ON, second_fixed & !IS_FIXED),
    };
    [
        (VOLUMES[0], left as u8),
        (VOLUMES[1], right as u8),
        (SECOND_VOLUME, second as u8),
        (SLIDER, slider),
        (SECOND_FIXED, second_fixed),
    ]
}

#[doc(alias = "SysConfigMenu_ApplyVolumeOverride")]
pub(super) fn apply_volume(volume: PercentOverride, balance: i8) -> Result {
    let codec = open_codec()?;
    let (slider, second_fixed) = (read(&codec, SLIDER)?, read(&codec, SECOND_FIXED)?);
    for ((page, number), value) in volume_registers(volume, balance, slider, second_fixed) {
        codec.write_registers2(page, number, &[value])?;
    }
    Ok(())
}

/// Position of the slider in percent.
#[doc(alias = "SysConfigMenu_SampleVolumeSliderPercentage")]
fn slider_position() -> u8 {
    /// The position from 0 to 63 that the MCU sends to the codec.
    const SLIDER_POSITION: u8 = 0x09;

    let mut position = [63];
    let _ = open_mcu().and_then(|mcu| mcu.read_register(SLIDER_POSITION, &mut position));
    ((100 * u32::from(position[0]) + 31) / 63) as u8
}

#[doc(alias = "SysConfigMenu_AdjustVolume")]
pub(super) fn adjust_volume(overlay: &Overlay) {
    let settings = settings::mcu();
    let page = VolumePage {
        volume: settings.volume_override,
        balance: settings.volume_balance,
        is_balance_selected: false,
        result: Ok(()),
    };
    page.show(overlay, slider_position, |volume, balance| {
        let result = apply_volume(volume, balance);
        let _ = settings::update_mcu(|settings| {
            settings.volume_override = volume;
            settings.volume_balance = balance;
        });
        result
    });
}

struct VolumePage {
    volume: PercentOverride,
    balance: i8,
    is_balance_selected: bool,
    /// Of the last change.
    result: Result,
}

impl VolumePage {
    /// `slider` returns the position of the slider, and `apply` gets volume and balance.
    fn show(
        mut self,
        overlay: &Overlay,
        slider: impl Fn() -> u8,
        apply: impl Fn(PercentOverride, i8) -> Result,
    ) {
        while !system::should_close() {
            // Follows the slider while there is no other value.
            let current = self.volume.percentage().unwrap_or_else(&slider);
            overlay.draw(|canvas| self.draw(canvas, current));

            let (pressed, held) = input::wait_held_timeout(15);
            if pressed.contains(Keys::B) {
                return;
            }
            let step = if held.contains(Keys::R) { 10 } else { 1 };
            if pressed.contains(Keys::A) {
                self.volume = toggled(self.volume, current);
            } else if pressed.intersects(Keys::UP | Keys::DOWN) {
                self.is_balance_selected = !self.is_balance_selected;
                continue;
            } else if pressed.contains(Keys::Y) {
                self.balance = 0;
            } else if pressed.contains(Keys::X) {
                self.volume = cleared(self.volume, &slider);
            } else if pressed.intersects(Keys::LEFT) {
                self.change(current, -step);
            } else if pressed.intersects(Keys::RIGHT) {
                self.change(current, step);
            } else {
                continue;
            }
            // Also without a change, because the sound of the camera may have ended the override.
            self.result = apply(self.volume, self.balance);
        }
    }

    fn change(&mut self, current: u8, step: i8) {
        if self.is_balance_selected {
            self.balance = (self.balance + step).clamp(-100, 100);
        } else {
            let percentage = current.saturating_add_signed(step);
            self.volume = self.volume.with_percentage(percentage);
        }
    }

    fn draw(&self, canvas: &mut Canvas, current: u8) {
        const HELP: &str = "Press Up/Down to select value.\n\
                            Press Right/Left to +/- by 1 point.\n\
                            Hold R to adjust by 10 points.\n\n\
                            Press A to toggle override.\n\
                            Press X to clear or refresh volume.\n\
                            Press Y to center stereo balance.\n\
                            Press B to go back.\n";

        canvas.print(10, 10, Color::TITLE, TITLE);
        draw_override(canvas, self.volume);
        let volume = Text::<16>::new(format_args!("{current}%"));
        let balance = match self.balance {
            0 => Text::<16>::new("centered"),
            left @ ..0 => Text::new(format_args!("L {}%", left.unsigned_abs())),
            right => Text::new(format_args!("R {right}%")),
        };
        let lines = [("Override value:", volume), ("Stereo balance:", balance)];
        for ((name, value), row) in lines.iter().zip(3..) {
            let text = format_args!("   {name}  {:<10}    ", value.as_str());
            print(canvas, grid(0, row), text);
            let is_selected = self.is_balance_selected == (row == 4);
            let (x, y) = grid(0, row);
            canvas.character(x, y, Color::TITLE, if is_selected { b'>' } else { b' ' });
        }
        print(canvas, grid(0, 6), HELP);
        let (x, y) = grid(0, 15);
        match self.result {
            Ok(()) => canvas.print(x, y, Color::WHITE, "                  "),
            Err(code) => canvas.print(x, y, Color::RED, format_args!("Failed: 0x{:08X}", code.0)),
        };
    }
}

#[cfg(test)]
mod tests {
    use ctru_sys::ResultCode;

    use super::*;
    use crate::testing::{Hash, assert_page};

    #[test]
    fn pages_look_like_the_original() {
        let check = |name, volume, balance, result: Result| {
            let page = VolumePage {
                volume,
                balance,
                is_balance_selected: false,
                result: Ok(()),
            };
            assert_page(name, |overlay| page.show(overlay, || 63, |_, _| result));
        };
        check("volume", PercentOverride::UNSET, 0, Ok(()));
        check(
            "volume_failed",
            PercentOverride(5),
            -95,
            Err(ResultCode(-1)),
        );
    }

    fn hash_write(hash: &mut Hash, (page, number): Register, value: u8) {
        hash.add(u32::from_be_bytes([0, page, number, value]));
    }

    #[test]
    fn volumes_are_those_of_the_original() {
        let mut hash = Hash::default();
        for volume in 0..=255 {
            for balance in -100..=100 {
                for [slider, second_fixed] in [[0, 0xFF], [0xFF, 0]] {
                    let volume = PercentOverride(volume);
                    let registers = volume_registers(volume, balance, slider, second_fixed);
                    for (register, value) in registers {
                        hash_write(&mut hash, register, value);
                    }
                }
            }
        }
        assert_eq!(hash.0, 0xF823_13B3);
    }

    #[test]
    fn outputs_are_those_of_the_original() {
        let mut hash = Hash::default();
        // Automatic without and with headphones, speakers, headphones.
        for to_headphones in [false, true, false, false, true, true] {
            for value in 0..=255 {
                hash_write(&mut hash, OUTPUT, output_register(value, to_headphones));
            }
        }
        assert_eq!(hash.0, 0x8FED_49C5);
    }

    #[test]
    fn attenuation_follows_its_formula() {
        for (percentage, &attenuation) in ATTENUATION.iter().enumerate() {
            let exact = -40.0 * libm::log10(1.0 - percentage as f64 / 100.0);
            assert_eq!(attenuation, libm::round(exact) as u8);
        }
    }
}
