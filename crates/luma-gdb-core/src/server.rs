// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The server with its connections.

use core::net::Ipv4Addr;
use core::ops::RangeInclusive;
use core::sync::atomic::{
    AtomicBool, AtomicI32, AtomicU32,
    Ordering::{AcqRel, Acquire, Relaxed, Release, SeqCst},
};
use core::time::Duration;

use ctru_sys::sync::{Mutex, MutexGuard, OnceLock};
use ctru_sys::{RawHandle, Result, ResultCode};

use crate::connections::{Client, Connections, PORTS};
use crate::context::{Context, Flags, Session, State, Watch};
use crate::events::Then;
use crate::packet::{Received, Reply};
use crate::platform::{Platform, SocketError};
use crate::request::{BUFFER_SIZE, Request};
use crate::watchpoints::Watchpoints;
use crate::{Errno, FIRST_PORT, NEXT_APPLICATION_PORT, PROCESSES};

/// Ports for processes that are already running.
const PROCESS_PORTS: RangeInclusive<u16> = FIRST_PORT..=NEXT_APPLICATION_PORT - 1;

/// The one that answers the clients and the monitor.
const THREADS: u32 = 2;

const FAILED: ResultCode = ResultCode(-1);
/// What the kernel returns when a wait takes too long.
const TIMEOUT: ResultCode = ResultCode(0x0940_1bfe);

/// What the server does with a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// It has a place, but there is neither a port nor a client.
    Reserved,
    /// Clients can connect to the port.
    Waiting { port: u16 },
    /// A client debugs the process.
    Attached { client: Ipv4Addr },
}

/// Why the next application does not wait for a client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextApplicationError {
    /// It already does.
    AlreadyOffered,
    /// All slots are taken.
    NoSlot,
    Failed(ResultCode),
}

pub(crate) struct Events<H> {
    /// Sticky, ends both threads.
    #[doc(alias = "shall_terminate_event")]
    pub stop: H,
    /// Makes the monitor look at the contexts again.
    #[doc(alias = "statusUpdated")]
    pub updated: H,
    /// Sticky, the monitor has done that.
    #[doc(alias = "statusUpdateReceived")]
    pub received: H,
    /// Sticky, clients can connect.
    #[doc(alias = "started_event")]
    pub started: H,
}

/// The GDB server. The contexts are at the end for the same reason as in [`Context`].
#[doc(alias = "GDBServer")]
#[repr(C)]
pub struct Server<P: Platform> {
    is_running: AtomicBool,
    pub(crate) is_monitored: AtomicBool,
    /// How many threads work for the server, and one more until everything is cleaned up.
    #[doc(alias = "referenceCount")]
    users: AtomicU32,
    /// Why the server did not start.
    #[doc(alias = "init_result")]
    result: AtomicI32,
    events: OnceLock<Events<P::Handle>>,
    /// Index of the context for the next application.
    #[doc(alias = "nextApplicationGdbCtx")]
    next_application: Mutex<Option<usize>>,
    pub(crate) watchpoints: Mutex<Watchpoints>,
    /// Do not lock a context while this is locked.
    connections: Mutex<Connections<P::Socket>>,
    /// Do not wait for the monitor while one of these is locked.
    #[doc(alias = "ctxs")]
    pub(crate) contexts: [Mutex<Context<P>>; PROCESSES],
}

impl<P: Platform> Server<P> {
    pub const fn new() -> Self {
        Self {
            contexts: [const { Mutex::new(Context::new()) }; PROCESSES],
            watchpoints: Mutex::new(Watchpoints::new()),
            connections: Mutex::new(Connections::new()),
            next_application: Mutex::new(None),
            events: OnceLock::new(),
            is_running: AtomicBool::new(false),
            is_monitored: AtomicBool::new(false),
            users: AtomicU32::new(0),
            result: AtomicI32::new(0),
        }
    }

    /// Whether clients can connect.
    pub fn is_running(&self) -> bool {
        self.is_running.load(Acquire)
    }

    /// Whether the server has a thread that has not ended yet.
    pub fn is_enabled(&self) -> bool {
        self.users.load(Acquire) != 0
    }

    /// Prepares everything for the two threads, which have to start after this. Call
    /// [`release`](Self::release) for each one that does not.
    #[doc(alias = "GDB_InitializeServer")]
    pub fn prepare(&self, platform: &P) -> Result {
        if self
            .users
            .compare_exchange(0, THREADS + 1, AcqRel, Relaxed)
            .is_err()
        {
            return Err(FAILED);
        }
        let result = self.reset(platform);
        if result.is_err() {
            self.users.store(0, Release);
        }
        result
    }

    // Out of line, because almost everything needs these.
    #[inline(never)]
    pub(crate) fn events(&self) -> Option<&Events<P::Handle>> {
        self.events.get()
    }

    fn reset(&self, platform: &P) -> Result {
        if self.events().is_none() {
            let events = Events {
                stop: platform.create_event(true)?,
                updated: platform.create_event(false)?,
                received: platform.create_event(true)?,
                started: platform.create_event(true)?,
            };
            // Only one thread gets here.
            let _ = self.events.set(events);
        }
        if let Some(events) = self.events() {
            platform.clear(&events.stop);
            platform.clear(&events.started);
        }
        self.result.store(0, Release);
        for context in &self.contexts {
            context.lock().end = None;
        }
        self.watchpoints.lock().reset(platform);
        Ok(())
    }

    /// Waits until clients can connect.
    pub fn wait_until_started(&self, platform: &P, timeout: Duration) -> Result {
        let events = self.events().ok_or(FAILED)?;
        let objects = [
            P::raw(&events.started),
            P::raw(&events.stop),
            platform.termination(),
        ];
        platform.wait(&objects, Some(timeout)).ok_or(TIMEOUT)?;
        ResultCode(self.result.load(Acquire)).ok()
    }

    /// Makes both threads end. Needs no sockets.
    pub fn stop(&self, platform: &P) {
        if let Some(events) = self.events() {
            platform.signal(&events.stop);
        }
    }

    /// Closes all connections at once. After [`stop`](Self::stop) the threads do that as well, but
    /// not while both of them wait for clients that do not read.
    #[doc(alias = "server_kill_connections")]
    pub fn disconnect(&self, platform: &P) {
        self.connections.lock().abort(platform);
    }

    /// Lets the next application run without a client. Call this when the threads have ended.
    pub fn finish(&self, platform: &P) {
        drop(platform.waiting_application());
        let _ = platform.debug_next_application(false);
        *self.next_application.lock() = None;
    }

    /// One thread less works for the server. The last one cleans up.
    #[doc(alias("GDB_DecrementServerReferenceCount", "GDB_FinalizeServer"))]
    pub fn release(&self, platform: &P) {
        if self.users.fetch_sub(1, AcqRel) != 2 {
            return;
        }
        self.disconnect(platform);
        *self.next_application.lock() = None;
        for index in 0..PROCESSES {
            let is_used = {
                let context = self.contexts[index].lock();
                context.is_allocated() || context.debug.is_some()
            };
            if is_used {
                self.close_client(platform, index);
            }
        }
        self.users.store(0, Release);
    }

    #[doc(alias = "server_should_exit")]
    pub(crate) fn should_exit(&self, platform: &P) -> bool {
        self.should_exit_within(platform, Duration::ZERO)
    }

    #[inline(never)]
    fn should_exit_within(&self, platform: &P, timeout: Duration) -> bool {
        self.events().is_none_or(|events| {
            let objects = [P::raw(&events.stop), platform.termination()];
            platform.wait(&objects, Some(timeout)).is_some()
        })
    }

    /// Waits for an object, but not longer than the server runs.
    pub(crate) fn wait_for(&self, platform: &P, object: RawHandle) -> Result {
        let events = self.events().ok_or(FAILED)?;
        let objects = [platform.termination(), P::raw(&events.stop), object];
        match platform.wait(&objects, None) {
            Some(2) => Ok(()),
            _ => Err(FAILED),
        }
    }

    pub(crate) fn session<'a>(
        &'a self,
        platform: &'a P,
        context: &'a mut Context<P>,
    ) -> Session<'a, P> {
        Session {
            server: self,
            platform,
            context,
        }
    }

    /// Answers the clients until the server stops.
    #[doc(alias = "GDB_RunServer")]
    pub fn run(&self, platform: &P) {
        let Some(events) = self.events() else {
            return;
        };
        match self.listen(platform) {
            Ok(()) => {
                self.is_running.store(true, Release);
                platform.signal(&events.started);
                self.serve(platform);
                self.is_running.store(false, Release);
                platform.clear(&events.started);
            }
            Err(code) => self.result.store(code.0, Release),
        }
        platform.signal(&events.stop);
        self.release(platform);
    }

    #[doc(alias = "server_bind")]
    fn listen(&self, platform: &P) -> Result {
        for (index, port) in (FIRST_PORT..=NEXT_APPLICATION_PORT).enumerate() {
            let socket = self.create_socket(platform)?;
            if let Err(error) = platform.listen(socket, port) {
                platform.close(socket);
                return Err(error.into());
            }
            self.connections.lock().sockets[index] = Some(socket);
        }
        Ok(())
    }

    /// Creates a socket. The network may need a moment for the first one.
    fn create_socket(&self, platform: &P) -> Result<P::Socket> {
        let mut retries = 14;
        loop {
            match platform.create_socket() {
                Err(SocketError::Call) if retries != 0 => retries -= 1,
                result => return result.map_err(ResultCode::from),
            }
            if self.should_exit_within(platform, Duration::from_millis(100)) {
                return Err(FAILED);
            }
        }
    }

    #[doc(alias = "server_run")]
    fn serve(&self, platform: &P) {
        while !self.should_exit(platform) {
            if platform.wait_until_open() {
                // The console has to connect to the network again.
                while !platform.is_connected() && !self.should_exit(platform) {
                    platform.sleep(Duration::from_secs(1));
                }
            }
            let sockets = self.connections.lock().sockets;
            if sockets.iter().all(Option::is_none) {
                platform.sleep(Duration::from_millis(12));
                continue;
            }
            let result = platform.poll(&sockets, Duration::from_millis(50));
            if self.should_exit(platform) || matches!(result, Err(SocketError::Service(_))) {
                break;
            }
            let ready = result.unwrap_or_default();
            for (index, socket) in sockets.into_iter().enumerate() {
                let Some(socket) = socket else {
                    continue;
                };
                let is_readable = ready.readable >> index & 1 != 0;
                let is_broken = ready.broken >> index & 1 != 0;
                if index >= PORTS {
                    let port = index - PORTS;
                    if is_broken || !self.keep_client(platform, port, is_readable) {
                        self.close(platform, port);
                    }
                } else if is_broken {
                    self.close_socket(platform, index);
                } else if is_readable {
                    self.accept(platform, socket, index);
                }
            }
        }
        self.disconnect(platform);
    }

    /// Answers a client if it sent something. Returns whether the connection goes on.
    fn keep_client(&self, platform: &P, port: usize, is_readable: bool) -> bool {
        let Some(client) = self.client(port) else {
            return false;
        };
        !client.is_unwanted && (!is_readable || self.answer(platform, client.context).is_ok())
    }

    fn client(&self, port: usize) -> Option<Client> {
        let connections = self.connections.lock();
        connections.sockets[PORTS + port].map(|_| connections.clients[port])
    }

    fn accept(&self, platform: &P, listener: P::Socket, port: usize) {
        let Ok((socket, address)) = platform.accept(listener) else {
            return;
        };
        let context = if self.client(port).is_none() && !self.should_exit(platform) {
            self.assign(platform, FIRST_PORT + port as u16)
        } else {
            None
        };
        let Some(context) = context else {
            platform.close(socket);
            return;
        };
        {
            let mut connections = self.connections.lock();
            connections.sockets[PORTS + port] = Some(socket);
            connections.clients[port] = Client {
                context,
                is_unwanted: false,
            };
        }
        if self
            .accept_client(platform, context, socket, address)
            .is_err()
        {
            self.close(platform, port);
        }
    }

    /// Ends the connection of a client.
    #[doc(alias = "server_close_ctx")]
    fn close(&self, platform: &P, port: usize) {
        if let Some(client) = self.client(port) {
            self.close_client(platform, client.context);
            // The user can wait for this.
            self.close_socket(platform, PORTS + port);
        }
    }

    fn close_socket(&self, platform: &P, index: usize) {
        let socket = self.connections.lock().sockets[index].take();
        if let Some(socket) = socket {
            platform.close(socket);
        }
    }

    #[doc(alias = "GDB_LockAllContexts")]
    fn lock_all(&self) -> [MutexGuard<'_, Context<P>>; PROCESSES] {
        self.contexts.each_ref().map(Mutex::lock)
    }

    /// Finds the context for a client that connects to `port`.
    #[doc(alias = "GDB_GetClient")]
    fn assign(&self, platform: &P, port: u16) -> Option<usize> {
        let index = {
            let mut contexts = self.lock_all();
            let index = match contexts.iter().position(|context| context.port == port) {
                Some(index) if contexts[index].flags.contains(Flags::USED) => return None,
                Some(index) => index,
                None if !PROCESS_PORTS.contains(&port) => return None,
                None => contexts
                    .iter()
                    .position(|context| !context.is_allocated())?,
            };
            contexts[index].port = port;
            contexts[index].flags |= Flags::USED;
            contexts[index].state = State::Connected;
            index
        };
        if port == NEXT_APPLICATION_PORT {
            loop {
                platform.sleep(Duration::from_millis(5));
                let context = self.contexts[index].lock();
                if context.debug.is_some() {
                    break;
                }
                // There was no application after all.
                if !context.flags.contains(Flags::SELECTED) {
                    return None;
                }
                drop(context);
                if self.should_exit(platform) {
                    return None;
                }
            }
        }
        Some(index)
    }

    #[doc(alias = "GDB_AcceptClient")]
    fn accept_client(
        &self,
        platform: &P,
        index: usize,
        socket: P::Socket,
        address: Ipv4Addr,
    ) -> Result {
        let mut context = self.contexts[index].lock();
        context.socket = Some(socket);
        context.client = address;
        context.state = State::Connected;
        context.packet.clear();
        context.is_acknowledged = false;
        if context.flags.contains(Flags::SELECTED) {
            self.session(platform, &mut context).attach()?;
        }
        Ok(())
    }

    #[doc(alias = "GDB_CloseClient")]
    fn close_client(&self, platform: &P, index: usize) {
        self.stop_watching(platform, index);
        let mut context = self.contexts[index].lock();
        if matches!(context.state, State::Attached | State::Detaching) || context.debug.is_some() {
            self.session(platform, &mut context).detach();
        }
        context.reset();
    }

    /// Makes sure that the monitor does not wait for the process any more.
    fn stop_watching(&self, platform: &P, index: usize) {
        self.contexts[index].lock().watch = Watch::Nothing;
        if let Some(events) = self.events() {
            platform.clear(&events.received);
            platform.signal(&events.updated);
            if self.is_monitored.load(SeqCst) {
                platform.wait(&[P::raw(&events.received)], None);
            }
        }
    }

    /// Lets the monitor look at the contexts again.
    pub(crate) fn update_monitor(&self, platform: &P) {
        if let Some(events) = self.events() {
            platform.signal(&events.updated);
        }
    }

    /// Reads a packet of the client and does what it says.
    #[doc(alias = "GDB_DoPacket")]
    fn answer(&self, platform: &P, index: usize) -> Reply {
        let mut buffer = [0; BUFFER_SIZE + 2];
        let mut context = self.contexts[index].lock();
        if context.state == State::Disconnected {
            return Err(Errno::Closed);
        }
        let was_continuing = context.flags.contains(Flags::CONTINUING);

        let mut session = self.session(platform, &mut context);
        let mut reply = match session.receive(&mut buffer)? {
            Received::Nothing => Ok(()),
            Received::Break => {
                session.handle_break();
                Ok(())
            }
            Received::Command(end) => {
                session.behind = buffer.len() - end;
                session.handle(Request::new(&buffer[1..]))
            }
        };
        while !matches!(context.then, Then::Nothing) {
            context.state = State::Detaching;
            drop(context);
            self.stop_watching(platform, index);
            context = self.contexts[index].lock();
            let mut session = self.session(platform, &mut context);
            session.detach();
            session.flags &= Flags::CONNECTION;
            reply = session.finish_detaching();
        }
        reply = match reply {
            Err(Errno::Answered) => Ok(()),
            Ok(()) | Err(Errno::Closed) => reply,
            Err(error) => self.session(platform, &mut context).reply_error(error),
        };

        if context.state == State::Detaching {
            if !context.flags.contains(Flags::EXTENDED_REMOTE) {
                return Err(Errno::Closed);
            }
            context.state = State::Connected;
            return reply;
        }
        let is_continuing = context.flags.contains(Flags::CONTINUING);
        if was_continuing && !is_continuing {
            let session = self.session(platform, &mut context);
            let result = session
                .debug()
                .and_then(|debug| platform.break_process(debug));
            if result.is_err() {
                context.flags |= Flags::CONTINUING;
            }
        } else if !was_continuing && is_continuing {
            context.is_continued = true;
            self.update_monitor(platform);
        }
        reply
    }

    /// Finds the context of a process.
    #[doc(alias = "GDB_FindAllocatedContextByPid")]
    fn find(contexts: &[MutexGuard<'_, Context<P>>], process: u32) -> Option<usize> {
        contexts.iter().rposition(|context| {
            (context.flags.contains(Flags::SELECTED) || context.state == State::Attached)
                && context.process == process
        })
    }

    /// Takes a free context and the first free port of `ports`.
    #[doc(alias = "GDB_SelectAvailableContext")]
    fn reserve(
        contexts: &mut [MutexGuard<'_, Context<P>>],
        mut ports: RangeInclusive<u16>,
    ) -> Option<usize> {
        let index = contexts
            .iter()
            .position(|context| !context.is_allocated())?;
        let port = ports.find(|&port| {
            let mut contexts = contexts.iter();
            !contexts.any(|context| context.is_allocated() && context.port == port)
        })?;
        contexts[index].flags |= Flags::SELECTED;
        contexts[index].port = port;
        Some(index)
    }

    /// What the server does with the process, if anything.
    pub fn slot(&self, process: u32) -> Option<Slot> {
        let contexts = self.lock_all();
        let context = &contexts[Self::find(&contexts, process)?];
        Some(if context.state == State::Attached {
            Slot::Attached {
                client: context.client,
            }
        } else if PROCESS_PORTS.contains(&context.port) {
            Slot::Waiting { port: context.port }
        } else {
            Slot::Reserved
        })
    }

    /// How many sockets are open.
    pub fn connections(&self) -> usize {
        self.connections.lock().len()
    }

    /// Offers a process to clients. If it already is, takes it back or ends the connection to its
    /// client.
    #[doc(alias = "ProcessListMenu_HandleSelected")]
    pub fn select(&self, platform: &P, process: u32) {
        let mut contexts = self.lock_all();
        let Some(index) = Self::find(&contexts, process) else {
            if let Some(index) = Self::reserve(&mut contexts, PROCESS_PORTS) {
                contexts[index].process = process;
            }
            return;
        };
        let context = &mut contexts[index];
        if context.flags.contains(Flags::USED | Flags::SELECTED) {
            drop(contexts);
            while self.is_running() && self.ask_to_close(index) {
                platform.sleep(Duration::from_millis(12));
            }
        } else if context.flags.contains(Flags::SELECTED) && PROCESS_PORTS.contains(&context.port) {
            context.flags -= Flags::SELECTED;
            context.port = 0;
        }
    }

    /// Returns whether there still is a client with this context.
    fn ask_to_close(&self, context: usize) -> bool {
        let Connections { sockets, clients } = &mut *self.connections.lock();
        let mut clients = clients.iter_mut().zip(&sockets[PORTS..]);
        let client = clients.find(|(client, socket)| socket.is_some() && client.context == context);
        client.is_some_and(|(client, _)| {
            client.is_unwanted = true;
            true
        })
    }

    /// Makes the next application wait for a client. Returns the port for it.
    #[doc(alias = "DebuggerMenu_DebugNextApplicationByForce")]
    pub fn offer_next_application(
        &self,
        platform: &P,
    ) -> core::result::Result<u16, NextApplicationError> {
        let mut next = self.next_application.lock();
        if next.is_some() {
            return Err(NextApplicationError::AlreadyOffered);
        }
        let mut contexts = self.lock_all();
        let ports = NEXT_APPLICATION_PORT..=NEXT_APPLICATION_PORT;
        let index = Self::reserve(&mut contexts, ports).ok_or(NextApplicationError::NoSlot)?;
        let context = &mut contexts[index];
        context.debug = None;
        context.process = u32::MAX;
        if let Err(code) = platform.debug_next_application(true) {
            context.flags = Flags::empty();
            context.port = 0;
            return Err(NextApplicationError::Failed(code));
        }
        *next = Some(index);
        Ok(NEXT_APPLICATION_PORT)
    }

    /// Takes the application that was started for a client.
    #[doc(alias = "debuggerFetchAndSetNextApplicationDebugHandleTask")]
    pub fn attach_next_application(&self, platform: &P) {
        let mut next = self.next_application.lock();
        let Some(index) = next.take() else {
            return;
        };
        let debug = platform.waiting_application();
        let mut context = self.contexts[index].lock();
        if debug.is_some() {
            context.debug = debug;
            context.flags |= Flags::ATTACHED_AT_START;
        } else {
            context.reset();
        }
    }
}

impl<P: Platform> Default for Server<P> {
    fn default() -> Self {
        Self::new()
    }
}
