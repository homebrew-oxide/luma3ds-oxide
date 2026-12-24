// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH
//! The menu entry, and the cheats of the running title.

use core::fmt;

use ctru_services::fs::{ArchiveId, OpenFlags};
use ctru_services::hid::Keys;
use ctru_sys::svc::{self, DebugFlags, MemoryState};
use ctru_sys::sync::Mutex;
use ctru_sys::{Handle, ResultCode};
use luma_menu::canvas::{Canvas, Color, SPACING_Y};
use luma_menu::files::LumaFile;
use luma_menu::list::{PAGE, Position};
use luma_menu::menu::Item;
use luma_menu::overlay::Overlay;
use luma_menu::{input, system};

use crate::engine::{Game, Random};
use crate::list::{Cheat, CheatList};

pub const ITEM: Item = Item::run("Cheats...", show);

struct State {
    list: CheatList,
    /// The title that the list belongs to.
    #[doc(alias = "cheatTitleInfo")]
    title: u64,
    #[doc(alias = "cheatRngState")]
    random: Random,
}

static STATE: Mutex<State> = Mutex::new(State {
    list: CheatList::new(),
    title: 0,
    random: Random::new(0),
});

/// Sets the start of the random numbers.
#[doc(alias = "Cheat_SeedRng")]
pub fn seed(seed: u64) {
    STATE.lock().random = Random::new(seed);
}

/// Runs the enabled cheats once. Forgets all of them when the title has ended.
#[doc(alias = "Cheat_ApplyCheats")]
pub fn apply() {
    let state = &mut *STATE.lock();
    if state.list.is_empty() {
        return;
    }
    let Some(app) = running_app().filter(|app| app.title == state.title) else {
        state.list.clear();
        return;
    };
    for index in 0..state.list.len() {
        if state.list.get(index).is_active {
            // The next round tries it again.
            let _ = state.run(index, app.process);
        }
    }
}

#[derive(Clone, Copy)]
struct App {
    title: u64,
    process: u32,
}

#[doc(alias = "Cheat_GetCurrentProcessAndTitleId")]
fn running_app() -> Option<App> {
    let app = system::get().pm_dbg.current_app_info().ok()?;
    let title = app.program_info.program_id;
    (title != 0).then_some(App {
        title,
        process: app.process_id,
    })
}

struct Failure {
    code: ResultCode,
    reason: &'static str,
}

impl State {
    #[doc(alias = "Cheat_LoadCheatsIntoMemory")]
    fn load(&mut self, title: u64) {
        self.title = title;
        self.list.clear();
        // Always on the SD card, also when the other files are in the NAND.
        let mut load = |path: fmt::Arguments<'_>| {
            let mut file = LumaFile::open_from(ArchiveId::SDMC, path, OpenFlags::READ)?;
            self.list.load(|data| file.read(data))
        };
        let _ = load(format_args!("/luma/titles/{title:016X}/cheats.txt"))
            .or_else(|_| load(format_args!("/cheats/{title:016X}.txt")));
    }

    /// Runs a cheat once and enables it if the process can be reached.
    #[doc(alias = "Cheat_MapMemoryAndApplyCheat")]
    fn run(&mut self, index: usize, process: u32) -> core::result::Result<(), Failure> {
        let failure = |reason| move |code| Failure { code, reason };
        let _process = svc::open_process(process).map_err(failure("Open process failed"))?;
        let debug = svc::debug_active_process(process).map_err(failure("Debug process failed"))?;
        let mut game = Process(debug);
        game.skip_events();
        self.list.run(index, &mut game, &mut self.random);
        self.list.set_active(index, true);
        Ok(())
    }
}

/// The process of the title while Rosalina debugs it. It stands still.
struct Process(Handle);

impl Process {
    /// A debugged process first reports what it consists of.
    #[doc(alias = "Cheat_EatEvents")]
    fn skip_events(&self) {
        const NO_EVENT: ResultCode = ResultCode(0xD840_2009_u32 as i32);

        let flags = DebugFlags::INHIBIT_USER_CPU_EXCEPTION_HANDLERS
            | DebugFlags::SIGNAL_FAULT_EXCEPTION_EVENTS;
        while svc::process_debug_event(self.0.raw()).err() != Some(NO_EVENT) {
            let _ = svc::continue_debug_event(self.0.raw(), flags);
        }
    }

    #[doc(alias = "Cheat_IsValidAddress")]
    fn has(&self, address: u32, size: usize) -> bool {
        svc::query_debug_process_memory(self.0.raw(), address).is_ok_and(|info| {
            let last = info.base_address.wrapping_add(info.size);
            info.state != MemoryState::FREE
                && info.base_address != 0
                && (info.base_address..=last.wrapping_sub(size as u32)).contains(&address)
        })
    }
}

impl Game for Process {
    #[doc(alias("Cheat_Read8", "Cheat_Read16", "Cheat_Read32"))]
    fn read(&mut self, address: u32, data: &mut [u8]) -> bool {
        self.has(address, data.len())
            && svc::read_process_memory(self.0.raw(), address, data).is_ok()
    }

    #[doc(alias("Cheat_Write8", "Cheat_Write16", "Cheat_Write32"))]
    fn write(&mut self, address: u32, data: &[u8]) -> bool {
        self.has(address, data.len())
            && svc::write_process_memory(self.0.raw(), address, data).is_ok()
    }

    fn buttons(&mut self) -> u32 {
        input::buttons()
    }

    fn touch(&mut self) -> (u16, u16) {
        input::touch()
    }
}

#[doc(alias = "RosalinaMenu_Cheats")]
fn show(overlay: &Overlay) {
    let state = &mut *STATE.lock();
    let app = running_app();
    if let Some(app) = app
        && (state.title != app.title || state.list.is_empty())
    {
        state.load(app.title);
    }
    overlay.clear();

    match app {
        Some(app) if !state.list.is_empty() => state.choose(overlay, app.process),
        _ => overlay.show(|canvas| {
            canvas.print(10, 10, Color::TITLE, "Cheats");
            if let Some(App { title, .. }) = app {
                let text = format_args!("No cheats found for title {title:016X}");
                canvas.print(10, 30, Color::WHITE, text);
            } else {
                canvas.print(10, 30, Color::WHITE, "No suitable title found");
            }
        }),
    }
}

impl State {
    fn choose(&mut self, overlay: &Overlay, process: u32) {
        let mut position = Position {
            selected: 0,
            count: self.list.len(),
        };
        let mut drawn_page = 0;
        let mut result = Ok(());
        loop {
            let mut screen = overlay.lock();
            if position.page() != drawn_page || result.is_err() {
                screen.clear();
            }
            match &result {
                Ok(()) => draw_list(&mut screen, &self.list, position),
                Err(Failure { code, reason }) => {
                    let text = format_args!("ERROR: {:08x}", code.0);
                    screen.print(10, 10, Color::TITLE, text);
                    screen.print(10, 30, Color::RED, reason);
                }
            }
            screen.flush();
            drop(screen);
            drawn_page = position.page();

            let pressed = input::wait();
            if pressed.contains(Keys::B) || system::should_close() {
                return;
            }
            if pressed.contains(Keys::A) && result.is_ok() {
                if self.list.get(position.selected).is_active {
                    self.list.set_active(position.selected, false);
                } else {
                    result = self.run(position.selected, process);
                }
            }
            position.press(pressed);
        }
    }
}

fn draw_list(canvas: &mut Canvas, list: &CheatList, position: Position) {
    canvas.print(10, 10, Color::TITLE, "Cheat list");
    let page = list.iter().enumerate().skip(position.page() * PAGE);
    for ((index, cheat), y) in page.take(PAGE).zip((30..).step_by(SPACING_Y as usize)) {
        let Cheat {
            name,
            is_active,
            is_valid,
            has_keys,
            ..
        } = cheat;
        let mut line = [0; 4 + 1 + 38];
        line[..4].copy_from_slice(if is_active { b"(x) " } else { b"( ) " });
        line[4] = if has_keys { b'*' } else { b' ' };
        line[5..5 + name.len()].copy_from_slice(name);
        let color = if is_valid { Color::WHITE } else { Color::RED };
        canvas.print_bytes(30, y, color, &line);
        let is_selected = index == position.selected;
        let mark = if is_selected { b'>' } else { b' ' };
        canvas.character(10, y, Color::TITLE, mark);
    }
}
