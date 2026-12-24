// SPDX-License-Identifier: MIT
//! System module that starts and ends processes.
#![cfg_attr(target_os = "horizon", no_std, no_main)]

#[cfg(target_os = "horizon")]
luma_module::entry!(main);

fn main() {}
