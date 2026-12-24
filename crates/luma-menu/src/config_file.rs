// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Writes the settings to `config.ini`.

use core::fmt::{self, Write};

use ctru_sys::Result;
use luma_abi::svc::SystemInfo;
use luma_config::{BootOptions, Config, FILE_NAME, MultiOptions, Options};

use crate::canvas::Color;
use crate::files::LumaFile;
use crate::menu::Item;
use crate::overlay::Overlay;
use crate::{filters, homebrew, settings, status, system};

pub const SAVE_ITEM: Item = Item::run("Save settings", |overlay| show_result(overlay, save()));

#[doc(alias = "RosalinaMenu_SaveSettings")]
fn show_result(overlay: &Overlay, result: Result) {
    overlay.show(|canvas| {
        canvas.print(10, 10, Color::TITLE, "Save settings");
        match result {
            Ok(()) => canvas.print(10, 30, Color::WHITE, "Operation succeeded."),
            Err(code) => {
                let text = format_args!("Operation failed (0x{:08x}).", code.0);
                canvas.print(10, 30, Color::WHITE, text)
            }
        };
    });
}

#[doc(alias("LumaConfig_SaveSettings", "CfgData"))]
pub(crate) fn save() -> Result {
    let info = |parameter| system::info(parameter);
    let [(top_filter, top), (bottom_filter, bottom)] = filters::saved();
    let config = Config {
        options: Options::from_bits_retain(info(SystemInfo::OPTIONS) as u32),
        multi_options: MultiOptions(info(SystemInfo::MULTI_OPTIONS) as u32),
        boot_options: BootOptions(info(SystemInfo::BOOT_OPTIONS) as u32),
        splash_duration: info(SystemInfo::SPLASH_DURATION) as u32,
        homebrew_title: homebrew::selected_title(),
        menu_combo: settings::menu_combo(),
        plugin_loader_flags: settings::plugin_loader_enabled().into(),
        time_zone_offset: settings::time_zone_offset(),
        top_filter,
        bottom_filter,
        twl_autoboot_title: info(SystemInfo::TWL_AUTOBOOT_TITLE) as u64,
        autoboot_memory_type: info(SystemInfo::AUTOBOOT_MEMORY_TYPE) as u8,
        autoboot_uses_ns: u8::from(info(SystemInfo::AUTOBOOT_USES_NS) != 0),
        ..Config::default()
    };
    let build = status::build();
    write_file(|out| luma_ini::write_with_float_filters(out, &config, build, &top, &bottom))
}

/// `write` runs twice, because the size of the file comes before its content.
fn write_file(write: impl Fn(&mut Output<'_>) -> fmt::Result) -> Result {
    let mut size = 0;
    Output::collect(&write, &mut |bytes| {
        size += bytes.len() as u64;
        Ok(())
    })?;
    let mut file = LumaFile::create(format_args!("/luma/{FILE_NAME}"))?;
    file.set_size(size)?;
    Output::collect(&write, &mut |bytes| file.write(bytes))
}

/// Text on its way to the file. The whole file is too large for the stack of the menu.
struct Output<'a> {
    buffer: [u8; 0x400],
    length: usize,
    sink: &'a mut dyn FnMut(&[u8]) -> Result,
    /// Of the first call of `sink` that failed.
    result: Result,
}

impl Output<'_> {
    fn collect(
        write: impl Fn(&mut Output<'_>) -> fmt::Result,
        sink: &mut dyn FnMut(&[u8]) -> Result,
    ) -> Result {
        let mut output = Output {
            buffer: [0; 0x400],
            length: 0,
            sink,
            result: Ok(()),
        };
        // An error can only come from `write_str`, which keeps it.
        let _ = write(&mut output).and_then(|()| output.flush());
        output.result
    }

    fn flush(&mut self) -> fmt::Result {
        self.result = (self.sink)(&self.buffer[..self.length]);
        self.length = 0;
        self.result.map_err(|_| fmt::Error)
    }
}

impl Write for Output<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let mut bytes = text.as_bytes();
        while !bytes.is_empty() {
            if self.length == self.buffer.len() {
                self.flush()?;
            }
            let room = &mut self.buffer[self.length..];
            let count = bytes.len().min(room.len());
            room[..count].copy_from_slice(&bytes[..count]);
            self.length += count;
            bytes = &bytes[count..];
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use ctru_sys::ResultCode;

    use super::*;
    use crate::testing::assert_page;

    #[test]
    fn pages_look_like_the_original() {
        assert_page("saved", |overlay| show_result(overlay, Ok(())));
        let code = ResultCode(0xC860_44E6_u32 as i32);
        assert_page("not_saved", |overlay| show_result(overlay, Err(code)));
    }

    #[test]
    fn writes_large_texts_in_parts() {
        let write = |out: &mut Output<'_>| (0..1000).try_for_each(|n| write!(out, "{n},"));
        let (mut text, mut parts) = (Vec::new(), Vec::new());
        let result = Output::collect(write, &mut |bytes| {
            text.extend_from_slice(bytes);
            parts.push(bytes.len());
            Ok(())
        });
        let expected: Vec<_> = (0..1000)
            .flat_map(|n| std::format!("{n},").into_bytes())
            .collect();
        assert_eq!(result, Ok(()));
        assert_eq!(text, expected);
        assert_eq!(parts, [1024, 1024, 1024, 818]);
    }

    #[test]
    fn stops_at_the_first_error() {
        let mut calls = 0;
        let write = |out: &mut Output<'_>| (0..1000).try_for_each(|n| write!(out, "{n},"));
        let result = Output::collect(write, &mut |_| {
            calls += 1;
            Err(ResultCode(-5))
        });
        assert_eq!((result, calls), (Err(ResultCode(-5)), 1));
    }
}
