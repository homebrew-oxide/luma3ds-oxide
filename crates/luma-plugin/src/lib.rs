// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Loads and runs 3GX plugins, which are programs that run inside of a game.
//!
//! The loader asks for the plugin of each game that it starts, see [`SERVICE`]. The plugin gets its
//! own memory in the game and runs before it. While the HOME menu is open on an Old 3DS, this
//! memory goes to a file.
//!
//! # Differences from the original
//!
//! Plugins and programs see the same as before, with these exceptions for cases in which the
//! original reads or writes memory that has nothing to do with them:
//!
//! - Command 10 gives out an empty path as long as there was no plugin. The original crashes.
//! - Texts and lists of a command end with the last page that the program passes along.
//! - Items of a menu show up to 55 characters.
//! - Commands 12 and 13 fail for functions that are not at an aligned address in the main memory.
//! - Paths in the file for persistent parameters end after 255 bytes.
//! - Names of plugin files with more than 100 bytes are cut without what lies behind them in
//!   memory. Neither finds the file.
//! - If the last game is not cleaned up yet when the next one starts, this happens before.
//! - After a problem that needs a restart of the console, nothing goes on until then.
#![no_std]
#![deny(unsafe_code)]

mod block;
mod buffer;
mod code;
mod commands;
mod events;
pub mod format;
mod loader;
mod memory_mode;
pub mod parameters;
mod screens;

use core::ffi::CStr;

use ctru_services::fs::OpenFlags;
use ctru_services::srv::PublishFlags;
use ctru_sys::svc;
use luma_menu::menu::Item;
use luma_menu::{settings, system, tasks};
use luma_module::services::{Name, Service};

pub use commands::handle_request;
use events::{Change, Event, GameState, channel};
use loader::{LOADER, open};
use parameters::LoadParameters;

/// The kernel extension sends this when a game with a plugin ends, or when the HOME menu opens or
/// closes. See [`handle_event`].
pub const EVENT: u32 = 0x1001;
/// The kernel extension waits for this before it goes on.
const EVENT_HANDLED: u32 = 0x1002;

#[doc(alias = "PluginLoader__MenuCallback")]
pub const ITEM: Item = Item::run_with_state(
    |f| {
        let state = if settings::plugin_loader_enabled() {
            "Enabled"
        } else {
            "Disabled"
        };
        write!(f, "Plugin Loader: [{state}]")
    },
    |_| {
        settings::set_plugin_loader_enabled(!settings::plugin_loader_enabled());
        settings::request_save();
    },
);

/// Port for the loader and for programs. Its requests go to [`handle_request`].
pub const SERVICE: Service = Service {
    name: Name::Port(c"plg:ldr"),
    max_sessions: 1,
};

/// Keeps parameters that count for more than one start.
const PARAMETER_FILE: &CStr = c"/luma/plugins/user_param.bin";

/// Prepares everything. Runs once, before all other functions.
#[doc(alias = "PluginLoader__Init")]
#[inline(never)]
pub fn start() {
    events::start();
    let mut loader = LOADER.lock();
    loader.reset_swap();
    loader.functions.reset_load();
    loader.uses_parameters = read_parameters(&mut loader.parameters);
}

/// Returns whether there are any.
fn read_parameters(parameters: &mut LoadParameters) -> bool {
    let Ok(mut file) = open(PARAMETER_FILE, OpenFlags::READ) else {
        return false;
    };
    let mut magic = 0;
    let mut read = |data: &mut [u8]| file.read(data).is_ok_and(|count| count == data.len());
    let is_complete = read(bytemuck::bytes_of_mut(&mut magic))
        && magic == LoadParameters::MAGIC
        && read(bytemuck::bytes_of_mut(parameters));
    parameters.path.terminate();
    is_complete
}

/// Tells a running plugin about the shell of the console.
pub fn notify_shell(is_closed: bool) {
    if channel().game_state() == GameState::RUNNING {
        let event = if is_closed {
            Event::SleepEntry
        } else {
            Event::SleepExit
        };
        LOADER.lock().notify(event);
    }
}

/// Reacts to [`EVENT`].
#[doc(alias = "PluginLoader__HandleKernelEvent")]
#[inline(never)]
pub fn handle_event() {
    let channel = channel();
    if channel.game_state() != GameState::EXITING {
        match channel.change() {
            Some(Change::Exit) => {
                channel.set_game_state(GameState::EXITING);
                let mut loader = LOADER.lock();
                if !loader.is_swapped {
                    loader.announce(Event::AboutToExit);
                }
                loader.is_exiting = true;
                drop(loader);
                tasks::run(clean_up);
            }
            Some(Change::HomeMenu) => LOADER.lock().switch_home_menu(),
            None => {}
        }
    }
    let _ = system::get()
        .srv
        .publish(EVENT_HANDLED, PublishFlags::empty());
}

/// Waits up to 2.5 seconds for the end of the game and takes back the memory of the plugin.
#[doc(alias = "WaitForProcessTerminated")]
fn clean_up() {
    for _ in 0..50 {
        let loader = LOADER.lock();
        // The next game may have started already.
        let is_over = !loader.is_exiting
            || loader
                .target
                .as_ref()
                .is_none_or(|target| svc::wait_synchronization(target.raw(), 0).0 == 0);
        drop(loader);
        if is_over {
            break;
        }
        svc::sleep_thread(50_000_000);
    }
    let mut loader = LOADER.lock();
    if loader.is_exiting {
        loader.clean_up();
    }
}
