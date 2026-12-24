// SPDX-License-Identifier: MIT
//! A kernel that sends random requests to the service manager and records what it does.

use std::collections::BTreeMap;
use std::fmt::Write;

use luma_sm_core::{CommandBuffer, Environment, Kernel, PortName};

/// Requests of one run.
pub const STEPS: usize = 6000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Object {
    Semaphore,
    ServerPort,
    ClientPort,
    Session,
    Process,
}

#[derive(Default)]
pub struct Sim {
    state: u64,
    next_handle: u32,
    pub objects: BTreeMap<u32, Object>,
    /// Count of the semaphore that wakes waiting sessions.
    wake_ups: i32,
    wake_up_semaphore: u32,
    pub trace: String,
    pub environment: Option<Environment>,
}

impl Sim {
    pub fn new(seed: u64) -> Self {
        let mut sim = Self {
            state: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            next_handle: 0x100,
            ..Self::default()
        };
        let kernel_minor = if seed % 5 == 4 { 38 } else { 55 };
        sim.environment = Some(Environment {
            kernel_minor,
            section0_modules: 5,
            own_pid: 2,
        });
        sim
    }

    fn random(&mut self, below: u32) -> u32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        ((self.state >> 16) % u64::from(below)) as u32
    }

    fn chance(&mut self, percent: u32) -> bool {
        self.random(100) < percent
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.random(items.len() as u32) as usize]
    }

    fn handle(&mut self, object: Object) -> u32 {
        self.next_handle += 1;
        self.objects.insert(self.next_handle, object);
        self.next_handle
    }

    fn name(&mut self) -> ([u32; 2], u32) {
        let names: [&[u8]; 9] = [
            b"a",
            b"ab",
            b"abc",
            b"abcdefg",
            b"abcdefgh",
            b"fs:USER",
            b"srv:pm",
            b"APT:U",
            b"x\0y",
        ];
        let name = self.pick(&names);
        let mut bytes = [0; 8];
        bytes[..name.len()].copy_from_slice(name);
        let size = if self.chance(85) {
            name.len() as u32
        } else {
            self.pick(&[0, 1, 2, 3, 8, 9, u32::MAX])
        };
        let words = [
            u32::from_le_bytes(bytes[..4].try_into().unwrap()),
            u32::from_le_bytes(bytes[4..].try_into().unwrap()),
        ];
        (words, size)
    }

    fn pid(&mut self) -> u32 {
        let small = self.chance(92);
        if small {
            self.random(12)
        } else {
            self.pick(&[64, 100, u32::MAX])
        }
    }

    fn notification(&mut self) -> u32 {
        if self.chance(80) {
            self.pick(&[0x100, 0x101, 0x179, 0x200])
        } else {
            self.random(40)
        }
    }

    /// Fills `cmdbuf` with a request, most of them well formed.
    fn request(&mut self, cmdbuf: &mut CommandBuffer) {
        let ([low, high], size) = self.name();
        let pre_7x = self.environment.unwrap().kernel_minor < 39;
        // A first word that a session of either port may take.
        let (header, rest): (u32, [u32; 5]) = match self.random(26) {
            0 | 1 => (0x0001_0002, [0x20, self.pid(), 0, 0, 0]),
            2 | 3 => (0x0002_0000, [low, high, size, 0, 0]),
            4 | 5 => (0x0003_0100, [low, high, size, self.random(70), 0]),
            6 => (0x0004_00c0, [low, high, size, 0, 0]),
            7..=10 => (0x0005_0100, [low, high, size, self.random(3), 0]),
            11 => {
                let port = self.handle(Object::ClientPort);
                (0x0006_00c2, [low, high, size, 0, port])
            }
            12 => (0x0007_00c0, [low, high, size, 0, 0]),
            13 | 14 => {
                let flags = self.pick(&[0, 1, 1, 0x100]);
                (0x0008_0100, [low, high, size, flags, 0])
            }
            15 | 16 => (0x0009_0040, [self.notification(), 0, 0, 0, 0]),
            17 => (0x000a_0040, [self.notification(), 0, 0, 0, 0]),
            18 => (0x000b_0000, [0; 5]),
            19 => (0x000c_0080, [self.notification(), self.random(4), 0, 0, 0]),
            20 => (0x000d_0040, [self.notification(), 0, 0, 0, 0]),
            21 => (0x000e_00c0, [low, high, size, 0, 0]),
            // `srv:pm`
            22 => {
                let process = self.handle(Object::Process);
                let header = 0x0001_0042;
                (header, [self.notification(), 0, process, 0, 0])
            }
            23 => (0x0002_0040, [self.notification(), 0, 0, 0, 0]),
            24 => {
                let size = self.pick(&[0, 2, 16, 34 * 8, 34 * 8 + 8, 32 * 8 + 8, 0x110, 0x3_ffff]);
                let descriptor = size << 14 | 2;
                (0x0003_0082, [self.pid(), size / 4, descriptor, 0, 0])
            }
            _ => (0x0004_0040, [self.pid(), 0, 0, 0, 0]),
        };
        let mut header = header;
        if self.chance(2) {
            header = header.wrapping_add(self.pick(&[1, 0x40]));
        }
        // The names of `srv:pm` commands before 7.0.
        if pre_7x && self.chance(40) || self.chance(2) {
            header |= 0x0400_0000;
        }
        if self.chance(3) {
            header = (self.random(20) << 16) | (header & 0xffff);
        }
        cmdbuf[0] = header;
        let count = ((header >> 6 & 0x3f) + (header & 0x3f)).min(5) as usize;
        cmdbuf[1..1 + count].copy_from_slice(&rest[..count]);
    }

    fn record(&mut self, args: std::fmt::Arguments<'_>) {
        writeln!(self.trace, "{args}").unwrap();
    }

    /// Records the call and what is replied, then picks what arrives next.
    pub fn receive(
        &mut self,
        handles: &[u32],
        target: u32,
        cmdbuf: &mut CommandBuffer,
    ) -> (i32, u32) {
        self.record(format_args!("wait {handles:x?} reply {target:x}"));
        if target == 0 {
            assert_eq!(cmdbuf[0], 0xffff_0000);
        } else {
            let words = ((cmdbuf[0] >> 6 & 0x3f) + (cmdbuf[0] & 0x3f) + 1) as usize;
            self.record(format_args!("  {:x?}", &cmdbuf[..words]));
        }
        let index_of = |sim: &Self, object: Object| -> Vec<usize> {
            (3..handles.len())
                .filter(|&i| sim.objects.get(&handles[i]) == Some(&object))
                .collect()
        };
        let sessions = index_of(self, Object::Session);
        let ports = index_of(self, Object::ClientPort);
        loop {
            match self.random(100) {
                // New sessions, more often while there are few.
                0..=7 if sessions.len() < 20 || self.chance(10) => {
                    let port = self.pick(&[1, 1, 1, 2]);
                    self.record(format_args!("> connect {port}"));
                    return (port, 0);
                }
                8..=17 if self.wake_ups > 0 => {
                    self.wake_ups -= 1;
                    self.record(format_args!("> semaphore"));
                    return (0, 0);
                }
                18..=21 if !sessions.is_empty() => {
                    let index = self.pick(&sessions);
                    self.record(format_args!("> closed {index}"));
                    return (index as i32, 0xc920_181a);
                }
                22 if sessions.iter().any(|&i| handles[i] == target) => {
                    self.record(format_args!("> target closed"));
                    return (-1, 0xc920_181a);
                }
                23..=26 if !ports.is_empty() => {
                    let index = self.pick(&ports);
                    self.record(format_args!("> port free {index}"));
                    return (index as i32, 0);
                }
                27 if !ports.is_empty() => {
                    let index = self.pick(&ports);
                    self.record(format_args!("> port closed {index}"));
                    return (index as i32, 0xc920_181a);
                }
                28.. if !sessions.is_empty() => {
                    let index = self.pick(&sessions);
                    self.request(cmdbuf);
                    self.record(format_args!("> message {index} {:x?}", &cmdbuf[..6]));
                    return (index as i32, 0);
                }
                _ => {}
            }
        }
    }
}

impl Kernel for Sim {
    fn reply_and_receive(
        &mut self,
        handles: &[u32],
        reply_target: u32,
        cmdbuf: &mut CommandBuffer,
    ) -> (i32, u32) {
        self.receive(handles, reply_target, cmdbuf)
    }

    fn create_port(
        &mut self,
        name: Option<PortName>,
        max_sessions: i32,
    ) -> Result<(u32, u32), u32> {
        if name.is_none() && self.chance(5) {
            self.record(format_args!("port {max_sessions} failed"));
            return Err(0xd8e0_07fd);
        }
        let server = self.handle(Object::ServerPort);
        let client = self.handle(Object::ClientPort);
        self.record(format_args!("port {name:?} {max_sessions} {server:x}"));
        Ok((server, client))
    }

    fn create_session_to_port(&mut self, client_port: u32) -> Result<u32, u32> {
        let result = match self.random(10) {
            0..=2 => Err(0xd040_1834),
            3 => Err(0xd8e0_07f7),
            _ => Ok(self.handle(Object::Session)),
        };
        self.record(format_args!("connect {client_port:x} {result:x?}"));
        result
    }

    fn accept_session(&mut self, server_port: u32) -> Result<u32, u32> {
        let session = self.handle(Object::Session);
        self.record(format_args!("accept {server_port:x} {session:x}"));
        Ok(session)
    }

    fn close_handle(&mut self, handle: u32) {
        self.record(format_args!("close {handle:x}"));
    }

    fn create_semaphore(&mut self, initial: i32, max: i32) -> Result<u32, u32> {
        let semaphore = self.handle(Object::Semaphore);
        if self.wake_up_semaphore == 0 {
            self.wake_up_semaphore = semaphore;
        }
        self.record(format_args!("semaphore {initial} {max} {semaphore:x}"));
        Ok(semaphore)
    }

    fn release_semaphore(&mut self, semaphore: u32, count: i32) -> Result<(), u32> {
        self.record(format_args!("release {semaphore:x} {count}"));
        if semaphore == self.wake_up_semaphore {
            self.wake_ups += count;
        }
        Ok(())
    }

    fn process_id(&mut self, process: u32) -> Result<u32, u32> {
        let result = if self.chance(5) {
            Err(0xd8e0_07f7)
        } else {
            Ok(self.random(12))
        };
        self.record(format_args!("pid {process:x} {result:x?}"));
        result
    }
}

/// FNV-1a, to keep the expected traces short.
pub fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    })
}
