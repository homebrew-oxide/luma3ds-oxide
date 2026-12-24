// SPDX-License-Identifier: GPL-3.0-or-later
//! System module with the overlay menu, the debugger and the plugin loader.
#![cfg_attr(target_os = "horizon", no_std, no_main)]

#[cfg(target_os = "horizon")]
mod horizon;

#[cfg(target_os = "horizon")]
luma_module::entry!(horizon::main);

#[cfg(not(target_os = "horizon"))]
fn main() {}
