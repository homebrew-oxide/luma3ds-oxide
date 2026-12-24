// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Threads and how packets name them.

use core::fmt::{self, Display, Formatter, Write};

use ctru_sys::svc::DebugThreadParameter;

use crate::Errno;
use crate::context::{Context, Session};
use crate::packet::{CONTENT_SIZE, Reply, send_part};
use crate::platform::Platform;
use crate::request::Request;

/// Most threads that a process can have.
#[doc(alias = "MAX_DEBUG_THREAD")]
const THREADS: usize = 127;

/// The process ID that stands for all processes.
pub(crate) const ALL_PROCESSES: u32 = u32::MAX;
/// Worse than every real priority.
const NO_PRIORITY: i32 = 65;

/// The value of the scheduling mask of a thread that runs.
const RUNNING: u32 = 1;
/// The value of the scheduling mask of a thread that has ended.
const ENDED: u32 = 2;

#[derive(Clone, Copy, Debug, Default)]
struct Thread {
    id: u32,
    local_storage: u32,
}

/// The threads of the debugged process in the order in which they were created.
pub(crate) struct Threads {
    all: [Thread; THREADS],
    len: usize,
    /// How many there have been so far.
    #[doc(alias = "totalNbCreatedThreads")]
    pub created: u32,
}

impl Threads {
    pub const fn new() -> Self {
        const NONE: Thread = Thread {
            id: 0,
            local_storage: 0,
        };
        Self {
            all: [NONE; THREADS],
            len: 0,
            created: 0,
        }
    }

    pub fn clear(&mut self) {
        self.len = 0;
        self.created = 0;
    }

    /// Adds a thread, unless there are too many.
    pub fn add(&mut self, id: u32, local_storage: u32) {
        if let Some(thread) = self.all.get_mut(self.len) {
            *thread = Thread { id, local_storage };
            self.len += 1;
            self.created += 1;
        }
    }

    pub fn remove(&mut self, id: u32) {
        let index = self.ids().position(|thread| thread == id);
        if let Some(index) = index {
            self.all.copy_within(index + 1..self.len, index);
            self.len -= 1;
        }
    }

    pub fn ids(&self) -> impl Iterator<Item = u32> {
        self.all[..self.len].iter().map(|thread| thread.id)
    }

    /// Address of the thread local storage.
    pub fn local_storage(&self, id: u32) -> Option<u32> {
        let mut threads = self.all[..self.len].iter();
        threads
            .find(|thread| thread.id == id)
            .map(|thread| thread.local_storage)
    }
}

/// A thread in the form that the client expects.
pub(crate) struct ThreadId {
    process: Option<u32>,
    thread: u32,
}

impl Display for ThreadId {
    #[doc(alias = "GDB_EncodeThreadId")]
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if let Some(process) = self.process {
            write!(f, "p{process:x}.")?;
        }
        write!(f, "{:x}", self.thread)
    }
}

/// Process IDs start with 1 for the client, because 0 has a meaning there.
#[doc(alias = "GDB_ConvertFromRealPid")]
pub(crate) const fn to_client(process: u32) -> u32 {
    process.wrapping_add(1)
}

#[doc(alias = "GDB_ConvertToRealPid")]
pub(crate) const fn from_client(process: u32) -> u32 {
    process.wrapping_sub(1)
}

impl<P: Platform> Context<P> {
    pub fn thread_id(&self, thread: u32) -> ThreadId {
        ThreadId {
            process: self.has_process_ids.then(|| to_client(self.process)),
            thread,
        }
    }

    /// Reads a process and a thread, which is zero for all or any of them. Returns them with what
    /// follows, which is `last` or the end of the packet.
    #[doc(alias = "GDB_ParseThreadId")]
    pub fn parse_thread<'a>(&self, text: Request<'a>, last: u8) -> Option<(u32, u32, Request<'a>)> {
        let mut process = self.process;
        let mut rest = text;
        if self.has_process_ids {
            if rest.at(0) != b'p' {
                // A process without a thread.
                if rest.text() == b"-1" {
                    return Some((ALL_PROCESSES, 0, rest.skip(2)));
                }
                let ([process], rest) = rest.hex(0)?;
                return Some((from_client(process), 0, rest));
            }
            rest = rest.skip(1);
            if rest.text().starts_with(b"-1.") {
                process = ALL_PROCESSES;
                rest = rest.skip(3);
            } else {
                let ([id], after) = rest.hex(b'.')?;
                process = from_client(id);
                rest = after.skip(1);
            }
        }

        let (thread, rest) = if rest.text().starts_with(b"-1") {
            (0, rest.skip(2))
        } else {
            let ([thread], rest) = rest.hex(last)?;
            (thread, rest)
        };
        if process == ALL_PROCESSES && thread != 0 {
            return None;
        }
        Some((process, thread, rest))
    }

    /// Reads one thread of the debugged process.
    #[doc(alias = "GDB_ParseDecodeSingleThreadId")]
    fn parse_own_thread(&self, text: Request<'_>) -> Option<u32> {
        let (process, thread, _) = self.parse_thread(text, 0)?;
        (process == self.process && thread != 0).then_some(thread)
    }
}

impl<P: Platform> Session<'_, P> {
    pub fn thread_parameter(&self, thread: u32, parameter: DebugThreadParameter) -> Option<u32> {
        let debug = self.debug().ok()?;
        self.platform
            .thread_parameter(debug, thread, parameter)
            .ok()
    }

    /// The priority that the thread has at the moment.
    #[doc(alias = "GDB_GetDynamicThreadPriority")]
    pub fn thread_priority(&self, thread: u32) -> i32 {
        let process = self.platform.open_process(self.process).ok();
        process
            .and_then(|process| self.platform.thread_priority(&process, thread))
            .unwrap_or(NO_PRIORITY)
    }

    pub fn is_running(&self, thread: u32) -> bool {
        self.thread_parameter(thread, DebugThreadParameter::SchedulingMaskLow) == Some(RUNNING)
    }

    /// Guesses which of `threads` the user means: the one that runs, or that would run next.
    #[doc(alias = "GDB_GetCurrentThreadFromList")]
    pub fn best_thread(&self, threads: impl Iterator<Item = u32>) -> Option<u32> {
        threads.min_by_key(|&thread| {
            let priority = self.thread_parameter(thread, DebugThreadParameter::Priority);
            (
                !self.is_running(thread),
                self.thread_priority(thread),
                priority.map_or(NO_PRIORITY, |priority| priority as i32),
            )
        })
    }

    /// Whether the kernel still knows the thread.
    fn is_alive(&self, thread: u32) -> bool {
        self.thread_parameter(thread, DebugThreadParameter::SchedulingMaskLow)
            .is_some_and(|mask| mask != ENDED)
    }

    /// `H` selects the thread that other commands work with.
    #[doc(alias = "GDB_HandleSetThreadId")]
    pub fn set_thread(&mut self, request: Request<'_>) -> Reply {
        let (for_continuing, error) = match request.at(0) {
            b'g' => (false, Errno::Malformed),
            b'c' => (true, Errno::NotPermitted),
            _ => return self.reply_error(Errno::NotPermitted),
        };
        let Some((process, thread, _)) = self.parse_thread(request.skip(1), 0) else {
            return self.reply_error(Errno::Malformed);
        };
        if process != ALL_PROCESSES && process != self.process {
            return self.reply_error(error);
        }
        if for_continuing {
            self.thread_to_continue = thread;
        } else {
            self.selected_thread = thread;
        }
        self.reply_ok()
    }

    /// `T` asks whether a thread is alive.
    #[doc(alias = "GDB_HandleIsThreadAlive")]
    pub fn check_thread(&mut self, request: Request<'_>) -> Reply {
        let Some(thread) = self.parse_own_thread(request) else {
            return self.reply_error(Errno::Malformed);
        };
        let is_alive = self.is_alive(thread);
        self.reply_result(is_alive.then_some(()).ok_or(Errno::NotPermitted))
    }

    #[doc(alias = "GDB_HandleQueryCurrentThreadId")]
    pub fn query_current_thread(&mut self) -> Reply {
        if self.current_thread == 0 {
            self.current_thread = self.best_thread(self.threads.ids()).unwrap_or(0);
        }
        if self.current_thread == 0 {
            return self.reply_error(Errno::NotPermitted);
        }
        let id = self.thread_id(self.current_thread);
        self.reply(format_args!("QC{id}"))
    }

    #[doc(alias = "GDB_GenerateThreadListData")]
    fn list_threads(&mut self) {
        for index in 0..self.threads.len {
            let thread = self.threads.all[index].id;
            if !self.is_alive(thread) {
                continue;
            }
            let id = self.thread_id(thread);
            let list = &mut self.thread_list;
            let separator = if list.is_empty() { "" } else { "," };
            if list
                .push_whole(|list| write!(list, "{separator}{id}"))
                .is_err()
            {
                break;
            }
        }
    }

    /// `qfThreadInfo` starts the list of threads.
    #[doc(alias = "GDB_HandleQueryfThreadInfo")]
    pub fn query_first_threads(&mut self) -> Reply {
        if self.thread_list.is_empty() {
            self.list_threads();
        }
        self.query_next_threads()
    }

    /// `qsThreadInfo` continues the list.
    #[doc(alias("GDB_HandleQuerysThreadInfo", "GDB_SendThreadData"))]
    pub fn query_next_threads(&mut self) -> Reply {
        const MOST: usize = CONTENT_SIZE - 1;

        let context = &mut *self.context;
        let list = context.thread_list.as_bytes();
        let offset = context.thread_list_position;
        let rest = list.get(offset..).unwrap_or_default();
        let length = if rest.len() <= MOST {
            rest.len()
        } else {
            // The original stops one character before the comma. Debuggers put the parts together.
            let comma = rest[..=MOST].iter().rposition(|&byte| byte == b',');
            comma.unwrap_or(0).saturating_sub(1)
        };
        let is_last = rest.is_empty();
        let part = (offset, length);
        let packet = &mut context.packet;
        let reply = send_part(self.platform, context.socket, packet, list, part, true);
        if is_last {
            context.thread_list_position = 0;
            context.thread_list.clear();
        } else {
            context.thread_list_position += length;
        }
        reply
    }

    /// `QThreadEvents` turns reports about new and ended threads on and off.
    #[doc(alias = "GDB_HandleQueryThreadEvents")]
    pub fn set_thread_events(&mut self, request: Request<'_>) -> Reply {
        self.reports_threads = match request.at(0) {
            b'0' => false,
            b'1' => true,
            _ => return self.reply_error(Errno::Malformed),
        };
        self.reply_ok()
    }

    /// `qThreadExtraInfo` describes a thread for the user.
    #[doc(alias = "GDB_HandleQueryThreadExtraInfo")]
    pub fn query_thread_info(&mut self, request: Request<'_>) -> Reply {
        let Some(thread) = self.parse_own_thread(request) else {
            return self.reply_error(Errno::Malformed);
        };
        let info = ThreadInfo {
            local_storage: self.threads.local_storage(thread).unwrap_or(0),
            is_running: self
                .thread_parameter(thread, DebugThreadParameter::SchedulingMaskLow)
                .map(|mask| mask == RUNNING),
            priority: Some(self.thread_priority(thread)).filter(|&value| value != NO_PRIORITY),
            base_priority: self.thread_parameter(thread, DebugThreadParameter::Priority),
            ideal_core: self.thread_parameter(thread, DebugThreadParameter::IdealProcessor),
            core: self.thread_parameter(thread, DebugThreadParameter::CreatorProcessor),
        };
        self.reply_output(|output| write!(output, "{info}"))
    }

    /// `qGetTLSAddr` asks for an address in the thread local storage of a thread.
    #[doc(alias = "GDB_HandleQueryGetTLSAddr")]
    pub fn query_local_storage(&mut self, request: Request<'_>) -> Reply {
        let Some(([thread, offset, _module], _)) = request.hex(0) else {
            return self.reply_error(Errno::Malformed);
        };
        match self.threads.local_storage(thread) {
            None | Some(0) => self.reply_error(Errno::Invalid),
            Some(address) => self.reply(format_args!("{:08x}", address.wrapping_add(offset))),
        }
    }
}

/// `None` stands for what the kernel does not tell.
struct ThreadInfo {
    local_storage: u32,
    is_running: Option<bool>,
    priority: Option<i32>,
    base_priority: Option<u32>,
    ideal_core: Option<u32>,
    core: Option<u32>,
}

impl Display for ThreadInfo {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "TLS: 0x{:08x}", self.local_storage)?;
        f.write_str(match self.is_running {
            Some(true) => ", running, ",
            Some(false) => ", idle, ",
            None => "",
        })?;
        if let Some(priority) = self.priority {
            write!(f, "dynamic prio.: {priority}, ")?;
        }
        if let Some(priority) = self.base_priority {
            write!(f, "static prio.: {}, ", priority as i32)?;
        }
        if let Some(core) = self.ideal_core {
            write!(f, "ideal core: {core}, ")?;
        }
        if let Some(core) = self.core {
            write!(f, "running on core {core}")?;
        }
        Ok(())
    }
}
