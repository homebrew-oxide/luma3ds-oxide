// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH
//! What the commands of the service `Loader` do.
//!
//! A request to a service takes more than 600 bytes of the stack, which has 4 KiB. Functions with
//! requests are therefore not inlined into the ones that go on with something else.

use core::slice;

use ctru_services::exheader::Info;
use ctru_services::fs::ProgramInfo;
use ctru_services::fsreg::FsReg;
use ctru_services::pxipm::PxiPm;
use ctru_sys::svc::{self, BreakReason, CodeSetHeader};
use ctru_sys::{Handle, Horizon, Result, ResultCode, os};
use luma_config::Options;
use luma_module::{fail, require};
use luma_patcher::homebrew::{self as homebrew_title, Launcher, RelocationBuffer};
use luma_patcher::{
    Error, File, MemoryModeOverride, PAGE_SIZE, Patcher, Program, TitlePath, cxi, decompress,
    is_application, is_system_module,
};

use crate::files::{Files, OpenFile};
use crate::homebrew;
use crate::memory::ProgramMemory;
use crate::plugin_loader;
use crate::shared_config::is_homebrew_title;

/// High half of the handles of system modules that come from files of the user.
#[doc(alias = "SYSMODULE_CXI_COOKIE_MASK")]
const MODULE_FILE: u64 = 0xEEEE_0000 << 32;
/// High half of the handles of programs that a host computer has loaded.
const HOST_LOADED: u64 = 0xFFFF_0000;

/// A file of the user is not a system module.
const INVALID_MODULE: ResultCode = ResultCode(-2);

/// The system module file that was used last.
pub struct ModuleFile {
    handle: u64,
    file: OpenFile,
}

/// Registers, loads and patches programs.
pub struct Loader {
    pub fs_registry: FsReg<Horizon>,
    pub pxi: PxiPm<Horizon>,
    pub files: Files,
    pub patcher: Patcher<'static>,
    pub launcher: &'static mut Launcher,
    pub relocations: &'static mut RelocationBuffer,
    /// Extended header of the program with [`Self::cached_handle`].
    #[doc(alias = "g_exheaderInfo")]
    pub info: &'static mut Info,
    #[doc(alias = "g_lastAppExheaderInfo")]
    pub last_application: &'static mut Info,
    #[doc(alias = "g_cached_programHandle")]
    pub cached_handle: u64,
    pub module: Option<ModuleFile>,
    pub memory_mode: MemoryModeOverride,
}

impl Loader {
    /// Starts nothing yet. The process waits for its first thread.
    pub fn load_process(&mut self, handle: u64) -> Result<Handle> {
        self.read_program_info(handle)?;
        // A program that is known but does not load ends this process, like in the original.
        Ok(if is_homebrew_title(self.info.aci.local_caps.title_id) {
            homebrew::load(self.info, &self.files, self.launcher, self.relocations)
        } else {
            self.load_program(handle)
        })
    }

    #[doc(alias = "LoadProcessImpl")]
    #[inline(never)]
    fn load_program(&mut self, handle: u64) -> Handle {
        let sections = self.info.sci.codeset_info;
        let title = self.info.aci.local_caps.title_id;
        let pages = |size: u32| size.div_ceil(PAGE_SIZE);
        let text = pages(sections.text.size);
        let rodata = pages(sections.rodata.size);
        let data = pages(sections.data.size);

        let mut memory = ProgramMemory::allocate(self.info, text + rodata + data);
        let image = memory.image();
        self.load_code(handle, image);
        let word = |index: usize| image[4 * index..].first_chunk().copied();
        let is_homebrew = word(0).map(u32::from_le_bytes) == Some(0xEA00_0006)
            && word(8).map(u32::from_le_bytes) == Some(0xE1A0_400E);

        let header = CodeSetHeader {
            name: sections.name,
            text_address: sections.text.address,
            text_size: text,
            text_size_total: text,
            rodata_address: sections.rodata.address,
            rodata_size: rodata,
            rodata_size_total: rodata,
            data_address: sections.data.address,
            data_size: data,
            data_size_total: pages(sections.data.size.wrapping_add(sections.bss_size)),
            program_id: title,
            ..CodeSetHeader::default()
        };
        let capabilities = &self.info.aci.kernel_caps.descriptors;
        let (process, _memory) = require(memory.into_process(&header, capabilities));
        if is_application(title) {
            let system_mode = self.info.aci.local_caps.core_info.flag0.o3ds_system_mode();
            let reboots = !self.patcher.settings().is_new_3ds && system_mode > 0;
            plugin_loader::load_plugin(process.raw(), is_homebrew, reboots);
        }
        process
    }

    #[doc(alias = "loadCode")]
    fn load_code(&mut self, handle: u64, image: &mut [u8]) {
        let title = self.info.aci.local_caps.title_id;
        let sections = &self.info.sci.codeset_info;
        let is_compressed = sections.flags.flags.compress_exefs_code();

        // The user has made these modules, so there is nothing to patch.
        if is_module_file(handle) {
            let size = require(self.read_module_code(handle, image).ok_or(()));
            if is_compressed && decompress(image, size).is_none() {
                fail()
            }
            return;
        }

        let replacement = self.patcher.load_code(&mut self.files, title, image);
        let size = match unwrap_patch(replacement) {
            Some(size) => size,
            None => {
                let size = self.read_code(handle, image);
                if is_compressed {
                    require(decompress(image, size).ok_or(()))
                } else {
                    size
                }
            }
        };
        let program = Program {
            title,
            sections,
            size,
        };
        unwrap_patch(self.patcher.patch(&mut self.files, program, image));
    }

    /// Reads the code of an installed title and returns its size.
    fn read_code(&self, handle: u64, image: &mut [u8]) -> usize {
        let file = require(self.files.open_code(handle));
        let size = require(file.size());
        let Some(target) = usize::try_from(size)
            .ok()
            .and_then(|size| image.get_mut(..size))
        else {
            fail()
        };
        require(file.read_all(0, target));
        target.len()
    }

    /// Stores the extended header of a program in [`Self::info`].
    #[doc(alias = "GetProgramInfo")]
    pub fn read_program_info(&mut self, handle: u64) -> Result {
        // The header of the title that homebrew replaces has to change each time.
        if handle == self.cached_handle && !is_homebrew_title(self.info.aci.local_caps.title_id) {
            return Ok(());
        }
        self.cached_handle = 0;
        self.fetch_program_info(handle)?;
        self.cached_handle = handle;
        if is_application(self.info.aci.local_caps.title_id) {
            *self.last_application = *self.info;
        }
        Ok(())
    }

    #[doc(alias = "GetProgramInfoImpl")]
    fn fetch_program_info(&mut self, handle: u64) -> Result {
        if is_module_file(handle) {
            return self.read_module_info(handle);
        }
        self.request_program_info(handle)?;

        let title = self.info.aci.local_caps.title_id;
        if is_homebrew_title(title) {
            let kernel = homebrew_title::Kernel {
                version: os::kernel_version(),
                core_version: os::system_core_version(),
                memory_type: os::application_memory_type(),
            };
            require(homebrew_title::patch_info(self.info, kernel).ok_or(()));
        } else {
            unwrap_patch(self.patcher.load_info(&mut self.files, title, self.info));
        }
        if title >> 32 == 0x0004_0000 {
            self.memory_mode
                .apply(&mut self.info.aci.local_caps.core_info);
        }
        Ok(())
    }

    #[inline(never)]
    fn request_program_info(&mut self, handle: u64) -> Result {
        if self.is_host_loaded(handle) {
            let info = slice::from_mut(&mut *self.info);
            self.fs_registry.program_info(info, handle)
        } else {
            self.pxi.program_info_into(handle, self.info)
        }
    }

    fn read_module_info(&mut self, handle: u64) -> Result {
        if self
            .module
            .as_ref()
            .is_none_or(|module| module.handle != handle)
        {
            self.module = None;
            self.module = Some(self.open_module(handle)?);
        }
        let file = &self.module.as_ref().ok_or(INVALID_MODULE)?.file;
        cxi::Header::read(file)
            .and_then(|header| header.read_info(file, self.info))
            .ok_or(INVALID_MODULE)
    }

    /// Reads the code and closes the file.
    fn read_module_code(&mut self, handle: u64, image: &mut [u8]) -> Option<usize> {
        let module = self
            .module
            .take()
            .filter(|module| module.handle == handle)?;
        cxi::Header::read(&module.file)?.read_code(&module.file, image)
    }

    #[doc(alias = "openSysmoduleCxi")]
    fn open_module(&self, handle: u64) -> Result<ModuleFile> {
        let title = 0x0004_0130 << 32 | handle & 0xFFFF_FFFF;
        let path = TitlePath::system_module(title, "cxi");
        let archive = self.patcher.settings().archive;
        let file = self.files.open_ascii(archive, path.as_c_str())?;
        Ok(ModuleFile { handle, file })
    }

    /// Whether the file system module got the program from a host computer.
    #[doc(alias = "IsHioId")]
    #[inline(never)]
    fn is_host_loaded(&self, id: u64) -> bool {
        id >> 32 == HOST_LOADED || self.fs_registry.check_host_load_id(id) == Ok(true)
    }

    /// Returns the handle of the program.
    #[inline(never)]
    pub fn register(&mut self, title: &ProgramInfo, update: &ProgramInfo) -> Result<u64> {
        let id = title.program_id;
        if self.is_host_loaded(id) {
            if title.media_type != update.media_type || id != update.program_id {
                fail()
            }
            let handle = self.fs_registry.load_program(title)?;
            if !self.is_host_loaded(handle) {
                fail()
            }
            return Ok(handle);
        }

        let options = self.patcher.settings().options;
        if is_system_module(id) && options.contains(Options::EXTERNAL_FIRMWARE_AND_MODULES) {
            // Reads the file again even if it is the same one.
            self.module = None;
            // The file is the same for all consoles.
            let handle = MODULE_FILE | id & 0x0FFF_FFFF;
            if let Ok(module) = self.open_module(handle) {
                self.module = Some(module);
                return Ok(handle);
            }
        }
        let handle = self.pxi.register_program(title, update)?;
        if self.is_host_loaded(handle) {
            fail()
        }
        Ok(handle)
    }

    #[inline(never)]
    pub fn unregister(&mut self, handle: u64) -> Result {
        if self.cached_handle == handle {
            self.cached_handle = 0;
        }
        if is_module_file(handle) {
            self.module.take_if(|module| module.handle == handle);
            Ok(())
        } else if self.is_host_loaded(handle) {
            self.fs_registry.unload_program(handle)
        } else {
            self.pxi.unregister_program(handle)
        }
    }
}

#[doc(alias = "IsSysmoduleCxiCookie")]
fn is_module_file(handle: u64) -> bool {
    handle >> 32 == MODULE_FILE >> 32
}

/// The value of `result`, or the end of the process with the reason that the original gives.
fn unwrap_patch<T>(result: core::result::Result<T, Error>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => {
            if error == Error::Mismatch {
                svc::break_execution(BreakReason::ASSERT);
            }
            fail()
        }
    }
}
