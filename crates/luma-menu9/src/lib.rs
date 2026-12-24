// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Configuration menu, PIN and chainloader menu on the ARM9.
//!
//! The program gives these what they need of the console through the traits here, and draws through
//! [`luma_screen9::Screens`]. An [`Error`] ends the start: the program shows
//! [`Error::message`], waits for a button and turns the console off.
#![no_std]
#![deny(unsafe_code)]

#[cfg(all(target_os = "none", target_arch = "arm"))]
mod chainload;
pub mod chainloader;
pub mod config_menu;
pub mod pin;
pub mod settings;
pub mod splash;
mod texts;

#[cfg(all(target_os = "none", target_arch = "arm"))]
pub use chainload::{chainload, start_payload};

pub use luma_arm9_hw::input::Buttons;
pub use luma_arm9_hw::power::PowerOff;

/// The files in the `luma` folder of the drive that Luma3DS runs from.
pub trait Files {
    /// Size of a file, zero if there is none.
    #[doc(alias = "getFileSize")]
    fn size(&mut self, path: &str) -> usize;
    /// Reads a whole file and returns its size. A file that is larger than `buffer` reads like a
    /// missing one.
    #[doc(alias = "fileRead")]
    fn read(&mut self, path: &str, buffer: &mut [u8]) -> usize;
    /// Replaces the content of a file, and creates its folder if that is missing.
    #[doc(alias = "fileWrite")]
    fn write(&mut self, path: &str, content: &[u8]) -> bool;
    #[doc(alias = "fileDelete")]
    fn delete(&mut self, path: &str) -> bool;
    /// Gives the name of everything in a folder to `entry`, in the order of the directory, until it
    /// returns `false`. Returns `false` if the folder cannot be opened or closed.
    #[doc(alias("f_opendir", "f_readdir"))]
    fn for_each(&mut self, folder: &str, entry: &mut dyn FnMut(&str) -> bool) -> bool;
    /// Gives the first name in a folder that fits a pattern of FatFs to `found`, if there is one.
    #[doc(alias = "f_findfirst")]
    fn find(&mut self, folder: &str, pattern: &str, found: &mut dyn FnMut(&str));
}

/// Registers of the MCU.
pub trait Mcu {
    /// Fills `output` with the registers from `register` on. Leaves it alone without an answer.
    fn read_registers(&mut self, register: u8, output: &mut [u8]);
    fn write_registers(&mut self, register: u8, input: &[u8]);
}

/// The buttons, see [`luma_arm9_hw::input::Input`].
pub trait Input {
    #[doc(alias = "waitInput")]
    fn wait(&mut self) -> core::result::Result<Buttons, PowerOff>;
    /// Like [`Self::wait`], but the directional pad repeats while it is down.
    fn wait_in_menu(&mut self) -> core::result::Result<Buttons, PowerOff>;
    /// The buttons that are down now.
    #[doc(alias = "HID_PAD")]
    fn pressed(&mut self) -> Buttons;
}

/// The hash that `pin.bin` holds, which only works on the console that made it.
pub trait PinHasher {
    /// Encrypts `block` with AES-CBC in keyslot 4, with the CID of the NAND as the initialization
    /// vector and input and output in big endian and normal word order, and returns the SHA-256 of
    /// the result.
    #[doc(alias = "computePinHash")]
    fn hash(&mut self, block: &[u8; 16]) -> [u8; 32];
}

/// Why the start cannot go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Turn off without a message.
    PowerOff,
    WriteConfig,
    WritePin,
    DeletePin,
    InvalidPayload,
}

impl Error {
    /// What the error screen says. `None` to turn off right away.
    pub const fn message(self) -> Option<&'static str> {
        Some(match self {
            Self::PowerOff => return None,
            Self::WriteConfig => "Error writing the configuration file",
            Self::WritePin => "Error writing the PIN file",
            Self::DeletePin => "Unable to delete PIN file",
            Self::InvalidPayload => "The payload is invalid or corrupted.",
        })
    }
}

impl From<PowerOff> for Error {
    fn from(_: PowerOff) -> Self {
        Self::PowerOff
    }
}

pub type Result<T = ()> = core::result::Result<T, Error>;
