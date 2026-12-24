// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The sockets of the server.

use crate::platform::Platform;
use crate::{FIRST_PORT, NEXT_APPLICATION_PORT};

/// How many ports there are. Each of them takes one client.
pub(crate) const PORTS: usize = (NEXT_APPLICATION_PORT - FIRST_PORT) as usize + 1;

#[derive(Clone, Copy)]
pub(crate) struct Client {
    /// Index of the context.
    pub context: usize,
    /// The user wants the connection to end.
    pub is_unwanted: bool,
}

#[doc(alias = "sock_server")]
pub(crate) struct Connections<S> {
    /// The listeners of all ports, then their clients.
    pub sockets: [Option<S>; 2 * PORTS],
    /// These belong to the second half of the sockets.
    pub clients: [Client; PORTS],
}

impl<S: Copy> Connections<S> {
    pub const fn new() -> Self {
        Self {
            sockets: [None; _],
            clients: [Client {
                context: 0,
                is_unwanted: false,
            }; _],
        }
    }

    pub fn len(&self) -> usize {
        self.sockets.iter().flatten().count()
    }

    /// Closes all sockets at once, whatever is still to be sent.
    #[doc(alias = "server_kill_connections")]
    pub fn abort(&mut self, platform: &impl Platform<Socket = S>) {
        for socket in &mut self.sockets {
            if let Some(socket) = socket.take() {
                platform.abort(socket);
            }
        }
    }
}
