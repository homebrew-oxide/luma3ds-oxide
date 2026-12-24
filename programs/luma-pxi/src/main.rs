// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! System module that talks to the ARM9.
#![cfg_attr(target_os = "horizon", no_std, no_main)]

#[cfg(target_os = "horizon")]
extern crate alloc;

#[cfg(target_os = "horizon")]
mod hardware;
#[cfg(target_os = "horizon")]
mod horizon;

#[cfg(target_os = "horizon")]
luma_module::entry!(horizon::main);

#[cfg(not(target_os = "horizon"))]
fn main() {}
