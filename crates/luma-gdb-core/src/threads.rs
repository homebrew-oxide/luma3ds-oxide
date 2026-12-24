// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Threads and how packets name them.

use core::fmt::{self, Display, Formatter};

use ctru_sys::svc::DebugThreadParameter;

use crate::Errno;
use crate::context::{Context, Session};
use crate::packet::{CONTENT_SIZE, Reply};
use crate::platform::Platform;
use crate::request::Request;
use crate::text::Text;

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

/// The threads of the debugged process in the order in which they were created.
pub(crate) struct Threads {
    len: usize,
    /// How many there have been so far.
    #[doc(alias = "totalNbCreatedThreads")]
    pub created: u32,
    ids: [u32; THREADS],
    local_storages: [u32; THREADS],
}

impl Threads {
    pub const fn new() -> Self {
        Self {
            len: 0,
            created: 0,
            ids: [0; THREADS],
            local_storages: [0; THREADS],
        }
    }

    pub fn clear(&mut self) {
        self.len = 0;
        self.created = 0;
    }

    /// Adds a thread, unless there are too many.
    pub fn add(&mut self, id: u32, local_storage: u32) {
        if self.len < THREADS {
            self.ids[self.len] = id;
            self.local_storages[self.len] = local_storage;
            self.len += 1;
            self.created += 1;
        }
    }

    pub fn remove(&mut self, id: u32) {
        if let Some(index) = self.find(id) {
            self.ids.copy_within(index + 1..self.len, index);
            self.local_storages.copy_within(index + 1..self.len, index);
            self.len -= 1;
        }
    }

    pub fn ids(&self) -> &[u32] {
        &self.ids[..self.len]
    }

    fn find(&self, id: u32) -> Option<usize> {
        self.ids().iter().position(|&thread| thread == id)
    }

    /// Address of the thread local storage.
    pub fn local_storage(&self, id: u32) -> Option<u32> {
        self.find(id).map(|index| self.local_storages[index])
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

/// The threads that the client is told about. It reads their list in parts, which stay the same up
/// to the last one.
#[doc(alias = "threadListData")]
pub(crate) struct ThreadList {
    len: usize,
    /// How much of the text the client has read.
    #[doc(alias = "threadListDataPos")]
    position: usize,
    process: Option<u32>,
    ids: [u32; THREADS],
}

impl ThreadList {
    pub const fn new() -> Self {
        Self {
            len: 0,
            position: 0,
            process: None,
            ids: [0; THREADS],
        }
    }

    pub fn clear(&mut self) {
        self.len = 0;
        self.position = 0;
    }

    fn write(&self, out: &mut Text<0x800>) {
        let mut separator = "";
        for &thread in &self.ids[..self.len] {
            let process = self.process;
            let id = ThreadId { process, thread };
            if out.push_whole(format_args!("{separator}{id}")).is_err() {
                break;
            }
            separator = ",";
        }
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

/// Reads an ID that ends at `last` or with the packet, or `-1`, which stands for all.
fn parse_id(text: Request<'_>, last: u8) -> Result<(Option<u32>, Request<'_>), Errno> {
    if text.at(0) == b'-' && text.at(1) == b'1' {
        return Ok((None, text.skip(2)));
    }
    let ([id], rest) = text.hex(&[last])?;
    Ok((Some(id), rest))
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
    #[inline(never)]
    pub fn parse_thread<'a>(
        &self,
        text: Request<'a>,
        last: u8,
    ) -> Result<(u32, u32, Request<'a>), Errno> {
        let mut process = self.process;
        let mut rest = text;
        if self.has_process_ids {
            let has_thread = rest.at(0) == b'p';
            let end = if has_thread { b'.' } else { 0 };
            let (id, after) = parse_id(rest.skip(has_thread.into()), end)?;
            if id.is_none() && after.at(0) != end {
                return Err(Errno::Malformed);
            }
            process = id.map_or(ALL_PROCESSES, from_client);
            if !has_thread {
                return Ok((process, 0, after));
            }
            rest = after.skip(1);
        }
        let (thread, rest) = parse_id(rest, last)?;
        if process == ALL_PROCESSES && thread.unwrap_or(0) != 0 {
            return Err(Errno::Malformed);
        }
        Ok((process, thread.unwrap_or(0), rest))
    }

    /// Reads one thread of the debugged process.
    #[doc(alias = "GDB_ParseDecodeSingleThreadId")]
    fn parse_own_thread(&self, text: Request<'_>) -> Option<u32> {
        let (process, thread, _) = self.parse_thread(text, 0).ok()?;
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

    /// Guesses which of `threads` the user means: the one that runs, or that would run next. Returns
    /// zero if there is none. Everything below one stands for no thread.
    #[doc(alias = "GDB_GetCurrentThreadFromList")]
    #[inline(never)]
    pub fn best_thread(&self, threads: &[u32]) -> u32 {
        let mut best = 0;
        let mut best_order = (true, i32::MAX, i32::MAX);
        for &thread in threads {
            if thread as i32 <= 0 {
                continue;
            }
            let priority = self.thread_parameter(thread, DebugThreadParameter::Priority);
            let order = (
                !self.is_running(thread),
                self.thread_priority(thread),
                priority.map_or(NO_PRIORITY, |priority| priority as i32),
            );
            if order < best_order {
                best = thread;
                best_order = order;
            }
        }
        best
    }

    /// Selects a thread if there is none yet.
    pub fn choose_any_thread(&mut self) {
        if self.current_thread == 0 {
            self.current_thread = self.best_thread(self.threads.ids());
        }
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
            _ => return Err(Errno::NotPermitted),
        };
        let (process, thread, _) = self.parse_thread(request.skip(1), 0)?;
        if process != ALL_PROCESSES && process != self.process {
            return Err(error);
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
        let thread = self.parse_own_thread(request);
        let thread = thread.ok_or(Errno::Malformed)?;
        if !self.is_alive(thread) {
            return Err(Errno::NotPermitted);
        }
        self.reply_ok()
    }

    #[doc(alias = "GDB_HandleQueryCurrentThreadId")]
    pub fn query_current_thread(&mut self) -> Reply {
        self.choose_any_thread();
        if self.current_thread == 0 {
            return Err(Errno::NotPermitted);
        }
        let id = self.thread_id(self.current_thread);
        self.reply(format_args!("QC{id}"))
    }

    #[doc(alias = "GDB_GenerateThreadListData")]
    fn list_threads(&mut self) {
        self.thread_list.process = self.thread_id(0).process;
        for index in 0..self.threads.len {
            let thread = self.threads.ids[index];
            if self.is_alive(thread) {
                let list = &mut self.thread_list;
                list.ids[list.len] = thread;
                list.len += 1;
            }
        }
    }

    /// `qfThreadInfo` starts the list of threads.
    #[doc(alias = "GDB_HandleQueryfThreadInfo")]
    pub fn query_first_threads(&mut self) -> Reply {
        if self.thread_list.len == 0 {
            self.list_threads();
        }
        self.query_next_threads()
    }

    /// `qsThreadInfo` continues the list. Its last part has no threads.
    #[doc(alias("GDB_HandleQuerysThreadInfo", "GDB_SendThreadData"))]
    pub fn query_next_threads(&mut self) -> Reply {
        const MOST: usize = CONTENT_SIZE - 1;

        let context = &mut *self.context;
        let list = &mut context.thread_list;
        let mut text = Text::new();
        list.write(&mut text);
        let rest = text.as_bytes().get(list.position..).unwrap_or_default();
        let length = if rest.len() <= MOST {
            rest.len()
        } else {
            // The original stops one character before the comma. Debuggers put the parts together.
            let comma = rest[..=MOST].iter().rposition(|&byte| byte == b',');
            comma.unwrap_or(0).saturating_sub(1)
        };
        if rest.is_empty() {
            list.clear();
        } else {
            list.position += length;
        }
        let kind = if rest.is_empty() { b"l" } else { b"m" };
        context.packet.start().push(kind).push(&rest[..length]);
        self.send_packet()
    }

    /// `QThreadEvents` turns reports about new and ended threads on and off.
    #[doc(alias = "GDB_HandleQueryThreadEvents")]
    pub fn set_thread_events(&mut self, request: Request<'_>) -> Reply {
        self.reports_threads = match request.at(0) {
            b'0' => false,
            b'1' => true,
            _ => return Err(Errno::Malformed),
        };
        self.reply_ok()
    }

    /// `qThreadExtraInfo` describes a thread for the user.
    #[doc(alias = "GDB_HandleQueryThreadExtraInfo")]
    pub fn query_thread_info(&mut self, request: Request<'_>) -> Reply {
        let thread = self.parse_own_thread(request);
        let thread = thread.ok_or(Errno::Malformed)?;
        let local_storage = self.threads.local_storage(thread).unwrap_or(0);
        self.packet
            .start_output()
            .format(format_args!("TLS: 0x{local_storage:08x}"));
        // The kernel does not tell some of these for each thread.
        let mask = self.thread_parameter(thread, DebugThreadParameter::SchedulingMaskLow);
        if let Some(mask) = mask {
            let is_running = mask == RUNNING;
            let text: &[u8] = if is_running {
                b", running, "
            } else {
                b", idle, "
            };
            self.packet.push_text(text);
        }
        let priority = self.thread_priority(thread);
        if priority != NO_PRIORITY {
            self.packet
                .format(format_args!("dynamic prio.: {priority}, "));
        }
        if let Some(priority) = self.thread_parameter(thread, DebugThreadParameter::Priority) {
            self.packet
                .format(format_args!("static prio.: {}, ", priority as i32));
        }
        if let Some(core) = self.thread_parameter(thread, DebugThreadParameter::IdealProcessor) {
            self.packet.format(format_args!("ideal core: {core}, "));
        }
        if let Some(core) = self.thread_parameter(thread, DebugThreadParameter::CreatorProcessor) {
            self.packet.format(format_args!("running on core {core}"));
        }
        self.send_packet()
    }

    /// `qGetTLSAddr` asks for an address in the thread local storage of a thread.
    #[doc(alias = "GDB_HandleQueryGetTLSAddr")]
    pub fn query_local_storage(&mut self, request: Request<'_>) -> Reply {
        let ([thread, offset, _module], _) = request.hex(b",,\0")?;
        match self.threads.local_storage(thread) {
            None | Some(0) => Err(Errno::Invalid),
            Some(address) => self.reply(format_args!("{:08x}", address.wrapping_add(offset))),
        }
    }
}
