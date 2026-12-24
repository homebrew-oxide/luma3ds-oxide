// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Finds out what a packet asks for.

use crate::Errno;
use crate::context::{Flags, Session};
use crate::packet::{CONTENT_SIZE, Reply};
use crate::platform::Platform;
use crate::request::Request;
use crate::watchpoints::Access;
use crate::{FIRST_PORT, PROCESSES};

pub(crate) type Command<'s, P> = fn(&mut Session<'s, P>, Request<'_>) -> Reply;

/// Finds a command by its name.
pub(crate) fn find<'s, P: Platform>(
    commands: &[(&str, Command<'s, P>)],
    name: &[u8],
) -> Option<Command<'s, P>> {
    let mut commands = commands.iter();
    let command = commands.find(|(known, _)| known.as_bytes() == name);
    command.map(|&(_, command)| command)
}

impl<'s, P: Platform> Session<'s, P> {
    /// The first character of a packet and what it stands for.
    const COMMANDS: [(u8, Command<'s, P>); 22] = [
        (b'?', |session, _| session.query_stop_reason()),
        (b'!', |session, _| session.enable_extended_mode()),
        (b'c', Self::handle_continue),
        (b'C', Self::handle_signal),
        (b'D', Self::handle_detach),
        (b'F', Self::finish_hio),
        (b'g', |session, _| session.read_registers()),
        (b'G', Self::write_registers),
        (b'H', Self::set_thread),
        (b'k', |session, _| session.handle_kill()),
        (b'm', Self::send_memory),
        (b'M', Self::receive_memory),
        (b'p', Self::read_register),
        (b'P', Self::write_register),
        (b'q', |session, request| {
            session.run_named(&Self::QUERIES, b":,", request)
        }),
        (b'Q', |session, request| {
            session.run_named(&Self::SETTINGS, b":,", request)
        }),
        (b'R', |session, _| session.handle_restart()),
        (b'T', Self::check_thread),
        (b'v', |session, request| {
            session.run_named(&Self::VERBOSE, b";:", request)
        }),
        (b'X', Self::receive_binary_memory),
        (b'z', |session, request| {
            session.set_stop_point(request, false)
        }),
        (b'Z', |session, request| {
            session.set_stop_point(request, true)
        }),
    ];

    /// `q` asks for something.
    #[doc(alias("GDB_HandleReadQuery", "GDB_HandleQuery"))]
    const QUERIES: [(&'static str, Command<'s, P>); 10] = [
        ("Supported", Self::query_features),
        ("Xfer", Self::query_transfer),
        ("Attached", |session, _| {
            let is_created = session.flags.contains(Flags::CREATED);
            session.reply_text(if is_created { "0" } else { "1" })
        }),
        ("fThreadInfo", |session, _| session.query_first_threads()),
        ("sThreadInfo", |session, _| session.query_next_threads()),
        ("ThreadExtraInfo", Self::query_thread_info),
        ("GetTLSAddr", Self::query_local_storage),
        ("C", |session, _| session.query_current_thread()),
        ("Search", Self::query_search),
        ("Rcmd", Self::query_command),
    ];

    /// `Q` changes something about the connection.
    #[doc(alias = "GDB_HandleWriteQuery")]
    const SETTINGS: [(&'static str, Command<'s, P>); 3] = [
        ("StartNoAckMode", |session, _| {
            session.is_no_ack_requested = true;
            session.reply_ok()
        }),
        ("ThreadEvents", Self::set_thread_events),
        ("CatchSyscalls", Self::catch_syscalls),
    ];

    /// `v` starts commands with long names.
    #[doc(alias = "GDB_HandleVerboseCommand")]
    const VERBOSE: [(&'static str, Command<'s, P>); 6] = [
        ("Attach", Self::handle_attach),
        ("Cont?", |session, _| session.reply_text("vCont;c;C")),
        ("Cont", Self::handle_continue_threads),
        ("File", Self::handle_file),
        ("Run", Self::handle_run),
        ("Kill", Self::handle_kill_process),
    ];

    /// Runs a command. `request` starts with its name.
    #[doc(alias = "GDB_GetCommandHandler")]
    pub fn handle(&mut self, request: Request<'_>) -> Reply {
        let name = request.at(0);
        let mut commands = Self::COMMANDS.iter();
        match commands.find(|(known, _)| *known == name) {
            Some((_, command)) => command(self, request.skip(1)),
            None => self.reply_empty(),
        }
    }

    /// Runs the one of `commands` whose name comes before one of `separators` or the end.
    #[inline(never)]
    pub fn run_named(
        &mut self,
        commands: &[(&str, Command<'s, P>)],
        separators: &[u8],
        request: Request<'_>,
    ) -> Reply {
        if request.is_empty() {
            return Err(Errno::Malformed);
        }
        let (name, rest) = request.split(separators);
        let rest = rest.unwrap_or(request.skip(name.len()));
        match find(commands, name) {
            Some(command) => command(self, rest),
            None => self.reply_empty(),
        }
    }

    /// `!` keeps the connection open when there is no process any more.
    #[doc(alias = "GDB_HandleEnableExtendedMode")]
    fn enable_extended_mode(&mut self) -> Reply {
        let last_port = FIRST_PORT + PROCESSES as u16 - 1;
        if !(FIRST_PORT..=last_port).contains(&self.port) {
            return self.reply_empty();
        }
        self.flags |= Flags::EXTENDED_REMOTE;
        self.reply_ok()
    }

    #[doc(alias = "GDB_HandleQuerySupported")]
    fn query_features(&mut self, request: Request<'_>) -> Reply {
        // The original only compares as many characters as the client sent, even if that is none.
        let mut features = request.text().split(|&byte| byte == b';');
        if features.any(|feature| b"multiprocess+".starts_with(feature)) {
            self.has_process_ids = true;
        }
        self.reply(format_args!(
            "PacketSize={CONTENT_SIZE:x};\
             qXfer:features:read+;qXfer:osdata:read+;\
             QStartNoAckMode+;QThreadEvents+;QCatchSyscalls+;\
             vContSupported+;swbreak+;multiprocess+"
        ))
    }

    /// `Z` adds a breakpoint or watchpoint, `z` removes it.
    #[doc(alias = "GDB_HandleToggleStopPoint")]
    fn set_stop_point(&mut self, request: Request<'_>, is_added: bool) -> Reply {
        let ([kind, address, size], rest) = request.hex(b",,;")?;
        let access = match kind {
            0 if matches!(size, 2 | 4) => {
                if is_added {
                    let is_persistent = rest.text().starts_with(b";cmds:1");
                    self.add_breakpoint(address, size == 2, is_persistent)?;
                } else {
                    self.remove_breakpoint(address)?;
                }
                return self.reply_ok();
            }
            2 => Access::Write,
            3 => Access::Read,
            4 => Access::Any,
            _ => return self.reply_empty(),
        };
        if is_added {
            self.add_watchpoint(address, size, access)?;
        } else {
            self.remove_watchpoint(address, access)?;
        }
        self.reply_ok()
    }
}
