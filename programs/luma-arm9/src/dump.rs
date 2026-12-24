// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Shows what an exception handler left and saves it to a file.

use core::fmt::Write;

use luma_abi::crash::DUMP_ADDRESS;
use luma_boot::{Color, Dump, Line, Screen};
use luma_firm::{FIRM_ADDRESS, Memory};
use luma_menu9::{Buttons, Input};
use luma_screen9::{Console, Formatted, SPACING_X, SPACING_Y, Screens, color};
use luma_storage::{Drive, Text};

use crate::failure::Failure;
use crate::system::System;

const QUESTION: [&[u8]; 2] = [
    b"Press A to save the crash dump",
    b"Press any other button to shutdown",
];

/// Goes on if there is no dump. Otherwise the console turns off after this.
#[doc(alias = "detectAndProcessExceptionDumps")]
pub fn process(screens: &mut Screens<Console>, system: &mut System<'_>) -> Result<(), Failure> {
    // SAFETY: nothing is loaded yet, and only the part outside of the video memory stays in use.
    let Memory { firm, .. } = unsafe { Memory::of_console() };
    let memory = &mut firm[(DUMP_ADDRESS - FIRM_ADDRESS) as usize..];
    let Some(dump) = Dump::parse(memory) else {
        return Ok(());
    };
    show(&dump, screens, system)?;
    let size = dump.bytes().len();
    memory[..size].fill(0);
    Err(Failure::PowerOff)
}

fn show(
    dump: &Dump<'_>,
    screens: &mut Screens<Console>,
    system: &mut System<'_>,
) -> Result<(), Failure> {
    use luma_screen9::Screen::Top;

    screens.init();
    let row = dump.describe(&mut |line| draw(screens, line));
    let mut y = 10 + row * SPACING_Y;
    let ask = |screens: &mut Screens<Console>, color| {
        for (line, text) in (1..).zip(QUESTION) {
            screens.draw_string(Top, 10, y + line * SPACING_Y, color, text);
        }
    };
    ask(screens, color::WHITE);
    if system.wait()? != Buttons::A {
        return Ok(());
    }
    ask(screens, color::BLACK);

    let mut path = Text::<64>::new();
    let too_long = "the path has a fixed length";
    write!(path, "dumps/arm{}", dump.processor()).expect(too_long);
    let name = system.storage.dump_name(&path);
    write!(path, "/{}", name.as_str()).expect(too_long);
    if system.storage.write(&path, dump.bytes()).is_ok() {
        let text = b"You can find the dump in the following file:";
        y = screens.draw_string(Top, 10, y + SPACING_Y, color::WHITE, text);
        let drive = match system.storage.main_drive() {
            Some(Drive::SdCard) => "SD",
            _ => "CTRNAND",
        };
        let text = Formatted::new(format_args!("{drive}:/luma/{}", path.as_str()));
        y = screens.draw_string(Top, 10, y + SPACING_Y, color::WHITE, text.as_bytes()) + SPACING_Y;
    } else {
        let text = b"Error writing the dump file";
        y = screens.draw_string(Top, 10, y + SPACING_Y, color::RED, text);
    }
    let text = b"Press any button to shutdown";
    screens.draw_string(Top, 10, y + SPACING_Y, color::WHITE, text);
    system.wait()?;
    Ok(())
}

fn draw(screens: &mut Screens<Console>, line: Line<'_>) {
    let screen = match line.screen {
        Screen::Top => luma_screen9::Screen::Top,
        Screen::Bottom => luma_screen9::Screen::Bottom,
    };
    let color = match line.color {
        Color::White => color::WHITE,
        Color::Red => color::RED,
        Color::Yellow => color::YELLOW,
    };
    let (x, y) = (10 + line.column * SPACING_X, 10 + line.row * SPACING_Y);
    screens.draw_string(screen, x, y, color, Formatted::new(line.text).as_bytes());
}
