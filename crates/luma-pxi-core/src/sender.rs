// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! The thread that owns the sessions.

use crate::{
    COMMAND_WORDS, CommandBuffer, Fifo, Handles, Kernel, SERVICES, STATIC_BUFFERS, Shared, State,
    require, result, send, words,
};

/// Static receive buffers that a command of each service needs.
const BUFFERS_BY_SERVICE: [u32; SERVICES.len()] = [0, 2, 2, 2, 2, 1, 4, 4, 4];
/// Handles that come before the sessions.
const FIXED: usize = 3;

/// The set bits of `bits` without its `count` highest ones.
fn without_highest(mut bits: u32, count: u32) -> u32 {
    for _ in 0..count {
        let Some(highest) = bits.checked_ilog2() else {
            break;
        };
        bits &= !(1 << highest);
    }
    bits
}

/// What `pxi:mc` command 5 asked for, while it is the last command.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SleepChange {
    None,
    /// Process9 goes to sleep: no more commands until it wakes up.
    Stop,
    Resume,
}

/// The state of the sender thread.
pub struct Sender {
    free_buffers: u32,
    provided_buffers: u32,
    used_buffers: [u32; SERVICES.len()],
    pending_commands: u32,
    sleep_change: SleepChange,
    sending_disabled: bool,
}

impl Default for Sender {
    fn default() -> Self {
        Self::new()
    }
}

impl Sender {
    pub const fn new() -> Self {
        Self {
            free_buffers: (1 << STATIC_BUFFERS) - 1,
            provided_buffers: 0,
            used_buffers: [0; SERVICES.len()],
            pending_commands: 0,
            sleep_change: SleepChange::None,
            sending_disabled: false,
        }
    }

    /// Takes four free buffers for the next command and hands them to the kernel.
    fn acquire_buffers(&mut self, kernel: &impl Kernel) {
        let free = self.free_buffers;
        self.free_buffers = without_highest(free, 4);
        self.provided_buffers = !self.free_buffers & free;
        let mut bits = self.provided_buffers;
        kernel.provide_buffers(core::array::from_fn(|_| {
            let page = (bits != 0).then(|| bits.trailing_zeros() as u8);
            bits &= bits.wrapping_sub(1);
            page
        }));
    }

    /// Frees the `count` highest buffers of `set`.
    fn release_buffers(&mut self, set: &mut u32, count: u32) {
        let kept = without_highest(*set, count);
        self.free_buffers |= !kept & *set;
        *set = kept;
    }

    /// Sends the commands that wait. Fails when the module has to end.
    fn forward(
        &mut self,
        shared: &Shared,
        kernel: &impl Kernel,
        fifo: &impl Fifo,
        handles: &Handles,
    ) -> Result<(), u32> {
        for service in 0..SERVICES.len() {
            if shared.session(service) == 0 || shared.state(service) != State::ReceivedFromArm11 {
                continue;
            }
            if !self.sending_disabled {
                self.pending_commands += 1;
            } else if self.pending_commands != 0 || self.sleep_change == SleepChange::None {
                continue;
            }
            shared.set_state(service, State::SentToArm9);
            send(kernel, fifo, handles, true, service, |i| {
                shared.word(service, i)
            })?;
        }
        Ok(())
    }

    /// Puts the reply of Process9 into `cmdbuf` and returns the session to answer.
    fn reply(&mut self, shared: &Shared, cmdbuf: &mut CommandBuffer) -> u32 {
        let found = (0..SERVICES.len()).find(|&i| shared.state(i) == State::ReceivedFromArm9);
        let service = require(found.ok_or(()));
        match self.sleep_change {
            SleepChange::Resume => {
                assert!(self.pending_commands == 0);
                self.sending_disabled = false;
            }
            SleepChange::None => self.pending_commands = self.pending_commands.wrapping_sub(1),
            SleepChange::Stop => {}
        }

        let size = words(shared.word(service, 0));
        assert!(size <= COMMAND_WORDS);
        for (i, word) in cmdbuf[..size].iter_mut().enumerate() {
            *word = shared.word(service, i);
        }
        let mut used = self.used_buffers[service];
        self.release_buffers(&mut used, 4);
        self.used_buffers[service] = used;
        shared.set_state(service, State::Idle);
        shared.session(service)
    }

    /// Keeps the command of a client until it is sent.
    fn accept_command(
        &mut self,
        shared: &Shared,
        kernel: &impl Kernel,
        service: usize,
        cmdbuf: &CommandBuffer,
    ) {
        assert!(shared.state(service) == State::Idle);
        self.sleep_change = if !(service == 0 && cmdbuf[0] >> 16 == 5) {
            SleepChange::None
        } else if cmdbuf[1] as u8 != 0 {
            assert!(!self.sending_disabled);
            self.sending_disabled = true;
            SleepChange::Stop
        } else {
            assert!(self.sending_disabled);
            SleepChange::Resume
        };

        let size = words(cmdbuf[0]);
        assert!(size <= COMMAND_WORDS);
        for (i, &word) in cmdbuf[..size].iter().enumerate() {
            shared.set_word(service, i, word);
        }
        shared.set_state(service, State::ReceivedFromArm11);

        let mut provided = self.provided_buffers;
        self.release_buffers(&mut provided, 4 - BUFFERS_BY_SERVICE[service]);
        self.used_buffers[service] = provided;
        self.acquire_buffers(kernel);
    }

    /// Serves the sessions until the module ends, then closes them. `cmdbuf` is the command
    /// buffer of the thread.
    pub fn run(
        &mut self,
        shared: &Shared,
        kernel: &impl Kernel,
        fifo: &impl Fifo,
        handles: &Handles,
        cmdbuf: &mut CommandBuffer,
    ) {
        let mut waited = [0; FIXED + SERVICES.len()];
        waited[..FIXED].copy_from_slice(&[
            handles.termination,
            handles.new_session,
            handles.replies,
        ]);
        let mut services = [0; SERVICES.len()];
        let mut reply_target = 0;
        self.acquire_buffers(kernel);

        loop {
            if reply_target == 0 {
                if self.forward(shared, kernel, fifo, handles).is_err() {
                    break;
                }
                cmdbuf[0] = 0xffff_0000;
            }

            let mut idle = 0;
            for service in 0..SERVICES.len() {
                let session = shared.session(service);
                if session != 0 && shared.state(service) == State::Idle {
                    waited[FIXED + idle] = session;
                    services[idle] = service;
                    idle += 1;
                }
            }

            let (index, result) =
                kernel.reply_and_receive(&waited[..FIXED + idle], reply_target, cmdbuf);
            if result == result::UNREACHABLE_REMOTE {
                let service = match usize::try_from(index) {
                    Ok(index) => services[index - FIXED],
                    Err(_) => {
                        let found =
                            (0..SERVICES.len()).find(|&i| shared.session(i) == reply_target);
                        require(found.ok_or(()))
                    }
                };
                // Closing it lets the next client in, and the main thread expects an empty slot.
                let session = shared.session(service);
                shared.set_session(service, 0);
                kernel.close_handle(session);
                reply_target = 0;
                continue;
            }
            assert!(result as i32 >= 0 && (index as usize) < FIXED + idle);

            match index as usize {
                0 => break,
                1 => reply_target = 0,
                2 => reply_target = self.reply(shared, cmdbuf),
                index => {
                    self.accept_command(shared, kernel, services[index - FIXED], cmdbuf);
                    reply_target = 0;
                }
            }
        }

        for service in 0..SERVICES.len() {
            let session = shared.session(service);
            if session != 0 {
                kernel.close_handle(session);
            }
        }
    }
}
