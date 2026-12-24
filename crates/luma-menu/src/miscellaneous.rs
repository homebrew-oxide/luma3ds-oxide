// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Entries that fit nowhere else.

use core::fmt::{self, Display, Formatter};

use ctru_services::fs::ArchiveId;
use ctru_sys::{Result, ResultCode};
use luma_config::McuFlags;

use crate::canvas::{Canvas, Color, SPACING_Y};
use crate::files::{self, LumaFile};
use crate::format::Combo;
use crate::memory::{ProcessMemory, open_process};
use crate::menu::{Item, Menu};
use crate::overlay::Overlay;
use crate::{clock, homebrew, input_redirection, settings};

pub const ITEM: Item = Item::open("Miscellaneous options...", &MENU);

pub(crate) const TITLE: &str = "Miscellaneous options menu";

#[doc(alias = "miscellaneousMenu")]
static MENU: Menu = Menu {
    title: TITLE,
    items: &[
        homebrew::ITEM,
        Item::run("Change the menu combo", change_combo),
        Item::run_with_state(
            |f| {
                f.write_str(if input_redirection::is_enabled() {
                    "Stop InputRedirection"
                } else {
                    "Start InputRedirection"
                })
            },
            input_redirection::toggle,
        ),
        Item::run("Update time and date via NTP", clock::update),
        Item::run("Nullify user time offset", clock::clear_offset),
        Item::run("Dump DSP firmware", dump_dsp_firmware),
        Item::run_with_state(temperature_title, toggle_temperature_unit),
    ],
};

#[doc(alias = "MiscellaneousMenu_UpdateTemperatureUnitEntry")]
fn temperature_title(f: &mut Formatter<'_>) -> fmt::Result {
    f.write_str(if settings::mcu_flags().contains(McuFlags::FAHRENHEIT) {
        "Show temperature in Celsius   "
    } else {
        "Show temperature in Fahrenheit"
    })
}

#[doc(alias = "MiscellaneousMenu_ToggleTemperatureUnit")]
fn toggle_temperature_unit(_: &Overlay) {
    let _ = settings::update_mcu(|settings| settings.flags ^= McuFlags::FAHRENHEIT);
}

/// Shows a page with one text until B is pressed.
pub(crate) fn show_text(overlay: &Overlay, text: impl Display) {
    overlay.show(|canvas| draw_text(canvas, &text));
}

/// Shows a text while something goes on.
pub(crate) fn show_progress(overlay: &Overlay, text: impl Display) {
    overlay.draw(|canvas| draw_text(canvas, &text));
}

fn draw_text(canvas: &mut Canvas, text: &impl Display) {
    canvas.print(10, 10, Color::TITLE, TITLE);
    canvas.print(10, 30, Color::WHITE, text);
}

pub(crate) fn show_failure(overlay: &Overlay, code: ResultCode) {
    show_text(
        overlay,
        format_args!("Operation failed (0x{:08x}).", code.0),
    );
}

#[doc(alias = "MiscellaneousMenu_ChangeMenuCombo")]
fn change_combo(overlay: &Overlay) {
    let combo = Combo(settings::menu_combo());
    change_combo_with(overlay, combo, |overlay| {
        let combo = overlay.lock().wait_combo_timeout(None);
        // Without a key, menus have to close. The menu would open all the time with such a
        // combination.
        (!combo.is_empty()).then(|| {
            settings::set_menu_combo(combo.bits());
            Combo(combo.bits())
        })
    });
}

fn change_combo_with(
    overlay: &Overlay,
    before: Combo,
    ask: impl FnOnce(&Overlay) -> Option<Combo>,
) {
    let draw = |canvas: &mut Canvas| {
        canvas.print(10, 10, Color::TITLE, TITLE);
        let text = format_args!("The current menu combo is:  {before}");
        canvas.print(10, 30, Color::WHITE, text) + SPACING_Y
    };
    overlay.draw(|canvas| {
        let y = draw(canvas);
        canvas.print(10, y, Color::WHITE, "Please enter the new combo:");
    });
    let Some(combo) = ask(overlay) else {
        return;
    };
    overlay.show(|canvas| {
        let y = draw(canvas);
        let text = format_args!("Please enter the new combo: {combo}");
        let y = canvas.print(10, y, Color::WHITE, text) + 2 * SPACING_Y;
        let text = "Successfully changed the menu combo.";
        canvas.print(10, y, Color::WHITE, text);
    });
}

#[doc(alias = "MiscellaneousMenu_DumpDspFirm")]
fn dump_dsp_firmware(overlay: &Overlay) {
    show_dump(overlay, save_dsp_firmware());
}

fn show_dump(overlay: &Overlay, result: Result) {
    match result {
        Ok(()) => show_text(
            overlay,
            "DSP firm. successfully written to /3ds/dspfirm.cdc\non the SD card.",
        ),
        Err(code) => show_text(
            overlay,
            format_args!(
                "Operation failed (0x{:08x}).\n\n\
                 Make sure that HOME Menu is running and that your\nSD card is inserted.",
                code.0
            ),
        ),
    }
}

/// Homebrew needs the firmware of the DSP in a file. The HOME menu has one in its data.
#[doc(alias = "MiscellaneousMenu_DumpDspFirmCallback")]
fn save_dsp_firmware() -> Result {
    let menu = open_process(b"menu")?;
    let (memory, layout) = ProcessMemory::map_program(menu.raw())?;
    let start = layout.text_size + layout.rodata_size;
    let firmware = find_dsp_firmware(|offset| memory.read_word(offset), start..memory.size())?;

    // Homebrew only looks on the SD card.
    files::create_folders_in(ArchiveId::SDMC, &[c"/3ds"])?;
    let mut file = LumaFile::create_in(ArchiveId::SDMC, "/3ds/dspfirm.cdc")?;
    let size = firmware.end - firmware.start;
    memory.save(firmware, &mut file)?;
    file.set_size(size.into())?;
    file.close()
}

/// The range of the firmware in `data`, the data of the HOME menu.
#[doc(alias("DspFirm", "DspFirmSegmentHeader"))]
fn find_dsp_firmware(
    read: impl Fn(u32) -> u32,
    data: core::ops::Range<u32>,
) -> Result<core::ops::Range<u32>> {
    const NOT_FOUND: ResultCode = ResultCode(-2);
    const INVALID: ResultCode = ResultCode(-3);

    const MAGIC: u32 = u32::from_le_bytes(*b"DSP1");
    /// Follows a signature.
    const MAGIC_OFFSET: u32 = 0x100;
    const SIZE_OFFSET: u32 = 0x104;
    const MAX_SIZE: u32 = 0x1_0000;
    /// Number of segments, in the third byte of a word.
    const SEGMENTS_OFFSET: u32 = 0x10C;
    const MAX_SEGMENTS: u32 = 10;

    let magic = data
        .clone()
        .step_by(4)
        .find(|&offset| read(offset) == MAGIC)
        .ok_or(NOT_FOUND)?;
    let start = magic - MAGIC_OFFSET;
    if start < data.start {
        return Err(NOT_FOUND);
    }
    let size = read(start + SIZE_OFFSET);
    let segments = read(start + SEGMENTS_OFFSET) >> 16 & 0xFF;
    if size > MAX_SIZE || segments > MAX_SEGMENTS || start + size >= data.end {
        return Err(INVALID);
    }
    Ok(start..start + size)
}

#[cfg(test)]
mod tests {
    use ctru_services::hid::Keys;

    use super::*;
    use crate::testing::assert_page;

    #[test]
    fn pages_look_like_the_original() {
        let combo = Keys::ZL | Keys::ZR | Keys::CPAD_DOWN | Keys::X | Keys::Y | Keys::SELECT;
        assert_page("combo", |overlay| {
            let before = Combo(luma_config::DEFAULT_MENU_COMBO);
            change_combo_with(overlay, before, |_| Some(Combo(combo.bits())));
        });
        assert_page("dsp_firmware", |overlay| show_dump(overlay, Ok(())));
        assert_page("no_dsp_firmware", |overlay| {
            show_dump(overlay, Err(ResultCode(-2)));
        });
        assert_page("no_clock", |overlay| {
            show_failure(overlay, ResultCode(0xD8E0_7BF7_u32 as i32));
        });
    }

    #[test]
    fn finds_the_dsp_firmware() {
        let mut data = [0; 0x400];
        let mut find = |edit: fn(&mut [u32; 0x400])| {
            data.fill(0);
            data[0x200] = u32::from_le_bytes(*b"DSP1");
            data[0x201] = 0x400;
            data[0x203] = 0x0A00_0000 >> 8;
            edit(&mut data);
            find_dsp_firmware(|offset| data[offset as usize / 4], 0x400..0x1000)
        };
        assert_eq!(find(|_| {}), Ok(0x700..0xB00));
        assert_eq!(find(|data| data[0x200] = 0), Err(ResultCode(-2)));
        assert_eq!(find(|data| data.swap(0x120, 0x200)), Err(ResultCode(-2)));
        assert_eq!(find(|data| data[0x201] = 0x1_0001), Err(ResultCode(-3)));
        assert_eq!(find(|data| data[0x203] = 0x0B_0000), Err(ResultCode(-3)));
        assert_eq!(find(|data| data[0x201] = 0x900), Err(ResultCode(-3)));
        assert_eq!(find(|data| data[0x201] = 0x8FF), Ok(0x700..0xFFF));
    }
}
