// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Code that comes from plugins, or that runs in the game before them.
#![allow(unsafe_code)]

use ctru_sys::Result;
use luma_mmio::Regs;

use crate::events::uncached;
use crate::format::{FAILED, Failure, Flags, Header, Source};

#[cfg(target_os = "horizon")]
mod linked {
    core::arch::global_asm!(include_str!("code.s"), options(raw));

    unsafe extern "C" {
        pub static luma_plugin_game_start: u8;
        pub static luma_plugin_game_code: u8;
        pub static luma_plugin_functions: u8;
    }
}

/// Has the next game start with the code that calls the plugin first. `code` is what the game has
/// at its start. Returns the address to jump to, which the game sees as well.
#[cfg(target_os = "horizon")]
#[doc(alias("gamePatchFunc", "g_savedGameInstr"))]
pub fn game_start(code: [u32; 2]) -> u32 {
    let shared = |part: *const u8| uncached(part.addr() as u32);
    let saved = shared(&raw const linked::luma_plugin_game_code) as usize;
    // SAFETY: the words lie in the section of the code, which only the game uses.
    let saved = unsafe { Regs::<u32, 2, 4>::new(saved) };
    saved.at(0).write(code[0]);
    saved.at(1).write(code[1]);
    shared(&raw const linked::luma_plugin_game_start)
}

#[cfg(not(target_os = "horizon"))]
pub fn game_start(_: [u32; 2]) -> u32 {
    panic!("only the console starts games");
}

/// Words of the longest function.
const FUNCTION_SIZE: usize = 32;
/// Ends functions in files and from programs.
const NOP: u32 = 0xE320_F000;
const RETURN: u32 = 0xE12F_FF1E;

/// What plugins do with their memory themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    /// Before the loader writes the memory to a file.
    #[doc(alias = "saveSwapFunc")]
    SwapSave,
    /// After it has read the memory again.
    #[doc(alias = "loadSwapFunc")]
    SwapLoad,
    /// After it has read the program.
    #[doc(alias = "loadExeFunc")]
    Load,
}

impl Function {
    #[cfg(target_os = "horizon")]
    fn address(self) -> usize {
        (&raw const linked::luma_plugin_functions).addr() + self as usize * FUNCTION_SIZE * 4
    }

    #[cfg(not(target_os = "horizon"))]
    fn address(self) -> usize {
        panic!("only the console runs functions of plugins");
    }

    fn words(self) -> Regs<u32, FUNCTION_SIZE, 4> {
        let address = uncached(self.address() as u32) as usize;
        // SAFETY: the room for this function, which does not cross the border of a page and holds
        // any words. Only `call` runs them.
        unsafe { Regs::new(address) }
    }

    /// Takes over the words before the first `NOP`. Fails if there is none, but has written the
    /// words by then.
    #[doc(alias("Set_3gx_LoadParams", "MemoryBlock__SetSwapSettings"))]
    pub fn set(self, code: impl Iterator<Item = u32>) -> Result {
        let words = self.words();
        let mut code = code.take(FUNCTION_SIZE);
        let mut count = 0;
        let result = loop {
            match code.next() {
                Some(NOP) => break Ok(()),
                Some(word) => words.at(count).write(word),
                None => break Err(FAILED),
            }
            count += 1;
        };
        self.update_caches();
        result
    }

    #[doc(alias("Reset_3gx_LoadParams", "MemoryBlock__ResetSwapSettings"))]
    pub fn reset(self) {
        let words = self.words();
        words.at(0).write(RETURN);
        for index in 1..FUNCTION_SIZE {
            words.at(index).write(NOP);
        }
        self.update_caches();
    }

    fn update_caches(self) {
        // SAFETY: the range is part of the program.
        unsafe {
            luma_svc::flush_data_cache_range(self.address() as u32, 4 * FUNCTION_SIZE as u32)
        };
        luma_svc::invalidate_instruction_cache();
    }

    /// Runs the function on `memory`. Returns its checksum.
    ///
    /// # Safety
    ///
    /// The function comes from a plugin. Like all code of plugins, it can do anything that this
    /// process can.
    pub unsafe fn call(self, memory: &mut [u8], arguments: &mut [u32; 4]) -> u32 {
        type Entry = unsafe extern "C" fn(*mut u8, *mut u8, *mut [u32; 4]) -> u32;
        // SAFETY: the address is that of a function in the program, and `set` keeps the caches up
        // to date.
        let entry = unsafe {
            core::mem::transmute::<*const (), Entry>(core::ptr::with_exposed_provenance(
                self.address(),
            ))
        };
        let range = memory.as_mut_ptr_range();
        // SAFETY: forwarded to the caller.
        unsafe { entry(range.start, range.end, arguments) }
    }
}

/// Functions with the arguments that they get each time.
#[derive(Debug)]
pub struct Functions {
    #[doc(alias = "g_loadExeArgs")]
    pub load_arguments: [u32; 4],
    #[doc(alias = "isExeLoadFunctionset")]
    pub has_load: bool,
    #[doc(alias = "g_loadSaveSwapArgs")]
    pub swap_arguments: [u32; 4],
    #[doc(alias = "isSwapFunctionset")]
    pub has_swap: bool,
}

impl Functions {
    pub const fn new() -> Self {
        Self {
            load_arguments: [0; 4],
            has_load: false,
            swap_arguments: [0; 4],
            has_swap: false,
        }
    }

    pub fn reset_load(&mut self) {
        self.load_arguments = [0; 4];
        self.has_load = false;
        Function::Load.reset();
    }

    pub fn reset_swap(&mut self) {
        self.swap_arguments = [0; 4];
        self.has_swap = false;
        Function::SwapSave.reset();
        Function::SwapLoad.reset();
    }

    pub fn set_load(&mut self, code: impl Iterator<Item = u32>, arguments: [u32; 4]) -> Result {
        self.load_arguments = arguments;
        Function::Load.set(code)?;
        self.has_load = true;
        Ok(())
    }

    /// Takes over the functions that the file of the plugin has.
    #[doc(alias = "Read_3gx_EmbeddedPayloads")]
    pub fn read(
        &mut self,
        file: &mut impl Source,
        header: &Header,
    ) -> core::result::Result<(), Failure> {
        self.read_all(file, header)
            .map_err(Failure::because("Invalid save/load payloads."))
    }

    fn read_all(&mut self, file: &mut impl Source, header: &Header) -> Result {
        let (info, program) = (&header.info, &header.program);
        // Words after the end of the file stay as they are.
        let mut code = [0u32; FUNCTION_SIZE];
        let mut read = |offset, code: &mut [u32; FUNCTION_SIZE]| {
            file.read_at(offset, bytemuck::cast_slice_mut(code))
        };
        if info.flags.contains(Flags::HAS_LOAD_FUNCTION) {
            read(program.load_function, &mut code)?;
            self.set_load(code.into_iter(), info.load_arguments)?;
        }
        if info.flags.contains(Flags::HAS_SWAP_FUNCTIONS) {
            read(program.swap_save_function, &mut code)?;
            self.swap_arguments = info.swap_arguments;
            Function::SwapSave.set(code.into_iter())?;
            read(program.swap_load_function, &mut code)?;
            Function::SwapLoad.set(code.into_iter())?;
            self.has_swap = true;
        }
        Ok(())
    }
}
