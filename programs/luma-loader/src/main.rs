// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH
//! System module that loads and patches titles.
#![cfg_attr(target_os = "horizon", no_std, no_main)]

#[cfg(target_os = "horizon")]
mod files;
#[cfg(target_os = "horizon")]
mod homebrew;
#[cfg(target_os = "horizon")]
mod horizon;
#[cfg(target_os = "horizon")]
mod loader;
#[cfg(target_os = "horizon")]
mod memory;
#[cfg(target_os = "horizon")]
mod plugin_loader;
#[cfg(target_os = "horizon")]
mod shared_config;

#[cfg(target_os = "horizon")]
luma_module::entry!(horizon::main);

#[cfg(not(target_os = "horizon"))]
fn main() {}
