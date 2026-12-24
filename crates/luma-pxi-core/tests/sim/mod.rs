// SPDX-License-Identifier: MIT
//! A world of clients and a Process9 that answer at random, and a record of what the module does.
//!
//! The threads of the module cannot run at once here. The simulation plays the part of the others
//! from inside the calls in which a thread waits.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt::Write;

use luma_pxi_core::{CommandBuffer, Fifo, Handles, Kernel, SERVICES, SRV11};

/// Waits of the sender in one run.
pub const STEPS: usize = 4000;

pub const HANDLES: Handles = Handles {
    sync_interrupt: 1,
    transfer: 2,
    termination: 3,
    new_session: 4,
    replies: 5,
    srv11_received: 6,
    srv11_replied: 7,
};
pub const PORTS: [u32; 10] = [20, 21, 22, 23, 24, 25, 26, 27, 28, 29];
pub const EVENTS: [u32; 2] = [8, 9];

/// What the sender's wait asks the simulation to do before it returns.
pub enum Action {
    /// Give the session to the module, as the main thread does.
    Open {
        service: usize,
        handle: u32,
    },
    /// Let the receiver take what is in the FIFO.
    Receive,
    Return {
        index: i32,
        result: u32,
    },
}

#[derive(Default)]
pub struct World {
    state: u64,
    pub trace: String,
    next_handle: u32,
    /// Session of each service, as the world sees it.
    open: [u32; 9],
    /// Services whose command is with the module.
    busy: [bool; 10],
    /// The service of the command that goes into the send FIFO, and the words still to come.
    sending: Option<(usize, Vec<u32>)>,
    last_pushed: u32,
    with_arm9: Vec<usize>,
    incoming: VecDeque<u32>,
    replies: u32,
    asleep: bool,
    received_bytes: u32,
    steps: usize,
}

pub struct Sim(pub RefCell<World>);

impl World {
    fn random(&mut self, below: u32) -> u32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        ((self.state >> 16) % u64::from(below)) as u32
    }

    fn chance(&mut self, percent: u32) -> bool {
        self.random(100) < percent
    }

    fn rarely(&mut self, one_in: u32) -> bool {
        self.random(one_in) == 0
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.random(items.len() as u32) as usize]
    }

    pub fn record(&mut self, args: std::fmt::Arguments<'_>) {
        writeln!(self.trace, "{args}").unwrap();
    }

    fn header(&mut self, command: u32) -> u32 {
        let normal = self.random(5);
        let translate = if self.rarely(5000) {
            63
        } else {
            self.random(4)
        };
        let normal = if translate == 63 { 8 } else { normal };
        command << 16 | normal << 6 | translate
    }

    fn command(&mut self, service: usize, cmdbuf: &mut CommandBuffer) {
        let command = if service == 0 && self.chance(30) {
            5
        } else {
            self.random(8)
        };
        let header = self.header(command);
        cmdbuf[0] = header;
        for word in &mut cmdbuf[1..12] {
            *word = self.random(1000);
        }
        if service == 0 && command == 5 {
            // Mostly in turns, as PM does it.
            let sleep = !self.asleep ^ self.rarely(500);
            self.asleep = sleep;
            cmdbuf[1] = u32::from(sleep);
        }
    }

    /// A reply or a request of Process9 in the receive FIFO.
    fn arm9_sends(&mut self) -> bool {
        let srv11 = self.chance(25) || self.with_arm9.is_empty();
        if srv11 && !self.with_arm9.contains(&SRV11) {
            return false;
        }
        let at = if srv11 {
            self.with_arm9.iter().position(|&s| s == SRV11).unwrap()
        } else {
            self.random(self.with_arm9.len() as u32) as usize
        };
        let service = self.with_arm9.swap_remove(at);
        let command = if service == SRV11 && self.chance(85) {
            1
        } else {
            self.random(8)
        };
        let header = self.header(command) & !0x20;
        let size = ((header & 0x3f) + ((header & 0xfc0) >> 6)) as usize;
        self.incoming.push_back(service as u32);
        self.incoming.push_back(header);
        for _ in 0..size {
            let word = self.random(1000);
            self.incoming.push_back(word);
        }
        if service != SRV11 {
            self.busy[service] = false;
        }
        true
    }

    /// The next thing that the sender's wait sees.
    pub fn sender_wait(
        &mut self,
        handles: &[u32],
        target: u32,
        cmdbuf: &mut CommandBuffer,
    ) -> Action {
        self.record(format_args!("serve {handles:?} reply {target}"));
        if target != 0 {
            let words = ((cmdbuf[0] >> 6 & 0x3f) + (cmdbuf[0] & 0x3f) + 1) as usize;
            self.record(format_args!("  {:?}", &cmdbuf[..words.min(64)]));
        }
        self.steps += 1;
        if self.steps >= STEPS {
            return Action::Return {
                index: 0,
                result: 0,
            };
        }
        loop {
            match self.random(100) {
                0..=5 => {
                    let service = self.random(SERVICES.len() as u32) as usize;
                    if self.open[service] == 0 {
                        self.next_handle += 1;
                        let handle = 100 + self.next_handle;
                        self.open[service] = handle;
                        return Action::Open { service, handle };
                    }
                }
                6 => {
                    if handles.len() > 3 {
                        let index = 3 + self.random(handles.len() as u32 - 3) as usize;
                        let service = self.service_of(handles[index]);
                        self.open[service] = 0;
                        self.record(format_args!("> closed {index}"));
                        return Action::Return {
                            index: index as i32,
                            result: 0xc920_181a,
                        };
                    }
                }
                7 => {
                    if target != 0 {
                        let service = self.service_of(target);
                        self.open[service] = 0;
                        self.record(format_args!("> target closed"));
                        return Action::Return {
                            index: -1,
                            result: 0xc920_181a,
                        };
                    }
                }
                8..=45 => {
                    if handles.len() > 3 {
                        let index = 3 + self.random(handles.len() as u32 - 3) as usize;
                        let service = self.service_of(handles[index]);
                        self.busy[service] = true;
                        self.command(service, cmdbuf);
                        self.record(format_args!("> command {index} {:?}", &cmdbuf[..8]));
                        return Action::Return {
                            index: index as i32,
                            result: 0,
                        };
                    }
                }
                46..=70 => {
                    if self.arm9_sends() {
                        let incoming = self.incoming.clone();
                        self.record(format_args!("> arm9 {incoming:?}"));
                        return Action::Receive;
                    }
                }
                71..=97 => {
                    if self.replies > 0 {
                        self.replies -= 1;
                        self.record(format_args!("> replied"));
                        return Action::Return {
                            index: 2,
                            result: 0,
                        };
                    }
                }
                _ => {
                    self.record(format_args!("> new session event"));
                    return Action::Return {
                        index: 1,
                        result: 0,
                    };
                }
            }
        }
    }

    fn service_of(&self, handle: u32) -> usize {
        self.open.iter().position(|&h| h == handle).unwrap()
    }
}

impl Sim {
    pub fn new(seed: u64) -> Self {
        Self(RefCell::new(World {
            state: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            with_arm9: vec![SRV11],
            ..World::default()
        }))
    }

    pub fn world<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        f(&mut self.0.borrow_mut())
    }

    pub fn trace(&self) -> String {
        self.0.borrow().trace.clone()
    }
}

impl Fifo for Sim {
    fn is_send_full(&self) -> bool {
        self.world(|w| w.chance(10))
    }

    fn is_receive_empty(&self) -> bool {
        self.world(|w| w.incoming.is_empty())
    }

    fn push(&self, word: u32) {
        self.world(|w| {
            w.record(format_args!("push {word}"));
            match w.sending.take() {
                // The first word after the interrupt is the header.
                Some((service, mut words)) => {
                    words.push(word);
                    let size = (words[0] >> 6 & 0x3f) + (words[0] & 0x3f) + 1;
                    if words.len() < size as usize {
                        w.sending = Some((service, words));
                    } else {
                        w.with_arm9.push(service);
                    }
                }
                None => w.last_pushed = word,
            }
        });
    }

    fn pop(&self) -> u32 {
        self.world(|w| {
            let word = w.incoming.pop_front().unwrap_or(0);
            w.record(format_args!("pop {word}"));
            word
        })
    }

    fn send_byte(&self, byte: u8) {
        self.world(|w| w.record(format_args!("byte {byte}")));
    }

    fn received_byte(&self) -> u8 {
        self.world(|w| {
            w.received_bytes += 1;
            (w.received_bytes / 3).min(2) as u8
        })
    }

    fn interrupt_arm9(&self) {
        self.world(|w| {
            w.record(format_args!("interrupt"));
            // It follows the ID of the service, and the command comes next.
            w.sending = Some((w.last_pushed as usize, Vec::new()));
        });
    }
}

/// The calls that neither thread needs a say in.
impl Kernel for Sim {
    fn wait(&self, handle: u32, timeout: i64) -> u32 {
        self.world(|w| {
            let result = if timeout == 0 && w.chance(15) {
                0x0940_1bfe
            } else {
                0
            };
            w.record(format_args!("wait {handle} {timeout} {result:x}"));
            result
        })
    }

    fn wait_any(&self, handles: &[u32], timeout: i64) -> (i32, u32) {
        self.world(|w| {
            let index = match handles.len() {
                // The mutex or the end of the module.
                2 if handles[0] == HANDLES.transfer => i32::from(w.rarely(200)),
                2 => i32::from(w.chance(20)),
                _ => w.random(handles.len() as u32) as i32,
            };
            w.record(format_args!("wait any {handles:?} {timeout} = {index}"));
            (index, 0)
        })
    }

    fn signal_event(&self, event: u32) {
        self.world(|w| w.record(format_args!("signal {event}")));
    }

    fn release_mutex(&self, mutex: u32) {
        self.world(|w| w.record(format_args!("unlock {mutex}")));
    }

    fn release_semaphore(&self, semaphore: u32) {
        self.world(|w| {
            w.replies += 1;
            w.record(format_args!("release {semaphore}"));
        });
    }

    fn reply_and_receive(&self, _: &[u32], _: u32, _: &mut CommandBuffer) -> (i32, u32) {
        unreachable!("the sender runs behind a wrapper that answers this")
    }

    fn provide_buffers(&self, pages: [Option<u8>; 4]) {
        self.world(|w| w.record(format_args!("buffers {pages:?}")));
    }

    fn close_handle(&self, handle: u32) {
        self.world(|w| w.record(format_args!("close {handle}")));
    }

    fn accept_session(&self, port: u32) -> Result<u32, u32> {
        self.world(|w| {
            w.next_handle += 1;
            let session = 100 + w.next_handle;
            w.record(format_args!("accept {port} {session}"));
            Ok(session)
        })
    }

    fn receive_notification(&self) -> Result<u32, u32> {
        self.world(|w| {
            let notification = w.pick(&[0x100, 0x179, 1]);
            w.record(format_args!("notification {notification}"));
            Ok(notification)
        })
    }

    fn publish_to_subscriber(&self, notification: u32, flags: u32) -> u32 {
        self.world(|w| {
            let result = if w.rarely(2000) { 0xd860_6408 } else { 0 };
            w.record(format_args!("publish {notification} {flags} {result:x}"));
            result
        })
    }
}

/// FNV-1a, to keep the expected traces short.
pub fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    })
}
