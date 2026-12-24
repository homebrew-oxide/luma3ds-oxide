// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! Logic of the PXI module: forwards commands of `pxi:*` sessions to Process9 and back.
//!
//! Four threads work on [`Shared`]. The main thread accepts sessions ([`run_main`]), the sender
//! serves them ([`Sender::run`]), the receiver reads the replies ([`run_receiver`]) and one more
//! handles the requests of Process9 itself ([`run_srv11`]).
//!
//! A session is owned by one thread at a time, which its [`State`] names. Taking it over goes
//! through that state, so the data needs no lock.
#![no_std]
#![forbid(unsafe_code)]

mod sender;

use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

pub use sender::Sender;

/// The services `pxi:mc` to `pxi:ps9` in the order of their IDs.
pub const SERVICES: [&str; 9] = [
    "pxi:mc", "PxiFS0", "PxiFS1", "PxiFSB", "PxiFSR", "PxiPM", "pxi:dev", "pxi:am9", "pxi:ps9",
];
/// ID of `pxi:srv11`, over which Process9 sends requests. It is not a registered service.
pub const SRV11: usize = 9;
const SESSIONS: usize = SERVICES.len() + 1;
/// Words of a command.
pub const COMMAND_WORDS: usize = 64;
/// Pages that receive the descriptions of the PXI buffers of a command.
pub const STATIC_BUFFERS: usize = 21;

const TERMINATE_NOTIFICATION: u32 = 0x100;
/// The command that tells Process9 to end.
const PXIMC_TERMINATE: u32 = 0x1_0000;

pub mod result {
    pub const UNREACHABLE_REMOTE: u32 = 0xc920_181a;
    pub const CANCEL_REQUESTED: u32 = 0xd920_43fb;
    pub const INVALID_COMMAND: u32 = 0xd900_182f;
    pub const NOTIFICATION_OVERFLOW: u32 = 0xd860_6408;
    /// Description of a wait that ran out of time. The code is a success.
    pub const TIMEOUT: u32 = 0x3fe;
}

/// The words of a thread's IPC command buffer.
pub type CommandBuffer = [u32; COMMAND_WORDS];

/// The two FIFOs and the registers around them.
pub trait Fifo {
    fn is_send_full(&self) -> bool;
    fn is_receive_empty(&self) -> bool;
    /// Writes to the send FIFO, which must not be full.
    fn push(&self, word: u32);
    /// Reads from the receive FIFO, which must not be empty.
    fn pop(&self) -> u32;
    fn send_byte(&self, byte: u8);
    fn received_byte(&self) -> u8;
    fn interrupt_arm9(&self);
}

/// The supervisor calls and service commands of the module. Handles and results are raw words.
pub trait Kernel {
    fn wait(&self, handle: u32, timeout: i64) -> u32;
    /// `svcWaitSynchronizationN` for any of the handles.
    fn wait_any(&self, handles: &[u32], timeout: i64) -> (i32, u32);
    fn signal_event(&self, event: u32);
    fn release_mutex(&self, mutex: u32);
    fn release_semaphore(&self, semaphore: u32);
    /// `svcReplyAndReceive`, with the receive buffers of [`Self::provide_buffers`].
    fn reply_and_receive(
        &self,
        handles: &[u32],
        reply_target: u32,
        cmdbuf: &mut CommandBuffer,
    ) -> (i32, u32);
    /// Sets the pages of the four static receive buffers of the calling thread.
    fn provide_buffers(&self, pages: [Option<u8>; 4]);
    fn close_handle(&self, handle: u32);
    fn accept_session(&self, port: u32) -> Result<u32, u32>;
    fn receive_notification(&self) -> Result<u32, u32>;
    fn publish_to_subscriber(&self, notification: u32, flags: u32) -> u32;
}

/// The events, the semaphore and the mutex of the module.
#[derive(Clone, Copy, Debug)]
pub struct Handles {
    /// Signaled by the interrupt that Process9 triggers.
    pub sync_interrupt: u32,
    /// Held while a command goes into the send FIFO.
    pub transfer: u32,
    /// Sticky event.
    pub termination: u32,
    /// Signaled when the main thread has a new session.
    pub new_session: u32,
    /// Counts the replies of Process9.
    pub replies: u32,
    pub srv11_received: u32,
    pub srv11_replied: u32,
}

/// Which thread the data of a session belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle = 0,
    ReceivedFromArm11 = 1,
    SentToArm9 = 2,
    ReceivedFromArm9 = 3,
}

struct Session {
    state: AtomicU8,
    handle: AtomicU32,
    buffer: [AtomicU32; COMMAND_WORDS],
}

/// What the threads share.
pub struct Shared {
    sessions: [Session; SESSIONS],
    terminating: AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

impl Shared {
    pub const fn new() -> Self {
        Self {
            sessions: [const {
                Session {
                    state: AtomicU8::new(State::Idle as u8),
                    handle: AtomicU32::new(0),
                    buffer: [const { AtomicU32::new(0) }; COMMAND_WORDS],
                }
            }; SESSIONS],
            terminating: AtomicBool::new(false),
        }
    }

    pub fn state(&self, service: usize) -> State {
        match self.sessions[service].state.load(Ordering::Acquire) {
            0 => State::Idle,
            1 => State::ReceivedFromArm11,
            2 => State::SentToArm9,
            _ => State::ReceivedFromArm9,
        }
    }

    fn set_state(&self, service: usize, state: State) {
        self.sessions[service]
            .state
            .store(state as u8, Ordering::Release);
    }

    /// The handle of the session of `service`, or zero.
    pub fn session(&self, service: usize) -> u32 {
        self.sessions[service].handle.load(Ordering::Acquire)
    }

    pub fn set_session(&self, service: usize, handle: u32) {
        self.sessions[service]
            .handle
            .store(handle, Ordering::Release);
    }

    fn word(&self, service: usize, index: usize) -> u32 {
        self.sessions[service].buffer[index].load(Ordering::Relaxed)
    }

    fn set_word(&self, service: usize, index: usize, word: u32) {
        self.sessions[service].buffer[index].store(word, Ordering::Relaxed);
    }
}

/// Words that the command with this header has, the header included.
const fn words(header: u32) -> usize {
    (header & 0x3f) as usize + ((header & 0xfc0) >> 6) as usize + 1
}

fn require<T, E>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(_) => panic!(),
    }
}

/// A result of a wait that must not fail.
fn check(result: u32) -> u32 {
    assert!(result as i32 >= 0);
    result
}

const fn timed_out(result: u32) -> bool {
    result & 0x3ff == result::TIMEOUT
}

fn push(fifo: &impl Fifo, word: u32) {
    while fifo.is_send_full() {}
    fifo.push(word);
}

fn pop(fifo: &impl Fifo) -> u32 {
    while fifo.is_receive_empty() {}
    fifo.pop()
}

/// Fills the send FIFO until Process9 answers. `events` are those of the interrupts for "receive
/// FIFO not empty" and "send FIFO empty".
pub fn wait_for_arm9(kernel: &impl Kernel, fifo: &impl Fifo, events: [u32; 2]) {
    loop {
        while !fifo.is_send_full() {
            push(fifo, 0);
        }
        if timed_out(check(kernel.wait(events[0], 0))) {
            let (index, result) = kernel.wait_any(&events, -1);
            check(result);
            if index != 0 {
                continue;
            }
        }
        break;
    }
}

/// The handshake that follows [`wait_for_arm9`].
pub fn synchronize(fifo: &impl Fifo) {
    fifo.send_byte(1);
    while fifo.received_byte() < 1 {}
    while !fifo.is_receive_empty() {
        pop(fifo);
    }
    fifo.send_byte(2);
    while fifo.received_byte() < 2 {}
}

/// Sends a command to Process9. With `cancelable`, gives up when the module has to end while
/// another thread is sending.
fn send(
    kernel: &impl Kernel,
    fifo: &impl Fifo,
    handles: &Handles,
    cancelable: bool,
    service: usize,
    command: impl Fn(usize) -> u32,
) -> Result<(), u32> {
    if cancelable {
        if timed_out(check(kernel.wait(handles.transfer, 0))) {
            let (index, result) = kernel.wait_any(&[handles.transfer, handles.termination], -1);
            check(result);
            if index == 1 {
                return Err(result::CANCEL_REQUESTED);
            }
        }
    } else {
        check(kernel.wait(handles.transfer, -1));
    }

    push(fifo, service as u32);
    fifo.interrupt_arm9();
    for i in 0..words(command(0)) {
        push(fifo, command(i));
    }
    kernel.release_mutex(handles.transfer);
    Ok(())
}

/// Takes one reply or request of Process9 out of the FIFO.
pub fn receive(shared: &Shared, kernel: &impl Kernel, fifo: &impl Fifo, handles: &Handles) {
    let service = pop(fifo) as usize;
    assert!(service < SESSIONS && shared.state(service) == State::SentToArm9);
    let header = pop(fifo);
    let size = words(header);
    assert!(size <= COMMAND_WORDS);
    shared.set_word(service, 0, header);
    for i in 1..size {
        shared.set_word(service, i, pop(fifo));
    }
    shared.set_state(service, State::ReceivedFromArm9);

    if service == 0 && shared.terminating.load(Ordering::Acquire) {
        kernel.signal_event(handles.termination);
    } else if service != SRV11 {
        kernel.release_semaphore(handles.replies);
    } else {
        kernel.signal_event(handles.srv11_received);
        check(kernel.wait(handles.srv11_replied, -1));
        assert!(shared.state(service) == State::SentToArm9);
    }
}

/// The receiver thread.
pub fn run_receiver(shared: &Shared, kernel: &impl Kernel, fifo: &impl Fifo, handles: &Handles) {
    check(kernel.wait(handles.srv11_replied, -1));
    loop {
        let (index, result) = kernel.wait_any(&[handles.sync_interrupt, handles.termination], -1);
        check(result);
        if index == 1 {
            return;
        }
        while !fifo.is_receive_empty() {
            receive(shared, kernel, fifo, handles);
        }
    }
}

/// The thread for `pxi:srv11`, over which Process9 publishes notifications.
pub fn run_srv11(shared: &Shared, kernel: &impl Kernel, fifo: &impl Fifo, handles: &Handles) {
    shared.set_state(SRV11, State::SentToArm9);
    kernel.signal_event(handles.srv11_replied);
    loop {
        let (index, result) = kernel.wait_any(&[handles.srv11_received, handles.termination], -1);
        check(result);
        if index == 1 {
            return;
        }
        handle_srv11(shared, kernel, fifo, handles);
    }
}

/// Answers the request of Process9 that `pxi:srv11` received.
pub fn handle_srv11(shared: &Shared, kernel: &impl Kernel, fifo: &impl Fifo, handles: &Handles) {
    assert!(shared.state(SRV11) == State::ReceivedFromArm9);
    shared.set_state(SRV11, State::Idle);

    if shared.word(SRV11, 0) >> 16 != 1 {
        shared.set_word(SRV11, 0, 0x40);
        shared.set_word(SRV11, 1, result::INVALID_COMMAND);
    } else {
        shared.set_word(SRV11, 0, 0x1_0040);
        let published = kernel.publish_to_subscriber(shared.word(SRV11, 1), 1);
        shared.set_word(SRV11, 1, published);
        shared.set_state(SRV11, State::ReceivedFromArm11);
        assert!(published != result::NOTIFICATION_OVERFLOW);
    }

    require(send(kernel, fifo, handles, true, SRV11, |i| {
        shared.word(SRV11, i)
    }));
    shared.set_state(SRV11, State::SentToArm9);
    kernel.signal_event(handles.srv11_replied);
}

/// Accepts sessions until the termination notification, then tells Process9 to end. `ports` are
/// the notification semaphore and the ports of [`SERVICES`].
pub fn run_main(
    shared: &Shared,
    kernel: &impl Kernel,
    fifo: &impl Fifo,
    handles: &Handles,
    ports: &[u32; 10],
) {
    while !shared.terminating.load(Ordering::Acquire) {
        let (index, result) = kernel.wait_any(ports, -1);
        check(result);
        if index == 0 {
            if require(kernel.receive_notification()) == TERMINATE_NOTIFICATION {
                shared.terminating.store(true, Ordering::Release);
            }
        } else {
            let service = index as usize - 1;
            let session = require(kernel.accept_session(ports[index as usize]));
            assert!(shared.session(service) == 0);
            shared.set_session(service, session);
            kernel.signal_event(handles.new_session);
        }
    }

    shared.set_state(0, State::SentToArm9);
    // Cannot be canceled, so it cannot fail.
    let _ = send(kernel, fifo, handles, false, 0, |_| PXIMC_TERMINATE);
}
