// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Protocol and state of the GDB server.
//!
//! A [`Server`] needs two threads. One runs [`Server::run`], which answers the packets of the
//! clients. The other one runs [`Server::monitor`], which reports what happens to the processes.
//! Everything that they need from the console is a [`Platform`], so both also run on a computer.
#![no_std]
#![forbid(unsafe_code)]

mod breakpoints;
mod commands;
mod connections;
mod context;
mod events;
mod files;
mod hio;
mod memory;
mod monitor;
mod packet;
mod platform;
mod query;
mod registers;
mod request;
mod server;
mod text;
mod threads;
mod transfer;
mod watchpoints;

pub use context::Launch;
pub use platform::{
    HandleDescription, MemoryUsage, Platform, Ready, Registers, SocketError, Version,
};
pub use server::{NextApplicationError, Server, Slot};

/// First of the ports for processes that are already running.
#[doc(alias = "GDB_PORT_BASE")]
pub const FIRST_PORT: u16 = 4000;
/// How many processes can be debugged at a time.
#[doc(alias = "MAX_DEBUG")]
pub const PROCESSES: usize = 3;
/// Port for the next application that starts.
pub const NEXT_APPLICATION_PORT: u16 = FIRST_PORT + PROCESSES as u16;

/// Error numbers of newlib. The reply to a command that fails is `E` with this number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Errno {
    NotPermitted = 1,
    NoMemory = 12,
    Fault = 14,
    Busy = 16,
    Invalid = 22,
    /// The connection is of no use any more and has to be closed. This one is not sent.
    Closed = 128,
    /// The client already got a text that says what is wrong. This one is not sent either.
    Answered = 129,
    /// `EILSEQ`, for packets that make no sense.
    Malformed = 138,
}
