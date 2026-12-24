// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2021 Aurora Wright, TuxSH
//! Reads and runs cheat codes, and lets the user choose them.
//!
//! # Differences from the original
//!
//! Cheat files, code types and results are the same, with these exceptions:
//!
//! - Codes of type E that end after line 256 of a cheat go on with the next code. The original goes
//!   back to an earlier line, mostly forever, which freezes the console. A cheat that still ends
//!   there runs some codes more than once, so it can write more than here.
//! - The same goes for loops (type C) that start after line 256.
//! - Codes of type E that need more lines than the memory for cheats has are invalid.
//! - Accesses that go past the end of the address space are invalid. The original crashes there.
//! - Cheats start with the first storage selected. The original keeps the selection of the cheat
//!   that was at the same place in memory before.
#![no_std]
#![forbid(unsafe_code)]

mod engine;
mod list;
pub mod menu;

pub use engine::{Game, Random};
pub use list::{Cheat, CheatList};
