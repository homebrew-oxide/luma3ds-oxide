// SPDX-License-Identifier: MIT
// Copyright (c) 2017-2020 TuxSH
//! Registered processes and their notifications.

use crate::{Kernel, MAX_PROCESSES, Sm, require, result};

const PENDING: usize = 16;
const SUBSCRIPTIONS: usize = 17;
/// Process IDs that `PublishAndGetSubscriber` can return.
const LISTED: usize = 60;

#[derive(Clone, Copy)]
pub(crate) struct Process {
    pid: u32,
    semaphore: u32,
    enabled: bool,
    /// Ring buffer of the notifications that were not received yet.
    pending: [u32; PENDING],
    first_pending: u8,
    pending_count: u8,
    subscribed: [u32; SUBSCRIPTIONS],
    subscribed_count: u8,
}

impl Process {
    pub const EMPTY: Self = Self {
        pid: 0,
        semaphore: 0,
        enabled: false,
        pending: [0; PENDING],
        first_pending: 0,
        pending_count: 0,
        subscribed: [0; SUBSCRIPTIONS],
        subscribed_count: 0,
    };

    fn is_subscribed(&self, notification: u32) -> bool {
        self.subscribed[..usize::from(self.subscribed_count)].contains(&notification)
    }

    /// `false` if the notification is lost. Flag 1 drops it if it is pending already, flag 2 if
    /// there is no room.
    fn publish(&mut self, kernel: &mut impl Kernel, notification: u32, flags: u32) -> bool {
        let first = usize::from(self.first_pending);
        let count = usize::from(self.pending_count);
        if flags & 1 != 0 && (0..count).any(|i| self.pending[(first + i) % PENDING] == notification)
        {
            return true;
        }
        if count == PENDING {
            return flags & 2 != 0;
        }
        self.pending[(first + count) % PENDING] = notification;
        self.pending_count += 1;
        require(kernel.release_semaphore(self.semaphore, 1));
        true
    }
}

impl Sm {
    fn find_process(&self, pid: u32) -> Option<usize> {
        self.processes[..self.process_count]
            .iter()
            .position(|process| process.pid == pid)
    }

    fn client(&mut self, pid: u32) -> Result<&mut Process, u32> {
        match self.find_process(pid) {
            Some(at) if self.processes[at].enabled => Ok(&mut self.processes[at]),
            _ => Err(result::NOT_A_CLIENT),
        }
    }

    fn add_process(&mut self, kernel: &mut impl Kernel, pid: u32) -> usize {
        assert!(self.process_count < MAX_PROCESSES);
        let semaphore = require(kernel.create_semaphore(0, PENDING as i32));
        self.processes.copy_within(..self.process_count, 1);
        self.processes[0] = Process {
            pid,
            semaphore,
            ..Process::EMPTY
        };
        self.process_count += 1;
        0
    }

    pub(crate) fn register_process(
        &mut self,
        kernel: &mut impl Kernel,
        pid: u32,
        access_list_size: u32,
    ) -> Result<(), u32> {
        // The list of services itself is not looked at.
        let size = access_list_size & !7;
        if self.find_process(pid).is_some() {
            return Err(result::DUPLICATE);
        }
        let entries = if self.environment.is_pre_93() { 32 } else { 34 };
        if size > 8 * entries {
            return Err(result::INVALID_SIZE);
        }
        self.add_process(kernel, pid);
        Ok(())
    }

    pub(crate) fn unregister_process(
        &mut self,
        kernel: &mut impl Kernel,
        pid: u32,
    ) -> Result<(), u32> {
        let at = self.find_process(pid).ok_or(result::NOT_A_CLIENT)?;
        kernel.close_handle(self.processes[at].semaphore);
        self.remove_services_of(kernel, pid);
        self.processes.copy_within(at + 1..self.process_count, at);
        self.process_count -= 1;
        Ok(())
    }

    pub(crate) fn enable_notification(
        &mut self,
        kernel: &mut impl Kernel,
        pid: u32,
    ) -> Result<u32, u32> {
        let at = match self.find_process(pid) {
            Some(at) => at,
            // The modules of the firmware are not registered by the process manager.
            None if pid < self.environment.section0_modules => self.add_process(kernel, pid),
            None => return Err(result::NOT_A_CLIENT),
        };
        self.processes[at].enabled = true;
        Ok(self.processes[at].semaphore)
    }

    pub(crate) fn subscribe(&mut self, pid: u32, notification: u32) -> Result<(), u32> {
        let process = self.client(pid)?;
        if process.is_subscribed(notification) {
            return Err(result::DUPLICATE);
        }
        let count = usize::from(process.subscribed_count);
        let slot = process
            .subscribed
            .get_mut(count)
            .ok_or(result::INVALID_SIZE)?;
        *slot = notification;
        process.subscribed_count += 1;
        Ok(())
    }

    pub(crate) fn unsubscribe(&mut self, pid: u32, notification: u32) -> Result<(), u32> {
        let process = self.client(pid)?;
        let count = usize::from(process.subscribed_count);
        let at = process.subscribed[..count]
            .iter()
            .position(|&other| other == notification)
            .ok_or(result::NOT_A_CLIENT)?;
        process.subscribed[at] = process.subscribed[count - 1];
        process.subscribed_count -= 1;
        Ok(())
    }

    pub(crate) fn receive_notification(&mut self, pid: u32) -> Result<u32, u32> {
        let process = self.client(pid)?;
        if process.pending_count == 0 {
            return Err(result::NOT_A_CLIENT);
        }
        let notification = process.pending[usize::from(process.first_pending)];
        process.first_pending = (process.first_pending + 1) % PENDING as u8;
        process.pending_count -= 1;
        Ok(notification)
    }

    /// Returns how many process IDs were written to `list`, or zero without one.
    pub(crate) fn publish_to_subscribers(
        &mut self,
        kernel: &mut impl Kernel,
        notification: u32,
        flags: u32,
        mut list: Option<&mut [u32]>,
    ) -> Result<u32, u32> {
        let mut listed = 0;
        for process in &mut self.processes[..self.process_count] {
            if !process.enabled || !process.is_subscribed(notification) {
                continue;
            }
            if !process.publish(kernel, notification, flags) {
                return Err(result::NOTIFICATION_OVERFLOW);
            }
            if let Some(list) = list.as_deref_mut()
                && listed < LISTED
            {
                list[listed] = process.pid;
                listed += 1;
            }
        }
        Ok(listed as u32)
    }

    /// Sends to the process behind `handle` and closes it.
    pub(crate) fn publish_to_process(
        &mut self,
        kernel: &mut impl Kernel,
        handle: u32,
        notification: u32,
    ) -> Result<(), u32> {
        let pid = kernel.process_id(handle)?;
        let res = self.client(pid).and_then(|process| {
            if process.publish(kernel, notification, 0) {
                Ok(())
            } else {
                Err(result::NOTIFICATION_OVERFLOW)
            }
        });
        kernel.close_handle(handle);
        res
    }

    pub(crate) fn publish_to_all(
        &mut self,
        kernel: &mut impl Kernel,
        notification: u32,
    ) -> Result<(), u32> {
        for process in &mut self.processes[..self.process_count] {
            if process.enabled && !process.publish(kernel, notification, 0) {
                return Err(result::NOTIFICATION_OVERFLOW);
            }
        }
        Ok(())
    }
}
