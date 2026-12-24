// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The menu that Rosalina shows on top of the running program.
#![no_std]
#![deny(unsafe_code)]

pub mod about;
mod bitmap;
pub mod canvas;
pub mod display;
pub mod files;
pub mod filters;
mod font;
pub mod format;
pub mod input;
pub mod memory;
mod memory_viewer;
pub mod menu;
pub mod network;
pub mod overlay;
pub mod power;
pub mod process_list;
pub mod screenshot;
pub mod settings;
pub mod sleep;
mod status;
pub mod system;
pub mod tasks;
#[cfg(test)]
mod testing;
