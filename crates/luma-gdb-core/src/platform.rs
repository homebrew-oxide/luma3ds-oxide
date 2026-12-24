// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! What the server needs from the system that it runs on.

use core::fmt;
use core::net::Ipv4Addr;
use core::time::Duration;

use ctru_services::fs::OpenFlags;
use ctru_sys::svc::{DebugEventInfo, DebugFlags, DebugThreadParameter, ThreadContextFlags};
use ctru_sys::{RawHandle, Result, ResultCode};

use crate::Launch;

/// Registers of a thread in the order of the `g` packet: r0 to r12, sp, lr, pc, cpsr, d0 to d15,
/// fpscr and fpexc.
#[doc(alias = "ThreadContext")]
pub type Registers = [u32; 51];

/// Why something with a socket did not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketError {
    /// The socket service does not answer any more.
    Service(ResultCode),
    /// Only this call failed.
    Call,
}

impl From<SocketError> for ResultCode {
    fn from(error: SocketError) -> Self {
        match error {
            SocketError::Service(code) => code,
            SocketError::Call => Self(-1),
        }
    }
}

/// What happened to a socket.
#[derive(Clone, Copy, Debug)]
pub struct Poll<S> {
    /// Nothing happens without a socket.
    pub socket: Option<S>,
    pub is_readable: bool,
    /// The connection is gone, or the socket is not valid.
    pub is_broken: bool,
}

/// Version of the custom firmware.
#[derive(Clone, Copy, Debug)]
pub struct Version {
    pub major: u8,
    pub minor: u8,
    pub build: u8,
    pub commit: u32,
    pub is_release: bool,
}

/// How much of a memory region is in use.
#[derive(Clone, Copy, Debug)]
pub struct MemoryUsage {
    pub used: u32,
    pub size: u32,
}

/// The kernel object behind a handle.
#[derive(Clone, Copy, Debug)]
pub struct HandleDescription {
    pub address: u32,
    /// Ends at the first zero, like the other names.
    pub class: [u8; 32],
    /// Not counting the handle that was asked about.
    pub references: u32,
    /// Empty for everything but sessions of services.
    pub service: [u8; 12],
    /// Name of the process if the handle belongs to one.
    pub process: Option<[u8; 8]>,
    /// Name of the process that owns the object.
    pub owner: Option<[u8; 8]>,
}

/// The console, or something that behaves like it.
///
/// Each thread can have its own one. They all have to work on the same objects.
pub trait Platform {
    /// A process, a debugged process or an event. Closed on drop.
    type Handle: Send + Sync;
    type Socket: Copy + Send;
    /// An open file. Closed on drop.
    type File: Send;

    fn raw(handle: &Self::Handle) -> RawHandle;
    /// Creates an event that one waiting thread takes, or that stays signaled if it is `sticky`.
    fn create_event(&self, sticky: bool) -> Result<Self::Handle>;
    fn signal(&self, event: &Self::Handle);
    fn clear(&self, event: &Self::Handle);
    /// Waits until one of `objects` is signaled and returns its index, or `None` if that took too
    /// long or if one of them does not exist.
    fn wait(&self, objects: &[RawHandle], timeout: Option<Duration>) -> Option<usize>;
    fn sleep(&self, duration: Duration);
    /// Sticky event that is signaled when the system shuts down.
    fn termination(&self) -> RawHandle;
    /// Waits while the console is closed. Returns whether it was.
    fn wait_until_open(&self) -> bool;
    fn is_connected(&self) -> bool;

    fn create_socket(&self) -> core::result::Result<Self::Socket, SocketError>;
    /// Makes `socket` accept connections to `port`, with a queue for two of them.
    fn listen(&self, socket: Self::Socket, port: u16) -> core::result::Result<(), SocketError>;
    fn accept(
        &self,
        socket: Self::Socket,
    ) -> core::result::Result<(Self::Socket, Ipv4Addr), SocketError>;
    /// Waits for at most `timeout` and returns how many sockets something happened to.
    fn poll(
        &self,
        sockets: &mut [Poll<Self::Socket>],
        timeout: Duration,
    ) -> core::result::Result<usize, SocketError>;
    /// Copies what has arrived without taking it.
    fn peek(
        &self,
        socket: Self::Socket,
        buffer: &mut [u8],
    ) -> core::result::Result<usize, SocketError>;
    fn receive(
        &self,
        socket: Self::Socket,
        buffer: &mut [u8],
    ) -> core::result::Result<usize, SocketError>;
    fn send(&self, socket: Self::Socket, data: &[u8]) -> core::result::Result<usize, SocketError>;
    fn close(&self, socket: Self::Socket);
    /// Closes the socket without waiting for data that is still to be sent.
    fn abort(&self, socket: Self::Socket);

    /// Starts to debug a process.
    fn debug_process(&self, process: u32) -> Result<Self::Handle>;
    /// Starts a program that waits for the debugger.
    fn launch(&self, launch: &Launch) -> Result<Self::Handle>;
    /// Sets whether the next application waits for the debugger.
    fn debug_next_application(&self, debug: bool) -> Result;
    /// Takes the application that waits for the debugger.
    fn waiting_application(&self) -> Option<Self::Handle>;
    fn next_event(&self, debug: &Self::Handle) -> Result<DebugEventInfo>;
    fn continue_event(&self, debug: &Self::Handle, flags: DebugFlags) -> Result;
    fn break_process(&self, debug: &Self::Handle) -> Result;
    fn terminate_process(&self, debug: &Self::Handle);
    /// Fills `registers`. The ones that `flags` leaves out are zero.
    fn thread_registers(
        &self,
        debug: &Self::Handle,
        thread: u32,
        flags: ThreadContextFlags,
        registers: &mut Registers,
    ) -> Result;
    fn set_thread_registers(
        &self,
        debug: &Self::Handle,
        thread: u32,
        registers: &Registers,
        flags: ThreadContextFlags,
    ) -> Result;
    fn thread_parameter(
        &self,
        debug: &Self::Handle,
        thread: u32,
        parameter: DebugThreadParameter,
    ) -> Result<u32>;
    fn read_memory(&self, debug: &Self::Handle, address: u32, buffer: &mut [u8]) -> Result;
    fn write_memory(&self, debug: &Self::Handle, address: u32, data: &[u8]) -> Result;
    /// Number that the watchpoint registers know a debugged process by.
    fn context_id(&self, debug: &Self::Handle) -> Result<u32>;
    fn enable_watchpoints(&self);
    fn set_watchpoint(&self, index: usize, address: u32, control: u32, context_id: u32);
    fn disable_watchpoint(&self, index: usize);
    /// Selects the supervisor calls that a process stops at. The first call is the highest bit of
    /// the first word.
    fn set_syscall_mask(&self, process: u32, mask: Option<&[u32; 8]>) -> Result;

    /// First address that does not belong to processes.
    fn process_address_limit(&self) -> u32;
    /// Reads memory above the limit. Returns whether that is possible.
    fn read_system_memory(&self, address: u32, buffer: &mut [u8]) -> bool;
    fn write_system_memory(&self, address: u32, data: &[u8]) -> bool;
    fn physical_address(&self, address: u32) -> Option<u32>;
    fn flush_caches(&self);

    fn open_process(&self, process: u32) -> Result<Self::Handle>;
    /// Fills `ids` and returns how many there are.
    fn processes(&self, ids: &mut [u32]) -> usize;
    fn process_name(&self, process: &Self::Handle) -> [u8; 8];
    fn thread_priority(&self, process: &Self::Handle, thread: u32) -> Option<i32>;
    fn physical_address_in(&self, process: &Self::Handle, address: u32) -> Result<u32>;
    /// Copies a handle of another process.
    fn copy_handle(&self, process: &Self::Handle, handle: u32) -> Result<Self::Handle>;
    fn describe_handle(&self, handle: &Self::Handle) -> HandleDescription;
    /// Name of the service that a session belongs to. Zero for everything else.
    fn service_name(&self, session: &Self::Handle) -> [u8; 12];
    /// Lists the handles of a process, all of them if `class_token` is zero.
    fn process_handles(
        &self,
        process: &Self::Handle,
        class_token: u32,
        handles: &mut [u32; 0x100],
    ) -> Result<usize>;
    /// Writes one line for each used address range, as long as it fits into `size` bytes.
    fn write_memory_map(
        &self,
        process: &Self::Handle,
        size: usize,
        out: &mut dyn fmt::Write,
    ) -> fmt::Result;
    /// The register TTBCR, which divides the address space.
    fn table_control(&self) -> u32;
    fn process_table(&self, process: &Self::Handle) -> u32;
    /// Table for the addresses of the kernel, which each core has its own one of.
    fn kernel_table(&self, core: u32) -> u32;
    fn cores(&self) -> u32;
    fn version(&self) -> Version;
    /// The regions APPLICATION, SYSTEM and BASE.
    fn memory_usage(&self) -> [MemoryUsage; 3];

    /// Creates an empty file on the SD card. All paths end with a zero.
    fn create_file(&self, path: &[u16]) -> Result;
    fn open_file(&self, path: &[u16], flags: OpenFlags) -> Result<Self::File>;
    fn open_directory(&self, path: &[u16]) -> Result;
    fn delete_file(&self, path: &[u16]) -> Result;
    fn file_size(&self, file: &Self::File) -> Result<u64>;
    fn set_file_size(&self, file: &Self::File, size: u64) -> Result;
    fn read_file(&self, file: &Self::File, offset: u64, buffer: &mut [u8]) -> Result<usize>;
    fn write_file(&self, file: &Self::File, offset: u64, data: &[u8]) -> Result<usize>;
    fn close_file(&self, file: Self::File) -> Result;
}
