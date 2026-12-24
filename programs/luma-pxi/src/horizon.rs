// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! The threads and the kernel behind them.

use alloc::boxed::Box;
use core::mem::MaybeUninit;

use ctru_ipc::descriptor::static_buffer;
use ctru_services::srv::{PublishFlags, Srv};
use ctru_sys::svc::{self, ResetType};
use ctru_sys::thread::{Builder, JoinHandle};
use ctru_sys::{Handle, Horizon, RawHandle, tls};
use luma_module::require;
use luma_pxi_core::{
    CommandBuffer, Handles, Kernel, SERVICES, STATIC_BUFFERS, Sender, Shared, run_main,
    run_receiver, run_srv11, synchronize, wait_for_arm9,
};

use crate::hardware::Pxi;

const PAGE: usize = 0x1000;
const PRIORITY: i32 = 0x2d;

/// The kernel writes the descriptions of PXI buffers here, and Process9 reads them.
#[repr(C, align(0x1000))]
struct Pages([[u8; PAGE]; STATIC_BUFFERS]);
static mut PAGES: Pages = Pages([[0; PAGE]; STATIC_BUFFERS]);

/// Stacks of the three threads, their thread local storage and the shared data.
static mut HEAP: [MaybeUninit<u8>; 0x3800] = [MaybeUninit::uninit(); 0x3800];

static SHARED: Shared = Shared::new();

#[derive(Clone, Copy)]
struct Calls {
    /// `None` until the handshake with Process9 is done.
    srv: Option<&'static Srv<Horizon>>,
}

impl Calls {
    fn srv(&self) -> &'static Srv<Horizon> {
        require(self.srv.ok_or(()))
    }
}

fn handles_of(handles: &[u32]) -> &[RawHandle] {
    // SAFETY: `RawHandle` is a transparent `u32`.
    unsafe { core::slice::from_raw_parts(handles.as_ptr().cast(), handles.len()) }
}

fn code(result: ctru_sys::Result) -> u32 {
    result.err().map_or(0, |code| code.0 as u32)
}

impl Kernel for Calls {
    fn wait(&self, handle: u32, timeout: i64) -> u32 {
        svc::wait_synchronization(RawHandle(handle), timeout).0 as u32
    }

    fn wait_any(&self, handles: &[u32], timeout: i64) -> (i32, u32) {
        let (index, result) = svc::wait_synchronization_n(handles_of(handles), false, timeout);
        (index, result.0 as u32)
    }

    fn signal_event(&self, event: u32) {
        require(svc::signal_event(RawHandle(event)));
    }

    fn release_mutex(&self, mutex: u32) {
        // The original ignores a failure.
        let _ = svc::release_mutex(RawHandle(mutex));
    }

    fn release_semaphore(&self, semaphore: u32) {
        require(svc::release_semaphore(RawHandle(semaphore), 1));
    }

    fn reply_and_receive(
        &self,
        handles: &[u32],
        reply_target: u32,
        cmdbuf: &mut CommandBuffer,
    ) -> (i32, u32) {
        let buffer = tls::command_buffer();
        // SAFETY: the area belongs to this thread and nothing borrows it.
        unsafe { buffer.write(*cmdbuf) };
        // SAFETY: the static buffers are pages of `PAGES` that no other command holds, which
        // `Sender` sees to, and Rust code never reads them.
        let (index, result) =
            unsafe { svc::reply_and_receive(handles_of(handles), RawHandle(reply_target)) };
        // SAFETY: as above.
        *cmdbuf = unsafe { buffer.read() };
        (index, code(result))
    }

    fn provide_buffers(&self, pages: [Option<u8>; 4]) {
        let first = (&raw mut PAGES).expose_provenance();
        let mut buffers = tls::static_buffers();
        // SAFETY: the area belongs to this thread and nothing borrows it.
        let buffers = unsafe { buffers.as_mut() };
        for (buffer, page) in buffers.iter_mut().zip(pages) {
            *buffer = match page {
                Some(page) => [
                    static_buffer(PAGE, 0),
                    (first + usize::from(page) * PAGE) as u32,
                ],
                None => [static_buffer(0, 0), 0],
            };
        }
    }

    fn close_handle(&self, handle: u32) {
        // The original ignores a failure.
        let _ = svc::close_handle(RawHandle(handle));
    }

    fn accept_session(&self, port: u32) -> Result<u32, u32> {
        svc::accept_session(RawHandle(port))
            .map(|session| session.into_raw().0)
            .map_err(|code| code.0 as u32)
    }

    fn receive_notification(&self) -> Result<u32, u32> {
        self.srv()
            .receive_notification()
            .map_err(|code| code.0 as u32)
    }

    fn publish_to_subscriber(&self, notification: u32, flags: u32) -> u32 {
        let flags = PublishFlags::from_bits_retain(flags);
        code(self.srv().publish(notification, flags))
    }
}

fn keep(handle: ctru_sys::Result<Handle>) -> u32 {
    require(handle).into_raw().0
}

fn close(handle: u32) {
    let _ = svc::close_handle(RawHandle(handle));
}

fn spawn(main: impl FnOnce() + Send + 'static) -> JoinHandle<()> {
    let thread = Builder::new().stack_size(0x1000).priority(PRIORITY);
    require(thread.spawn(main))
}

pub fn main() {
    #[allow(
        clippy::deref_addrof,
        reason = "a plain borrow of a mutable static is worse"
    )]
    // SAFETY: nothing else uses the array.
    ctru_sys::use_as_heap(unsafe { &mut *(&raw mut HEAP) });

    let termination = keep(svc::create_event(ResetType::Sticky));
    let new_session = keep(svc::create_event(ResetType::OneShot));
    let replies = keep(svc::create_semaphore(0, 9));
    let srv11_received = keep(svc::create_event(ResetType::OneShot));
    let srv11_replied = keep(svc::create_event(ResetType::OneShot));

    Pxi::reset();
    let handles = Handles {
        sync_interrupt: keep(svc::create_event(ResetType::OneShot)),
        transfer: keep(svc::create_mutex(false)),
        termination,
        new_session,
        replies,
        srv11_received,
        srv11_replied,
    };
    // Receive FIFO not empty and send FIFO empty.
    let events = [(); 2].map(|()| keep(svc::create_event(ResetType::OneShot)));
    Pxi::bind_interrupts(handles.sync_interrupt, events);

    wait_for_arm9(&Calls { srv: None }, &Pxi, events);
    Pxi::unbind_fifo_interrupts(events);
    synchronize(&Pxi);
    for event in events {
        close(event);
    }

    let srv: &'static Srv<Horizon> = Box::leak(Box::new(luma_module::connect_srv()));
    let calls = Calls { srv: Some(srv) };

    let mut ports = [0; 10];
    for (port, name) in ports[1..].iter_mut().zip(SERVICES) {
        *port = require(srv.register_service(name, 1)).into_raw().0;
    }

    let receiver = spawn(move || run_receiver(&SHARED, &calls, &Pxi, &handles));
    let sender = spawn(move || {
        let mut cmdbuf = [0; 64];
        Sender::new().run(&SHARED, &calls, &Pxi, &handles, &mut cmdbuf);
    });
    let srv11 = spawn(move || run_srv11(&SHARED, &calls, &Pxi, &handles));

    ports[0] = require(srv.enable_notification()).into_raw().0;
    run_main(&SHARED, &calls, &Pxi, &handles, &ports);

    receiver.join();
    sender.join();
    srv11.join();
    for port in ports {
        close(port);
    }

    Pxi::unbind_sync_interrupt(handles.sync_interrupt);
    close(handles.transfer);
    close(handles.sync_interrupt);
    Pxi::reset();
    for handle in [
        termination,
        new_session,
        replies,
        srv11_received,
        srv11_replied,
    ] {
        close(handle);
    }
}
