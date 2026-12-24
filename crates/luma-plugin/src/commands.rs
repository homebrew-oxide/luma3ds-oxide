// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The commands of `plg:ldr`.

use core::{iter, mem};

use ctru_ipc::descriptor::{Header, Rights, mapped_buffer, shared_handles};
use ctru_services::fs::{ArchiveId, OpenFlags, Path, WriteFlags};
use ctru_sys::result::description;
use ctru_sys::{Result, ResultCode, svc};
use luma_menu::display::TOP;
use luma_menu::{settings, system, tasks};

use crate::PARAMETER_FILE;
use crate::buffer::{Buffer, physical_words};
use crate::code::Function;
use crate::events::{Event, GameState, channel};
use crate::format::{Failure, Message, invalid};
use crate::loader::{LOADER, Loader, open};
use crate::memory_mode;
use crate::parameters::{LoadParameters, MemoryStrategy};
use crate::screens::{self, PluginMenu};

/// 1.0.3, in the form of system versions.
#[doc(alias = "PLGLDR_VERSION")]
const VERSION: u32 = 1 << 24 | 3 << 8;

const UNKNOWN_COMMAND: ResultCode = ResultCode(0xD900_182F_u32 as i32);
const WRONG_HEADER: ResultCode = ResultCode(0xD900_1830_u32 as i32);

/// Bytes that a program gets of a path.
const PATH_SIZE: usize = 255;

/// The headers that the commands need to have, from 1 on.
const HEADERS: [Header; 14] = [
    Header::new(1, 2, 0),
    Header::new(2, 0, 0),
    Header::new(3, 1, 0),
    Header::new(4, 2, 4),
    Header::new(5, 1, 8),
    Header::new(6, 0, 4),
    Header::new(7, 1, 4),
    Header::new(8, 0, 0),
    Header::new(9, 0, 0),
    Header::new(10, 0, 2),
    Header::new(11, 1, 0),
    Header::new(12, 2, 4),
    Header::new(13, 1, 2),
    Header::new(14, 0, 0),
];

/// Handles a command for [`SERVICE`](crate::SERVICE). The reply takes its place.
///
/// The stack of the thread has only 4 KiB, and each request to a service needs a third of them. So
/// no command may add to what the others use.
#[doc(alias = "PluginLoader__HandleCommands")]
#[inline(never)]
pub fn handle_request(words: &mut [u32; 64]) {
    let id = (words[0] >> 16) as usize;
    match id.checked_sub(1).and_then(|index| HEADERS.get(index)) {
        Some(header) if header.0 == words[0] => handle(id as u16, words),
        Some(_) => reply(words, 0, [WRONG_HEADER.0 as u32]),
        None => reply(words, 0, [UNKNOWN_COMMAND.0 as u32]),
    }

    let mut loader = LOADER.lock();
    let Failure { code, message } = mem::replace(&mut loader.error, Failure::NONE);
    match message {
        Message::None => {}
        Message::Text(text) => screens::show_error(&text, code),
        Message::WrongGame => screens::show_error(&loader.names, code),
    }
}

fn reply<const N: usize>(words: &mut [u32; 64], id: u16, values: [u32; N]) {
    words[0] = Header::new(id, N as u32, 0).0;
    words[1..=N].copy_from_slice(&values);
}

/// A reply with one descriptor and its value.
fn reply_with(words: &mut [u32; 64], id: u16, descriptor: u32, value: u32) {
    words[0] = Header::new(id, 1, 2).0;
    words[1..4].copy_from_slice(&[0, descriptor, value]);
}

fn code_of(result: Result) -> u32 {
    result.err().map_or(0, |code| code.0 as u32)
}

fn handle(id: u16, words: &mut [u32; 64]) {
    let arguments = [words[1], words[2]];
    let buffer = |index| Buffer::new(words, index);
    match id {
        1 => load(arguments[0], arguments[1] != 0),
        2 => return reply(words, id, [0, settings::plugin_loader_enabled().into()]),
        3 => {
            if arguments[0] != settings::plugin_loader_enabled().into() {
                settings::set_plugin_loader_enabled(arguments[0] != 0);
                settings::request_save();
            }
        }
        4 => {
            let result = choose_plugin(arguments, buffer(3), buffer(5));
            return reply(words, id, [code_of(result)]);
        }
        5 => {
            let [count, _] = arguments;
            let states = words[3];
            let menu = PluginMenu {
                count,
                states: buffer(2),
                title: buffer(4),
                items: buffer(6),
                hints: buffer(8),
            };
            menu.show();
            let descriptor = mapped_buffer(count as usize, Rights::READ | Rights::WRITE);
            return reply_with(words, id, descriptor, states);
        }
        6 => screens::show_message(&buffer(1), &buffer(3), None),
        7 => {
            let code = ResultCode(arguments[0] as i32);
            screens::show_message(&buffer(2), &buffer(4), Some(code));
        }
        8 => return reply(words, id, [0, VERSION]),
        9 => return reply_with(words, id, shared_handles(1), channel().arbiter().0),
        10 => {
            let target = buffer(1);
            let loader = LOADER.lock();
            let path = loader.plugin_path().to_bytes().iter().copied();
            let path = path.chain(iter::repeat(0)).take(PATH_SIZE);
            (0..)
                .zip(path)
                .for_each(|(offset, byte)| target.write(offset, byte));
            let descriptor = mapped_buffer(PATH_SIZE, Rights::READ | Rights::WRITE);
            return reply_with(words, id, descriptor, words[2]);
        }
        11 => system::block_menu(arguments[0]),
        12 => {
            let loader = &mut *LOADER.lock();
            let result = set_swap_functions(loader, arguments, buffer(3), buffer(5));
            return reply(words, id, [code_of(result)]);
        }
        13 => {
            let loader = &mut *LOADER.lock();
            let result = set_load_function(loader, arguments[0], buffer(2).words());
            return reply(words, id, [code_of(result)]);
        }
        _ => {
            forget_parameters();
            // The original has the header of its last request to the file system here. Without
            // its size, programs would not get the result.
            words[..2].copy_from_slice(&[Header::new(0x80E, 1, 0).0, 0]);
            return;
        }
    }
    reply(words, id, [0]);
}

/// Loads the plugin of a game that starts right after this command.
#[inline(never)]
fn load(process_id: u32, is_homebrew: bool) {
    let mut loader = LOADER.lock();
    if loader.is_exiting {
        // The game before ended, but the task that waits for that has not seen it yet.
        loader.clean_up();
    }
    channel().notify(Event::Ok);
    if loader.uses_parameters && loader.parameters.memory_strategy == MemoryStrategy::LARGER_MODE {
        // Later, because the loader waits for the reply to this command.
        drop(loader);
        tasks::run(memory_mode::restore);
        loader = LOADER.lock();
    }
    let has_flash = !loader.uses_parameters || loader.parameters.no_flash == 0;
    if let Ok(process) = svc::open_process(process_id)
        && settings::plugin_loader_enabled()
        && loader.load(process.raw(), is_homebrew)
    {
        loader.target = Some(process);
        if has_flash {
            flash();
        }
        channel().set_game_state(GameState::RUNNING);
    }
}

/// Shows that there is a plugin.
fn flash() {
    for _ in 0..64 {
        TOP.fill_color.write(0x01FF_9933);
        svc::sleep_thread(5_000_000);
    }
    TOP.fill_color.write(0);
}

/// Has the next game start with this plugin.
#[inline(never)]
fn choose_plugin([flags, title]: [u32; 2], path: Buffer, config: Buffer) -> Result {
    let loader = &mut *LOADER.lock();
    loader.uses_parameters = true;
    let parameters = &mut loader.parameters;
    parameters.set_flags(flags);
    parameters.title = title;
    parameters.path.set(path.bytes());
    parameters.config = config.words();
    if parameters.persistent != 0 {
        save(parameters);
    }
    if parameters.memory_strategy == MemoryStrategy::LARGER_MODE {
        memory_mode::enlarge()
    } else {
        Ok(())
    }
}

/// Without the file, the parameters count until the console restarts.
fn save(parameters: &LoadParameters) {
    let flags = OpenFlags::CREATE | OpenFlags::READ | OpenFlags::WRITE;
    if let Ok(mut file) = open(PARAMETER_FILE, flags) {
        let _ = file.write_with(&LoadParameters::MAGIC.to_le_bytes(), WriteFlags::empty());
        let _ = file.write_with(bytemuck::bytes_of(parameters), WriteFlags::empty());
    }
}

#[inline(never)]
fn forget_parameters() {
    let mut loader = LOADER.lock();
    loader.uses_parameters = false;
    loader.parameters = LoadParameters::EMPTY;

    let fs = &system::get().fs;
    // There may be none.
    let _ = fs
        .open_archive(ArchiveId::SDMC, Path::EMPTY)
        .and_then(|sd_card| fs.delete_file(sd_card.raw(), Path::ascii(PARAMETER_FILE)));
}

const NO_FUNCTION: ResultCode = invalid(description::INVALID_ADDRESS);
const FUNCTION_TOO_LARGE: ResultCode = invalid(description::TOO_LARGE);

/// `functions` are the physical addresses of the ones that save and load.
#[inline(never)]
fn set_swap_functions(
    loader: &mut Loader,
    functions: [u32; 2],
    arguments: Buffer,
    path: Buffer,
) -> Result {
    loader.reset_swap();
    let is_new_3ds = system::get().is_new_3ds;
    let [Some(save), Some(load)] = functions.map(|address| physical_words(address, is_new_3ds))
    else {
        return Err(NO_FUNCTION);
    };
    let result = Function::SwapSave
        .set(save)
        .and_then(|()| Function::SwapLoad.set(load));
    if result.is_err() {
        loader.reset_swap();
        return Err(FUNCTION_TOO_LARGE);
    }
    loader.functions.swap_arguments = arguments.words();
    loader.functions.has_swap = true;
    loader.swap_path.set(path.bytes());
    Ok(())
}

#[inline(never)]
fn set_load_function(loader: &mut Loader, function: u32, arguments: [u32; 4]) -> Result {
    loader.functions.reset_load();
    let is_new_3ds = system::get().is_new_3ds;
    let code = physical_words(function, is_new_3ds).ok_or(NO_FUNCTION)?;
    if loader.functions.set_load(code, arguments).is_err() {
        loader.functions.reset_load();
        return Err(FUNCTION_TOO_LARGE);
    }
    Ok(())
}
