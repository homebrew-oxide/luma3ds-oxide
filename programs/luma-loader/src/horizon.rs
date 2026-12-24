// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH

use bytemuck::{Zeroable, cast, cast_mut};
use ctru_ipc::{Header, descriptor};
use ctru_services::exheader::{Arm11StorageInfo, FsAccess, Info};
use ctru_services::fs::{ArchiveId, Fs, MediaType, ProgramInfo};
use ctru_services::fsreg::FsReg;
use ctru_services::pxipm::PxiPm;
use ctru_services::srv::Srv;
use ctru_sys::{Horizon, Result, ResultCode, os, svc};
use luma_abi::IS_FOR_EXPLOIT_DEVELOPMENT;
use luma_abi::svc::{SystemInfo, system_info_type};
use luma_config::{BootOptions, DEFAULT_HOMEBREW_TITLE, MultiOptions, Options};
use luma_module::services::{Handler, Message, Service, serve};
use luma_module::{connect_srv, fail, require};
use luma_patcher::homebrew::{ARGUMENTS_SIZE, Launcher, RelocationBuffer};
use luma_patcher::{Buffer, MemoryModeOverride, Patcher, Settings};

use crate::files::Files;
use crate::loader::Loader;
use crate::shared_config;

const UNKNOWN_COMMAND: ResultCode = ResultCode(0xD900_182F_u32 as i32);

/// Index of the port for the homebrew launcher in [`SERVICES`].
const HOMEBREW_LAUNCHER: usize = 1;
const SERVICES: [Service; 2] = [
    Service {
        name: c"Loader",
        max_sessions: 2,
        is_port: false,
    },
    Service {
        name: c"hb:ldr",
        max_sessions: 2,
        is_port: true,
    },
];

/// What is too large for the stack of the module.
struct Buffers {
    info: [u64; size_of::<Info>() / 8],
    last_application: [u64; size_of::<Info>() / 8],
    launcher: Launcher,
    relocations: RelocationBuffer,
    patches: Buffer,
    received: Received,
}

/// Static buffers have to start at a whole word.
#[repr(align(4))]
struct Received([u8; ARGUMENTS_SIZE]);

static mut BUFFERS: Buffers = Buffers {
    info: [0; size_of::<Info>() / 8],
    last_application: [0; size_of::<Info>() / 8],
    launcher: Launcher::new(),
    relocations: RelocationBuffer::new(),
    patches: Buffer::new(),
    received: Received([0; ARGUMENTS_SIZE]),
};

pub fn main() {
    let settings = load_settings();
    let buffers = &raw mut BUFFERS;
    // SAFETY: only this names the static, and it runs once.
    let buffers = unsafe { &mut *buffers };

    let srv = connect_srv();
    let (fs_registry, fs, pxi) = require(connect(&srv));
    let mut loader = Loader {
        fs_registry,
        pxi,
        files: Files::new(fs),
        patcher: Patcher::new(settings, &mut buffers.patches),
        launcher: &mut buffers.launcher,
        relocations: &mut buffers.relocations,
        info: cast_mut(&mut buffers.info),
        last_application: cast_mut(&mut buffers.last_application),
        cached_handle: 0,
        module: None,
        memory_mode: MemoryModeOverride::new(),
    };
    let received = &mut buffers.received.0;
    require(serve(&srv, &SERVICES, &[], received, &mut loader));
}

/// Connects to the services that the loader needs. `main` goes on for as long as the system runs,
/// so the stack for these requests must not be a part of it.
#[inline(never)]
fn connect(srv: &Srv<Horizon>) -> Result<(FsReg<Horizon>, Fs<Horizon>, PxiPm<Horizon>)> {
    let fs_registry = FsReg::open(srv)?;
    raise_permissions(&fs_registry)?;
    // SAFETY: the service has the commands of `fs:USER`.
    let fs = Fs::from_session(unsafe { srv.service("fs:LDR") }?);
    fs.initialize_with_sdk_version(0x0702_00C8)?;
    fs.set_priority(0)?;
    Ok((fs_registry, fs, PxiPm::open(srv)?))
}

/// Reads the settings of the user, and shares the title that homebrew replaces.
#[doc(alias = "loadCFWInfo")]
fn load_settings() -> Settings {
    let has_kernel_extension =
        svc::system_info_with_code(system_info_type::EMULATOR, 0).0 == ResultCode(1);
    let mut homebrew_title = 0;
    let settings = if has_kernel_extension {
        // The extension knows all of these.
        let value = |parameter| luma_svc::system_info(parameter).unwrap_or_default();
        homebrew_title = value(SystemInfo::HOMEBREW_TITLE) as u64;
        Settings {
            options: Options::from_bits_retain(value(SystemInfo::OPTIONS) as u32),
            multi_options: MultiOptions(value(SystemInfo::MULTI_OPTIONS) as u32),
            boot_options: BootOptions(value(SystemInfo::BOOT_OPTIONS) as u32),
            is_new_3ds: value(SystemInfo::IS_NEW_3DS) != 0,
            archive: if value(SystemInfo::IS_SD_MODE) != 0 {
                ArchiveId::SDMC
            } else {
                ArchiveId::NAND_RW
            },
            has_kernel_extension,
        }
    } else {
        // A FIRM with six modules is from Luma3DS, and has to have the extension.
        if svc::system_info(26, 0).unwrap_or_default() >= 6 {
            fail()
        }
        Settings {
            options: if IS_FOR_EXPLOIT_DEVELOPMENT {
                Options::empty()
            } else {
                Options::PATCH_VERSION_STRING
                    | Options::GAME_PATCHING
                    | Options::EXTERNAL_FIRMWARE_AND_MODULES
            },
            multi_options: MultiOptions(0),
            boot_options: BootOptions(0),
            is_new_3ds: os::application_memory_type() >= 6,
            archive: ArchiveId::SDMC,
            has_kernel_extension,
        }
    };
    if homebrew_title == 0 {
        homebrew_title = DEFAULT_HOMEBREW_TITLE;
    }
    shared_config::initialize(homebrew_title);
    settings
}

/// Lets this process use the NAND and the SD card.
#[doc(alias = "fsldrPatchPermissions")]
fn raise_permissions(fs_registry: &FsReg<Horizon>) -> Result {
    let this_module = ProgramInfo {
        program_id: 0x0004_0130_0000_1302,
        media_type: MediaType::NAND,
        padding: [0; 7],
    };
    let storage = Arm11StorageInfo {
        fs_access_info: FsAccess::NANDRW | FsAccess::NANDRO_RO | FsAccess::SDMC_RW,
        ..Arm11StorageInfo::zeroed()
    };
    let id = svc::process_id(svc::CURRENT_PROCESS)?;
    fs_registry.register(id, 0xFFFF_0000 << 32, &this_module, &storage)
}

impl Handler for Loader {
    #[doc(alias = "loaderHandleCommands")]
    fn request(&mut self, message: Message<'_>) {
        let words = message.words;
        if message.service == HOMEBREW_LAUNCHER {
            let Some(received) = message.received.first_chunk() else {
                fail()
            };
            self.launcher.request(words, received);
            return;
        }

        let command = Header(words[0]).command();
        let handle = || u64::from(words[1]) | u64::from(words[2]) << 32;
        match command {
            1 => {
                let (code, process) = match self.load_process(handle()) {
                    Ok(process) => (0, process.into_raw().0),
                    Err(error) => (error.0 as u32, 0),
                };
                reply(
                    words,
                    command,
                    [1, 2],
                    [code, descriptor::moved_handles(1), process],
                );
            }
            2 => {
                let program = |start: usize| -> ProgramInfo {
                    cast([
                        words[start],
                        words[start + 1],
                        words[start + 2],
                        words[start + 3],
                    ])
                };
                let (code, handle) = match self.register(&program(1), &program(5)) {
                    Ok(handle) => (0, handle),
                    Err(error) => (error.0 as u32, 0),
                };
                let handle_words = [handle as u32, (handle >> 32) as u32];
                reply(
                    words,
                    command,
                    [3, 0],
                    [code, handle_words[0], handle_words[1]],
                );
            }
            3 => {
                let code = result_word(self.unregister(handle()));
                reply(words, command, [1, 0], [code]);
            }
            4 => {
                let code = result_word(self.read_program_info(handle()));
                reply_with_info(words, command, code, self.info);
            }
            // The rest is not in the official loader.
            0x100 => {
                self.patcher.skips_next_application = true;
                reply(words, command, [1, 0], [0]);
            }
            0x101 => {
                let mode = self.memory_mode.request(words[1]);
                reply(words, command, [2, 0], [0, mode]);
            }
            0x102 => reply_with_info(words, command, 0, self.last_application),
            _ => reply(words, 0, [1, 0], [UNKNOWN_COMMAND.0 as u32]),
        }
    }
}

fn result_word(result: Result) -> u32 {
    result.err().map_or(0, |code| code.0 as u32)
}

/// Writes a reply with this number of normal words and of words that the kernel translates.
fn reply<const N: usize>(
    words: &mut [u32; 64],
    command: u16,
    [normal, translate]: [u32; 2],
    values: [u32; N],
) {
    words[0] = Header::new(command, normal, translate).0;
    words[1..=N].copy_from_slice(&values);
}

/// The kernel copies `info` when the reply goes out, so it has to be in [`BUFFERS`].
fn reply_with_info(words: &mut [u32; 64], command: u16, code: u32, info: &Info) {
    let address = (&raw const *info).expose_provenance() as u32;
    let buffer = descriptor::static_buffer(size_of::<Info>(), 0);
    reply(words, command, [1, 2], [code, buffer, address]);
}
