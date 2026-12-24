// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Starts the plugin of a game, and moves it out of the way of the HOME menu.

use core::ffi::CStr;
use core::fmt::Display;

use ctru_services::fs::{
    Archive, ArchiveId, Directory, DirectoryEntry, OpenFlags, Path, WriteFlags,
};
use ctru_sys::result::{description, level, module, summary};
use ctru_sys::svc;
use ctru_sys::sync::Mutex;
use ctru_sys::{Handle, Horizon, RawHandle, Result, ResultCode};
use ctru_util::utf::utf16_to_utf8;
use luma_abi::svc::ProcessInfo;
use luma_menu::files::LumaFile;
use luma_menu::memory::ProcessMemory;
use luma_menu::system;
use luma_module::require;

use crate::block::{Block, Layout};
use crate::code::{Function, Functions, game_start};
use crate::events::{Event, GameState, channel};
use crate::format::{FAILED, Failure, Flags, Header, MAGIC, Message, Names, Source, invalid};
use crate::parameters::{LoadParameters, MemoryStrategy, PathText, PluginHeader};
use crate::screens;

#[doc(alias = "g_title")]
pub const TITLE: &str = "Plugin loader";

const DEFAULT_PLUGIN: &CStr = c"/luma/plugins/default.3gx";
const DEFAULT_SWAP_FILE: &CStr = c"/luma/plugins/.swap";

const NO_ENTRY: DirectoryEntry = DirectoryEntry {
    name: [0; 0x106],
    short_name: [0; 10],
    short_ext: [0; 4],
    valid: 0,
    reserved: 0,
    attributes: 0,
    file_size: 0,
};

/// Where the path of the current plugin comes from. Programs that ask for it see later changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PluginPath {
    Unknown,
    Found,
    Default,
    Parameters,
}

/// State of the plugin loader and the plugin that it runs.
#[doc(alias = "PluginLoaderContext")]
pub struct Loader {
    /// The game with the plugin.
    pub target: Option<Handle>,
    /// The game ends, but its plugin is still there.
    pub is_exiting: bool,
    /// The game is gone from the memory while the HOME menu is open.
    #[doc(alias = "pluginIsSwapped")]
    pub is_swapped: bool,
    #[doc(alias = "pluginIsHome")]
    is_in_home_menu: bool,
    /// Shown after the next command.
    pub error: Failure,
    /// For [`Message::WrongGame`].
    #[doc(alias = "errorBuf")]
    pub names: Names,

    #[doc(alias = "useUserLoadParameters")]
    pub uses_parameters: bool,
    #[doc(alias = "userLoadParameters")]
    pub parameters: LoadParameters,
    memory_strategy: MemoryStrategy,

    path: PluginPath,
    #[doc(alias = "g_path")]
    found_path: PathText,
    /// The [default](DEFAULT_SWAP_FILE) one if it is empty.
    #[doc(alias = "g_swapFileName")]
    pub swap_path: PathText,
    #[doc(alias = "g_entries")]
    entries: [DirectoryEntry; 10],

    /// As the plugin got it.
    header: PluginHeader,
    pub functions: Functions,
    #[doc(alias = "swapLoadChecksum")]
    swap_checksum: u32,
    #[doc(alias = "eventsSelfManaged")]
    has_own_events: bool,
    #[doc(alias = "isMemPrivate")]
    is_memory_private: bool,
    #[doc(alias = "g_memBlockSize")]
    memory_size: u32,
    block: Option<Block>,
}

// All zeros, so that it takes no space in the file of the program.
#[doc(alias = "PluginLoaderCtx")]
pub static LOADER: Mutex<Loader> = Mutex::new(Loader {
    target: None,
    is_exiting: false,
    is_swapped: false,
    is_in_home_menu: false,
    error: Failure::NONE,
    names: Names::EMPTY,
    uses_parameters: false,
    parameters: LoadParameters::EMPTY,
    memory_strategy: MemoryStrategy::SWAP,
    path: PluginPath::Unknown,
    found_path: PathText::EMPTY,
    swap_path: PathText::EMPTY,
    entries: [NO_ENTRY; 10],
    header: PluginHeader::EMPTY,
    functions: Functions::new(),
    swap_checksum: 0,
    has_own_events: false,
    is_memory_private: false,
    memory_size: 0,
    block: None,
});

impl Source for LumaFile {
    fn read_at(&mut self, offset: u32, data: &mut [u8]) -> Result<usize> {
        self.seek(offset.into());
        self.read(data)
    }
}

/// Files of the plugin loader are always on the SD card.
pub fn open(path: &CStr, flags: OpenFlags) -> Result<LumaFile> {
    LumaFile::open_path(ArchiveId::SDMC, Path::ascii(path), flags)
}

/// The kernel restarts the console. Nobody can go on without the memory of the plugin.
fn reboot() -> ! {
    const REBOOT: u32 = 7;
    // SAFETY: this kind has no parameters.
    #[allow(unsafe_code)]
    let _ = unsafe { svc::kernel_set_state(REBOOT, [0; 3]) };
    loop {
        svc::sleep_thread(1_000_000_000);
    }
}

fn fail(message: impl Display, code: ResultCode) -> ! {
    screens::show_error(TITLE, message, code);
    reboot()
}

impl Loader {
    /// Changes everything back that a program or a plugin can set for the swap file.
    #[doc(alias = "MemoryBlock__ResetSwapSettings")]
    pub fn reset_swap(&mut self) {
        self.functions.reset_swap();
        self.swap_path = PathText::EMPTY;
    }

    fn open_swap_file(&self, flags: OpenFlags) -> LumaFile {
        let path = match self.swap_path.as_c_str() {
            path if path.is_empty() => DEFAULT_SWAP_FILE,
            path => path,
        };
        open(path, flags).unwrap_or_else(|code| {
            let message = "CRITICAL: Failed to open swap file.\n\nConsole will now reboot.";
            fail(message, code)
        })
    }

    #[doc(alias = "pluginPath")]
    pub fn plugin_path(&self) -> &CStr {
        match self.path {
            PluginPath::Unknown => c"",
            PluginPath::Found => self.found_path.as_c_str(),
            PluginPath::Default => DEFAULT_PLUGIN,
            PluginPath::Parameters => self.parameters.path.as_c_str(),
        }
    }

    /// Puts the plugin for `process` in front of the game. Returns whether there is one.
    #[doc(alias = "TryToLoadPlugin")]
    pub fn load(&mut self, process: RawHandle, is_homebrew: bool) -> bool {
        let title = luma_svc::process_info(process, ProcessInfo::TitleId).unwrap_or(0) as u64;
        self.header = PluginHeader::EMPTY;
        self.header.magic = MAGIC;
        let Ok(mut file) = self.open_plugin(title) else {
            return false;
        };
        let result = self
            .read_plugin(&mut file, process, title as u32, is_homebrew)
            .and_then(|()| self.install(process));
        drop(file);
        if let Err(failure) = result {
            self.error = failure;
            self.free_block();
        }
        result.is_ok()
    }

    /// Opens the plugin that a program chose, the one of the title or the default one.
    #[doc(alias = "OpenPluginFile")]
    #[inline(never)]
    fn open_plugin(&mut self, title: u64) -> Result<LumaFile> {
        if self.uses_parameters && self.parameters.is_for(title as u32) {
            self.uses_parameters = self.parameters.persistent != 0;
            self.memory_strategy = self.parameters.memory_strategy;
            let file = open(self.parameters.path.as_c_str(), OpenFlags::READ)?;
            self.path = PluginPath::Parameters;
            self.header.config = self.parameters.config;
            return Ok(file);
        }
        if self.find_plugin(title).is_ok()
            && let Ok(file) = open(self.found_path.as_c_str(), OpenFlags::READ)
        {
            return Ok(file);
        }
        let file = open(DEFAULT_PLUGIN, OpenFlags::READ)?;
        self.path = PluginPath::Default;
        self.header.is_default_plugin = 1;
        Ok(file)
    }

    #[doc(alias = "FindPluginFile")]
    #[inline(never)]
    fn find_plugin(&mut self, title: u64) -> Result {
        const NOT_FOUND: ResultCode =
            ResultCode::new(level::USAGE, summary::NOTFOUND, module::COMMON, 1018);

        let fs = &system::get().fs;
        self.found_path.set_folder_of(title);
        let sd_card = fs.open_archive(ArchiveId::SDMC, Path::EMPTY)?;
        let folder = open_folder(sd_card.raw(), &self.found_path)?;
        self.found_path.push(b"/");
        loop {
            let count = read_folder(&folder, &mut self.entries)?;
            if count == 0 {
                return Err(NOT_FOUND);
            }
            let entries = self.entries.iter().take(count);
            if let Some((name, length)) = entries.filter_map(plugin_name).next() {
                self.found_path.push(&name[..length]);
                self.path = PluginPath::Found;
                return Ok(());
            }
        }
    }

    #[inline(never)]
    fn read_plugin(
        &mut self,
        file: &mut LumaFile,
        process: RawHandle,
        title: u32,
        is_homebrew: bool,
    ) -> core::result::Result<(), Failure> {
        file.size()
            .map_err(Failure::because("Couldn't get file size"))?;
        let header = Header::read(file)?;
        header.check_platform(is_homebrew)?;

        let flags = header.info.flags;
        self.has_own_events = flags.contains(Flags::EVENTS_SELF_MANAGED);
        self.is_memory_private = flags.contains(Flags::PRIVATE_MEMORY);
        if self.memory_strategy == MemoryStrategy::SWAP && flags.contains(Flags::SWAP_NOT_NEEDED) {
            self.memory_strategy = MemoryStrategy::NONE;
        }

        self.set_memory_size(flags.memory_size())
            .map_err(Failure::because("Couldn't set memblock size."))?;
        self.allocate_block();
        let program_size = header.program.memory_size();
        if program_size > self.memory_size.into() {
            let message = "Plugin is too big for its memory region.";
            return Err(Failure::new(invalid(description::TOO_LARGE), message));
        }
        self.functions.read(file, &header)?;
        header.check_title(file, title).inspect_err(|failure| {
            if failure.message == Message::WrongGame {
                self.names.read(file, &header);
            }
        })?;
        self.read_program(file, &header)?;

        if header.data_offset != 0 {
            self.header.data_file = share_data(file, &header, process)?;
        }
        self.header.version = header.version;
        self.header.program_size = program_size as u32;
        Ok(())
    }

    #[doc(alias = "MemoryBlock__SetSize")]
    fn set_memory_size(&mut self, size: u32) -> Result {
        const ALREADY_INITIALIZED: ResultCode = ResultCode::new(
            level::PERMANENT,
            summary::INVALIDSTATE,
            module::LDR,
            description::ALREADY_INITIALIZED,
        );
        if self.block.is_some() {
            return Err(ALREADY_INITIALIZED);
        }
        self.memory_size = size;
        Ok(())
    }

    /// Restarts the console if there is no memory. Parts of it may be allocated by then.
    #[inline(never)]
    fn allocate_block(&mut self) {
        let from_game =
            system::get().is_new_3ds || self.memory_strategy == MemoryStrategy::LARGER_MODE;
        match Block::allocate(self.memory_size, from_game) {
            Ok(block) => self.block = Some(block),
            Err(code) if from_game => fail("Cannot map plugin memory.", code),
            Err(code) => fail(
                "A console reboot is needed to\nclose extended memory games.\n\nPress [B] to reboot.",
                code,
            ),
        }
    }

    fn free_block(&mut self) {
        if let Some(Err(code)) = self.block.take().map(Block::free) {
            screens::show_error(TITLE, "Couldn't free memblock", code);
        }
    }

    #[doc(alias = "Read_3gx_LoadSegments")]
    fn read_program(
        &mut self,
        file: &mut LumaFile,
        header: &Header,
    ) -> core::result::Result<(), Failure> {
        let block = require(self.block.as_mut().ok_or(()));
        // `read_plugin` has checked the size.
        let program = &mut block.as_mut_slice()[size_of::<PluginHeader>()..];
        let program = &mut program[..header.program.file_size() as usize];
        let result = file.read_at(header.program.code_offset, program);
        if result.is_ok() && !self.functions.has_load {
            let message = "This plugin requires a loading function.";
            return Err(Failure::new(invalid(description::NO_DATA), message));
        }
        let result = result
            .map_err(Failure::because("Couldn't read plugin's code"))
            .and_then(|_| {
                let arguments = &mut self.functions.load_arguments;
                // SAFETY: the user wants this plugin to run.
                #[allow(unsafe_code)]
                let checksum = unsafe { Function::Load.call(program, arguments) };
                if checksum == header.info.checksum {
                    return Ok(());
                }
                let message = "This plugin file is corrupted.";
                Err(Failure::new(invalid(description::INVALID_ADDRESS), message))
            });
        self.functions.reset_load();
        result
    }

    /// Writes the rest of the memory, maps it into the game and has the game start with it.
    #[inline(never)]
    fn install(&mut self, process: RawHandle) -> core::result::Result<(), Failure> {
        const TIMEOUT: i64 = 10_000_000_000;

        let block = require(self.block.as_mut().ok_or(()));
        let layout = block.layout(self.header.program_size);
        self.header.heap_address = layout.heap_address;
        self.header.heap_size = layout.heap_size;
        [self.header.event_address, self.header.reply_address] = channel().addresses();
        self.header.wait_for_reply_timeout = TIMEOUT;
        let memory = block.as_mut_slice();
        memory[..size_of::<PluginHeader>()].copy_from_slice(bytemuck::bytes_of(&self.header));
        memory[layout.program_size as usize..].fill(0);
        self.notify(Event::Ok);

        // The next steps fail as well if these do.
        let _ = luma_svc::unprotect_process(process);
        let _ = luma_svc::signal_on_exit(process);
        self.map_block(process)?;
        // The first time does not reach pages of 64 KiB.
        luma_svc::unprotect_process(process).map_err(|code| Failure {
            code,
            message: Message::None,
        })?;
        hook_game(process).map_err(Failure::because("Couldn't map process"))
    }

    fn map_block(&self, process: RawHandle) -> core::result::Result<(), Failure> {
        let block = require(self.block.as_ref().ok_or(()));
        let layout = Layout::from(&self.header);
        block
            .map_program(process, layout, self.is_memory_private)
            .map_err(Failure::because("Couldn't map exe memory block"))?;
        block
            .map_heap(process, layout, self.is_memory_private)
            .map_err(Failure::because("Couldn't map heap memory block"))
    }

    pub fn notify(&self, event: Event) {
        if !self.has_own_events {
            channel().notify(event);
        }
    }

    /// Announces `event` and waits until the plugin is ready for it.
    pub fn announce(&self, event: Event) {
        self.notify(event);
        if let Some(block) = &self.block
            && !self.has_own_events
        {
            channel().wait_for_reply(block.reply_timeout());
        }
    }

    /// The HOME menu opens or closes.
    pub fn switch_home_menu(&mut self) {
        if self.memory_strategy == MemoryStrategy::SWAP && !system::get().is_new_3ds {
            if self.is_swapped {
                self.resume();
            } else {
                self.suspend();
            }
            self.is_swapped = !self.is_swapped;
            return;
        }
        let (event, state) = if self.is_in_home_menu {
            (Event::HomeExit, GameState::RUNNING)
        } else {
            (Event::HomeEnter, GameState::IN_HOME_MENU)
        };
        // Old plugins do not know these events.
        if self.block.as_ref().is_some_and(Block::wants_home_events) {
            self.announce(event);
        }
        channel().set_game_state(state);
        self.is_in_home_menu = !self.is_in_home_menu;
    }

    /// Gives the memory to the system. The content goes to a file.
    fn suspend(&mut self) {
        self.announce(Event::AboutToSwap);
        self.stop_plugin(true);
        self.unmap_block();
        self.write_swap_file();
        self.free_block();
        channel().set_game_state(GameState::IN_HOME_MENU);
    }

    fn resume(&mut self) {
        self.allocate_block();
        self.read_swap_file();
        if let Some(target) = &self.target
            && let Err(failure) = self.map_block(target.raw())
        {
            self.error = failure;
        }
        self.stop_plugin(false);
        self.notify(Event::Ok);
        if !self.has_own_events {
            channel().wake_plugin();
        }
        channel().set_game_state(GameState::RUNNING);
    }

    /// Stops the threads of the plugin, or lets them go on.
    fn stop_plugin(&self, stop: bool) {
        if let Some(target) = &self.target {
            let filter = (is_plugin_thread as *const ()).addr() as u32;
            // SAFETY: the filter only reads the thread and its local storage.
            #[allow(unsafe_code)]
            let _ = unsafe { luma_svc::schedule_threads(target.raw(), stop, filter) };
        }
    }

    fn unmap_block(&self) {
        if let Some(target) = &self.target {
            Block::unmap(target.raw(), Layout::from(&self.header));
        }
    }

    #[doc(alias = "MemoryBlock__ToSwapFile")]
    #[inline(never)]
    fn write_swap_file(&mut self) {
        let flags = OpenFlags::READ | OpenFlags::WRITE | OpenFlags::CREATE;
        let mut file = self.open_swap_file(flags);
        let block = require(self.block.as_mut().ok_or(()));
        block.flush();
        if !self.functions.has_swap {
            let message = "CRITICAL: Swap save function\nis not set.\n\nConsole will now reboot.";
            fail(message, ResultCode::SUCCESS);
        }
        let memory = block.as_mut_slice();
        let arguments = &mut self.functions.swap_arguments;
        // SAFETY: the user wants this plugin to run.
        #[allow(unsafe_code)]
        let checksum = unsafe { Function::SwapSave.call(memory, arguments) };
        self.swap_checksum = checksum;
        if let Err(code) = file.write_with(memory, WriteFlags::FLUSH) {
            fail(
                "CRITICAL: Couldn't write swap to SD.\n\nConsole will now reboot.",
                code,
            );
        }
    }

    #[doc(alias = "MemoryBlock__FromSwapFile")]
    #[inline(never)]
    fn read_swap_file(&mut self) {
        let mut file = self.open_swap_file(OpenFlags::READ);
        let block = require(self.block.as_mut().ok_or(()));
        let memory = block.as_mut_slice();
        let result = file.read(memory);
        if result != Ok(memory.len()) {
            let message = "CRITICAL: Couldn't read swap from SD.\n\nConsole will now reboot.";
            fail(message, result.err().unwrap_or(ResultCode::SUCCESS));
        }
        let arguments = &mut self.functions.swap_arguments;
        // SAFETY: the user wants this plugin to run.
        #[allow(unsafe_code)]
        let checksum = unsafe { Function::SwapLoad.call(memory, arguments) };
        if checksum != self.swap_checksum {
            fail(
                "CRITICAL: Swap file is corrupted.\n\nConsole will now reboot.",
                FAILED,
            );
        }
        block.flush();
    }

    /// Forgets the game after its end.
    pub fn clean_up(&mut self) {
        if !self.is_swapped {
            self.unmap_block();
            self.free_block();
        }
        self.target = None;
        channel().set_game_state(GameState::NONE);
        self.is_exiting = false;
        self.is_swapped = false;
        self.is_in_home_menu = false;
        self.functions.has_load = false;
        self.memory_strategy = MemoryStrategy::SWAP;
        self.has_own_events = false;
        self.is_memory_private = false;
        system::block_menu(0);
        self.reset_swap();
    }
}

#[inline(never)]
fn open_folder(archive: Archive, path: &PathText) -> Result<Directory<Horizon>> {
    let path = Path::ascii(path.as_c_str());
    system::get().fs.open_directory(archive, path)
}

#[inline(never)]
fn read_folder(folder: &Directory<Horizon>, entries: &mut [DirectoryEntry]) -> Result<usize> {
    folder.read(entries).map(|count| count as usize)
}

/// The name of a file as UTF-8, with its length, if it is a plugin.
#[inline(never)]
fn plugin_name(entry: &DirectoryEntry) -> Option<([u8; 100], usize)> {
    const IS_FOLDER: u32 = 1;
    const EXTENSION: [u16; 3] = [b'3' as u16, b'g' as u16, b'x' as u16];

    let end = entry.name.iter().position(|&unit| unit == 0);
    let name = &entry.name[..end.unwrap_or(entry.name.len())];
    if entry.attributes & IS_FOLDER != 0 || name.len() <= 5 || !name.ends_with(&EXTENSION) {
        return None;
    }
    let mut text = [0; 100];
    let length = utf16_to_utf8(&mut text, name)?;
    // The file of a longer name is not found.
    Some((text, length.min(100)))
}

/// Gives the plugin a handle to the part of its file that is for itself.
#[inline(never)]
fn share_data(
    file: &LumaFile,
    header: &Header,
    process: RawHandle,
) -> core::result::Result<u32, Failure> {
    let part = file
        .open_part(header.data_offset.into(), header.data_size.into())
        .map_err(Failure::because("Failed to open builtin data subfile"))?;
    luma_svc::copy_handle(process, part.session(), RawHandle::CURRENT_PROCESS)
        .map(|handle| handle.0)
        .map_err(Failure::because("Failed to copy builtin data handle"))
}

/// Has the game start with [`game_start`], which brings back the code that was there.
#[inline(never)]
fn hook_game(process: RawHandle) -> Result {
    /// `ldr pc, [pc, #-4]`, which jumps to the address behind it.
    const JUMP: u32 = 0xE51F_F004;
    const START: u32 = ProcessMemory::PROGRAM_ADDRESS;

    let game = ProcessMemory::map(process, START, 0x1000, START)?;
    let entry = game_start([game.read_word(0), game.read_word(4)]);
    game.write_word(0, JUMP);
    game.write_word(4, entry);
    luma_svc::flush_data_cache();
    Ok(())
}

/// Tells the kernel which threads belong to the plugin. Runs in the kernel.
///
/// # Safety
///
/// `thread` has to be a thread object of the game, and the memory of the game has to be mapped.
#[doc(alias = "ThreadPredicate")]
#[allow(unsafe_code)]
unsafe extern "C" fn is_plugin_thread(thread: *const u32) -> bool {
    const LOCAL_STORAGE: usize = 0x26;
    /// Plugins mark their threads with this.
    const THREADVARS_MAGIC: u32 = u32::from_le_bytes(*b"$VT!");

    // SAFETY: the kernel calls this with its own object, whose local storage is always mapped.
    unsafe {
        let storage: *const u32 =
            core::ptr::with_exposed_provenance(*thread.add(LOCAL_STORAGE) as usize);
        *storage == THREADVARS_MAGIC
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::string::String;

    use super::*;

    fn name(name: &str, attributes: u32) -> Option<String> {
        let mut entry = NO_ENTRY;
        entry.attributes = attributes;
        for (target, unit) in entry.name.iter_mut().zip(name.encode_utf16()) {
            *target = unit;
        }
        plugin_name(&entry).map(|(text, length)| String::from_utf8(text[..length].into()).unwrap())
    }

    #[test]
    fn finds_names_of_plugins() {
        const FILE: u32 = 0x20;
        for plugin in ["ab.3gx", "Caf\u{e9}\u{3042}.3gx", "abc3gx"] {
            assert_eq!(name(plugin, FILE).as_deref(), Some(plugin));
        }
        for other in ["", ".3gx", "a.3gx", "ab.3GX", "ab.3gxx", "3gx"] {
            assert_eq!(name(other, FILE), None);
        }
        assert_eq!(name("folder.3gx", 1), None);
        let long = "a".repeat(120) + ".3gx";
        assert_eq!(name(&long, FILE), Some("a".repeat(100)));
    }
}
