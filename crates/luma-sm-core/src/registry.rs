// SPDX-License-Identifier: MIT
// Copyright (c) 2017-2020 TuxSH
//! Services and ports by name.

use crate::{Kernel, MAX_SERVICES, Queue, Sm, result};

/// A name in a request: eight bytes and the length that the client claims.
#[derive(Clone, Copy)]
pub(crate) struct Name {
    bytes: [u8; 8],
    size: i32,
}

impl Name {
    pub const fn new(bytes: &[u8; 8], size: i32) -> Self {
        Self {
            bytes: *bytes,
            size,
        }
    }

    pub fn from_words(low: u32, high: u32, size: i32) -> Self {
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&low.to_le_bytes());
        bytes[4..].copy_from_slice(&high.to_le_bytes());
        Self { bytes, size }
    }

    fn check(&self) -> Result<usize, u32> {
        let size = match self.size {
            1..=8 => self.size as usize,
            _ => return Err(result::INVALID_SIZE),
        };
        if self.bytes[..size].contains(&0) {
            return Err(result::EMBEDDED_NUL);
        }
        Ok(size)
    }

    /// The bytes up to the first zero, which is what gets stored.
    fn stored(&self) -> [u8; 8] {
        let len = self.bytes.iter().position(|&b| b == 0).unwrap_or(8);
        let mut stored = [0; 8];
        stored[..len].copy_from_slice(&self.bytes[..len]);
        stored
    }
}

/// Whether `long` begins with the `size` bytes of `name` (up to a zero) and ends there.
fn names_equal(long: &[u8; 8], name: &[u8; 8], size: usize) -> bool {
    for i in 0..size {
        if long[i] != name[i] {
            return false;
        }
        if long[i] == 0 {
            break;
        }
    }
    size == 8 || long[size] == 0
}

#[derive(Clone, Copy)]
pub(crate) struct Service {
    name: [u8; 8],
    client_port: u32,
    pid: u32,
    is_named_port: bool,
}

impl Service {
    pub const EMPTY: Self = Self {
        name: [0; 8],
        client_port: 0,
        pid: 0,
        is_named_port: false,
    };
}

impl Sm {
    fn find_service(&self, is_named_port: bool, name: &[u8; 8], size: usize) -> Option<usize> {
        self.services[..self.service_count].iter().position(|info| {
            info.is_named_port == is_named_port && names_equal(&info.name, name, size)
        })
    }

    pub(crate) fn register(
        &mut self,
        kernel: &mut impl Kernel,
        pid: u32,
        server_port: &mut u32,
        name: Name,
        max_sessions: i32,
    ) -> u32 {
        self.add(kernel, pid, name, None, |kernel| {
            let (server, client) = kernel
                .create_port(None, max_sessions)
                .map_err(|_| result::ALREADY_REGISTERED)?;
            *server_port = server;
            Ok(client)
        })
    }

    pub(crate) fn register_port(
        &mut self,
        kernel: &mut impl Kernel,
        pid: u32,
        client_port: u32,
        name: Name,
    ) -> u32 {
        self.add(kernel, pid, name, Some(client_port), |_| Ok(client_port))
    }

    /// Adds a service, or the port `named_port` under a name, and wakes up who waits for it.
    fn add<K: Kernel>(
        &mut self,
        kernel: &mut K,
        pid: u32,
        name: Name,
        named_port: Option<u32>,
        client_port: impl FnOnce(&mut K) -> Result<u32, u32>,
    ) -> u32 {
        let is_named_port = named_port.is_some();
        let size = match name.check() {
            Ok(size) => size,
            Err(res) => return res,
        };
        if self
            .find_service(is_named_port, &name.bytes, size)
            .is_some()
        {
            return result::ALREADY_REGISTERED;
        }
        if self.service_count >= MAX_SERVICES {
            return result::OUT_OF_SERVICES;
        }
        let client_port = match client_port(kernel) {
            Ok(port) => port,
            Err(res) => return res,
        };
        self.services[self.service_count] = Service {
            name: name.stored(),
            client_port,
            pid,
            is_named_port,
        };
        self.service_count += 1;

        let command = if is_named_port { 0x8_0000 } else { 0x5_0000 };
        let mut woken = 0;
        let mut next = 0;
        while let Some(&index) = self.awaiting_registration.items().get(next) {
            let [header, low, high, size] = self.sessions[usize::from(index)].replay;
            let waiting = Name::from_words(low, high, size as i32);
            if header & 0xf_0000 == command
                && names_equal(&waiting.bytes, &name.bytes, size as usize)
            {
                self.move_session(index, Queue::ToWakeUp);
                woken += 1;
            } else {
                next += 1;
            }
        }
        if woken > 0 {
            crate::require(kernel.release_semaphore(self.wake_up, woken));
        }
        0
    }

    pub(crate) fn unregister(
        &mut self,
        kernel: &mut impl Kernel,
        pid: u32,
        name: Name,
        is_named_port: bool,
    ) -> u32 {
        let size = match name.check() {
            Ok(size) => size,
            Err(res) => return res,
        };
        let Some(at) = self.find_service(is_named_port, &name.bytes, size) else {
            return result::PORT_NOT_FOUND;
        };
        if self.services[at].pid != pid {
            return result::ACCESS_DENIED;
        }
        self.remove_service(kernel, at);
        0
    }

    fn remove_service(&mut self, kernel: &mut impl Kernel, at: usize) {
        kernel.close_handle(self.services[at].client_port);
        self.service_count -= 1;
        self.services[at] = self.services[self.service_count];
    }

    /// Removes all services and ports of a process.
    pub(crate) fn remove_services_of(&mut self, kernel: &mut impl Kernel, pid: u32) {
        let mut at = 0;
        while at < self.service_count {
            if self.services[at].pid == pid {
                self.remove_service(kernel, at);
            } else {
                at += 1;
            }
        }
    }

    pub(crate) fn is_registered(&self, name: Name) -> Result<bool, u32> {
        let size = name.check()?;
        Ok(self.find_service(false, &name.bytes, size).is_some())
    }

    /// Luma3DS does not check whether the client may use the service.
    pub(crate) fn service_handle(
        &mut self,
        kernel: &mut impl Kernel,
        index: u8,
        session: &mut u32,
        name: Name,
        flags: u32,
    ) -> u32 {
        let size = match name.check() {
            Ok(size) => size,
            Err(res) => return res,
        };
        let Some(at) = self.find_service(false, &name.bytes, size) else {
            return result::NOT_REGISTERED;
        };
        let port = self.services[at].client_port;
        match kernel.create_session_to_port(port) {
            Ok(handle) => {
                *session = handle;
                0
            }
            Err(result::PORT_FULL) if flags & 1 == 0 => {
                self.sessions[usize::from(index)].busy_port = port;
                result::SERVICE_FULL
            }
            Err(res) => res,
        }
    }

    pub(crate) fn port(&self, port: &mut u32, name: Name, flags: u8) -> u32 {
        let size = match name.check() {
            Ok(size) => size,
            Err(res) => return res,
        };
        match self.find_service(true, &name.bytes, size) {
            None if flags != 0 => result::NOT_REGISTERED,
            None => result::PORT_NOT_FOUND,
            Some(at) => {
                if flags == 0 {
                    *port = self.services[at].client_port;
                }
                0
            }
        }
    }
}
