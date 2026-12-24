// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Finds out what a packet asks for.

use crate::Errno;
use crate::context::{Flags, Session};
use crate::events::Step;
use crate::packet::{CONTENT_SIZE, Reply};
use crate::platform::Platform;
use crate::request::Request;
use crate::watchpoints::Access;
use crate::{FIRST_PORT, PROCESSES};

impl<P: Platform> Session<'_, P> {
    /// Runs a command. `request` starts with its name.
    #[doc(alias = "GDB_GetCommandHandler")]
    pub fn handle(&mut self, request: Request<'_>) -> Step {
        let rest = request.skip(1);
        Step::Done(match request.at(0) {
            b'?' => self.query_stop_reason(),
            b'!' => self.enable_extended_mode(),
            b'c' | b'C' => self.handle_continue(request),
            b'D' => return self.handle_detach(rest),
            b'F' => self.finish_hio(rest),
            b'g' => self.read_registers(),
            b'G' => self.write_registers(rest),
            b'H' => self.set_thread(rest),
            b'k' => return self.handle_kill(),
            b'm' => self.send_memory(rest),
            b'M' => self.receive_memory(rest),
            b'p' => self.read_register(rest),
            b'P' => self.write_register(rest),
            b'q' => self.handle_query(rest),
            b'Q' => self.handle_setting(rest),
            b'R' => return self.handle_restart(),
            b'T' => self.check_thread(rest),
            b'v' => return self.handle_verbose(rest),
            b'X' => self.receive_binary_memory(rest),
            b'z' => self.set_stop_point(rest, false),
            b'Z' => self.set_stop_point(rest, true),
            _ => self.reply_empty(),
        })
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

    /// `q` asks for something.
    #[doc(alias("GDB_HandleReadQuery", "GDB_HandleQuery"))]
    fn handle_query(&mut self, request: Request<'_>) -> Reply {
        if request.is_empty() {
            return self.reply_error(Errno::Malformed);
        }
        let (name, rest) = request.split(|byte| matches!(byte, b':' | b','));
        let rest = rest.unwrap_or(request.skip(name.len()));
        match name {
            b"Supported" => self.query_features(rest),
            b"Xfer" => self.query_transfer(rest),
            b"Attached" => {
                let is_created = self.flags.contains(Flags::CREATED);
                self.reply(format_args!("{}", u8::from(!is_created)))
            }
            b"fThreadInfo" => self.query_first_threads(),
            b"sThreadInfo" => self.query_next_threads(),
            b"ThreadExtraInfo" => self.query_thread_info(rest),
            b"GetTLSAddr" => self.query_local_storage(rest),
            b"C" => self.query_current_thread(),
            b"Search" => self.query_search(rest),
            b"Rcmd" => self.query_command(rest),
            _ => self.reply_empty(),
        }
    }

    /// `Q` changes something about the connection.
    #[doc(alias = "GDB_HandleWriteQuery")]
    fn handle_setting(&mut self, request: Request<'_>) -> Reply {
        if request.is_empty() {
            return self.reply_error(Errno::Malformed);
        }
        let (name, rest) = request.split(|byte| matches!(byte, b':' | b','));
        let rest = rest.unwrap_or(request.skip(name.len()));
        match name {
            b"StartNoAckMode" => {
                self.is_no_ack_requested = true;
                self.reply_ok()
            }
            b"ThreadEvents" => self.set_thread_events(rest),
            b"CatchSyscalls" => self.catch_syscalls(rest),
            _ => self.reply_empty(),
        }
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

    /// `v` starts commands with long names.
    #[doc(alias = "GDB_HandleVerboseCommand")]
    fn handle_verbose(&mut self, request: Request<'_>) -> Step {
        if request.is_empty() {
            return Step::Done(self.reply_error(Errno::Malformed));
        }
        let (name, rest) = request.split(|byte| matches!(byte, b';' | b':'));
        let has_nothing = Request::new(&[], 0);
        Step::Done(match name {
            b"Attach" => return self.handle_attach(rest.unwrap_or(has_nothing)),
            b"Cont?" => self.reply(format_args!("vCont;c;C")),
            b"Cont" => self.handle_continue_threads(rest.unwrap_or(has_nothing)),
            b"File" => self.handle_file(rest.unwrap_or(has_nothing)),
            b"Run" => return self.handle_run(rest.unwrap_or(has_nothing)),
            b"Kill" => return self.handle_kill_process(rest.unwrap_or(has_nothing)),
            _ => self.reply_empty(),
        })
    }

    /// `Z` adds a breakpoint or watchpoint, `z` removes it.
    #[doc(alias = "GDB_HandleToggleStopPoint")]
    fn set_stop_point(&mut self, request: Request<'_>, is_added: bool) -> Reply {
        let Some(([kind, address, size], rest)) = request.hex(b';') else {
            return self.reply_error(Errno::Malformed);
        };
        let access = match kind {
            0 if matches!(size, 2 | 4) => {
                let result = if is_added {
                    let is_persistent = rest.text().starts_with(b";cmds:1");
                    self.add_breakpoint(address, size == 2, is_persistent)
                } else {
                    self.remove_breakpoint(address)
                };
                return self.reply_result(result);
            }
            2 => Access::Write,
            3 => Access::Read,
            4 => Access::Any,
            _ => return self.reply_empty(),
        };
        let result = if is_added {
            self.add_watchpoint(address, size, access)
        } else {
            self.remove_watchpoint(address, access)
        };
        self.reply_result(result)
    }
}
