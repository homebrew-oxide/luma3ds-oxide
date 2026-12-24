// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
//! A console with processes, sockets and files that only exist in memory.

pub mod cpu;
pub mod process;
pub mod program;
pub mod session;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::net::Ipv4Addr;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use ctru_services::fs::OpenFlags;
use ctru_sys::svc::{
    DebugEventInfo, DebugFlags, DebugThreadParameter, ExitProcessReason, ExitThreadReason,
    ThreadContextFlags,
};
use ctru_sys::{RawHandle, Result, ResultCode};
use luma_gdb_core::{
    HandleDescription, Launch, MemoryUsage, Platform, Ready, Registers, Server, SocketError,
    Version,
};
use process::{Activity, Memory, Process, Status, Watchpoint};

const INVALID_HANDLE: ResultCode = ResultCode(0xd8e0_07f7_u32 as i32);
const HAS_ENDED: ResultCode = ResultCode(0xd8a0_2008_u32 as i32);
const NO_EVENT: ResultCode = ResultCode(0xd840_2009_u32 as i32);
const NOT_AUTHORIZED: ResultCode = ResultCode(0xd920_01ea_u32 as i32);
const NOT_FOUND: ResultCode = ResultCode(0xc880_4478_u32 as i32);
const EXISTS: ResultCode = ResultCode(0x0820_44be);

/// Where memory of the system starts.
pub const SYSTEM: u32 = 0x4000_0000;
/// The part of it that exists.
pub const KERNEL: u32 = 0xfff0_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Object {
    Event {
        is_sticky: bool,
        is_signaled: bool,
    },
    Process(u32),
    Debug(u32),
    /// What `handle` stands for in the process `owner`.
    Copy {
        owner: u32,
        handle: u32,
    },
}

pub enum Socket {
    New,
    Listener(VecDeque<u32>),
    Stream {
        input: VecDeque<u8>,
        output: Vec<u8>,
        /// The client has closed its end.
        is_shut: bool,
        /// The server has.
        is_closed: bool,
    },
}

/// What a thread of the server waits for.
#[derive(Clone)]
enum Wait {
    Objects(Vec<RawHandle>),
    Sockets(Vec<u32>),
}

#[derive(Default)]
pub struct State {
    pub objects: HashMap<u32, Object>,
    last_id: u32,
    pub processes: Vec<Process>,
    pub program: Vec<u32>,
    pub system: Memory,
    pub sockets: BTreeMap<u32, Socket>,
    pub ports: HashMap<u16, u32>,
    pub files: BTreeMap<String, Vec<u8>>,
    pub debugs_next_application: bool,
    pub waiting_application: Option<u32>,
    /// How often the service still refuses to create a socket.
    pub refused_sockets: u32,
    pub flushes: usize,
    blocked: HashMap<ThreadId, Wait>,
    threads: usize,
}

impl State {
    fn new_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    pub fn add_object(&mut self, object: Object) -> RawHandle {
        let raw = 0x1000 + self.new_id();
        self.objects.insert(raw, object);
        RawHandle(raw)
    }

    pub fn process(&mut self, id: u32) -> Result<&mut Process> {
        let mut processes = self.processes.iter_mut();
        processes
            .find(|process| process.id == id)
            .ok_or(INVALID_HANDLE)
    }

    pub fn debugged(&mut self, debug: RawHandle) -> Result<&mut Process> {
        match self.objects.get(&debug.0) {
            Some(&Object::Debug(id)) => self.process(id),
            _ => Err(INVALID_HANDLE),
        }
    }

    fn is_signaled(&mut self, object: RawHandle) -> bool {
        match self.objects.get(&object.0) {
            Some(Object::Event { is_signaled, .. }) => *is_signaled,
            Some(Object::Debug(_)) => self
                .debugged(object)
                .is_ok_and(|process| !process.events.is_empty()),
            _ => false,
        }
    }

    /// Whether something can be read, and whether the client is gone.
    fn socket_status(&self, socket: u32) -> (bool, bool) {
        match self.sockets.get(&socket) {
            Some(Socket::Listener(clients)) => (!clients.is_empty(), false),
            Some(Socket::Stream {
                input,
                is_shut,
                is_closed: false,
                ..
            }) => (!input.is_empty(), *is_shut && input.is_empty()),
            _ => (false, true),
        }
    }

    fn is_ready(&mut self, wait: &Wait) -> bool {
        match wait {
            Wait::Objects(objects) => objects.iter().any(|&object| self.is_signaled(object)),
            Wait::Sockets(sockets) => sockets.iter().any(|&socket| {
                let (is_readable, is_broken) = self.socket_status(socket);
                is_readable || is_broken
            }),
        }
    }

    pub fn close_object(&mut self, raw: RawHandle) {
        if let Ok(process) = self.debugged(raw) {
            process.detach();
            process.run();
        }
        self.objects.remove(&raw.0);
    }

    pub fn debug_process(&mut self, id: u32) -> Result<RawHandle> {
        let process = self.process(id)?;
        if process.is_debugged || process.status == Status::Ended {
            return Err(NOT_AUTHORIZED);
        }
        process.attach();
        Ok(self.add_object(Object::Debug(id)))
    }

    /// Adds a process that waits for a debugger.
    pub fn start_process(&mut self, name: &[u8]) -> u32 {
        let id = self.processes.iter().map(|process| process.id).max();
        let id = id.unwrap_or(0) + 1;
        let process = Process::new(id, name, &self.program);
        self.processes.push(process);
        id
    }

    pub fn launch(&mut self, launch: &Launch) -> Result<RawHandle> {
        if launch.title_id != 0x0004_0000_0000_1000 {
            return Err(NOT_FOUND);
        }
        let id = self.start_process(b"launched");
        self.debug_process(id)
    }

    pub fn next_event(&mut self, debug: RawHandle) -> Result<DebugEventInfo> {
        let process = self.debugged(debug)?;
        let info = process.events.pop_front().ok_or(NO_EVENT)?;
        process.has_to_continue |= info.flags & 1 != 0;
        Ok(info)
    }

    pub fn continue_event(&mut self, debug: RawHandle) -> Result {
        let process = self.debugged(debug)?;
        if process.events.is_empty() && process.status == Status::Ended {
            return Err(HAS_ENDED);
        }
        if !std::mem::take(&mut process.has_to_continue) {
            return Err(NO_EVENT);
        }
        if process.events.is_empty() {
            if process.status == Status::Stopped {
                process.status = Status::Running;
            }
            process.run();
        }
        Ok(())
    }

    pub fn break_process(&mut self, debug: RawHandle) -> Result {
        let process = self.debugged(debug)?;
        if process.status != Status::Running {
            return Err(NOT_AUTHORIZED);
        }
        process.interrupt();
        Ok(())
    }

    pub fn terminate_process(&mut self, debug: RawHandle) {
        if let Ok(process) = self.debugged(debug) {
            let thread = ExitThreadReason::TERMINATE_PROCESS;
            process.end(thread, ExitProcessReason::DEBUG_TERMINATE);
        }
    }

    pub fn thread_registers(
        &mut self,
        debug: RawHandle,
        thread: u32,
        flags: ThreadContextFlags,
    ) -> Result<Registers> {
        let process = self.debugged(debug)?;
        let thread = process.thread(thread).ok_or(INVALID_HANDLE)?;
        if thread.activity == Activity::Ended {
            return Err(INVALID_HANDLE);
        }
        let mut registers = [0; 51];
        for index in selected(flags) {
            registers[index] = thread.registers[index];
        }
        Ok(registers)
    }

    pub fn set_thread_registers(
        &mut self,
        debug: RawHandle,
        thread: u32,
        registers: &Registers,
        flags: ThreadContextFlags,
    ) -> Result {
        let process = self.debugged(debug)?;
        let thread = process.thread(thread).ok_or(INVALID_HANDLE)?;
        for index in selected(flags) {
            thread.registers[index] = registers[index];
        }
        Ok(())
    }

    pub fn thread_parameter(
        &mut self,
        debug: RawHandle,
        thread: u32,
        parameter: DebugThreadParameter,
    ) -> Result<u32> {
        let process = self.debugged(debug)?;
        let is_running = process.running() == Some(thread);
        let thread = process.thread(thread).ok_or(INVALID_HANDLE)?;
        Ok(match parameter {
            DebugThreadParameter::Priority => thread.priority,
            DebugThreadParameter::SchedulingMaskLow => match thread.activity {
                Activity::Ended => 2,
                _ => u32::from(is_running),
            },
            DebugThreadParameter::IdealProcessor => 0,
            DebugThreadParameter::CreatorProcessor => 1,
        })
    }

    pub fn set_watchpoint(&mut self, index: usize, address: u32, control: u32, context: u32) {
        let bytes = control >> 5 & 0xf;
        self.disable_watchpoint(index);
        if let Ok(process) = self.process(context) {
            process.watchpoints[index] = Some(Watchpoint {
                address: address + bytes.trailing_zeros() - address % 4,
                size: bytes.count_ones(),
            });
        }
    }

    pub fn disable_watchpoint(&mut self, index: usize) {
        for process in &mut self.processes {
            process.watchpoints[index] = None;
        }
    }

    pub fn physical_address(&mut self, address: u32) -> Option<u32> {
        self.system.read(address, &mut [0])?;
        Some(address - KERNEL + 0x2000_0000)
    }
}

fn selected(flags: ThreadContextFlags) -> impl Iterator<Item = usize> {
    let groups = [
        (ThreadContextFlags::CPU_GPRS, 0..13),
        (ThreadContextFlags::CPU_SPRS, 13..17),
        (ThreadContextFlags::FPU_GPRS, 17..49),
        (ThreadContextFlags::FPU_SPRS, 49..51),
    ];
    let groups = groups
        .into_iter()
        .filter(move |(flag, _)| flags.contains(*flag));
    groups.flat_map(|(_, range)| range)
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

/// The console. All clones are the same one.
#[derive(Clone)]
pub struct Console(Arc<Shared>);

pub struct Handle {
    raw: RawHandle,
    console: Console,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.console.change(|state| state.close_object(self.raw));
    }
}

pub struct File(String);

/// The computer that is connected to the console.
pub struct Client {
    console: Console,
    socket: u32,
}

impl Console {
    /// A console where the process with the ID 1 runs `program`.
    pub fn new(program: &[u32]) -> Self {
        let mut state = State {
            program: program.to_vec(),
            ..State::default()
        };
        // The event for the end of the system.
        state.add_object(Object::Event {
            is_sticky: true,
            is_signaled: false,
        });
        state.system.map(KERNEL, 0x2000);
        let content: Vec<u8> = (0..0x2000_u32)
            .map(|index| ((index * 7) >> 3) as u8)
            .collect();
        state.system.write(KERNEL, &content).unwrap();
        let id = state.start_process(b"program");
        let process = state.process(id).unwrap();
        process.run();
        Self(Arc::new(Shared {
            state: Mutex::new(state),
            changed: Condvar::new(),
        }))
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        // A test that fails still has to close everything.
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes something that a thread may wait for.
    pub fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let result = change(&mut self.lock());
        self.0.changed.notify_all();
        result
    }

    pub fn raw_termination(&self) -> RawHandle {
        RawHandle(0x1001)
    }

    pub fn handle(&self, raw: RawHandle) -> Handle {
        Handle {
            raw,
            console: self.clone(),
        }
    }

    fn block<T>(
        &self,
        wait: &Wait,
        timeout: Option<Duration>,
        ready: impl Fn(&mut State) -> Option<T>,
    ) -> Option<T> {
        let end = timeout.map(|timeout| Instant::now() + timeout);
        let thread = thread::current().id();
        let mut state = self.lock();
        loop {
            if let Some(result) = ready(&mut state) {
                return Some(result);
            }
            let left = end.map_or(Duration::from_secs(1), |end| {
                end.saturating_duration_since(Instant::now())
            });
            if left.is_zero() {
                return None;
            }
            state.blocked.insert(thread, wait.clone());
            self.0.changed.notify_all();
            state = self.0.changed.wait_timeout(state, left).unwrap().0;
            state.blocked.remove(&thread);
        }
    }

    pub fn wait_raw(&self, objects: &[RawHandle], timeout: Option<Duration>) -> Option<usize> {
        let exist = {
            let state = self.lock();
            let mut objects = objects.iter();
            objects.all(|object| state.objects.contains_key(&object.0))
        };
        if !exist {
            return None;
        }
        self.block(&Wait::Objects(objects.to_vec()), timeout, |state| {
            let index = objects
                .iter()
                .position(|&object| state.is_signaled(object))?;
            if let Some(Object::Event {
                is_sticky: false,
                is_signaled,
            }) = state.objects.get_mut(&objects[index].0)
            {
                *is_signaled = false;
            }
            Some(index)
        })
    }

    pub fn set_event(&self, event: RawHandle, value: bool) {
        self.change(|state| {
            if let Some(Object::Event { is_signaled, .. }) = state.objects.get_mut(&event.0) {
                *is_signaled = value;
            }
        });
    }

    /// Tells how many threads the server has from now on.
    pub fn set_threads(&self, threads: usize) {
        self.change(|state| state.threads = threads);
    }

    /// Waits until the server has nothing to do any more.
    pub fn settle(&self) {
        let end = Instant::now() + Duration::from_secs(20);
        let mut state = self.lock();
        loop {
            let blocked: Vec<Wait> = state.blocked.values().cloned().collect();
            if blocked.len() == state.threads && !blocked.iter().any(|wait| state.is_ready(wait)) {
                return;
            }
            assert!(Instant::now() < end, "the server does not get done");
            let timeout = Duration::from_millis(100);
            state = self.0.changed.wait_timeout(state, timeout).unwrap().0;
        }
    }

    /// Connects to the server.
    pub fn connect(&self, port: u16) -> Client {
        let socket = self.change(|state| {
            let id = state.new_id();
            let stream = Socket::Stream {
                input: VecDeque::new(),
                output: Vec::new(),
                is_shut: false,
                is_closed: false,
            };
            state.sockets.insert(id, stream);
            let listener = state.ports.get(&port).copied();
            match listener.and_then(|listener| state.sockets.get_mut(&listener)) {
                Some(Socket::Listener(clients)) => clients.push_back(id),
                _ => panic!("nothing listens to the port {port}"),
            }
            id
        });
        Client {
            console: self.clone(),
            socket,
        }
    }

    pub fn close_socket(&self, socket: u32) {
        self.change(|state| match state.sockets.get_mut(&socket) {
            // What was sent before still arrives.
            Some(Socket::Stream { is_closed, .. }) => *is_closed = true,
            _ => drop(state.sockets.remove(&socket)),
        });
    }

    pub fn accept_raw(&self, socket: u32) -> std::result::Result<u32, SocketError> {
        self.change(|state| match state.sockets.get_mut(&socket) {
            Some(Socket::Listener(clients)) => clients.pop_front().ok_or(SocketError::Call),
            _ => Err(SocketError::Call),
        })
    }

    pub fn receive_raw(
        &self,
        socket: u32,
        buffer: &mut [u8],
        is_taken: bool,
    ) -> std::result::Result<usize, SocketError> {
        self.change(|state| match state.sockets.get_mut(&socket) {
            Some(Socket::Stream {
                input,
                is_closed: false,
                ..
            }) => {
                let len = input.len().min(buffer.len());
                for (byte, value) in buffer.iter_mut().zip(input.iter()) {
                    *byte = *value;
                }
                if is_taken {
                    input.drain(..len);
                }
                Ok(len)
            }
            _ => Err(SocketError::Call),
        })
    }
}

impl Client {
    pub fn send(&self, data: &[u8]) {
        self.console.change(|state| {
            if let Some(Socket::Stream { input, .. }) = state.sockets.get_mut(&self.socket) {
                input.extend(data);
            }
        });
    }

    /// Everything that the server sends until it has nothing to do any more.
    pub fn receive(&self) -> Vec<u8> {
        self.console.settle();
        match self.console.lock().sockets.get_mut(&self.socket) {
            Some(Socket::Stream { output, .. }) => std::mem::take(output),
            _ => Vec::new(),
        }
    }

    /// Whether the server has not closed the connection.
    pub fn is_open(&self) -> bool {
        matches!(
            self.console.lock().sockets.get(&self.socket),
            Some(Socket::Stream {
                is_closed: false,
                ..
            })
        )
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.console.change(|state| {
            if let Some(Socket::Stream { is_shut, .. }) = state.sockets.get_mut(&self.socket) {
                *is_shut = true;
            }
        });
    }
}

type SocketResult<T> = std::result::Result<T, SocketError>;

impl Platform for Console {
    type Handle = Handle;
    type Socket = u32;
    type File = File;

    fn raw(handle: &Handle) -> RawHandle {
        handle.raw
    }

    fn create_event(&self, sticky: bool) -> Result<Handle> {
        let event = Object::Event {
            is_sticky: sticky,
            is_signaled: false,
        };
        Ok(self.handle(self.lock().add_object(event)))
    }

    fn signal(&self, event: &Handle) {
        self.set_event(event.raw, true);
    }

    fn clear(&self, event: &Handle) {
        self.set_event(event.raw, false);
    }

    fn wait(&self, objects: &[RawHandle], timeout: Option<Duration>) -> Option<usize> {
        self.wait_raw(objects, timeout)
    }

    fn sleep(&self, duration: Duration) {
        thread::sleep(duration.min(Duration::from_millis(1)));
    }

    fn termination(&self) -> RawHandle {
        self.raw_termination()
    }

    fn wait_until_open(&self) -> bool {
        false
    }

    fn is_connected(&self) -> bool {
        true
    }

    fn create_socket(&self) -> SocketResult<u32> {
        self.change(|state| {
            if let Some(left) = state.refused_sockets.checked_sub(1) {
                state.refused_sockets = left;
                return Err(SocketError::Service(NOT_AUTHORIZED));
            }
            let id = state.new_id();
            state.sockets.insert(id, Socket::New);
            Ok(id)
        })
    }

    fn listen(&self, socket: u32, port: u16) -> SocketResult<()> {
        self.change(|state| {
            let listener = Socket::Listener(VecDeque::new());
            state.sockets.insert(socket, listener);
            state.ports.insert(port, socket);
        });
        Ok(())
    }

    fn accept(&self, socket: u32) -> SocketResult<(u32, Ipv4Addr)> {
        let client = self.accept_raw(socket)?;
        Ok((client, Ipv4Addr::new(192, 168, 0, 2)))
    }

    fn poll(&self, sockets: &[Option<u32>], timeout: Duration) -> SocketResult<Ready> {
        let ids: Vec<u32> = sockets.iter().flatten().copied().collect();
        let wait = Wait::Sockets(ids.clone());
        let status = self.block(&wait, Some(timeout), |state| {
            let status = ids.iter().map(|&socket| state.socket_status(socket));
            let status: Vec<(bool, bool)> = status.collect();
            status
                .contains(&(true, false))
                .then_some(())
                .or(status.iter().any(|status| status.1).then_some(()))?;
            Some(status)
        });
        let mut ready = Ready::default();
        let used = sockets
            .iter()
            .enumerate()
            .filter(|socket| socket.1.is_some());
        for ((index, _), (is_readable, is_broken)) in used.zip(status.unwrap_or_default()) {
            ready.readable |= u32::from(is_readable) << index;
            ready.broken |= u32::from(is_broken) << index;
        }
        Ok(ready)
    }

    fn peek(&self, socket: u32, buffer: &mut [u8]) -> SocketResult<usize> {
        self.receive_raw(socket, buffer, false)
    }

    fn receive(&self, socket: u32, buffer: &mut [u8]) -> SocketResult<usize> {
        self.receive_raw(socket, buffer, true)
    }

    fn send(&self, socket: u32, data: &[u8]) -> SocketResult<usize> {
        self.change(|state| match state.sockets.get_mut(&socket) {
            Some(Socket::Stream {
                output,
                is_shut: false,
                is_closed: false,
                ..
            }) => {
                output.extend(data);
                Ok(data.len())
            }
            _ => Err(SocketError::Call),
        })
    }

    fn close(&self, socket: u32) {
        self.close_socket(socket);
    }

    fn abort(&self, socket: u32) {
        self.close_socket(socket);
    }

    fn debug_process(&self, process: u32) -> Result<Handle> {
        let raw = self.lock().debug_process(process)?;
        Ok(self.handle(raw))
    }

    fn launch(&self, launch: &Launch) -> Result<Handle> {
        let raw = self.lock().launch(launch)?;
        Ok(self.handle(raw))
    }

    fn debug_next_application(&self, debug: bool) -> Result {
        self.lock().debugs_next_application = debug;
        Ok(())
    }

    fn waiting_application(&self) -> Option<Handle> {
        let mut state = self.lock();
        let process = state.waiting_application.take()?;
        let raw = state.debug_process(process).ok()?;
        Some(self.handle(raw))
    }

    fn next_event(&self, debug: &Handle) -> Result<DebugEventInfo> {
        self.lock().next_event(debug.raw)
    }

    fn continue_event(&self, debug: &Handle, _: DebugFlags) -> Result {
        self.change(|state| state.continue_event(debug.raw))
    }

    fn break_process(&self, debug: &Handle) -> Result {
        self.change(|state| state.break_process(debug.raw))
    }

    fn terminate_process(&self, debug: &Handle) {
        self.change(|state| state.terminate_process(debug.raw));
    }

    fn thread_registers(
        &self,
        debug: &Handle,
        thread: u32,
        flags: ThreadContextFlags,
        registers: &mut Registers,
    ) -> Result {
        *registers = self.lock().thread_registers(debug.raw, thread, flags)?;
        Ok(())
    }

    fn set_thread_registers(
        &self,
        debug: &Handle,
        thread: u32,
        registers: &Registers,
        flags: ThreadContextFlags,
    ) -> Result {
        self.lock()
            .set_thread_registers(debug.raw, thread, registers, flags)
    }

    fn thread_parameter(
        &self,
        debug: &Handle,
        thread: u32,
        parameter: DebugThreadParameter,
    ) -> Result<u32> {
        self.lock().thread_parameter(debug.raw, thread, parameter)
    }

    fn read_memory(&self, debug: &Handle, address: u32, buffer: &mut [u8]) -> Result {
        let mut state = self.lock();
        let memory = &mut state.debugged(debug.raw)?.memory;
        memory.read(address, buffer).ok_or(INVALID_HANDLE)
    }

    fn write_memory(&self, debug: &Handle, address: u32, data: &[u8]) -> Result {
        let mut state = self.lock();
        let memory = &mut state.debugged(debug.raw)?.memory;
        memory.write(address, data).ok_or(INVALID_HANDLE)
    }

    fn context_id(&self, debug: &Handle) -> Result<u32> {
        Ok(self.lock().debugged(debug.raw)?.id)
    }

    fn enable_watchpoints(&self) {}

    fn set_watchpoint(&self, index: usize, address: u32, control: u32, context_id: u32) {
        self.lock()
            .set_watchpoint(index, address, control, context_id);
    }

    fn disable_watchpoint(&self, index: usize) {
        self.lock().disable_watchpoint(index);
    }

    fn set_syscall_mask(&self, process: u32, mask: Option<&[u32; 8]>) -> Result {
        self.lock().process(process)?.syscall_mask = mask.copied();
        Ok(())
    }

    fn process_address_limit(&self) -> u32 {
        SYSTEM
    }

    fn read_system_memory(&self, address: u32, buffer: &mut [u8]) -> bool {
        self.lock().system.read(address, buffer).is_some()
    }

    fn write_system_memory(&self, address: u32, data: &[u8]) -> bool {
        self.lock().system.write(address, data).is_some()
    }

    fn physical_address(&self, address: u32) -> Option<u32> {
        self.lock().physical_address(address)
    }

    fn flush_caches(&self) {
        self.lock().flushes += 1;
    }

    fn open_process(&self, process: u32) -> Result<Handle> {
        let mut state = self.lock();
        state.process(process)?;
        let raw = state.add_object(Object::Process(process));
        Ok(self.handle(raw))
    }

    fn processes(&self, ids: &mut [u32]) -> usize {
        let state = self.lock();
        for (id, process) in ids.iter_mut().zip(&state.processes) {
            *id = process.id;
        }
        state.processes.len().min(ids.len())
    }

    fn process_name(&self, process: &Handle) -> [u8; 8] {
        let mut state = self.lock();
        match state.objects[&process.raw.0] {
            Object::Process(id) => state.process(id).unwrap().name,
            _ => [0; 8],
        }
    }

    fn thread_priority(&self, process: &Handle, thread: u32) -> Option<i32> {
        let mut state = self.lock();
        let Object::Process(id) = state.objects[&process.raw.0] else {
            return None;
        };
        let thread = state.process(id).ok()?.thread(thread)?;
        (thread.activity != Activity::Ended).then_some(thread.priority as i32 + 1)
    }

    fn physical_address_in(&self, process: &Handle, address: u32) -> Result<u32> {
        let mut state = self.lock();
        let Object::Process(id) = state.objects[&process.raw.0] else {
            return Err(INVALID_HANDLE);
        };
        let memory = &mut state.process(id)?.memory;
        memory.read(address, &mut [0]).ok_or(INVALID_HANDLE)?;
        Ok(address + 0x2400_0000)
    }

    fn copy_handle(&self, process: &Handle, handle: u32) -> Result<Handle> {
        let mut state = self.lock();
        let Object::Process(owner) = state.objects[&process.raw.0] else {
            return Err(INVALID_HANDLE);
        };
        if !state.process(owner)?.handles.contains_key(&handle) {
            return Err(INVALID_HANDLE);
        }
        let raw = state.add_object(Object::Copy { owner, handle });
        Ok(self.handle(raw))
    }

    fn describe_handle(&self, handle: &Handle) -> HandleDescription {
        let mut state = self.lock();
        let Object::Copy { owner, handle } = state.objects[&handle.raw.0] else {
            panic!("this handle is not from another process");
        };
        state.process(owner).unwrap().handles[&handle]
    }

    fn service_name(&self, session: &Handle) -> [u8; 12] {
        self.describe_handle(session).service
    }

    fn process_handles(
        &self,
        process: &Handle,
        class_token: u32,
        handles: &mut [u32; 0x100],
    ) -> Result<usize> {
        let mut state = self.lock();
        let Object::Process(id) = state.objects[&process.raw.0] else {
            return Err(INVALID_HANDLE);
        };
        let all = &state.process(id)?.handles;
        let found = all.iter().filter(|(_, description)| {
            // The first byte of the name stands for the token.
            class_token == 0 || class_token == description.class[0].into()
        });
        let found: Vec<u32> = found.map(|(&handle, _)| handle).collect();
        handles[..found.len()].copy_from_slice(&found);
        Ok(found.len())
    }

    fn write_memory_map(
        &self,
        process: &Handle,
        size: usize,
        out: &mut dyn fmt::Write,
    ) -> fmt::Result {
        let mut state = self.lock();
        let Object::Process(id) = state.objects[&process.raw.0] else {
            return Ok(());
        };
        let mut len = 0;
        for (address, size_of_range) in state.process(id).unwrap().memory.ranges() {
            let line = format!("{address:08x} - {:08x}\n", address + size_of_range);
            len += line.len();
            if len < size {
                out.write_str(&line)?;
            }
        }
        Ok(())
    }

    fn table_control(&self) -> u32 {
        2
    }

    fn process_table(&self, _: &Handle) -> u32 {
        0x1ff8_4000
    }

    fn kernel_table(&self, core: u32) -> u32 {
        0x1ff9_0000 + 0x4000 * core
    }

    fn cores(&self) -> u32 {
        2
    }

    fn version(&self) -> Version {
        Version {
            major: 13,
            minor: 1,
            build: 2,
            commit: 0xabcd_1234,
            is_release: true,
        }
    }

    fn memory_usage(&self) -> [MemoryUsage; 3] {
        [
            (0x0012_3000, 0x0400_0000),
            (0x01c8_7000, 0x02c0_0000),
            (0x0130_1000, 0x0140_0000),
        ]
        .map(|(used, size)| MemoryUsage { used, size })
    }

    fn create_file(&self, path: &[u16]) -> Result {
        let mut state = self.lock();
        if state.files.contains_key(&text(path)) {
            return Err(EXISTS);
        }
        state.files.insert(text(path), Vec::new());
        Ok(())
    }

    fn open_file(&self, path: &[u16], flags: OpenFlags) -> Result<File> {
        let mut state = self.lock();
        let path = text(path);
        if path.ends_with('/') {
            return Err(NOT_FOUND);
        }
        if !state.files.contains_key(&path) {
            if !flags.contains(OpenFlags::CREATE) {
                return Err(NOT_FOUND);
            }
            state.files.insert(path.clone(), Vec::new());
        }
        Ok(File(path))
    }

    fn open_directory(&self, path: &[u16]) -> Result {
        let is_there = text(path) == "/";
        is_there.then_some(()).ok_or(NOT_FOUND)
    }

    fn delete_file(&self, path: &[u16]) -> Result {
        let file = self.lock().files.remove(&text(path));
        file.map(drop).ok_or(NOT_FOUND)
    }

    fn file_size(&self, file: &File) -> Result<u64> {
        let state = self.lock();
        let content = state.files.get(&file.0).ok_or(NOT_FOUND)?;
        Ok(content.len() as u64)
    }

    fn set_file_size(&self, file: &File, size: u64) -> Result {
        let mut state = self.lock();
        let content = state.files.get_mut(&file.0).ok_or(NOT_FOUND)?;
        content.resize(size as usize, 0);
        Ok(())
    }

    fn read_file(&self, file: &File, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        let state = self.lock();
        let content = state.files.get(&file.0).ok_or(NOT_FOUND)?;
        let rest = usize::try_from(offset).ok();
        let rest = rest.and_then(|offset| content.get(offset..)).unwrap_or(&[]);
        let len = rest.len().min(buffer.len());
        buffer[..len].copy_from_slice(&rest[..len]);
        Ok(len)
    }

    fn write_file(&self, file: &File, offset: u64, data: &[u8]) -> Result<usize> {
        let mut state = self.lock();
        let content = state.files.get_mut(&file.0).ok_or(NOT_FOUND)?;
        if offset > 0x1_0000 {
            return Err(NOT_AUTHORIZED);
        }
        let end = offset as usize + data.len();
        content.resize(content.len().max(end), 0);
        content[offset as usize..end].copy_from_slice(data);
        Ok(data.len())
    }

    fn close_file(&self, _: File) -> Result {
        Ok(())
    }
}

pub fn text(path: &[u16]) -> String {
    let end = path.iter().position(|&unit| unit == 0).unwrap();
    String::from_utf16_lossy(&path[..end])
}

/// A server and its two threads.
pub struct Host {
    pub console: Console,
    pub server: Arc<Server<Console>>,
    threads: Vec<thread::JoinHandle<()>>,
}

impl Host {
    pub fn start(console: &Console) -> Self {
        let server = Arc::new(Server::new());
        server.prepare(console).unwrap();
        console.set_threads(2);
        let threads = [Server::run, Server::monitor].map(|main| {
            let (server, console) = (server.clone(), console.clone());
            thread::spawn(move || main(&server, &console))
        });
        let host = Self {
            console: console.clone(),
            server,
            threads: threads.into(),
        };
        let timeout = Duration::from_secs(5);
        host.server.wait_until_started(console, timeout).unwrap();
        host
    }

    pub fn stop(self) {
        self.server.stop(&self.console);
        for thread in self.threads {
            thread.join().unwrap();
        }
        self.server.finish(&self.console);
        self.console.set_threads(0);
        assert!(!self.server.is_running() && !self.server.is_enabled());
    }
}
