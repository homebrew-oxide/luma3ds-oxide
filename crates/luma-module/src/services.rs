// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Runs the services of a module on one thread.

use core::ffi::CStr;

use ctru_services::srv::Srv;
use ctru_sys::{Horizon, RawHandle, Result, ResultCode, svc, tls};

/// The client closed the session, or its process ended.
const SESSION_CLOSED: ResultCode = ResultCode(0xC920_181A_u32 as i32);
/// Header that receives a request without a reply to an earlier one.
const NO_REPLY: u32 = 0xFFFF_0000;

/// Asks the process to end.
pub const TERMINATE: u32 = 0x100;
/// Tells `ns` that everything is ready for a restart.
const READY_FOR_REBOOT: u32 = 0x179;

/// Most handles that a module waits for at the same time.
const MAX_HANDLES: usize = 16;

/// A service or a port that programs connect to.
#[doc(alias = "ServiceManagerServiceEntry")]
#[derive(Clone, Copy, Debug)]
pub struct Service {
    pub name: &'static CStr,
    pub max_sessions: u32,
    /// Ports are open to every process, while a program has to list its services.
    #[doc(alias = "isGlobalPort")]
    pub is_port: bool,
}

/// A request that a program sent.
#[derive(Debug)]
pub struct Message<'a> {
    /// Index of the service that got it.
    pub service: usize,
    /// The command. The reply takes its place.
    ///
    /// It is a copy, so the handler can send requests to other services.
    pub words: &'a mut [u32; 64],
    /// What the program sent as static buffer 0 or 1. The command says how much of it counts.
    pub received: &'a mut [u8],
}

/// What a module does with its requests.
pub trait Handler {
    fn request(&mut self, message: Message<'_>);

    /// Gets the notifications that were passed to [`serve`].
    fn notification(&mut self, id: u32) {
        let _ = id;
    }
}

/// Registers `services` and handles their requests until [`TERMINATE`] arrives.
///
/// `receive_buffer` takes static buffer 0 or 1 of a request, whichever the request has. Requests
/// with a larger one fail in the program that sends them. Programs may send [`TERMINATE`] to every
/// module, so it only has to be among `notifications` when the handler wants to know.
///
/// # Panics
///
/// If there are more sessions than a thread can wait for.
#[doc(alias = "ServiceManager_Run")]
pub fn serve(
    srv: &Srv<Horizon>,
    services: &[Service],
    notifications: &[u32],
    receive_buffer: &'static mut [u8],
    handler: &mut impl Handler,
) -> Result {
    let mut handles = Handles::new(services);
    let mut system = Module {
        srv: Some(srv),
        receive_buffer,
    };
    let result = start(srv, services, notifications, &mut handles)
        .and_then(|()| handles.run(&mut system, notifications, handler));

    for &handle in handles.all() {
        // Nothing is left to do about a handle that does not close.
        let _ = svc::close_handle(handle);
    }
    stop(srv, services, notifications);
    result
}

/// Handles the requests to a port that one program can use at a time, until `stop` is signaled.
///
/// `receive_buffer` is like in [`serve`].
pub fn serve_port(
    port: &'static CStr,
    stop: RawHandle,
    receive_buffer: &'static mut [u8],
    handler: &mut impl Handler,
) -> Result {
    let service = Service {
        name: port,
        max_sessions: 1,
        is_port: true,
    };
    let mut handles = Handles::new(&[service]);
    let mut system = Module {
        srv: None,
        receive_buffer,
    };
    handles.push(stop, 0);
    handles.push(svc::create_port(Some(port), 1)?.0.into_raw(), 0);
    let result = handles.run(&mut system, &[], handler);

    // The first one belongs to the caller.
    for &handle in &handles.all()[1..] {
        let _ = svc::close_handle(handle);
    }
    result
}

// A request to a service takes more than 600 bytes of a stack that has 4 KiB. The functions with
// requests stay out of the ones that wait or call the handler, which would keep this space.

#[inline(never)]
fn start(
    srv: &Srv<Horizon>,
    services: &[Service],
    notifications: &[u32],
    handles: &mut Handles,
) -> Result {
    handles.push(srv.enable_notification()?.into_raw(), 0);
    for id in subscriptions(notifications) {
        srv.subscribe(id)?;
    }
    for service in services {
        let port = if service.is_port {
            svc::create_port(Some(service.name), service.max_sessions as i32)?.0
        } else {
            srv.register_service(name(service), service.max_sessions)?
        };
        handles.push(port.into_raw(), 0);
    }
    Ok(())
}

#[inline(never)]
fn stop(srv: &Srv<Horizon>, services: &[Service], notifications: &[u32]) {
    for id in subscriptions(notifications) {
        let _ = srv.unsubscribe(id);
    }
    for service in services.iter().filter(|service| !service.is_port) {
        let _ = srv.unregister_service(name(service));
    }
}

/// Programs send some notifications to a process, not to whoever subscribed.
fn subscriptions(notifications: &[u32]) -> impl Iterator<Item = u32> {
    let sent_directly = |id: &u32| matches!(*id, TERMINATE | READY_FOR_REBOOT);
    notifications
        .iter()
        .copied()
        .filter(move |id| !sent_directly(id))
}

fn name(service: &Service) -> &'static str {
    crate::require(service.name.to_str())
}

/// The calls that [`Handles::run`] needs.
trait System {
    /// Sends the reply in `words` to `reply_target` and stores the next request there.
    fn receive(
        &mut self,
        handles: &[RawHandle],
        reply_target: RawHandle,
        words: &mut [u32; 64],
    ) -> (i32, Result);
    /// What the last request sent as static buffer 0 or 1.
    fn received(&mut self) -> &mut [u8];
    fn notification(&mut self) -> Result<u32>;
    fn accept(&mut self, port: RawHandle) -> Result<RawHandle>;
    fn close(&mut self, session: RawHandle);
}

struct Module<'a> {
    /// `None` without notifications. Then the first handle asks to stop.
    srv: Option<&'a Srv<Horizon>>,
    receive_buffer: &'static mut [u8],
}

impl System for Module<'_> {
    fn receive(
        &mut self,
        handles: &[RawHandle],
        reply_target: RawHandle,
        words: &mut [u32; 64],
    ) -> (i32, Result) {
        let size = self.receive_buffer.len();
        let address = self.receive_buffer.as_mut_ptr().expose_provenance() as u32;
        // SAFETY: both areas belong to this thread and nothing borrows them. The kernel writes to
        // the buffer during the call only, while `self` is borrowed.
        unsafe {
            let buffer = |id| [ctru_ipc::descriptor::static_buffer(size, id), address];
            tls::static_buffers()
                .cast::<[[u32; 2]; 2]>()
                .write([buffer(0), buffer(1)]);
            tls::command_buffer().write(*words);
            let result = svc::reply_and_receive(handles, reply_target);
            *words = tls::command_buffer().read();
            result
        }
    }

    fn received(&mut self) -> &mut [u8] {
        self.receive_buffer
    }

    #[inline(never)]
    fn notification(&mut self) -> Result<u32> {
        self.srv.map_or(Ok(TERMINATE), Srv::receive_notification)
    }

    fn accept(&mut self, port: RawHandle) -> Result<RawHandle> {
        svc::accept_session(port).map(|session| session.into_raw())
    }

    fn close(&mut self, session: RawHandle) {
        let _ = svc::close_handle(session);
    }
}

/// Everything that the thread waits for: the semaphore of the notifications, the ports, then the
/// sessions.
struct Handles {
    handles: [RawHandle; MAX_HANDLES],
    /// Index of the service of each session.
    services: [u8; MAX_HANDLES],
    len: usize,
    first_session: usize,
}

impl Handles {
    fn new(services: &[Service]) -> Self {
        let sessions: u32 = services.iter().map(|service| service.max_sessions).sum();
        let first_session = 1 + services.len();
        assert!(first_session + sessions as usize <= MAX_HANDLES);
        Self {
            handles: [RawHandle::NULL; MAX_HANDLES],
            services: [0; MAX_HANDLES],
            len: 0,
            first_session,
        }
    }

    fn all(&self) -> &[RawHandle] {
        &self.handles[..self.len]
    }

    fn push(&mut self, handle: RawHandle, service: u8) {
        self.handles[self.len] = handle;
        self.services[self.len] = service;
        self.len += 1;
    }

    /// The last session takes the place of the removed one.
    fn swap_remove(&mut self, index: usize) -> RawHandle {
        let removed = self.handles[index];
        self.len -= 1;
        self.handles[index] = self.handles[self.len];
        self.services[index] = self.services[self.len];
        removed
    }

    fn run(
        &mut self,
        system: &mut impl System,
        notifications: &[u32],
        handler: &mut impl Handler,
    ) -> Result {
        let mut words = [0; 64];
        let mut reply_target = RawHandle::NULL;
        loop {
            if reply_target.is_null() {
                words[0] = NO_REPLY;
            }
            let (index, result) = system.receive(self.all(), reply_target, &mut words);
            if result == Err(SESSION_CLOSED) {
                // Without an index the client went away before it got its reply.
                let index = usize::try_from(index).ok().or_else(|| {
                    let mut sessions = self.first_session..self.len;
                    sessions.find(|&index| self.handles[index] == reply_target)
                });
                match index {
                    Some(index) if index >= self.first_session => {
                        system.close(self.swap_remove(index));
                    }
                    _ => return result,
                }
                reply_target = RawHandle::NULL;
                continue;
            }
            result?;

            reply_target = RawHandle::NULL;
            let index = index as usize;
            if index == 0 {
                let id = system.notification()?;
                if notifications.contains(&id) {
                    handler.notification(id);
                }
                if id == TERMINATE {
                    return Ok(());
                }
            } else if index < self.first_session {
                let session = system.accept(self.handles[index])?;
                self.push(session, index as u8 - 1);
            } else {
                handler.request(Message {
                    service: self.services[index].into(),
                    words: &mut words,
                    received: system.received(),
                });
                reply_target = self.handles[index];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::collections::VecDeque;
    use std::vec::Vec;

    use super::*;

    const SEMAPHORE: RawHandle = RawHandle(1);
    const SERVICE: RawHandle = RawHandle(2);
    const PORT: RawHandle = RawHandle(3);

    #[derive(Debug, PartialEq)]
    enum Call {
        /// Handles, reply target and first word.
        Receive(Vec<u32>, u32, u32),
        Close(u32),
    }

    enum Event {
        /// Signals a handle, with the first word of the request.
        Signal(RawHandle, u32),
        Closed(Option<RawHandle>),
        Fails,
    }

    struct Script {
        events: VecDeque<Event>,
        notifications: VecDeque<u32>,
        next_session: u32,
        calls: Vec<Call>,
    }

    impl System for Script {
        fn receive(
            &mut self,
            handles: &[RawHandle],
            reply_target: RawHandle,
            words: &mut [u32; 64],
        ) -> (i32, Result) {
            let list = handles.iter().map(|handle| handle.0).collect();
            self.calls
                .push(Call::Receive(list, reply_target.0, words[0]));
            let index =
                |wanted| handles.iter().position(|&handle| handle == wanted).unwrap() as i32;
            match self.events.pop_front().unwrap() {
                Event::Signal(handle, word) => {
                    words[0] = word;
                    (index(handle), Ok(()))
                }
                Event::Closed(handle) => (handle.map_or(-1, index), Err(SESSION_CLOSED)),
                Event::Fails => (-1, Err(ResultCode(-5))),
            }
        }

        fn received(&mut self) -> &mut [u8] {
            &mut []
        }

        fn notification(&mut self) -> Result<u32> {
            Ok(self.notifications.pop_front().unwrap())
        }

        fn accept(&mut self, _: RawHandle) -> Result<RawHandle> {
            self.next_session += 1;
            Ok(RawHandle(self.next_session))
        }

        fn close(&mut self, session: RawHandle) {
            self.calls.push(Call::Close(session.0));
        }
    }

    #[derive(Default)]
    struct Log {
        requests: Vec<(usize, u32)>,
        notifications: Vec<u32>,
    }

    impl Handler for Log {
        fn request(&mut self, message: Message<'_>) {
            self.requests.push((message.service, message.words[0]));
            message.words[0] += 0x40;
        }

        fn notification(&mut self, id: u32) {
            self.notifications.push(id);
        }
    }

    fn run(events: Vec<Event>, notifications: &[u32]) -> (Result, Vec<Call>, Log) {
        let service = |name, is_port| Service {
            name,
            max_sessions: 2,
            is_port,
        };
        let mut handles = Handles::new(&[service(c"abc", false), service(c"def", true)]);
        for handle in [SEMAPHORE, SERVICE, PORT] {
            handles.push(handle, 0);
        }
        let mut script = Script {
            events: events.into(),
            notifications: notifications.iter().copied().collect(),
            next_session: 9,
            calls: Vec::new(),
        };
        let mut log = Log::default();
        let result = handles.run(&mut script, &[0x200], &mut log);
        (result, script.calls, log)
    }

    #[test]
    fn replies_to_the_session_that_asked() {
        let events = std::vec![
            Event::Signal(PORT, 0),
            Event::Signal(SERVICE, 0),
            Event::Signal(RawHandle(11), 0x1_0000),
            Event::Signal(RawHandle(10), 0x2_0000),
            Event::Signal(SEMAPHORE, 0),
        ];
        let (result, calls, log) = run(events, &[TERMINATE]);
        assert_eq!(result, Ok(()));
        assert_eq!(log.requests, [(0, 0x1_0000), (1, 0x2_0000)]);
        assert_eq!(
            calls,
            [
                Call::Receive(std::vec![1, 2, 3], 0, NO_REPLY),
                Call::Receive(std::vec![1, 2, 3, 10], 0, NO_REPLY),
                Call::Receive(std::vec![1, 2, 3, 10, 11], 0, NO_REPLY),
                Call::Receive(std::vec![1, 2, 3, 10, 11], 11, 0x1_0040),
                Call::Receive(std::vec![1, 2, 3, 10, 11], 10, 0x2_0040),
            ]
        );
    }

    #[test]
    fn drops_closed_sessions() {
        let events = std::vec![
            Event::Signal(SERVICE, 0),
            Event::Signal(PORT, 0),
            Event::Closed(Some(RawHandle(10))),
            Event::Signal(RawHandle(11), 0x1_0000),
            // The client is gone before the reply.
            Event::Closed(None),
            Event::Signal(SEMAPHORE, 0),
        ];
        let (result, calls, log) = run(events, &[TERMINATE]);
        assert_eq!(result, Ok(()));
        assert_eq!(log.requests, [(1, 0x1_0000)]);
        assert_eq!(calls[3], Call::Close(10));
        assert_eq!(calls[4], Call::Receive(std::vec![1, 2, 3, 11], 0, NO_REPLY));
        assert_eq!(calls[6], Call::Close(11));
        assert_eq!(calls[7], Call::Receive(std::vec![1, 2, 3], 0, NO_REPLY));
    }

    #[test]
    fn passes_on_expected_notifications_only() {
        let signals = || (0..3).map(|_| Event::Signal(SEMAPHORE, 0)).collect();
        let (result, _, log) = run(signals(), &[0x200, 0x201, TERMINATE]);
        assert_eq!(result, Ok(()));
        assert_eq!(log.notifications, [0x200]);
    }

    #[test]
    fn ends_on_errors() {
        assert_eq!(run(std::vec![Event::Fails], &[]).0, Err(ResultCode(-5)));
        // Nobody can close a port, and there is no reply that could have failed.
        for closed in [Some(PORT), None] {
            let (result, ..) = run(std::vec![Event::Closed(closed)], &[]);
            assert_eq!(result, Err(SESSION_CLOSED));
        }
    }
}
