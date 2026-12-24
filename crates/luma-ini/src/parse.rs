// SPDX-License-Identifier: GPL-3.0-or-later AND BSD-3-Clause
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
// Copyright (C) 2009-2020 Ben Hoyt (line syntax of inih, see LICENSE.inih)

use bytemuck::Zeroable;
use luma_config::{Config, MultiOption, Options, ScreenFilter};

use crate::KEY_NAMES;

/// Longest piece that is read as one line. The rest of a longer line counts as the next one.
const MAX_LINE: usize = 199;
/// Longest section or option name that is remembered.
const MAX_NAME: usize = 49;

/// Keys of the first options, in the order of their bits in [`Options`].
const BOOT_FLAGS: [&[u8]; 6] = [
    b"autoboot_emunand",
    b"enable_external_firm_and_modules",
    b"enable_game_patching",
    b"app_syscore_threads_on_core_2",
    b"show_system_settings_string",
    b"show_gba_boot_screen",
];

const MISC_FLAGS: [&[u8]; 4] = [
    b"use_dev_unitinfo",
    b"enable_dsi_external_filter",
    b"disable_arm11_exception_handlers",
    b"enable_safe_firm_rosalina",
];

/// Reads the content of a configuration file into options that start out all zero.
///
/// `None` stands for an unknown key or a value that is not allowed. A line without the syntax of a
/// key, a section or a comment ends the file there, without an error.
#[doc(alias("ini_parse_string", "configIniHandler"))]
pub fn parse(text: &[u8]) -> Option<Config> {
    let mut rest = text.split(|&byte| byte == 0).next().unwrap_or_default();
    let mut config = Config::zeroed();
    let mut section: &[u8] = b"";
    let mut previous: &[u8] = b"";
    let mut first = true;

    while !rest.is_empty() {
        let limit = rest.len().min(MAX_LINE);
        let length = rest[..limit]
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(limit, |end| end + 1);
        let (line, next) = rest.split_at(length);
        rest = next;

        let bom = if first && line.starts_with(b"\xEF\xBB\xBF") {
            3
        } else {
            0
        };
        first = false;
        let trimmed = trim_end(&line[bom..]);
        let start = trim_start(trimmed);
        let indented = bom != 0 || start.len() != trimmed.len();

        match start.first() {
            None | Some(b';' | b'#') => {}
            Some(_) if !previous.is_empty() && indented => {
                apply(&mut config, section, previous, start)?;
            }
            Some(b'[') => {
                let name = &start[1..];
                let end = find(name, b"]");
                if name.get(end) != Some(&b']') {
                    break;
                }
                section = &name[..end.min(MAX_NAME)];
                previous = b"";
            }
            Some(_) => {
                let end = find(start, b"=:");
                if !matches!(start.get(end), Some(b'=' | b':')) {
                    break;
                }
                let name = trim_end(&start[..end]);
                let value = &start[end + 1..];
                let value = trim_end(trim_start(&value[..find(value, b"")]));
                previous = &name[..name.len().min(MAX_NAME)];
                apply(&mut config, section, name, value)?;
            }
        }
    }
    Some(config)
}

/// The space characters of C, which include the vertical tab.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

fn trim_start(text: &[u8]) -> &[u8] {
    let start = text.iter().position(|&byte| !is_space(byte));
    &text[start.unwrap_or(text.len())..]
}

fn trim_end(text: &[u8]) -> &[u8] {
    let end = text.iter().rposition(|&byte| !is_space(byte));
    &text[..end.map_or(0, |end| end + 1)]
}

/// Position of the first of `stops` or of a comment, which is a `;` behind a space.
fn find(text: &[u8], stops: &[u8]) -> usize {
    let mut space = false;
    text.iter()
        .position(|&byte| {
            let found = stops.contains(&byte) || (space && byte == b';');
            space = is_space(byte);
            found
        })
        .unwrap_or(text.len())
}

fn apply(config: &mut Config, section: &[u8], name: &[u8], value: &[u8]) -> Option<()> {
    match section {
        b"meta" => {
            let target = match name {
                b"config_version_major" => &mut config.format_version_major,
                b"config_version_minor" => &mut config.format_version_minor,
                _ => return None,
            };
            *target = integer(value, 0, 0xFFFF)? as u16;
        }
        b"boot" => boot(config, name, value)?,
        b"rosalina" => match name {
            b"hbldr_3dsx_titleid" => config.homebrew_title = hexadecimal(value)?,
            b"rosalina_menu_combo" => config.menu_combo = key_combo(value)?,
            b"plugin_loader_enabled" => {
                config.plugin_loader_flags =
                    config.plugin_loader_flags & !1 | u32::from(boolean(value)?);
            }
            b"ntp_tz_offset_min" => config.time_zone_offset = integer(value, -779, 899)? as i16,
            _ => return None,
        },
        b"screen_filters" => {
            let (filter, key) = if let Some(key) = name.strip_prefix(b"screen_filters_top_") {
                (&mut config.top_filter, key)
            } else {
                let key = name.strip_prefix(b"screen_filters_bot_")?;
                (&mut config.bottom_filter, key)
            };
            screen_filter(filter, key, value)?;
        }
        b"autoboot" => match name {
            b"autoboot_dsi_titleid" => config.twl_autoboot_title = hexadecimal(value)?,
            b"autoboot_3ds_app_mem_type" => {
                config.autoboot_memory_type = integer(value, 0, 4)? as u8;
            }
            b"autoboot_3ds_use_ns" => config.autoboot_uses_ns = u8::from(boolean(value)?),
            _ => return None,
        },
        b"misc" => {
            let index = MISC_FLAGS.iter().position(|&key| key == name)?;
            set_flag(config, Options::CONFIGURABLE_COUNT as usize + index, value)?;
        }
        _ => return None,
    }
    Some(())
}

/// A repeated key can turn an option on but not off again.
fn set_flag(config: &mut Config, bit: usize, value: &[u8]) -> Option<()> {
    let bits = u32::from(boolean(value)?) << bit;
    config.options |= Options::from_bits_retain(bits);
    Some(())
}

fn boot(config: &mut Config, name: &[u8], value: &[u8]) -> Option<()> {
    if let Some(bit) = BOOT_FLAGS.iter().position(|&key| key == name) {
        return set_flag(config, bit, value);
    }
    let (option, choice) = match name {
        b"default_emunand_number" => (MultiOption::DefaultEmunand, integer(value, 1, 4)? - 1),
        b"brightness_level" => (MultiOption::Brightness, 4 - integer(value, 1, 4)?),
        b"splash_position" => (
            MultiOption::Splash,
            word(value, &["off", "before payloads", "after payloads"])?,
        ),
        b"splash_duration_ms" => {
            config.splash_duration = integer(value, 0, 0xFFFF_FFFF)? as u32;
            return Some(());
        }
        b"pin_lock_num_digits" => {
            let choice = match integer(value, 0, 8)? {
                0 => 0,
                4 => 1,
                6 => 2,
                8 => 3,
                _ => return None,
            };
            (MultiOption::Pin, choice)
        }
        b"app_launch_new_3ds_cpu" => (
            MultiOption::NewCpu,
            word(value, &["off", "clock", "l2", "clock+l2"])?,
        ),
        b"autoboot_mode" => (
            MultiOption::AutobootMode,
            word(value, &["off", "3ds", "dsi"])?,
        ),
        _ => return None,
    };
    // Repeated keys combine their bits.
    config.multi_options.0 |= (choice as u32) << (2 * option as u32);
    Some(())
}

fn screen_filter(filter: &mut ScreenFilter, key: &[u8], value: &[u8]) -> Option<()> {
    match key {
        b"cct" => filter.temperature = integer(value, 1000, 25100)? as u16,
        b"invert" => filter.invert = u8::from(boolean(value)?),
        _ => {
            let (values, channel, max) = if let Some(channel) = key.strip_prefix(b"gamma_") {
                (&mut filter.gamma, channel, 4)
            } else {
                let channel = key.strip_prefix(b"contrast_")?;
                (&mut filter.contrast, channel, 8)
            };
            let channel = match channel {
                b"r" => 0,
                b"g" => 1,
                b"b" => 2,
                _ => return None,
            };
            values[channel] = fixed_point(value, 0, max * ScreenFilter::ONE)?;
        }
    }
    Some(())
}

fn word(value: &[u8], words: &[&str]) -> Option<i64> {
    let index = words
        .iter()
        .position(|word| value.eq_ignore_ascii_case(word.as_bytes()))?;
    Some(index as i64)
}

fn boolean(value: &[u8]) -> Option<bool> {
    match value {
        b"0" => Some(false),
        b"1" => Some(true),
        _ => None,
    }
}

/// Digits with an optional sign, which needs a second character. No digits at all read as zero, and
/// numbers that do not fit wrap around.
fn digits(text: &[u8]) -> Option<i64> {
    let (sign, text) = match text {
        [b'+', rest @ ..] if !rest.is_empty() => (1, rest),
        [b'-', rest @ ..] if !rest.is_empty() => (-1, rest),
        _ => (1, text),
    };
    let mut result = 0i64;
    for &byte in text {
        if !byte.is_ascii_digit() {
            return None;
        }
        result = result.wrapping_mul(10).wrapping_add(i64::from(byte - b'0'));
    }
    Some(result.wrapping_mul(sign))
}

fn integer(value: &[u8], min: i64, max: i64) -> Option<i64> {
    digits(value).filter(|number| (min..=max).contains(number))
}

/// A decimal number as a multiple of [`ScreenFilter::ONE`].
///
/// A leading minus sign counts twice for the integer part and once for the whole, so that `-1.5`
/// reads as 0.5. Upstream does the same, and files may depend on it.
fn fixed_point(value: &[u8], min: i64, max: i64) -> Option<i64> {
    let (sign, value) = match value {
        [] => return None,
        [b'+', rest @ ..] => (1, rest),
        [b'-', rest @ ..] => (-1, rest),
        _ => (1, value),
    };
    if value.is_empty() || value == b"." {
        return None;
    }
    let point = value
        .iter()
        .position(|&byte| byte == b'.')
        .unwrap_or(value.len());
    let integer = digits(&value[..point])?;
    let mut result = integer.wrapping_mul(sign).checked_mul(ScreenFilter::ONE)?;

    let mut scale = ScreenFilter::ONE / 10;
    for &byte in value.get(point + 1..).unwrap_or_default() {
        if scale == 0 {
            break;
        }
        if !byte.is_ascii_digit() {
            return None;
        }
        result = result.wrapping_add(i64::from(byte - b'0') * scale);
        scale /= 10;
    }
    Some(result.wrapping_mul(sign)).filter(|number| (min..=max).contains(number))
}

/// No digits at all read as zero, and numbers that do not fit wrap around.
fn hexadecimal(value: &[u8]) -> Option<u64> {
    value.iter().try_fold(0u64, |result, &byte| {
        let digit = char::from(byte).to_digit(16)?;
        Some(result.wrapping_mul(16).wrapping_add(u64::from(digit)))
    })
}

fn key_combo(value: &[u8]) -> Option<u32> {
    // A `+` at the end and an empty value are not allowed.
    if value.is_empty() || value.ends_with(b"+") {
        return None;
    }
    value
        .split(|&byte| byte == b'+')
        .try_fold(0, |combo, name| {
            if name == b"?" {
                return None;
            }
            let bits = KEY_NAMES
                .iter()
                .enumerate()
                .filter(|(_, key)| name.eq_ignore_ascii_case(key.as_bytes()))
                .fold(0, |bits, (bit, _)| bits | 1 << bit);
            (bits != 0).then_some(combo | bits)
        })
}
