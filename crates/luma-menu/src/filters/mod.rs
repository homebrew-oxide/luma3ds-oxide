// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Changes the colors of the screens.

mod colors;
mod srgb;
mod white_point;

use core::fmt::{self, Formatter};

use ctru_services::hid::Keys;
use ctru_sys::svc;
use ctru_sys::sync::Mutex;
use luma_abi::svc::{RosalinaState, SystemInfo};
use luma_config::{McuFlags, ScreenFilter};
use luma_ini::FloatFilter;

use crate::canvas::{Canvas, Color, SPACING_X, SPACING_Y};
use crate::display::{self, Panel};
use crate::format::{Decimal, Text};
use crate::menu::{Item, Menu};
use crate::overlay::Overlay;
use crate::{input, settings, system};
use colors::Colors;

pub const ITEM: Item = Item::open("Screen filters...", &MENU);

#[doc(alias = "screenFiltersMenu")]
static MENU: Menu = Menu {
    title: "Screen filters menu",
    items: &[
        Item::run("[6500K] Default temperature", |_| set_temperature(6500)),
        Item::run("[10000K] Aquarium", |_| set_temperature(10000)),
        Item::run("[7500K] Overcast Sky", |_| set_temperature(7500)),
        Item::run("[5500K] Daylight", |_| set_temperature(5500)),
        Item::run("[4200K] Fluorescent", |_| set_temperature(4200)),
        Item::run("[3400K] Halogen", |_| set_temperature(3400)),
        Item::run("[2700K] Incandescent", |_| set_temperature(2700)),
        Item::run("[2300K] Warm Incandescent", |_| set_temperature(2300)),
        Item::run("[1900K] Candle", |_| set_temperature(1900)),
        Item::run("[1200K] Ember", |_| set_temperature(1200)),
        Item::run_with_state(|f| curve_title(f, Panel::Top), |_| toggle_curve(Panel::Top)),
        Item::run_with_state(
            |f| curve_title(f, Panel::Bottom),
            |_| toggle_curve(Panel::Bottom),
        ),
        Item::run("Advanced configuration...", configure),
    ],
};

const DEFAULT_TEMPERATURE: u16 = 6500;
const MIN_TEMPERATURE: u16 = 1000;
const MAX_TEMPERATURE: u16 = 25100;
#[doc(alias = "SCREEN_FILTER_MAX_GAMMA")]
const MAX_GAMMA: f32 = 4.0;
/// More than 1 makes the image brighter. Channels that reach the maximum are cut off.
#[doc(alias = "SCREEN_FILTER_MAX_CONTRAST")]
const MAX_CONTRAST: f32 = 8.0;

/// Changes colors to look more like sRGB.
#[doc(alias = "colorCurveCorrection")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Curve {
    Unchanged,
    /// With the values of the top screen.
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Filter {
    temperature: u16,
    is_inverted: bool,
    curve: Curve,
    /// For red, green and blue.
    gamma: [f32; 3],
    contrast: [f32; 3],
}

impl Filter {
    const DEFAULT: Self = Self {
        temperature: DEFAULT_TEMPERATURE,
        is_inverted: false,
        curve: Curve::Unchanged,
        gamma: [1.0; 3],
        contrast: [1.0; 3],
    };

    /// Whether all channels are the same.
    #[doc(alias = "ScreenFiltersMenu_IsUnified")]
    fn is_unified(&self) -> bool {
        [self.gamma, self.contrast]
            .iter()
            .all(|&[red, green, blue]| green == red && blue == red)
    }

    #[doc(alias = "ScreenFiltersMenu_Unify")]
    fn unify(&mut self) {
        self.gamma = [self.gamma[0]; 3];
        self.contrast = [self.contrast[0]; 3];
    }
}

struct State {
    /// For the top and the bottom screen.
    filters: [Filter; 2],
    colors: Colors,
}

static STATE: Mutex<State> = Mutex::new(State {
    filters: [Filter::DEFAULT; 2],
    colors: Colors::new(),
});

impl State {
    /// Shows the filter. The GPU must not work on anything.
    fn apply(&mut self, panel: Panel) {
        let colors = self.colors.compute(&self.filters[panel as usize]);
        // There is no screen on the computer.
        if !cfg!(test) {
            display::write_colors(panel, colors);
        }
    }

    fn apply_all(&mut self) {
        self.apply(Panel::Top);
        self.apply(Panel::Bottom);
    }
}

/// Takes over what the first stage has read. The settings of the MCU have to be there already.
#[doc(alias = "ScreenFiltersMenu_LoadConfig")]
pub fn load() {
    let number = |parameter, max, default| {
        let value = (system::info(parameter) as f64 / ScreenFilter::ONE as f64) as f32;
        if (0.0..=max).contains(&value) {
            value
        } else {
            default
        }
    };
    let filter =
        |temperature, gamma: fn(u32) -> SystemInfo, contrast: fn(u32) -> SystemInfo, invert| {
            let temperature = system::info(temperature) as u16;
            let is_valid = (MIN_TEMPERATURE..=MAX_TEMPERATURE).contains(&temperature);
            Filter {
                temperature: if is_valid {
                    temperature
                } else {
                    DEFAULT_TEMPERATURE
                },
                is_inverted: system::info(invert) != 0,
                curve: Curve::Unchanged,
                gamma: [0, 1, 2].map(|channel| number(gamma(channel), MAX_GAMMA, 1.0)),
                contrast: [0, 1, 2].map(|channel| number(contrast(channel), MAX_CONTRAST, 1.0)),
            }
        };
    let mut filters = [
        filter(
            SystemInfo::TOP_TEMPERATURE,
            SystemInfo::top_gamma,
            SystemInfo::top_contrast,
            SystemInfo::TOP_INVERT,
        ),
        filter(
            SystemInfo::BOTTOM_TEMPERATURE,
            SystemInfo::bottom_gamma,
            SystemInfo::bottom_contrast,
            SystemInfo::BOTTOM_INVERT,
        ),
    ];
    for panel in [Panel::Top, Panel::Bottom] {
        if settings::mcu_flags().contains(curve_flag(panel)) {
            filters[panel as usize].curve = curve_of(panel);
        }
    }
    STATE.lock().filters = filters;
}

/// The filters of the top and the bottom screen for the settings file. The second parts have the
/// values for the colors.
pub(crate) fn saved() -> [(ScreenFilter, FloatFilter); 2] {
    STATE.lock().filters.map(|filter| {
        let settings = ScreenFilter {
            temperature: filter.temperature,
            invert: filter.is_inverted.into(),
            ..ScreenFilter::default()
        };
        let colors = FloatFilter {
            gamma: filter.gamma,
            contrast: filter.contrast,
        };
        (settings, colors)
    })
}

/// Shows the filters again after the console was closed. The menu must not be open.
#[doc(alias = "ScreenFiltersMenu_RestoreSettings")]
pub fn restore() {
    if STATE.lock().filters == [Filter::DEFAULT; 2] {
        return;
    }
    // `gsp` writes its own colors first.
    svc::sleep_thread(20_000_000);

    // If the GPU works on something meanwhile, the colors stay wrong.
    let toggle_gsp = || {
        system::toggle_state(RosalinaState::LOCK_GSP);
        svc::sleep_thread(500_000);
    };
    toggle_gsp();
    STATE.lock().apply_all();
    toggle_gsp();
}

#[doc(alias(
    "ScreenFiltersMenu_SetCct",
    "ScreenFiltersMenu_SetDefault",
    "ScreenFiltersMenu_SetAquarium",
    "ScreenFiltersMenu_SetOvercastSky",
    "ScreenFiltersMenu_SetDaylight",
    "ScreenFiltersMenu_SetFluorescent",
    "ScreenFiltersMenu_SetHalogen",
    "ScreenFiltersMenu_SetIncandescent",
    "ScreenFiltersMenu_SetWarmIncandescent",
    "ScreenFiltersMenu_SetCandle",
    "ScreenFiltersMenu_SetEmber"
))]
fn set_temperature(temperature: u16) {
    let mut state = STATE.lock();
    for filter in &mut state.filters {
        filter.temperature = temperature;
    }
    state.apply_all();
}

const fn curve_of(panel: Panel) -> Curve {
    match panel {
        Panel::Top => Curve::Top,
        Panel::Bottom => Curve::Bottom,
    }
}

const fn curve_flag(panel: Panel) -> McuFlags {
    match panel {
        Panel::Top => McuFlags::ENHANCE_TOP_SCREEN_COLORS,
        Panel::Bottom => McuFlags::ENHANCE_BOTTOM_SCREEN_COLORS,
    }
}

#[doc(alias = "ScreenFiltersMenu_UpdateEntries")]
fn curve_title(f: &mut Formatter<'_>, panel: Panel) -> fmt::Result {
    let name = match panel {
        Panel::Top => "top",
        Panel::Bottom => "bottom",
    };
    if STATE.lock().filters[panel as usize].curve == Curve::Unchanged {
        write!(f, "[IPS recommended] Enhance {name} screen colors")
    } else {
        write!(f, "Restore {name} screen color curve")
    }
}

#[doc(alias(
    "ScreenFiltersMenu_SetColorCurveCorrection",
    "ScreenFiltersMenu_SetTopScreenSrgbColorCurve",
    "ScreenFiltersMenu_RestoreTopScreenColorCurve",
    "ScreenFiltersMenu_SetBottomScreenSrgbColorCurve",
    "ScreenFiltersMenu_RestoreBottomScreenColorCurve"
))]
fn toggle_curve(panel: Panel) {
    let is_changed = {
        let mut state = STATE.lock();
        let curve = &mut state.filters[panel as usize].curve;
        *curve = if *curve == Curve::Unchanged {
            curve_of(panel)
        } else {
            Curve::Unchanged
        };
        let is_changed = *curve != Curve::Unchanged;
        state.apply(panel);
        is_changed
    };
    // The filter works without it, but only until the console is turned off.
    let _ = settings::update_mcu(|mcu| mcu.flags.set(curve_flag(panel), is_changed));
}

/// What the page for the details can change of each screen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Temperature,
    Gamma,
    Contrast,
    Invert,
}

impl Field {
    const ALL: [Self; 4] = [Self::Temperature, Self::Gamma, Self::Contrast, Self::Invert];
}

struct Page {
    /// Number of the field, first those of the top screen.
    selected: usize,
    /// Changes go to both screens.
    is_synchronized: bool,
    /// Red, green and blue have their own values.
    is_split: bool,
    channel: usize,
}

#[doc(alias = "ScreenFiltersMenu_AdvancedConfiguration")]
fn configure(overlay: &Overlay) {
    let mut page = Page {
        selected: 0,
        is_synchronized: true,
        is_split: !STATE.lock().filters.iter().all(Filter::is_unified),
        channel: 0,
    };
    loop {
        {
            let filters = STATE.lock().filters;
            let mut screen = overlay.lock();
            page.draw(&mut screen, &filters);
            screen.flush();
        }
        let (pressed, held) = input::wait_held_timeout(None);
        page.press(pressed, held);
        if pressed.intersects(Keys::A | Keys::B) || system::should_close() {
            return;
        }
    }
}

impl Page {
    fn press(&mut self, pressed: Keys, held: Keys) {
        const FIELDS: usize = 2 * Field::ALL.len();

        let step = if held.contains(Keys::R) { 10 } else { 1 };
        if pressed.contains(Keys::L) {
            self.is_synchronized = !self.is_synchronized;
        }
        if pressed.contains(Keys::Y) {
            self.is_split = !self.is_split;
            self.channel = 0;
            let mut state = STATE.lock();
            if !self.is_split && !state.filters.iter().all(Filter::is_unified) {
                state.filters.iter_mut().for_each(Filter::unify);
                state.apply_all();
            }
        }
        if pressed.contains(Keys::X) && self.is_split {
            self.channel = (self.channel + 1) % 3;
        }
        if pressed.intersects(Keys::LEFT) {
            self.change(-step);
        }
        if pressed.intersects(Keys::RIGHT) {
            self.change(step);
        }
        if pressed.intersects(Keys::UP) {
            self.selected = (self.selected + FIELDS - 1) % FIELDS;
        }
        if pressed.intersects(Keys::DOWN) {
            self.selected = (self.selected + 1) % FIELDS;
        }
    }

    #[doc(alias = "ScreenFiltersMenu_AdvancedConfigurationChangeValue")]
    fn change(&self, step: i16) {
        let mut state = STATE.lock();
        let field = Field::ALL[self.selected % Field::ALL.len()];
        let panel = self.selected / Field::ALL.len();
        for (index, filter) in state.filters.iter_mut().enumerate() {
            if index != panel && !self.is_synchronized {
                continue;
            }
            match field {
                Field::Temperature => {
                    filter.temperature = filter
                        .temperature
                        .saturating_add_signed(100 * step)
                        .clamp(MIN_TEMPERATURE, MAX_TEMPERATURE);
                }
                Field::Gamma => self.change_channel(&mut filter.gamma, step, MAX_GAMMA),
                Field::Contrast => self.change_channel(&mut filter.contrast, step, MAX_CONTRAST),
                Field::Invert => filter.is_inverted = !filter.is_inverted,
            }
        }
        state.apply_all();
    }

    #[doc(alias = "ScreenFiltersMenu_StepChannel")]
    fn change_channel(&self, values: &mut [f32; 3], step: i16, max: f32) {
        let channel = if self.is_split { self.channel } else { 0 };
        let value = (values[channel] + 0.01 * f32::from(step)).clamp(0.0, max);
        if self.is_split {
            values[channel] = value;
        } else {
            *values = [value; 3];
        }
    }

    fn draw(&self, canvas: &mut Canvas, filters: &[Filter; 2]) {
        let yes_or_no = |value| if value { "yes" } else { "no" };

        canvas.print(10, 10, Color::TITLE, "Screen filters menu");
        let help = "Use left/right to increase/decrease the sel. value.\n\
                    Hold R to change the value faster.\n\
                    Press X to select R/G/B channel (when split).\n";
        let mut y = canvas.print(10, 30, Color::WHITE, help) + SPACING_Y;
        let modes = format_args!(
            "Update both screens: {} (L to toggle)   \n\
             Per-channel gamma/contrast: {} (Y to toggle)   \n",
            yes_or_no(self.is_synchronized),
            yes_or_no(self.is_split),
        );
        y = canvas.print(10, y, Color::WHITE, modes) + SPACING_Y;
        let titles = ["Top screen:\n", "Bottom screen:\n"];
        for (index, (title, filter)) in titles.iter().zip(filters).enumerate() {
            y = canvas.print(10, y, Color::WHITE, title);
            let selected = self.selected.checked_sub(index * Field::ALL.len());
            let selected = selected.and_then(|selected| Field::ALL.get(selected).copied());
            y = self.draw_filter(canvas, y, filter, selected) + SPACING_Y;
        }
    }

    #[doc(alias = "ScreenFiltersMenu_AdvancedConfigurationHelper")]
    fn draw_filter(
        &self,
        canvas: &mut Canvas,
        mut y: u32,
        filter: &Filter,
        selected: Option<Field>,
    ) -> u32 {
        for field in Field::ALL {
            let is_selected = selected == Some(field);
            let mark = if is_selected { b'>' } else { b' ' };
            canvas.character(10, y, Color::TITLE, mark);
            match field {
                Field::Temperature => {
                    let text = format_args!("Temperature: {:12}K    ", filter.temperature);
                    canvas.print(30, y, Color::WHITE, text);
                }
                Field::Gamma => self.draw_channels(canvas, y, "Gamma:", &filter.gamma, is_selected),
                Field::Contrast => {
                    self.draw_channels(canvas, y, "Contrast:", &filter.contrast, is_selected);
                }
                Field::Invert => {
                    let text = format_args!("Invert:      {:>13}    ", filter.is_inverted);
                    canvas.print(30, y, Color::WHITE, text);
                }
            }
            y += SPACING_Y;
        }
        y
    }

    #[doc(alias = "ScreenFiltersMenu_AdvancedConfigurationDrawChannels")]
    fn draw_channels(
        &self,
        canvas: &mut Canvas,
        y: u32,
        label: &str,
        values: &[f32; 3],
        is_selected: bool,
    ) {
        // Pure blue is hard to read on black.
        const LIGHT_BLUE: Color = Color::new(0x08, 0x20, 0x1F);
        const COLORS: [Color; 3] = [Color::RED, Color::GREEN, LIGHT_BLUE];

        let number = |value| Text::<8>::new(Decimal::padded(value, 2));
        canvas.print(30, y, Color::WHITE, format_args!("{label:13}"));
        let x = 30 + 13 * SPACING_X;
        if !self.is_split {
            // As long as the text with three numbers, to erase that.
            let number = number(values[0]);
            let text = format_args!("{:>13}           ", number.as_str());
            canvas.print(x, y, Color::WHITE, text);
            return;
        }
        for (channel, (&value, x)) in values
            .iter()
            .zip((x..).step_by(8 * SPACING_X as usize))
            .enumerate()
        {
            let is_active = channel == self.channel;
            let mark = if is_active && is_selected { b'>' } else { b' ' };
            canvas.character(x, y, COLORS[channel], mark);
            let color = if is_active {
                Color::TITLE
            } else {
                Color::WHITE
            };
            canvas.character(x + SPACING_X, y, color, b"RGB"[channel]);
            let number = number(value);
            let text = format_args!(" {} ", number.as_str());
            canvas.print(x + 2 * SPACING_X, y, Color::WHITE, text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assert_page;

    /// One test, because the pages share the filters.
    #[test]
    fn looks_like_the_original() {
        assert_page("filters", configure);
        STATE.lock().filters = [Filter::DEFAULT; 2];
        assert_page("split_filters", configure);
        STATE.lock().filters = [Filter {
            temperature: 1050,
            gamma: [3.95, 0.005, 1.0],
            contrast: [1.0, 1.0, 7.999],
            ..Filter::DEFAULT
        }; 2];
        assert_page("limits", configure);
    }
}
