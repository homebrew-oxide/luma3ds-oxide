// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Start code and helpers of the system modules.
//!
//! A module has no heap at its start and runs on the stack that the kernel made for it, whose size
//! is in the RSF file. Hand over static memory with [`ctru_sys::use_as_heap`] where a heap is
//! needed, for example to start threads.
#![no_std]

pub mod services;
pub mod tasks;

use core::fmt::Debug;

use ctru_services::srv::Srv;
use ctru_sys::svc::{self, BreakReason};
use ctru_sys::{Horizon, Result, ResultCode};

#[doc(hidden)]
pub use ctru_sys;

/// Names the function that runs after startup. The process ends when it returns.
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        $crate::ctru_sys::config!($crate::ctru_sys::Config {
            allocate_heaps: false,
            ..$crate::ctru_sys::Config::DEFAULT
        });
        $crate::ctru_sys::entry!($main);
    };
}

#[cfg(target_os = "horizon")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    fail()
}

/// Ends the process. The exception handler of the kernel extension shows where.
#[doc(alias = "panic")]
pub fn fail() -> ! {
    svc::break_execution(BreakReason::PANIC);
    svc::exit_process()
}

/// The value of `result`, or the end of the process.
///
/// Unlike [`Result::unwrap`] this needs no code to print the error.
#[doc(alias = "assertSuccess")]
#[track_caller]
pub fn require<T, E: Debug>(result: core::result::Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(_) => fail(),
    }
}

/// The service manager has not made its port yet.
const PORT_NOT_READY: ResultCode = ResultCode(0xD880_07FA_u32 as i32);

/// Repeats `connect` until the port of the service manager exists. Any other error ends the
/// process.
pub fn wait_for_port<T>(mut connect: impl FnMut() -> Result<T>) -> T {
    loop {
        match connect() {
            Err(PORT_NOT_READY) => svc::sleep_thread(500_000),
            result => return require(result),
        }
    }
}

/// Connects to the service manager. The modules of a FIRM start at the same time, so it may not be
/// there yet.
// Keeps the request out of the stack of `main`, see `services`.
#[inline(never)]
pub fn connect_srv() -> Srv<Horizon> {
    wait_for_port(|| Srv::connect(Horizon))
}
