// SPDX-License-Identifier: MIT
// Copyright (c) 2017-2020 TuxSH
//! Logic of the service manager: `srv:`, `srv:pm` and the notifications.
//!
//! [`Sm::step`] waits once and answers what arrived. The kernel behind it is a [`Kernel`], so the
//! whole state machine also runs on a computer.
#![no_std]
#![forbid(unsafe_code)]

mod list;
mod notification;
mod registry;

use list::List;
use notification::Process;
use registry::{Name, Service};

/// The words of a thread's IPC command buffer.
pub type CommandBuffer = [u32; 64];

/// The supervisor calls of the service manager. Handles and result codes are raw words.
pub trait Kernel {
    /// `svcReplyAndReceive`. The index counts also when a session was closed.
    fn reply_and_receive(
        &mut self,
        handles: &[u32],
        reply_target: u32,
        cmdbuf: &mut CommandBuffer,
    ) -> (i32, u32);
    /// `svcCreatePort` without a name or with `srv:`/`srv:pm`. Returns server and client port.
    fn create_port(&mut self, name: Option<PortName>, max_sessions: i32)
    -> Result<(u32, u32), u32>;
    fn create_session_to_port(&mut self, client_port: u32) -> Result<u32, u32>;
    fn accept_session(&mut self, server_port: u32) -> Result<u32, u32>;
    fn close_handle(&mut self, handle: u32);
    fn create_semaphore(&mut self, initial: i32, max: i32) -> Result<u32, u32>;
    fn release_semaphore(&mut self, semaphore: u32, count: i32) -> Result<(), u32>;
    fn process_id(&mut self, process: u32) -> Result<u32, u32>;
}

/// The ports that have a name in the kernel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortName {
    Srv,
    SrvPm,
}

/// What the kernel tells the module at the start.
#[derive(Clone, Copy, Debug)]
pub struct Environment {
    /// Minor version of the kernel.
    pub kernel_minor: u8,
    /// Number of modules that the firmware started itself.
    pub section0_modules: u32,
    /// Process ID of the service manager.
    pub own_pid: u32,
}

impl Environment {
    const fn is_pre_7x(&self) -> bool {
        self.kernel_minor < 39
    }

    const fn is_pre_93(&self) -> bool {
        self.kernel_minor < 48
    }
}

/// Result codes of the service manager.
pub mod result {
    pub const UNREACHABLE_REMOTE: u32 = 0xc920_181a;
    pub const PORT_FULL: u32 = 0xd040_1834;
    pub const NOT_REGISTERED: u32 = 0xd040_6401;
    pub const SERVICE_FULL: u32 = 0xd040_6402;
    pub const NOTIFICATION_OVERFLOW: u32 = 0xd860_6408;
    pub const OUT_OF_SERVICES: u32 = 0xd860_67f3;
    pub const NOT_A_CLIENT: u32 = 0xd880_6404;
    pub const PORT_NOT_FOUND: u32 = 0xd880_1bfa;
    pub const ACCESS_DENIED: u32 = 0xd8e0_6406;
    pub const INVALID_PM_COMMAND: u32 = 0xd900_182f;
    pub const INVALID_COMMAND: u32 = 0xd900_1830;
    pub const ALREADY_REGISTERED: u32 = 0xd900_1bfc;
    pub const DUPLICATE: u32 = 0xd900_6403;
    pub const INVALID_SIZE: u32 = 0xd900_6405;
    pub const EMBEDDED_NUL: u32 = 0xd900_6407;
}

const fn header(command: u32, normal: u32, translate: u32) -> u32 {
    command << 16 | (normal & 0x3f) << 6 | (translate & 0x3f)
}

const MOVE_HANDLE: u32 = 0x10;
const CUR_PROCESS_ID: u32 = 0x20;
const SHARED_HANDLE: u32 = 0;

/// Sessions that can be open at once.
pub const MAX_SESSIONS: usize = 76;
/// Processes that can be registered at once.
pub const MAX_PROCESSES: usize = 64;
/// Services and ports that can be registered at once.
pub const MAX_SERVICES: usize = 0xa0;
const FIXED_HANDLES: usize = 3;
const MAX_HANDLES: usize = FIXED_HANDLES + 2 * MAX_SESSIONS;

/// Why a session does not get its answer yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Queue {
    #[default]
    Free,
    InUse,
    AwaitingRegistration,
    ToWakeUp,
    AwaitingPort,
}

#[derive(Clone, Copy)]
struct Session {
    pid: u32,
    /// The request that is answered later. Only four words of it are kept.
    replay: [u32; 4],
    /// The port of the service that had no free session.
    busy_port: u32,
    handle: u32,
    is_srv_pm: bool,
    queue: Queue,
}

impl Session {
    const EMPTY: Self = Self {
        pid: 0,
        replay: [0; 4],
        busy_port: 0,
        handle: 0,
        is_srv_pm: false,
        queue: Queue::Free,
    };
}

/// The state of the service manager.
pub struct Sm {
    sessions: [Session; MAX_SESSIONS],
    in_use: List<MAX_SESSIONS>,
    awaiting_registration: List<MAX_SESSIONS>,
    to_wake_up: List<MAX_SESSIONS>,
    awaiting_port: List<MAX_SESSIONS>,
    /// Newest first.
    processes: [Process; MAX_PROCESSES],
    process_count: usize,
    services: [Service; MAX_SERVICES],
    service_count: usize,
    handles: [u32; MAX_HANDLES],
    reply_target: u32,
    environment: Environment,
    /// Counts the sessions that can go on after a service or port was registered.
    wake_up: u32,
    srv_port: u32,
    srv_pm_port: u32,
}

impl Default for Sm {
    fn default() -> Self {
        Self::new()
    }
}

impl Sm {
    pub const fn new() -> Self {
        Self {
            sessions: [Session::EMPTY; MAX_SESSIONS],
            in_use: List::new(),
            awaiting_registration: List::new(),
            to_wake_up: List::new(),
            awaiting_port: List::new(),
            processes: [Process::EMPTY; MAX_PROCESSES],
            process_count: 0,
            services: [Service::EMPTY; MAX_SERVICES],
            service_count: 0,
            handles: [0; MAX_HANDLES],
            reply_target: 0,
            environment: Environment {
                kernel_minor: 0,
                section0_modules: 0,
                own_pid: 0,
            },
            wake_up: 0,
            srv_port: 0,
            srv_pm_port: 0,
        }
    }

    /// Creates the semaphore and the two ports.
    ///
    /// # Panics
    ///
    /// If the kernel refuses one of them.
    pub fn start(&mut self, kernel: &mut impl Kernel, environment: Environment) {
        self.environment = environment;
        self.wake_up = require(kernel.create_semaphore(0, 64));
        self.srv_port = require(kernel.create_port(Some(PortName::Srv), 64)).0;
        self.srv_pm_port = if environment.is_pre_7x() {
            require(kernel.create_port(Some(PortName::SrvPm), 64)).0
        } else {
            let mut port = 0;
            let name = Name::new(b"srv:pm\0\0", 6);
            require(check(self.register(
                kernel,
                environment.own_pid,
                &mut port,
                name,
                64,
            )));
            port
        };
    }

    /// Waits for one event and handles it. `cmdbuf` must be the same buffer each time, because
    /// some requests are completed with words that are still in it.
    ///
    /// # Panics
    ///
    /// Where the service manager cannot go on: a full table or a failing kernel.
    pub fn step(&mut self, kernel: &mut impl Kernel, cmdbuf: &mut CommandBuffer) {
        if self.reply_target == 0 {
            cmdbuf[0] = 0xffff_0000;
        }

        self.handles[0] = self.wake_up;
        self.handles[1] = self.srv_port;
        self.handles[2] = self.srv_pm_port;
        let mut count = FIXED_HANDLES;
        for &index in self.in_use.items() {
            self.handles[count] = self.sessions[usize::from(index)].handle;
            count += 1;
        }
        let open_sessions = count - FIXED_HANDLES;
        for &index in self.awaiting_port.items() {
            self.handles[count] = self.sessions[usize::from(index)].busy_port;
            count += 1;
        }

        let (id, res) = kernel.reply_and_receive(&self.handles[..count], self.reply_target, cmdbuf);
        if res == result::UNREACHABLE_REMOTE {
            let id = usize::try_from(id).unwrap_or_else(|_| {
                let target = self.reply_target;
                let found = self.handles[..count].iter().position(|&h| h == target);
                require(found.ok_or(()))
            });
            assert!(id >= FIXED_HANDLES);
            let handle = self.handles[id];
            if id < FIXED_HANDLES + open_sessions {
                self.close_session(kernel, handle);
            } else {
                self.port_closed(handle);
            }
            self.reply_target = 0;
            return;
        }
        assert!(res as i32 >= 0);
        self.reply_target = 0;

        let index = match id {
            1 | 2 => {
                let port = if id == 1 {
                    self.srv_port
                } else {
                    self.srv_pm_port
                };
                let handle = require(kernel.accept_session(port));
                self.open_session(handle, id == 2);
                return;
            }
            0 => {
                let index = require(self.to_wake_up.items().first().copied().ok_or(()));
                self.move_session(index, Queue::InUse);
                cmdbuf[..4].copy_from_slice(&self.sessions[usize::from(index)].replay);
                index
            }
            _ => {
                let id = id as usize;
                let handle = self.handles[id];
                if id >= FIXED_HANDLES + open_sessions {
                    // The client may have ended since the list was made.
                    let Some(index) = self.find(&self.awaiting_port, |s| s.busy_port == handle)
                    else {
                        return;
                    };
                    self.move_session(index, Queue::InUse);
                    let session = &mut self.sessions[usize::from(index)];
                    cmdbuf[..4].copy_from_slice(&session.replay);
                    session.busy_port = 0;
                    index
                } else {
                    require(self.find(&self.in_use, |s| s.handle == handle).ok_or(()))
                }
            }
        };

        let res = if self.sessions[usize::from(index)].is_srv_pm {
            self.handle_srv_pm(kernel, index, cmdbuf)
        } else {
            self.handle_srv(kernel, index, cmdbuf)
        };

        match res {
            result::NOT_REGISTERED => self.move_session(index, Queue::AwaitingRegistration),
            result::SERVICE_FULL => self.move_session(index, Queue::AwaitingPort),
            _ => {
                // Module SRV and summary "would block" are only the two codes above.
                assert!((res >> 10 & 0xff, res >> 21 & 0x3f) != (0x19, 2));
                self.reply_target = self.sessions[usize::from(index)].handle;
            }
        }
    }

    fn find(&self, list: &List<MAX_SESSIONS>, is: impl Fn(&Session) -> bool) -> Option<u8> {
        list.items()
            .iter()
            .copied()
            .find(|&index| is(&self.sessions[usize::from(index)]))
    }

    fn list(&mut self, queue: Queue) -> Option<&mut List<MAX_SESSIONS>> {
        match queue {
            Queue::Free => None,
            Queue::InUse => Some(&mut self.in_use),
            Queue::AwaitingRegistration => Some(&mut self.awaiting_registration),
            Queue::ToWakeUp => Some(&mut self.to_wake_up),
            Queue::AwaitingPort => Some(&mut self.awaiting_port),
        }
    }

    /// Open sessions go to the front, waiting ones to the end of their queue.
    fn move_session(&mut self, index: u8, to: Queue) {
        let from = self.sessions[usize::from(index)].queue;
        if from == to {
            return;
        }
        if let Some(list) = self.list(from) {
            list.remove(index);
        }
        self.sessions[usize::from(index)].queue = to;
        if let Some(list) = self.list(to) {
            if to == Queue::InUse {
                list.push_front(index);
            } else {
                list.push_back(index);
            }
        }
    }

    fn open_session(&mut self, handle: u32, is_srv_pm: bool) {
        let free = self.sessions.iter().position(|s| s.queue == Queue::Free);
        let index = require(free.ok_or(()));
        self.sessions[index] = Session {
            pid: u32::MAX,
            handle,
            is_srv_pm,
            ..Session::EMPTY
        };
        self.move_session(index as u8, Queue::InUse);
    }

    fn close_session(&mut self, kernel: &mut impl Kernel, handle: u32) {
        let index = require(self.find(&self.in_use, |s| s.handle == handle).ok_or(()));
        kernel.close_handle(handle);
        self.move_session(index, Queue::Free);
    }

    /// The server closed a port that sessions wait for. They wait for a registration again.
    fn port_closed(&mut self, port: u32) {
        let mut next = 0;
        while let Some(&index) = self.awaiting_port.items().get(next) {
            let session = &mut self.sessions[usize::from(index)];
            if session.busy_port != port {
                next += 1;
                continue;
            }
            // Replaces the first half of the name, so no registration wakes the session up. The
            // original does this and software may hang on it either way.
            session.replay[1] = result::NOT_REGISTERED;
            session.busy_port = 0;
            self.move_session(index, Queue::AwaitingRegistration);
        }
    }

    fn handle_srv(
        &mut self,
        kernel: &mut impl Kernel,
        index: u8,
        cmdbuf: &mut CommandBuffer,
    ) -> u32 {
        let slot = usize::from(index);
        let pid = self.sessions[slot].pid;
        let name = Name::from_words(cmdbuf[1], cmdbuf[2], cmdbuf[3] as i32);
        let mut res = 0;
        match cmdbuf[0] >> 16 {
            // RegisterClient
            1 if cmdbuf[0] == header(1, 0, 2) && cmdbuf[1] == CUR_PROCESS_ID => {
                self.sessions[slot].pid = cmdbuf[2];
                cmdbuf[0] = header(1, 1, 0);
                cmdbuf[1] = 0;
            }
            // EnableNotification
            2 => {
                let semaphore = self.enable_notification(kernel, pid);
                res = code(semaphore);
                cmdbuf[..4].copy_from_slice(&[
                    header(2, 1, 2),
                    res,
                    SHARED_HANDLE,
                    semaphore.unwrap_or(0),
                ]);
            }
            // RegisterService
            3 => {
                let max_sessions = cmdbuf[4] as i32;
                let mut port = 0;
                res = self.register(kernel, pid, &mut port, name, max_sessions);
                cmdbuf[..4].copy_from_slice(&[header(3, 1, 2), res, MOVE_HANDLE, port]);
            }
            // UnregisterService
            4 => {
                res = self.unregister(kernel, pid, name, false);
                cmdbuf[..2].copy_from_slice(&[header(4, 1, 0), res]);
            }
            // GetServiceHandle
            5 => {
                let flags = cmdbuf[4];
                let mut session = 0;
                res = self.service_handle(kernel, index, &mut session, name, flags);
                if res == result::NOT_REGISTERED || res == result::SERVICE_FULL {
                    self.sessions[slot].replay.copy_from_slice(&cmdbuf[..4]);
                } else {
                    cmdbuf[..4].copy_from_slice(&[header(5, 1, 2), res, MOVE_HANDLE, session]);
                }
            }
            // RegisterPort
            6 if cmdbuf[0] == header(6, 3, 2) && cmdbuf[4] == SHARED_HANDLE => {
                res = self.register_port(kernel, pid, cmdbuf[5], name);
                cmdbuf[..2].copy_from_slice(&[header(6, 1, 0), res]);
            }
            // UnregisterPort
            7 => {
                res = self.unregister(kernel, pid, name, true);
                cmdbuf[..2].copy_from_slice(&[header(7, 1, 0), res]);
            }
            // GetPort
            8 => {
                let flags = cmdbuf[4] as u8;
                let mut port = 0;
                res = self.port(&mut port, name, flags);
                if res == result::NOT_REGISTERED {
                    self.sessions[slot].replay.copy_from_slice(&cmdbuf[..4]);
                } else {
                    cmdbuf[..4].copy_from_slice(&[header(8, 1, 2), res, SHARED_HANDLE, port]);
                }
            }
            // Subscribe
            9 => {
                res = code(self.subscribe(pid, cmdbuf[1]));
                cmdbuf[..2].copy_from_slice(&[header(9, 1, 0), res]);
            }
            // Unsubscribe
            10 => {
                res = code(self.unsubscribe(pid, cmdbuf[1]));
                cmdbuf[..2].copy_from_slice(&[header(10, 1, 0), res]);
            }
            // ReceiveNotification
            11 => {
                let received = self.receive_notification(pid);
                res = code(received);
                cmdbuf[..3].copy_from_slice(&[header(11, 2, 0), res, received.unwrap_or(0)]);
            }
            // PublishToSubscriber
            12 => {
                res = code(self.publish_to_subscribers(kernel, cmdbuf[1], cmdbuf[2], None));
                cmdbuf[..2].copy_from_slice(&[header(12, 1, 0), res]);
            }
            // PublishAndGetSubscriber
            13 => {
                let notification = cmdbuf[1];
                let published =
                    self.publish_to_subscribers(kernel, notification, 0, Some(&mut cmdbuf[3..63]));
                res = code(published);
                cmdbuf[..3].copy_from_slice(&[header(13, 62, 0), res, published.unwrap_or(0)]);
            }
            // IsServiceRegistered
            14 => {
                let registered = self.is_registered(name);
                res = code(registered);
                let registered = u32::from(registered.unwrap_or(false));
                cmdbuf[..3].copy_from_slice(&[header(14, 2, 0), res, registered]);
            }
            _ => {
                res = result::INVALID_COMMAND;
                cmdbuf[..2].copy_from_slice(&[header(0, 1, 0), res]);
            }
        }
        res
    }

    fn handle_srv_pm(
        &mut self,
        kernel: &mut impl Kernel,
        index: u8,
        cmdbuf: &mut CommandBuffer,
    ) -> u32 {
        let pre_7x = self.environment.is_pre_7x();
        // Before 7.0 the port also takes the commands of `srv:`, and its own ones are marked.
        let mask = (cmdbuf[0] & 0x0400_0000) >> 16;
        if pre_7x && mask == 0 {
            return self.handle_srv(kernel, index, cmdbuf);
        }
        let command = (cmdbuf[0] >> 16) & !mask;
        let res = match command {
            _ if !pre_7x && mask != 0 => None,
            // PublishToProcess
            1 if cmdbuf[0] == header(mask | 1, 1, 2) && cmdbuf[2] == SHARED_HANDLE => {
                Some(self.publish_to_process(kernel, cmdbuf[3], cmdbuf[1]))
            }
            // PublishToAll
            2 => Some(self.publish_to_all(kernel, cmdbuf[1])),
            // RegisterProcess, with a static buffer with the ID 0 of any size
            3 if cmdbuf[0] == header(mask | 3, 2, 2) && cmdbuf[3] & 0x3c0f == 2 => {
                let size = cmdbuf[3] >> 14;
                Some(self.register_process(kernel, cmdbuf[1], size))
            }
            // UnregisterProcess
            4 => Some(self.unregister_process(kernel, cmdbuf[1])),
            _ => None,
        };
        let (reply, res) = match res {
            Some(res) => (header(mask | command, 1, 0), code(res)),
            None => (header(0, 1, 0), result::INVALID_PM_COMMAND),
        };
        cmdbuf[..2].copy_from_slice(&[reply, res]);
        res
    }
}

fn require<T, E>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(_) => panic!(),
    }
}

const fn check(res: u32) -> Result<(), u32> {
    if (res as i32) < 0 { Err(res) } else { Ok(()) }
}

fn code<T>(result: Result<T, u32>) -> u32 {
    result.err().unwrap_or(0)
}
