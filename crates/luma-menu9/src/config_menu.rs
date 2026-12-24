// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The menu that shows up with SELECT.

use luma_abi::arm11::SCREEN_HEIGHT;
use luma_abi::boot::BootType;
use luma_config::{MultiOption, Options};
use luma_ini::Build;
use luma_screen9::{Formatted, Panel, SPACING_X, SPACING_Y, Screen, Screens, color};

use crate::chainloader::{self, Launch, Payloads};
use crate::settings::Settings;
use crate::texts::{DESCRIPTIONS, MULTI, SINGLE};
use crate::{Buttons, Error, Files, Input, Mcu, PinHasher, Result, pin};

/// What the menu shows besides the options.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub build: Build,
    pub boot_type: BootType,
    /// Luma3DS runs from the SD card and not from CTRNAND.
    pub sd: bool,
    /// An EmuNAND was found. Only looked for on the SD card.
    #[doc(alias = "locateEmuNand")]
    pub emunand: bool,
    pub new_3ds: bool,
}

const SELECTED_MARK: u8 = b'x';
/// Where "Boot chainloader" is in [`SINGLE`].
const CHAINLOADER: usize = SINGLE.len() - 2;
const SAVE_AND_EXIT: usize = SINGLE.len() - 1;
const LAST: usize = MULTI.len() + SINGLE.len() - 1;

#[derive(Clone, Copy, Default)]
struct Multi {
    /// Columns of the marks, zero behind the last choice.
    columns: [u32; 4],
    y: u32,
    value: u32,
    visible: bool,
}

#[derive(Clone, Copy, Default)]
struct Single {
    y: u32,
    enabled: bool,
    visible: bool,
}

struct Rows {
    multi: [Multi; MULTI.len()],
    single: [Single; SINGLE.len()],
}

impl Rows {
    fn new(settings: &Settings, context: &Context) -> Self {
        let config = &settings.config;
        let mut multi = [Multi::default(); MULTI.len()];
        for (index, (row, text)) in multi.iter_mut().zip(MULTI).enumerate() {
            let marks = (1..).zip(text).filter(|&(_, &c)| c == b'(');
            for (column, (position, _)) in row.columns.iter_mut().zip(marks) {
                *column = position;
            }
            row.value = config.multi_options.0 >> (2 * index) & 3;
            row.visible = true;
        }
        multi[MultiOption::DefaultEmunand as usize].visible = context.emunand;
        multi[MultiOption::NewCpu as usize].visible = context.new_3ds;

        let mut single = [Single::default(); SINGLE.len()];
        for (index, row) in single.iter_mut().enumerate() {
            row.enabled = config.options.bits() >> index & 1 != 0;
            row.visible = true;
        }
        single[0].visible = context.emunand;
        single[3].visible = context.new_3ds;
        Self { multi, single }
    }

    /// Whether the cursor can go to a row. The multiple choice rows come first.
    fn is_visible(&self, index: usize) -> bool {
        match index.checked_sub(MULTI.len()) {
            None => self.multi[index].visible,
            Some(index) => self.single[index].visible,
        }
    }

    fn draw_mark(&self, screens: &mut Screens<impl Panel>, index: usize, color: u32) {
        let (x, y) = match index.checked_sub(MULTI.len()) {
            None => {
                let row = &self.multi[index];
                (row.columns[row.value as usize], row.y)
            }
            Some(index) => (1, self.single[index].y),
        };
        let x = 10 + x * SPACING_X;
        screens.draw_character(Screen::Top, x, y, color, SELECTED_MARK);
    }

    /// Draws the text of a row and returns the height of its last line.
    fn draw_text(&self, screens: &mut Screens<impl Panel>, index: usize, color: u32) -> u32 {
        let (text, y) = match index.checked_sub(MULTI.len()) {
            None => (MULTI[index], self.multi[index].y),
            Some(index) => (SINGLE[index], self.single[index].y),
        };
        screens.draw_string(Screen::Top, 10, y, color, text)
    }

    /// Whether a row has a box that shows a mark.
    fn has_box(index: usize) -> bool {
        SINGLE[index].starts_with(b"(")
    }

    /// Shows the whole menu and returns the row of the cursor.
    fn draw(&mut self, screens: &mut Screens<impl Panel>) -> usize {
        let mut end = 10 + 2 * SPACING_Y;
        for index in 0..MULTI.len() {
            if self.multi[index].visible {
                self.multi[index].y = end + SPACING_Y;
                end = self.draw_text(screens, index, color::WHITE);
                self.draw_mark(screens, index, color::WHITE);
            }
        }
        end += SPACING_Y / 2;

        let mut selected = None;
        for index in 0..SINGLE.len() {
            if !self.single[index].visible {
                continue;
            }
            let row = MULTI.len() + index;
            let color = match selected {
                None => color::RED,
                Some(_) => color::WHITE,
            };
            self.single[index].y = end + SPACING_Y;
            end = self.draw_text(screens, row, color);
            if self.single[index].enabled && Self::has_box(index) {
                self.draw_mark(screens, row, color);
            }
            selected = selected.or(Some(row));
        }
        selected.unwrap_or(LAST)
    }

    /// The row that `direction` leads to, skipping hidden ones.
    fn next(&self, mut selected: usize, mut direction: Buttons) -> usize {
        loop {
            match direction {
                Buttons::UP => selected = selected.checked_sub(1).unwrap_or(LAST),
                Buttons::DOWN => selected = if selected == LAST { 0 } else { selected + 1 },
                Buttons::LEFT => {
                    direction = Buttons::DOWN;
                    selected = 0;
                }
                Buttons::RIGHT => {
                    direction = Buttons::UP;
                    selected = LAST;
                }
                _ => {}
            }
            if self.is_visible(selected) {
                return selected;
            }
        }
    }
}

fn boot_type_name(boot_type: BootType) -> &'static str {
    match boot_type {
        BootType::Boot9strap => "B9S",
        BootType::Boot9strapNtr => "B9S (ntrboot)",
        BootType::Firm0 => "FIRM0",
        BootType::Firm1 => "FIRM1",
        // The menu cannot show up after a firmware launch. Upstream has no name for the boot ROM
        // with a DS cartridge and reads past its list there.
        BootType::FirmLaunch | BootType::Ntr => "NTR",
    }
}

/// Runs the menu until it is left, then stores the options and asks for a new PIN.
///
/// `had_pin` says that a PIN was entered before, `old_pin_mode` is the option of that time. Returns
/// a payload if one was chosen in the chainloader, which drops all changes.
#[doc(alias = "configMenu")]
pub fn run<S>(
    screens: &mut Screens<impl Panel>,
    system: &mut S,
    settings: &mut Settings,
    context: &Context,
    had_pin: bool,
    old_pin_mode: u32,
) -> Result<Option<Launch>>
where
    S: Files + Input + Mcu + PinHasher + Payloads,
{
    let mut rows = Rows::new(settings, context);
    screens.init();

    let title = Formatted::new(format_args!("Luma3DS {} configuration", context.build));
    screens.draw_string(Screen::Top, 10, 10, color::TITLE, title.as_bytes());
    let help = b"Use the DPAD and A to change settings";
    screens.draw_string(Screen::Top, 10, 10 + SPACING_Y, color::TITLE, help);
    let booted = Formatted::new(format_args!(
        "Booted from {} via {}",
        if context.sd { "SD" } else { "CTRNAND" },
        boot_type_name(context.boot_type),
    ));
    let y = SCREEN_HEIGHT - 2 * SPACING_Y;
    screens.draw_string(Screen::Bottom, 10, y, color::YELLOW, booted.as_bytes());

    let mut selected = rows.draw(screens);
    let description = DESCRIPTIONS[selected];
    screens.draw_string(Screen::Bottom, 10, 10, color::WHITE, description);

    // START moves to "Save and exit" and runs it on the next round.
    let mut start_pressed = false;
    loop {
        let mut pressed = Buttons::empty();
        if !start_pressed {
            while pressed.is_empty() {
                pressed = system.wait_in_menu()? & Buttons::MENU;
            }
        }
        if pressed.contains(Buttons::START) {
            start_pressed = true;
            pressed = Buttons::RIGHT;
        }

        if pressed.intersects(Buttons::DPAD) {
            let old = selected;
            selected = rows.next(selected, pressed & Buttons::DPAD);
            if selected == old && !start_pressed {
                continue;
            }
            rows.draw_text(screens, old, color::WHITE);
            let marked = match old.checked_sub(MULTI.len()) {
                None => true,
                Some(index) => rows.single[index].enabled,
            };
            if marked {
                rows.draw_mark(screens, old, color::WHITE);
            }
            rows.draw_text(screens, selected, color::RED);
            screens.draw_string(Screen::Bottom, 10, 10, color::BLACK, DESCRIPTIONS[old]);
            let description = DESCRIPTIONS[selected];
            screens.draw_string(Screen::Bottom, 10, 10, color::WHITE, description);
        } else if pressed.contains(Buttons::A) || start_pressed {
            match selected.checked_sub(MULTI.len()) {
                None => {
                    rows.draw_mark(screens, selected, color::BLACK);
                    let row = &mut rows.multi[selected];
                    let next = row.value as usize + 1;
                    row.value = match row.columns.get(next) {
                        Some(&column) if column != 0 => next as u32,
                        _ => 0,
                    };
                    if selected == MultiOption::Brightness as usize {
                        screens.set_brightness(row.value);
                    }
                }
                Some(SAVE_AND_EXIT) => {
                    rows.draw_text(screens, selected, color::GREEN);
                    break;
                }
                Some(CHAINLOADER) => {
                    let none = Buttons::empty();
                    let launch = chainloader::choose(screens, system, none, context.sd)?;
                    if launch.is_some() {
                        return Ok(launch);
                    }
                    break;
                }
                Some(index) => {
                    let row = &mut rows.single[index];
                    row.enabled = !row.enabled;
                    if !row.enabled {
                        rows.draw_mark(screens, selected, color::BLACK);
                    }
                }
            }
        }

        let marked = match selected.checked_sub(MULTI.len()) {
            None => true,
            Some(index) => rows.single[index].enabled && Rows::has_box(index),
        };
        if marked {
            rows.draw_mark(screens, selected, color::RED);
        }
    }

    let config = &mut settings.config;
    config.multi_options.0 = (0..)
        .zip(&rows.multi)
        .fold(0, |all, (index, row)| all | row.value << (2 * index));
    // Only the options of the menu are cleared first, so the others can only stay as they are.
    let configurable = (1 << Options::CONFIGURABLE_COUNT) - 1;
    let shown = (0..)
        .zip(&rows.single)
        .fold(0, |all, (index, row)| all | u32::from(row.enabled) << index);
    config.options = Options::from_bits_retain(config.options.bits() & !configurable | shown);
    let pin_mode = config.multi_options.get(MultiOption::Pin);

    settings.save_options(system, context.build)?;

    if pin_mode != 0 {
        let allow_skipping = had_pin && pin_mode == old_pin_mode;
        pin::create(screens, system, allow_skipping, pin_mode)?;
    } else if had_pin && !system.delete(pin::FILE_NAME) {
        return Err(Error::DeletePin);
    }

    while system.pressed().intersects(Buttons::PIN) {}
    screens.panel().wait(2000);
    Ok(None)
}
