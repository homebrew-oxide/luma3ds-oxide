// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Values as the menu and the settings file write them.

use core::fmt::{self, Display, Formatter, Write};

/// A number with up to six decimal places, rounded.
#[doc(alias = "floatToString")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decimal {
    pub value: f32,
    pub places: u32,
    /// Keeps zeros at the end.
    pub pad: bool,
}

impl Decimal {
    pub const fn new(value: f32, places: u32) -> Self {
        Self {
            value,
            places,
            pad: false,
        }
    }

    pub const fn padded(value: f32, places: u32) -> Self {
        Self {
            value,
            places,
            pad: true,
        }
    }
}

impl Display for Decimal {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if self.value.is_nan() {
            return f.write_str("NaN");
        }
        if self.value.is_infinite() {
            return f.write_str(if self.value > 0.0 { "inf" } else { "-inf" });
        }
        let mut places = self.places.min(6) as usize;
        let scale = 10u64.pow(places as u32);
        let scaled = (f64::from(self.value.abs()) * scale as f64 + 0.5) as u64;
        if self.value < 0.0 && scaled != 0 {
            f.write_char('-')?;
        }
        let (whole, mut fraction) = (scaled / scale, scaled % scale);
        write!(f, "{whole}")?;
        if self.pad {
            return write!(f, ".{fraction:0places$}");
        }
        if fraction == 0 {
            return Ok(());
        }
        while fraction % 10 == 0 {
            fraction /= 10;
            places -= 1;
        }
        write!(f, ".{fraction:0places$}")
    }
}

/// The names of the buttons in a set, the highest bit first.
#[doc(alias = "LumaConfig_ConvertComboToString")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo(pub u32);

impl Display for Combo {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        const NAMES: [&str; 32] = [
            "A",
            "B",
            "Select",
            "Start",
            "Right",
            "Left",
            "Up",
            "Down",
            "R",
            "L",
            "X",
            "Y",
            "?",
            "?",
            "ZL",
            "ZR",
            "?",
            "?",
            "?",
            "?",
            "Touch",
            "?",
            "?",
            "?",
            "CStick Right",
            "CStick Left",
            "CStick Up",
            "CStick Down",
            "CPad Right",
            "CPad Left",
            "CPad Up",
            "CPad Down",
        ];
        let mut separator = "";
        for (bit, name) in NAMES.iter().enumerate().rev() {
            if self.0 >> bit & 1 != 0 {
                write!(f, "{separator}{name}")?;
                separator = "+";
            }
        }
        Ok(())
    }
}

const MS_PER_DAY: u64 = 1000 * 3600 * 24;

/// A point in time, split into its parts.
#[doc(alias = "calendarTimeToString")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarTime {
    pub year: i32,
    /// 1 to 12.
    pub month: u8,
    /// 1 to 31.
    pub day: u8,
    /// 0 for Sunday to 6 for Saturday.
    pub weekday: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub millisecond: u16,
}

impl CalendarTime {
    /// Length of the text that [`Display`] writes, for years with four digits.
    #[doc(alias = "CALENDAR_TIME_STR_SIZE")]
    pub const TEXT_LENGTH: usize = "Wed, 31 Dec 2025 23:59".len();

    /// `time` counts milliseconds since January 1900, as [`ctru_sys::os::time`] does.
    #[doc(alias = "calendarTimeFromMsSince1900")]
    pub const fn new(time: u64) -> Self {
        let days_since_1900 = (time / MS_PER_DAY) as u32;
        let ms = (time % MS_PER_DAY) as u32;

        // The date comes from the algorithm of Cassio Neri and Lorenz Schneider, with the names of
        // their paper. Adapted from https://github.com/cassioneri/eaf, which is
        // Copyright (C) 2022 Cassio Neri and Lorenz Schneider and has the MIT license.
        const S: u32 = 82;
        const K: u32 = 719_468 + 146_097 * S;
        const L: u32 = 400 * S;
        // 1900 begins 25567 days before 1970.
        let n = days_since_1900.wrapping_sub(25_567).wrapping_add(K);

        let n_1 = n.wrapping_mul(4).wrapping_add(3);
        let c = n_1 / 146_097;
        let n_c = n_1 % 146_097 / 4;

        let n_2 = 4 * n_c + 3;
        let p_2 = 2_939_745 * n_2 as u64;
        let z = (p_2 >> 32) as u32;
        let n_y = p_2 as u32 / 2_939_745 / 4;
        let y = 100 * c + z;

        let n_3 = 2141 * n_y + 197_913;
        let m = n_3 >> 16;
        let d = (n_3 & 0xFFFF) / 2141;

        let is_next_year = n_y >= 306;
        let seconds = ms / 1000;
        Self {
            year: y.wrapping_sub(L) as i32 + is_next_year as i32,
            month: if is_next_year { m - 12 } else { m } as u8,
            day: d as u8 + 1,
            // 1900 began on a Monday.
            weekday: ((1 + days_since_1900 as u64) % 7) as u8,
            hour: (seconds / 3600) as u8,
            minute: (seconds / 60 % 60) as u8,
            second: (seconds % 60) as u8,
            millisecond: (ms % 1000) as u16,
        }
    }
}

impl Display for CalendarTime {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        write!(
            f,
            "{}, {:02} {} {:04} {:02}:{:02}",
            WEEKDAYS[usize::from(self.weekday)],
            self.day,
            MONTHS[usize::from(self.month) - 1],
            self.year.clamp(0, 9999),
            self.hour,
            self.minute,
        )
    }
}

/// Date and time that sort by their text.
#[doc(alias = "dateTimeToString")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub time: CalendarTime,
    /// Adds the milliseconds and leaves out what a file name cannot have.
    pub is_file_name: bool,
}

impl Display for DateTime {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let time = &self.time;
        write!(f, "{:04}-{:02}-{:02}", time.year, time.month, time.day)?;
        let (hour, minute, second) = (time.hour, time.minute, time.second);
        if self.is_file_name {
            let ms = time.millisecond;
            write!(f, "_{hour:02}-{minute:02}-{second:02}.{ms:03}")
        } else {
            write!(f, " {hour:02}:{minute:02}:{second:02}")
        }
    }
}

/// Text of a fixed maximum size, for places that need its bytes or its length.
#[derive(Clone, Debug)]
pub struct Text<const SIZE: usize> {
    bytes: [u8; SIZE],
    len: usize,
}

impl<const SIZE: usize> Text<SIZE> {
    /// Takes as much of `text` as there is room for.
    pub fn new(text: impl Display) -> Self {
        let mut this = Self {
            bytes: [0; SIZE],
            len: 0,
        };
        // The end is cut off without an error.
        let _ = write!(this, "{text}");
        this
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn as_str(&self) -> &str {
        // Only whole characters are stored.
        core::str::from_utf8(self.as_bytes()).unwrap_or_default()
    }
}

impl<const SIZE: usize> Write for Text<SIZE> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let mut end = text.len().min(SIZE - self.len);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        self.bytes[self.len..][..end].copy_from_slice(&text.as_bytes()[..end]);
        self.len += end;
        if end == text.len() {
            Ok(())
        } else {
            Err(fmt::Error)
        }
    }
}

/// The name of a process or another text that ends at the first zero byte.
///
/// Every byte is a glyph of code page 437, see [`crate::canvas::Canvas::print`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name<'a>(pub &'a [u8]);

impl Display for Name<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let length = self.0.iter().take_while(|&&byte| byte != 0).count();
        for &byte in &self.0[..length] {
            f.write_char(char::from(byte))?;
        }
        for _ in length..f.width().unwrap_or(0) {
            f.write_char(' ')?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::ToString;

    use super::*;

    #[test]
    fn decimals_match_upstream() {
        for (value, places, plain, padded) in [
            (0.0, 6, "0", "0.000000"),
            (1.0, 2, "1", "1.00"),
            (-0.001, 2, "0", "0.00"),
            (1.5, 6, "1.5", "1.500000"),
            (-2.25, 1, "-2.3", "-2.3"),
            (0.05, 2, "0.05", "0.05"),
            (1.005, 2, "1", "1.00"),
            (1411.0, 0, "1411", "1411.0"),
            (0.123_456_79, 9, "0.123457", "0.123457"),
            (f32::NAN, 2, "NaN", "NaN"),
            (f32::NEG_INFINITY, 2, "-inf", "-inf"),
        ] {
            assert_eq!(Decimal::new(value, places).to_string(), plain);
            assert_eq!(Decimal::padded(value, places).to_string(), padded);
        }
    }

    #[test]
    fn combos_start_with_the_highest_bit() {
        assert_eq!(Combo(0x284).to_string(), "L+Down+Select");
        assert_eq!(Combo(0x8010_1001).to_string(), "CPad Down+Touch+?+A");
        assert_eq!(Combo(0).to_string(), "");
    }

    #[test]
    fn splits_times() {
        const DAY: u64 = MS_PER_DAY;
        assert_eq!(CalendarTime::new(0).to_string(), "Mon, 01 Jan 1900 00:00");
        // 2000 was a leap year, 1900 was not.
        let leap_day = CalendarTime::new((36_524 + 59) * DAY);
        assert_eq!(leap_day.to_string(), "Tue, 29 Feb 2000 00:00");
        assert_eq!(
            CalendarTime::new(59 * DAY).to_string(),
            "Thu, 01 Mar 1900 00:00"
        );
        let time = CalendarTime::new(46_020 * DAY + 86_399_987);
        assert_eq!(time.to_string(), "Wed, 31 Dec 2025 23:59");
        assert_eq!(time.to_string().len(), CalendarTime::TEXT_LENGTH);
        let text = |is_file_name| DateTime { time, is_file_name }.to_string();
        assert_eq!(text(false), "2025-12-31 23:59:59");
        assert_eq!(text(true), "2025-12-31_23-59-59.987");
    }

    #[test]
    fn text_is_cut_at_a_whole_character() {
        assert_eq!(
            Text::<8>::new(format_args!("{}{}", 12, "ab")).as_str(),
            "12ab"
        );
        assert_eq!(Text::<3>::new("ab\u{F8}c").as_str(), "ab");
    }

    #[test]
    fn names_end_at_a_zero_byte() {
        assert_eq!(Name(b"menu\0\0ab").to_string(), "menu");
        assert_eq!(std::format!("[{:8}]", Name(b"menu\0\0ab")), "[menu    ]");
        assert_eq!(
            std::format!("[{:8}]", Name(b"\xF8nstaller")),
            "[\u{F8}nstaller]"
        );
    }
}
