// SPDX-License-Identifier: MIT
// Copyright (c) 2017-2020 TuxSH
//! System module that manages services.
#![cfg_attr(target_os = "horizon", no_std, no_main)]

#[cfg(target_os = "horizon")]
mod horizon;

#[cfg(target_os = "horizon")]
luma_module::entry!(horizon::main);

#[cfg(not(target_os = "horizon"))]
fn main() {}
