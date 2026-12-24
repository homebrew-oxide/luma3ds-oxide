// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Copies of a NAND on the SD card.
//!
//! An EmuNAND lies in front of the partition with the files. There are two formats. A RedNAND is a
//! plain copy that starts at the second sector. The format of Gateway starts at the first sector,
//! and has the first sector of the NAND behind the end of the copy.
//!
//! [`Patcher`] changes the driver in Process9, the part of the firmware that runs on the ARM9. The
//! driver then calls a hook, which moves every access from the NAND to the copy.
//!
//! The code that finds the driver is by Normmatt.

mod hook;
mod locate;
mod patch;

pub use locate::EmuNand;
pub use patch::Patcher;

pub(crate) use locate::locate;
