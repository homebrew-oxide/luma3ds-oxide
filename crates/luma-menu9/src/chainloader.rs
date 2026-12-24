// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Chooses a payload from the `payloads` folder.

use luma_screen9::{Panel, SPACING_Y, Screen, Screens, color};

use crate::{Buttons, Error, Files, Input, Result};

const FOLDER: &str = "payloads";
const EXTENSION: &str = ".firm";
/// Payloads that the menu lists. Others are not shown.
const MAX_LISTED: usize = 20;
/// Longest name in the list, without the extension.
const MAX_LISTED_NAME: usize = 47;
/// Bytes of the longest path: `sdmc:/luma/payloads/` or `nand:/rw/luma/payloads/`, a long name and
/// a zero.
pub(crate) const PATH_SIZE: usize = 24 + 255;

/// A path with a zero behind it.
#[derive(Clone, Copy)]
pub struct Path {
    bytes: [u8; PATH_SIZE],
    length: usize,
}

impl Path {
    fn new(parts: &[&str]) -> Self {
        let mut path = Self {
            bytes: [0; PATH_SIZE],
            length: 0,
        };
        for part in parts {
            let free = &mut path.bytes[path.length..PATH_SIZE - 1];
            let length = part.len().min(free.len());
            free[..length].copy_from_slice(&part.as_bytes()[..length]);
            path.length += length;
        }
        path
    }

    pub fn as_str(&self) -> &str {
        // Paths are made of whole strings, and names of FatFs are shorter than the buffer.
        str::from_utf8(&self.bytes[..self.length]).unwrap_or_default()
    }

    /// The bytes and the zero.
    pub fn as_bytes_with_nul(&self) -> &[u8] {
        &self.bytes[..=self.length]
    }
}

impl core::fmt::Debug for Path {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.as_str().fmt(f)
    }
}

/// Loads a payload to the address where firmware waits for its start.
pub trait Payloads {
    /// Reads the file and checks it. `None` if it is no valid FIRM of more than 0x200 bytes. The
    /// flag is bit 0 of the byte at 0x10, which asks for screens that are on.
    #[doc(alias = "checkFirm")]
    fn load(&mut self, path: &str) -> Option<bool>;
}

/// A loaded payload that only has to start.
#[derive(Clone, Copy, Debug)]
pub struct Launch {
    /// First argument of the payload: its path with the drive.
    pub path: Path,
    /// The screens are on, and the second argument of the payload tells where the images are.
    pub with_screens: bool,
}

/// The file that starts when `buttons` are down, without the folder.
fn pattern(buttons: Buttons) -> &'static str {
    [
        (Buttons::LEFT, "left_*.firm"),
        (Buttons::RIGHT, "right_*.firm"),
        (Buttons::UP, "up_*.firm"),
        (Buttons::DOWN, "down_*.firm"),
        (Buttons::START, "start_*.firm"),
        (Buttons::B, "b_*.firm"),
        (Buttons::X, "x_*.firm"),
        (Buttons::Y, "y_*.firm"),
        (Buttons::R, "r_*.firm"),
        (Buttons::A, "a_*.firm"),
    ]
    .into_iter()
    .find(|&(button, _)| buttons.contains(button))
    .map_or("select_*.firm", |(_, pattern)| pattern)
}

#[derive(Clone, Copy)]
struct Name {
    bytes: [u8; MAX_LISTED_NAME],
    length: usize,
}

impl Name {
    fn as_str(&self) -> &str {
        str::from_utf8(&self.bytes[..self.length]).unwrap_or_default()
    }
}

struct List {
    names: [Name; MAX_LISTED],
    count: usize,
}

impl List {
    /// Returns whether there is room for more.
    fn add(&mut self, file: &str) -> bool {
        if !file.starts_with('.')
            && (6..=MAX_LISTED_NAME + EXTENSION.len()).contains(&file.len())
            && let Some(name) = file.strip_suffix(EXTENSION)
        {
            let entry = &mut self.names[self.count];
            entry.length = name.len();
            entry.bytes[..name.len()].copy_from_slice(name.as_bytes());
            self.count += 1;
        }
        self.count < MAX_LISTED
    }
}

fn draw_name(screens: &mut Screens<impl Panel>, list: &List, index: usize, color: u32) {
    let y = 10 + (3 + index as u32) * SPACING_Y;
    let name = list.names[index].as_str();
    screens.draw_string(Screen::Top, 10, y, color, name.as_bytes());
}

/// The menu of all payloads. `None` if there is none or START was pressed. The flag says whether
/// the menu was on the screen, which it is not for a single payload.
#[doc(alias = "payloadMenu")]
fn menu<S: Files + Input>(
    screens: &mut Screens<impl Panel>,
    system: &mut S,
) -> Result<Option<(Path, bool)>> {
    let empty = Name {
        bytes: [0; MAX_LISTED_NAME],
        length: 0,
    };
    let mut list = List {
        names: [empty; MAX_LISTED],
        count: 0,
    };
    if !system.for_each(FOLDER, &mut |file| list.add(file)) || list.count == 0 {
        return Ok(None);
    }

    let mut pressed = Buttons::empty();
    let mut selected = 0usize;
    let shown = list.count != 1;
    if shown {
        screens.init();
        let title = b"Luma3DS chainloader";
        screens.draw_string(Screen::Top, 10, 10, color::TITLE, title);
        let help = b"Press A to select, START to quit";
        screens.draw_string(Screen::Top, 10, 10 + SPACING_Y, color::TITLE, help);
        for index in 0..list.count {
            let color = if index == 0 { color::RED } else { color::WHITE };
            draw_name(screens, &list, index, color);
        }

        while pressed != Buttons::A && pressed != Buttons::START {
            loop {
                pressed = system.wait_in_menu()? & Buttons::MENU;
                if !pressed.is_empty() {
                    break;
                }
            }
            let old = selected;
            selected = match pressed {
                Buttons::UP => selected.checked_sub(1).unwrap_or(list.count - 1),
                Buttons::DOWN => (selected + 1) % list.count,
                Buttons::LEFT => 0,
                Buttons::RIGHT => list.count - 1,
                _ => continue,
            };
            if old != selected {
                draw_name(screens, &list, old, color::WHITE);
                draw_name(screens, &list, selected, color::RED);
            }
        }
    }

    if pressed == Buttons::START {
        while system.pressed().intersects(Buttons::MENU) {}
        screens.panel().wait(2000);
        return Ok(None);
    }
    let name = list.names[selected].as_str();
    Ok(Some((Path::new(&[FOLDER, "/", name, EXTENSION]), shown)))
}

/// The payload that belongs to the buttons.
#[doc(alias = "findPayload")]
fn find(files: &mut impl Files, buttons: Buttons) -> Option<Path> {
    let mut path = None;
    files.find(FOLDER, pattern(buttons), &mut |name| {
        path = Some(Path::new(&[FOLDER, "/", name]));
    });
    path
}

/// Loads the payload of `buttons`, or the one that is chosen in the menu if there are none.
///
/// `sd` says whether Luma3DS runs from the SD card. `None` goes on with the start.
#[doc(alias = "loadHomebrewFirm")]
pub fn choose<S: Files + Input + Payloads>(
    screens: &mut Screens<impl Panel>,
    system: &mut S,
    buttons: Buttons,
    sd: bool,
) -> Result<Option<Launch>> {
    let (path, shown) = if buttons.is_empty() {
        match menu(screens, system)? {
            Some(chosen) => chosen,
            None => return Ok(None),
        }
    } else {
        match find(system, buttons) {
            Some(path) => (path, false),
            None => return Ok(None),
        }
    };

    let with_screens = system.load(path.as_str()).ok_or(Error::InvalidPayload)?;
    let folder = if sd { "sdmc:/luma/" } else { "nand:/rw/luma/" };
    if !shown && with_screens {
        screens.init();
    }
    Ok(Some(Launch {
        path: Path::new(&[folder, path.as_str()]),
        with_screens,
    }))
}
