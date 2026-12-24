// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2022 Aurora Wright, TuxSH
//! What the menu shows around its entries: version, time and battery.

use core::fmt::{self, Display, Formatter};

use ctru_services::gsplcd::GspLcd;
use ctru_services::mcuhwc::McuHwc;
use ctru_sys::sync::Mutex;
use ctru_sys::{Horizon, Result, ResultCode, os, tls};
use luma_abi::svc::SystemInfo;
use luma_config::McuFlags;

use crate::canvas::{Canvas, Color, HEIGHT, SPACING_X, WIDTH};
use crate::format::{CalendarTime, Text};
use crate::{network, settings, system};

/// Properties of the console that do not change.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Console {
    /// Major and minor version of the MCU firmware.
    pub mcu_version: Option<(u8, u8)>,
    /// Bytes of register 0x7F.
    #[doc(alias = "mcuInfoTable")]
    pub mcu_info: Option<[u8; 10]>,
    /// Panels of the top and the bottom screen.
    pub screen_types: Option<[&'static str; 2]>,
}

static CONSOLE: Mutex<Console> = Mutex::new(Console {
    mcu_version: None,
    mcu_info: None,
    screen_types: None,
});

pub(crate) fn console() -> Console {
    *CONSOLE.lock()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Battery {
    /// In degrees Celsius.
    temperature: u8,
    /// In percent, rounded to 0.1.
    level: f32,
    /// In volts, rounded to 0.01.
    voltage: f32,
}

impl Battery {
    /// Takes the registers 0x0A to 0x0D of the MCU.
    fn new([temperature, whole, fraction, voltage]: [u8; 4]) -> Self {
        let level = f32::from(whole) + f32::from(fraction) / 256.0;
        let voltage = 0.02 * f32::from(voltage);
        Self {
            temperature,
            level: ((level + 0.05) * 10.0) as u32 as f32 / 10.0,
            voltage: ((voltage + 0.005) * 100.0) as u32 as f32 / 100.0,
        }
    }
}

/// `mcu::HWC` has few sessions, so another process may have to share its own.
pub(crate) fn open_mcu() -> Result<McuHwc<Horizon>> {
    const NOT_FOUND: ResultCode = ResultCode(-1);

    let system = system::get();
    if !system.has_service("mcu::HWC") {
        return Err(NOT_FOUND);
    }
    McuHwc::open(&system.srv).or_else(|_| {
        let session = luma_svc::steal_client_session(c"mcu::HWC")?;
        // SAFETY: the requests of the client only carry addresses that it borrows.
        #[allow(unsafe_code)]
        let session = unsafe { ctru_services::Session::from_handle(session) };
        Ok(McuHwc::from_session(session))
    })
}

#[doc(alias = "menuUpdateMcuInfo")]
pub(crate) fn battery() -> Result<Battery> {
    let mcu = open_mcu()?;
    let mut registers = [0; 4];
    let result = mcu.read_register(0xA, &mut registers);

    let mut console = CONSOLE.lock();
    if console.mcu_version.is_none()
        && let (Ok(high), Ok(low)) = (mcu.fw_ver_high(), mcu.fw_ver_low())
    {
        console.mcu_version = Some((high.wrapping_sub(0x10), low));
    }
    if console.mcu_info.is_none() {
        let mut info = [0; 10];
        console.mcu_info = mcu.read_register(0x7F, &mut info).is_ok().then_some(info);
    }
    result.map(|()| Battery::new(registers))
}

#[doc(alias = "menuGetScreenTypeStr")]
const fn screen_type(vendor: u8) -> &'static str {
    match vendor {
        1 => "IPS",
        12 => "TN",
        _ => "unknown",
    }
}

#[doc(alias = "menuReadScreenTypes")]
pub(crate) fn read_screen_types() {
    let system = system::get();
    let types = if system.is_new_3ds {
        tls::set_srv_non_blocking(false);
        let vendors = GspLcd::open(&system.srv).and_then(|lcd| lcd.vendors());
        tls::set_srv_non_blocking(true);
        vendors
            .ok()
            .map(|vendors| [screen_type(vendors >> 4), screen_type(vendors & 0xF)])
    } else {
        // No Old 3DS has others, and it cannot tell.
        Some(["TN", "TN"])
    };
    CONSOLE.lock().screen_types = types;
}

/// The version as the menu and the settings file show it.
pub(crate) struct Version {
    /// As in [`SystemInfo::VERSION`].
    pub version: u32,
    /// `None` in releases.
    pub commit: Option<u32>,
}

impl Version {
    pub fn current() -> Self {
        let is_release = system::info(SystemInfo::IS_RELEASE) != 0;
        let commit = system::info(SystemInfo::COMMIT_HASH) as u32;
        Self {
            version: system::info(SystemInfo::VERSION) as u32,
            commit: (!is_release).then_some(commit),
        }
    }
}

impl Display for Version {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let [major, minor, build, _] = self.version.to_be_bytes();
        write!(f, "Luma3DS v{major}.{minor}")?;
        if build != 0 {
            write!(f, ".{build}")?;
        }
        match self.commit {
            Some(commit) => write!(f, "-{commit:08x}"),
            None => Ok(()),
        }
    }
}

const BOTTOM_LINE: u32 = HEIGHT - 20;

pub(crate) fn draw(canvas: &mut Canvas, battery: Result<Battery>) {
    match network::address() {
        Some(address) => draw_top_right(canvas, address),
        None => draw_top_right(canvas, CalendarTime::new(os::time())),
    }
    let fahrenheit = settings::mcu_flags().contains(McuFlags::FAHRENHEIT);
    draw_battery(canvas, battery.ok(), fahrenheit);
    canvas.print(10, BOTTOM_LINE, Color::TITLE, Version::current());
}

fn draw_top_right(canvas: &mut Canvas, text: impl Display) {
    // The spaces replace what was there before.
    const LENGTH: usize = CalendarTime::TEXT_LENGTH;
    let text = Text::<{ LENGTH }>::new(text);
    let x = WIDTH - 10 - SPACING_X * LENGTH as u32;
    canvas.print(
        x,
        10,
        Color::WHITE,
        format_args!("{:>LENGTH$}", text.as_str()),
    );
}

fn draw_battery(canvas: &mut Canvas, battery: Option<Battery>, fahrenheit: bool) {
    let text = match battery {
        Some(battery) => {
            let voltage = (battery.voltage * 100.0) as u32;
            let level = (battery.level * 10.0) as u32;
            let numbers = format_args!(
                "{}.{:02}V  {}.{}%",
                battery.voltage as u32,
                voltage % 100,
                battery.level as u32,
                level % 10
            );
            let celsius = i32::from(battery.temperature);
            // Both units take the same width. Two fifths make the division round.
            if fahrenheit {
                let temperature = (9 * celsius + 2) / 5 + 32;
                Text::<32>::new(format_args!("  {temperature:3}\u{F8}F  {numbers}"))
            } else {
                Text::new(format_args!("   {celsius:02}\u{F8}C  {numbers}"))
            }
        }
        None => Text::new(format_args!("{:19}", "")),
    };
    let length = text.as_str().chars().count() as u32;
    let x = WIDTH - 10 - SPACING_X * length;
    canvas.print(x, BOTTOM_LINE, Color::WHITE, text.as_str());
}
