// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH
//! What the loader does to a program between reading it and starting it.
//!
//! Nothing here talks to the system. The program `luma-loader` does that and implements
//! [`System`] and [`File`]. Files of the user can hold anything, so every access to the image of a
//! program is checked. A damaged file ends in an error.
//!
//! The files of this crate have the license of the files in Luma3DS that they come from. Most of
//! the loader is under the MIT license, see `LICENSE-MIT`.
#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

mod bps;
mod compression;
pub mod cxi;
mod file;
pub mod homebrew;
mod image;
mod ips;
mod layered_fs;
mod locale;
mod memory_mode;
pub mod paslr;
mod patcher;
mod path;
mod reader;
mod titles;
mod ups;
mod version_string;

pub use compression::decompress;
pub use file::{File, System};
pub use locale::Locale;
pub use memory_mode::MemoryModeOverride;
pub use patcher::{Error, Patcher, Program, Settings};
pub use path::{TitlePath, is_application, is_system_module};
pub use reader::Buffer;

use ctru_services::exheader::Info;

/// Address space and other data of a program have to start at one.
pub const PAGE_SIZE: u32 = 0x1000;

/// Memory region that the program wants, as the kernel numbers them in `ControlMemory`. `None` if
/// its header does not name one.
pub fn memory_region(program: &Info) -> Option<u32> {
    let descriptors = &program.aci.kernel_caps.descriptors;
    let flags = descriptors.iter().rfind(|&&word| word >> 23 == 0x1FE)?;
    Some(flags & 0xF00).filter(|&region| region != 0)
}

#[cfg(test)]
mod testing;
