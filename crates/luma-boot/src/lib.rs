// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Decisions of the first stage: how it was started, what it starts, and what a crash dump says.
//!
//! Nothing here touches the hardware, so all of it runs in tests.
#![no_std]
#![forbid(unsafe_code)]

mod arguments;
mod choice;
mod dump;

pub use arguments::{BootRomStatus, InvalidLoader, Launch, Loader, MountPoint};
pub use choice::{Choice, Console, choose};
pub use dump::{Color, Dump, Line, Screen};
