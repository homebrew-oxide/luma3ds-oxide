// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The connection to one client and the process that it debugs.

use core::net::Ipv4Addr;
use core::ops::{Deref, DerefMut};

use bitflags::bitflags;
use ctru_sys::svc::{DebugEvent, DebugEventInfo, DebugFlags};
use ctru_sys::{RawHandle, Result, ResultCode};

use crate::breakpoints::Breakpoints;
use crate::events::Then;
use crate::files::Files;
use crate::hio::HioRequest;
use crate::packet::Packet;
use crate::platform::Platform;
use crate::server::Server;
use crate::text::Text;
use crate::threads::Threads;

bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct Flags: u32 {
        /// The user chose the process on the console.
        const SELECTED = 1 << 0;
        /// A client is connected.
        const USED = 1 << 1;
        /// The client can attach to other processes and stays connected without one.
        const EXTENDED_REMOTE = 1 << 2;
        /// Packets are not acknowledged.
        const NO_ACK = 1 << 3;
        /// The process runs.
        const CONTINUING = 1 << 4;
        /// The process ends when the debugger detaches.
        const TERMINATE = 1 << 5;
        /// The process has not run yet when the debugger attaches.
        const ATTACHED_AT_START = 1 << 6;
        /// The client started the process.
        const CREATED = 1 << 7;

        const ALLOCATED = Self::SELECTED.bits() | Self::USED.bits();
        /// What stays when the process is gone and the client is not.
        #[doc(alias = "GDB_FLAG_PROC_RESTART_MASK")]
        const CONNECTION = Self::USED.bits() | Self::EXTENDED_REMOTE.bits() | Self::NO_ACK.bits();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(alias = "GDBState")]
pub(crate) enum State {
    Disconnected,
    Connected,
    Attached,
    Detaching,
}

/// A program to start for the debugger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Launch {
    pub title_id: u64,
    pub media_type: u8,
    pub flags: u32,
}

/// What the monitor waits for.
#[doc(alias = "eventToWaitFor")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Watch {
    /// A process.
    Nothing,
    /// The client, which has to let the process run.
    Stopped,
    /// An event of the process.
    Running,
}

/// How a process ended. With these numbers `None` is zero, see [`LastEvent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProcessEnd {
    Exited = 1,
    Terminated = 2,
}

/// The last event of a process, if there is one.
///
/// Because of the fixed layout this is all zero without an event, which an `Option` is not. If
/// everything in a new server is zero, the program file does not have to contain it.
#[derive(Clone, Copy)]
#[repr(u8)]
pub(crate) enum LastEvent {
    None,
    Some(DebugEventInfo),
}

impl LastEvent {
    pub const fn get(self) -> Option<DebugEventInfo> {
        match self {
            Self::None => None,
            Self::Some(event) => Some(event),
        }
    }
}

/// The order of the fields keeps the small ones close to the start, where a single instruction
/// reaches them.
#[doc(alias = "GDBContext")]
#[repr(C)]
pub(crate) struct Context<P: Platform> {
    pub flags: Flags,
    pub state: State,
    pub watch: Watch,
    /// The client let the process run, and the monitor does not know that yet. As in the original,
    /// this also happens without a process and then counts for the next one.
    #[doc(alias = "continuedEvent")]
    pub is_continued: bool,
    /// An acknowledgment was read, but nothing after it.
    pub is_acknowledged: bool,
    /// [`Flags::NO_ACK`] follows with the next packet.
    #[doc(alias = "noAckSent")]
    pub is_no_ack_requested: bool,
    #[doc(alias = "multiprocessExtEnabled")]
    pub has_process_ids: bool,
    pub reports_threads: bool,
    #[doc(alias = "enableExternalMemoryAccess")]
    pub has_system_memory: bool,
    /// Zero without a port.
    pub port: u16,
    pub client: Ipv4Addr,
    pub socket: Option<P::Socket>,

    pub process: u32,
    pub debug: Option<P::Handle>,
    /// How to start the process again.
    pub launch: Option<Launch>,
    pub end: Option<ProcessEnd>,
    #[doc(alias = "latestDebugEvent")]
    pub last_event: LastEvent,

    /// These are zero without a thread.
    pub current_thread: u32,
    pub selected_thread: u32,
    pub thread_to_continue: u32,
    #[doc(alias = "threadListDataPos")]
    pub thread_list_position: usize,

    pub hio: Option<HioRequest>,
    pub files: Files<P::File>,
    pub packet: Packet,
    pub breakpoints: Breakpoints,
    pub threads: Threads,
    pub thread_list: Text<[u8; 0x800]>,
    pub memory_list: Text<[u8; 0x800]>,
    pub process_list: Text<[u8; 0x1800]>,
}

/// What the kernel returns for a handle that does not exist.
const NO_PROCESS: ResultCode = ResultCode(0xd8e0_07f7_u32 as i32);

/// What a debugged process reports.
const DEBUG_FLAGS: DebugFlags = DebugFlags::SIGNAL_FAULT_EXCEPTION_EVENTS
    .union(DebugFlags::INHIBIT_USER_CPU_EXCEPTION_HANDLERS);

impl<P: Platform> Context<P> {
    #[doc(alias = "GDB_InitializeContext")]
    pub const fn new() -> Self {
        Self {
            socket: None,
            client: Ipv4Addr::UNSPECIFIED,
            port: 0,
            flags: Flags::empty(),
            state: State::Disconnected,
            is_acknowledged: false,
            is_no_ack_requested: false,
            packet: Packet::new(),
            process: 0,
            debug: None,
            watch: Watch::Nothing,
            is_continued: false,
            launch: None,
            end: None,
            last_event: LastEvent::None,
            threads: Threads::new(),
            current_thread: 0,
            selected_thread: 0,
            thread_to_continue: 0,
            has_process_ids: false,
            reports_threads: false,
            has_system_memory: false,
            breakpoints: Breakpoints::new(),
            hio: None,
            files: Files::new(),
            thread_list: Text::new(),
            thread_list_position: 0,
            memory_list: Text::new(),
            process_list: Text::new(),
        }
    }

    pub fn is_allocated(&self) -> bool {
        self.flags.intersects(Flags::ALLOCATED)
    }

    /// The thread that commands without a thread mean.
    pub fn select_thread(&mut self) -> u32 {
        if self.selected_thread == 0 {
            self.selected_thread = self.current_thread;
        }
        self.selected_thread
    }

    /// Prepares the context for its next use.
    pub fn reset(&mut self) {
        self.socket = None;
        self.port = 0;
        self.has_system_memory = false;
        self.flags = Flags::empty();
        self.state = State::Disconnected;
        self.reports_threads = false;
        self.has_process_ids = false;
        self.last_event = LastEvent::None;
        self.memory_list.clear();
        self.process_list.clear();
        self.files.close_all();
    }
}

/// A locked context and what its commands work with.
pub(crate) struct Session<'a, P: Platform> {
    pub server: &'a Server<P>,
    pub platform: &'a P,
    pub context: &'a mut Context<P>,
    /// How many bytes come after the packet in its buffer.
    pub behind: usize,
    /// If a command sets this, the debugger lets go of the process, but the client stays. The
    /// context has to be unlocked for a moment before that.
    pub then: Option<Then>,
}

impl<P: Platform> Deref for Session<'_, P> {
    type Target = Context<P>;

    fn deref(&self) -> &Context<P> {
        self.context
    }
}

impl<P: Platform> DerefMut for Session<'_, P> {
    fn deref_mut(&mut self) -> &mut Context<P> {
        self.context
    }
}

impl<P: Platform> Session<'_, P> {
    pub fn debug(&self) -> Result<&P::Handle> {
        self.context.debug.as_ref().ok_or(NO_PROCESS)
    }

    pub fn debug_id(&self) -> RawHandle {
        self.context.debug.as_ref().map_or(RawHandle(0), P::raw)
    }

    pub fn next_event(&self) -> Result<DebugEventInfo> {
        self.platform.next_event(self.debug()?)
    }

    fn keep_event(&mut self, mut event: DebugEventInfo) {
        self.prepare_event(&mut event);
        self.last_event = LastEvent::Some(event);
    }

    /// Lets the process run after an event.
    pub fn continue_event(&self) -> Result {
        self.platform.continue_event(self.debug()?, DEBUG_FLAGS)
    }

    /// Starts to debug the process, which is stopped afterwards.
    #[doc(alias = "GDB_AttachToProcess")]
    pub fn attach(&mut self) -> Result {
        let is_at_start = self.flags.contains(Flags::ATTACHED_AT_START);
        if !is_at_start {
            self.debug = Some(self.platform.debug_process(self.process)?);
        }
        self.end = None;

        if is_at_start {
            // The process itself, the stop because of the debugger, and later the main thread.
            for is_thread in [false, false, true] {
                if is_thread {
                    self.server.wait_for(self.platform, self.debug_id())?;
                }
                let event = self.next_event()?;
                self.keep_event(event);
                if !is_thread {
                    self.continue_event()?;
                }
            }
        } else {
            // The process and all of its threads come before the stop because of the debugger.
            while let Ok(event) = self.next_event() {
                if matches!(event.event, DebugEvent::Exception(_)) {
                    self.last_event = LastEvent::Some(event);
                    break;
                }
                self.keep_event(event);
                let _ = self.continue_event();
            }
        }
        self.state = State::Attached;
        if self.watch == Watch::Nothing {
            self.watch = Watch::Stopped;
        }
        self.server.update_monitor(self.platform);
        Ok(())
    }

    #[doc(alias = "GDB_CreateProcess")]
    pub fn launch(&mut self, launch: Launch) -> Result {
        self.debug = None;
        self.debug = Some(self.platform.launch(&launch)?);
        self.flags |= Flags::CREATED | Flags::ATTACHED_AT_START;
        self.launch = Some(launch);
        self.attach()
    }

    /// Lets go of the process, which runs on or ends.
    #[doc(alias = "GDB_DetachFromProcess")]
    pub fn detach(&mut self) {
        self.remove_breakpoints();
        let debug = self.debug_id();
        self.server
            .watchpoints
            .lock()
            .remove_all(self.platform, debug);
        let _ = self.platform.set_syscall_mask(self.process, None);

        let ends = self.flags.contains(Flags::TERMINATE);
        if let Some(debug) = self.debug.take() {
            self.finish_events(&debug);
            if ends {
                self.platform.terminate_process(&debug);
            }
            self.finish_events(&debug);
        }
        if ends {
            self.end = Some(ProcessEnd::Terminated);
        }

        self.watch = Watch::Nothing;
        self.launch = None;
        self.process = 0;
        self.current_thread = 0;
        self.selected_thread = 0;
        self.thread_to_continue = 0;
        self.threads.clear();
        self.thread_list.clear();
        self.thread_list_position = 0;
        self.hio = None;
    }

    fn finish_events(&self, debug: &P::Handle) {
        while self.platform.next_event(debug).is_ok() {}
        let flags = DebugFlags::empty();
        while self.platform.continue_event(debug, flags).is_ok() {}
    }
}
