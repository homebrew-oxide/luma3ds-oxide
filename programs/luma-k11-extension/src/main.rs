// SPDX-License-Identifier: GPL-3.0-or-later
//! Extension for the ARM11 kernel.
#![cfg_attr(target_os = "none", no_std, no_main)]

#[cfg(target_os = "none")]
mod cpu;
#[cfg(target_os = "none")]
mod exceptions;
#[cfg(target_os = "none")]
mod kernel;
#[cfg(target_os = "none")]
mod lock;
#[cfg(target_os = "none")]
mod object;
#[cfg(target_os = "none")]
mod plugin;
#[cfg(target_os = "none")]
mod scheduler;
#[cfg(target_os = "none")]
mod session;
#[cfg(target_os = "none")]
mod start;
#[cfg(target_os = "none")]
mod syscall;
#[cfg(target_os = "none")]
mod user;
#[cfg(target_os = "none")]
mod watchpoint;

#[cfg(target_os = "none")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    cpu::abort()
}

#[cfg(not(target_os = "none"))]
fn main() {}
