// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH

use core::fmt::{self, Display, Write};

use luma_config::{
    Config, FORMAT_VERSION_MAJOR, FORMAT_VERSION_MINOR, MultiOption, Options, ScreenFilter,
};

use crate::KEY_NAMES;

/// The file with a conversion of C in each place for a value.
const TEMPLATE: &str = include_str!("config_template.ini");

/// Which build of Luma3DS this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Build {
    /// Major, minor and build number.
    pub version: (u8, u8, u8),
    pub commit_hash: u32,
    /// A release does not show its commit.
    pub is_release: bool,
}

/// Writes the version as `v13.5` or `v13.5.1`, followed by the commit if this is no release.
///
/// This is what the title of the configuration menu and the head of the file show.
impl Display for Build {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (major, minor, build) = self.version;
        write!(f, "v{major}.{minor}")?;
        if build != 0 {
            write!(f, ".{build}")?;
        }
        if !self.is_release {
            write!(f, "-{:08x}", self.commit_hash)?;
        }
        Ok(())
    }
}

/// Gamma and contrast of one screen as Rosalina holds them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatFilter {
    pub gamma: [f32; 3],
    pub contrast: [f32; 3],
}

#[derive(Clone, Copy)]
enum Value<'a> {
    Text(&'a str),
    Build(Build),
    Number(i64),
    Title(u64),
    Combo(u32),
    Fixed(i64),
    Float(f32),
}

impl Display for Value<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Text(text) => f.write_str(text),
            Self::Build(build) => write!(f, "Luma3DS {build}"),
            Self::Number(number) => write!(f, "{number}"),
            Self::Title(title) => write!(f, "{title:016x}"),
            Self::Combo(combo) => write_combo(f, combo),
            Self::Fixed(number) => write_fixed(f, number),
            Self::Float(number) => write_float(f, number),
        }
    }
}

fn write_combo(f: &mut fmt::Formatter<'_>, combo: u32) -> fmt::Result {
    let names = (0..32)
        .rev()
        .filter(|bit| combo >> bit & 1 != 0)
        .map(|bit| KEY_NAMES[bit]);
    for (index, name) in names.enumerate() {
        if index != 0 {
            f.write_char('+')?;
        }
        f.write_str(name)?;
    }
    Ok(())
}

/// The digits behind a point, without the zeros at the end.
fn write_fraction(f: &mut fmt::Formatter<'_>, fraction: i64, digits: u32) -> fmt::Result {
    let mut text = [b'0'; 24];
    let mut rest = fraction;
    for byte in text[..digits as usize].iter_mut().rev() {
        *byte += (rest % 10) as u8;
        rest /= 10;
    }
    let text = str::from_utf8(&text[..digits as usize]).map_err(|_| fmt::Error)?;
    write!(f, ".{}", text.trim_end_matches('0'))
}

/// Digits are dropped from the end of the fraction until it ends in a zero, which changes numbers
/// with all eight digits in use. Upstream does the same.
fn write_fixed(f: &mut fmt::Formatter<'_>, number: i64) -> fmt::Result {
    let sign = if number >= 0 { 1i64 } else { -1 };
    let magnitude = number.wrapping_mul(sign);
    let mut fraction = magnitude % ScreenFilter::ONE;
    while fraction % 10 != 0 {
        fraction /= 10;
    }
    write!(f, "{}", sign.wrapping_mul(magnitude / ScreenFilter::ONE))?;
    if fraction == 0 {
        return Ok(());
    }
    write_fraction(f, fraction, ScreenFilter::DIGITS)
}

/// Six digits behind the point, without zeros at the end.
fn write_float(f: &mut fmt::Formatter<'_>, number: f32) -> fmt::Result {
    if number.is_nan() {
        return f.write_str("NaN");
    }
    if number.is_infinite() {
        return f.write_str(if number > 0.0 { "inf" } else { "-inf" });
    }
    const SCALE: u64 = 1_000_000;
    let scaled = (f64::from(number.abs()) * SCALE as f64 + 0.5) as u64;
    if number < 0.0 && scaled != 0 {
        f.write_char('-')?;
    }
    write!(f, "{}", scaled / SCALE)?;
    if scaled.is_multiple_of(SCALE) {
        return Ok(());
    }
    write_fraction(f, (scaled % SCALE) as i64, 6)
}

/// Writes the file that the first stage writes.
#[doc(alias = "saveLumaIniConfigToStr")]
pub fn write(out: &mut impl Write, config: &Config, build: Build) -> fmt::Result {
    let fixed = |filter: &ScreenFilter| {
        (
            filter.gamma.map(Value::Fixed),
            filter.contrast.map(Value::Fixed),
        )
    };
    fill(
        out,
        config,
        build,
        fixed(&config.top_filter),
        fixed(&config.bottom_filter),
    )
}

/// Writes the file that Rosalina writes. It formats gamma and contrast from floating-point numbers
/// and takes everything else from `config`.
#[doc(alias = "LumaConfig_SaveLumaIniConfigToStr")]
pub fn write_with_float_filters(
    out: &mut impl Write,
    config: &Config,
    build: Build,
    top: &FloatFilter,
    bottom: &FloatFilter,
) -> fmt::Result {
    let float = |filter: &FloatFilter| {
        (
            filter.gamma.map(Value::Float),
            filter.contrast.map(Value::Float),
        )
    };
    fill(out, config, build, float(top), float(bottom))
}

type Channels = ([Value<'static>; 3], [Value<'static>; 3]);

fn fill(
    out: &mut impl Write,
    config: &Config,
    build: Build,
    (top_gamma, top_contrast): Channels,
    (bottom_gamma, bottom_contrast): Channels,
) -> fmt::Result {
    use Value::{Number, Text};

    let flag = |option: Options| Number(i64::from(config.options.contains(option)));
    let multi = |option| config.multi_options.get(option);
    let choice = |option, words: &[&'static str]| {
        Text(words.get(multi(option) as usize).copied().unwrap_or("off"))
    };

    let values = [
        Value::Build(build),
        // The template has a second place for the commit, which `Build` already holds.
        Text(""),
        Number(FORMAT_VERSION_MAJOR.into()),
        Number(FORMAT_VERSION_MINOR.into()),
        flag(Options::AUTOBOOT_EMUNAND),
        flag(Options::EXTERNAL_FIRMWARE_AND_MODULES),
        flag(Options::GAME_PATCHING),
        flag(Options::REDIRECT_APP_THREADS),
        flag(Options::PATCH_VERSION_STRING),
        flag(Options::SHOW_GBA_BOOT_SCREEN),
        Number(1 + i64::from(multi(MultiOption::DefaultEmunand))),
        Number(4 - i64::from(multi(MultiOption::Brightness))),
        choice(
            MultiOption::Splash,
            &["off", "before payloads", "after payloads"],
        ),
        Number(config.splash_duration.into()),
        Number([0, 4, 6, 8][multi(MultiOption::Pin) as usize]),
        choice(MultiOption::NewCpu, &["off", "clock", "l2", "clock+l2"]),
        choice(MultiOption::AutobootMode, &["off", "3ds", "dsi"]),
        Value::Title(config.homebrew_title),
        Value::Combo(config.menu_combo),
        Number(i64::from(config.plugin_loader_flags & 1)),
        Number(config.time_zone_offset.into()),
        Number(config.top_filter.temperature.into()),
        Number(config.bottom_filter.temperature.into()),
        top_gamma[0],
        top_gamma[1],
        top_gamma[2],
        bottom_gamma[0],
        bottom_gamma[1],
        bottom_gamma[2],
        top_contrast[0],
        top_contrast[1],
        top_contrast[2],
        bottom_contrast[0],
        bottom_contrast[1],
        bottom_contrast[2],
        Number(config.top_filter.invert.into()),
        Number(config.bottom_filter.invert.into()),
        Value::Title(config.twl_autoboot_title),
        Number(config.autoboot_memory_type.into()),
        Number(config.autoboot_uses_ns.into()),
        flag(Options::PATCH_UNITINFO),
        flag(Options::DSI_EXTERNAL_FILTER),
        flag(Options::DISABLE_ARM11_EXCEPTION_HANDLERS),
        flag(Options::SAFE_FIRM_ROSALINA),
    ];

    let mut values = values.iter();
    let mut pieces = TEMPLATE.split('%');
    out.write_str(pieces.next().unwrap_or_default())?;
    while let Some(piece) = pieces.next() {
        if piece.is_empty() {
            out.write_char('%')?;
            out.write_str(pieces.next().unwrap_or_default())?;
            continue;
        }
        let conversion = ["s", "d", "u", "016llx"]
            .into_iter()
            .find(|conversion| piece.starts_with(conversion))
            .ok_or(fmt::Error)?;
        write!(out, "{}", values.next().ok_or(fmt::Error)?)?;
        out.write_str(&piece[conversion.len()..])?;
    }
    Ok(())
}
