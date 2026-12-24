// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Files, firmware, backups and EmuNAND of the first stage.
//!
//! [`Storage`] has everything that works with files. Below it, [`Drives`] joins the SD card and the
//! encrypted CTRNAND partition to the file systems. The program keeps one of them:
//!
//! ```no_run
//! use luma_storage::{Drive, Storage};
//!
//! let mut storage = Storage::new();
//! storage.enter(Drive::SdCard)?;
//! let mut options = [0; 0x2000];
//! let size = storage.read("config.ini", &mut options)?;
//! # Ok::<(), luma_storage::Error>(())
//! ```
//!
//! # What can write to the NAND
//!
//! Only files on [`Drive::CtrNand`]. The driver refuses every sector outside of the CTR partition,
//! so nothing here can damage the boot sectors and the firmware partitions. While the drive is an
//! EmuNAND, it cannot be written at all.
//!
//! [`emunand`] finds the copies of a NAND on the SD card and has the firmware use one of them.
#![no_std]

mod backup;
mod console;
mod drives;
pub mod emunand;
mod files;
mod firmware;

pub use console::Console;
pub use drives::{Drives, Hardware};
pub use files::{Error, Result, Storage};
pub use luma_fat::{Drive, Entry, Text};
