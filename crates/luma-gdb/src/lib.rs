// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! GDB server for running processes.
//!
//! Clients connect to port 4000, 4001 or 4002 for processes that already run, and to port 4003 for
//! the next application that starts. `luma-gdb-core` has the protocol. This crate connects it to
//! the console and to the menu.
//!
//! # Differences from the original
//!
//! Packets, replies and menus are the same. Only what makes the original crash, hang or write
//! outside of its buffers is different:
//!
//! - A client that cannot attach to its process is disconnected.
//! - Packets without the data that they need get the reply `E8a`, and reads that do not fit into a
//!   packet `E0c`.
//! - Writes to addresses of the kernel that do not exist get the reply `E0e`.
//! - `vAttach` and `vRun` let go of the current process first, which otherwise stays frozen.
//! - A client that waits on port 4003 is disconnected when the server stops, or when no
//!   application came.
//! - Writes to registers do not go past the end of the data.
#![no_std]
#![deny(unsafe_code)]

mod console;
mod menu;
mod system_memory;

use core::time::Duration;

use ctru_sys::thread::{Stack, StaticThread};
use ctru_sys::{Result, ResultCode, tls};
use luma_gdb_core::{Server, Slot};
use luma_menu::process_list::{Debugger, Target};
use luma_menu::tasks::SYSTEM_CORE;

use console::Console;
pub use menu::ITEM;

const TIMEOUT: ResultCode = ResultCode(0x0940_1BFE);

#[doc(alias = "gdbServer")]
static SERVER: Server<Console> = Server::new();
/// For work without sockets.
static OFFLINE: Console = Console::without_network();

// The original has larger stacks. These still have a few kilobytes more than the deepest calls need:
// 12.5 KB when the client searches memory, and 5.5 KB when the monitor reports a stop.
#[doc(alias = "debuggerSocketThreadStack")]
static CLIENT_STACK: Stack<0x4000> = Stack::new();
#[doc(alias("debuggerSocketThread", "debuggerCreateSocketThread"))]
static CLIENT_THREAD: StaticThread = StaticThread::new(&CLIENT_STACK);
#[doc(alias = "debuggerDebugThreadStack")]
static MONITOR_STACK: Stack<0x2000> = Stack::new();
#[doc(alias("debuggerDebugThread", "debuggerCreateDebugThread"))]
static MONITOR_THREAD: StaticThread = StaticThread::new(&MONITOR_STACK);

fn enable() -> Result {
    // Keeps the sockets open until the threads have their own access to them.
    let console = Console::open();
    console.check_network()?;
    SERVER.prepare(&console)?;
    let threads: [(&'static StaticThread, fn()); 2] = [
        (&CLIENT_THREAD, answer_clients),
        (&MONITOR_THREAD, watch_processes),
    ];
    let mut result = Ok(());
    for (thread, main) in threads {
        if let Err(code) = thread.start(0x20, SYSTEM_CORE, main) {
            SERVER.release(&console);
            SERVER.stop(&console);
            result = Err(code);
        }
    }
    result?;
    SERVER.wait_until_started(&console, Duration::from_secs(5))
}

#[doc(alias = "debuggerSocketThreadMain")]
fn answer_clients() {
    tls::set_srv_non_blocking(true);
    SERVER.run(&Console::open());
}

#[doc(alias = "debuggerDebugThreadMain")]
fn watch_processes() {
    tls::set_srv_non_blocking(true);
    SERVER.monitor(&Console::open());
}

/// Stops the debugger because the user wants that.
#[doc(alias = "debuggerDisable")]
fn disable() -> Result {
    SERVER.stop(&OFFLINE);
    SERVER.disconnect(&Console::open());
    finish(2_000_000_000)
}

/// Stops the debugger if it is on, because the system shuts down. The main thread calls this, and
/// its stack is too small for sockets.
#[doc(alias = "debuggerDisable")]
pub fn terminate() {
    if SERVER.is_enabled() {
        SERVER.stop(&OFFLINE);
        let _ = finish(100_000_000);
    }
}

/// Waits for at most `timeout` nanoseconds for each of the two threads.
fn finish(timeout: i64) -> Result {
    let has_ended = MONITOR_THREAD.join_timeout(timeout) && CLIENT_THREAD.join_timeout(timeout);
    SERVER.finish(&OFFLINE);
    if has_ended { Ok(()) } else { Err(TIMEOUT) }
}

/// Takes the application that waits for the debugger. The process manager tells about it with the
/// notification 0x1000. It needs Rosalina while this runs, so this has to be a task.
#[doc(alias = "debuggerFetchAndSetNextApplicationDebugHandleTask")]
pub fn attach_next_application() {
    SERVER.attach_next_application(&OFFLINE);
}

/// The debugger for the process list, while clients can connect to it.
pub fn running() -> Option<&'static dyn Debugger> {
    SERVER.is_running().then_some(&Processes)
}

struct Processes;

impl Debugger for Processes {
    fn target(&self, process: u32) -> Target {
        match SERVER.slot(process) {
            None => Target::Free,
            Some(Slot::Reserved) => Target::Reserved,
            Some(Slot::Waiting { port }) => Target::Waiting { port },
            Some(Slot::Attached { client }) => Target::Attached { client },
        }
    }

    fn connections(&self) -> usize {
        SERVER.connections()
    }

    fn select(&self, process: u32) {
        SERVER.select(&OFFLINE, process);
    }
}
