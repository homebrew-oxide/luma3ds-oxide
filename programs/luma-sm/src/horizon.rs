// SPDX-License-Identifier: MIT
//! The kernel behind [`Sm`].

use core::cell::UnsafeCell;

use ctru_sys::svc;
use ctru_sys::sync::Mutex;
use ctru_sys::{Handle, RawHandle, ResultCode, os, tls};
use luma_module::require;
use luma_sm_core::{CommandBuffer, Environment, Kernel, PortName, Sm};

/// All tables, which would not fit on the stack of the module.
static SM: Mutex<Sm> = Mutex::new(Sm::new());

/// Room for the service list that `RegisterProcess` sends along.
#[repr(C, align(4))]
struct AccessList(UnsafeCell<[u8; 0x110]>);
// SAFETY: only the kernel writes to it, and nothing reads it.
unsafe impl Sync for AccessList {}
static ACCESS_LIST: AccessList = AccessList(UnsafeCell::new([0; 0x110]));

struct Horizon;

const fn raw(handle: u32) -> RawHandle {
    RawHandle(handle)
}

fn word(result: ctru_sys::Result<Handle>) -> Result<u32, u32> {
    result
        .map(|handle| handle.into_raw().0)
        .map_err(|code| code.0 as u32)
}

impl Kernel for Horizon {
    fn reply_and_receive(
        &mut self,
        handles: &[u32],
        reply_target: u32,
        cmdbuf: &mut CommandBuffer,
    ) -> (i32, u32) {
        let buffer = tls::command_buffer();
        // SAFETY: the area belongs to this thread and nothing borrows it.
        unsafe { buffer.write(*cmdbuf) };
        // SAFETY: `RawHandle` is a transparent `u32`.
        let handles = unsafe {
            core::slice::from_raw_parts(handles.as_ptr().cast::<RawHandle>(), handles.len())
        };
        // SAFETY: the only static buffer is `ACCESS_LIST`, set up in `main`.
        let (index, result) = unsafe { svc::reply_and_receive(handles, raw(reply_target)) };
        // SAFETY: as above.
        *cmdbuf = unsafe { buffer.read() };
        (index, result.err().map_or(0, |code| code.0 as u32))
    }

    fn create_port(
        &mut self,
        name: Option<PortName>,
        max_sessions: i32,
    ) -> Result<(u32, u32), u32> {
        let name = name.map(|name| match name {
            PortName::Srv => c"srv:",
            PortName::SrvPm => c"srv:pm",
        });
        svc::create_port(name, max_sessions)
            .map(|(server, client)| (server.into_raw().0, client.into_raw().0))
            .map_err(|code| code.0 as u32)
    }

    fn create_session_to_port(&mut self, client_port: u32) -> Result<u32, u32> {
        word(svc::create_session_to_port(raw(client_port)))
    }

    fn accept_session(&mut self, server_port: u32) -> Result<u32, u32> {
        word(svc::accept_session(raw(server_port)))
    }

    fn close_handle(&mut self, handle: u32) {
        // The original ignores a failure too.
        let _ = svc::close_handle(raw(handle));
    }

    fn create_semaphore(&mut self, initial: i32, max: i32) -> Result<u32, u32> {
        word(svc::create_semaphore(initial, max))
    }

    fn release_semaphore(&mut self, semaphore: u32, count: i32) -> Result<(), u32> {
        svc::release_semaphore(raw(semaphore), count)
            .map(drop)
            .map_err(|ResultCode(code)| code as u32)
    }

    fn process_id(&mut self, process: u32) -> Result<u32, u32> {
        svc::process_id(raw(process)).map_err(|code| code.0 as u32)
    }
}

pub fn main() {
    let mut buffers = tls::static_buffers();
    // SAFETY: the area belongs to this thread. The buffer is static and only the kernel uses it.
    unsafe {
        let address = ACCESS_LIST.0.get().expose_provenance() as u32;
        buffers.as_mut()[0] = [ctru_ipc::descriptor::static_buffer(0x110, 0), address];
    }

    let environment = Environment {
        kernel_minor: os::kernel_version().minor(),
        section0_modules: require(svc::system_info(26, 0)) as u32,
        own_pid: require(svc::process_id(svc::CURRENT_PROCESS)),
    };
    let mut sm = SM.lock();
    sm.start(&mut Horizon, environment);
    let mut cmdbuf = [0; 64];
    loop {
        sm.step(&mut Horizon, &mut cmdbuf);
    }
}
