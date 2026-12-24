// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! The sockets of the server.

use crate::platform::{Platform, Poll};
use crate::{FIRST_PORT, NEXT_APPLICATION_PORT};

/// How many ports there are. Each of them takes one client.
const PORTS: usize = (NEXT_APPLICATION_PORT - FIRST_PORT) as usize + 1;

/// Which socket something happened to. The number is that of the port, starting with zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    Listener(usize),
    Client(usize),
}

/// With these numbers a server without clients is all zero, see [`crate::context::LastEvent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wish {
    Stay = 1,
    /// The user wants the connection to end.
    Close = 2,
}

#[derive(Clone, Copy)]
pub(crate) struct Client<S> {
    pub socket: S,
    /// Index of the context.
    pub context: usize,
    pub wish: Wish,
}

#[doc(alias = "sock_server")]
pub(crate) struct Connections<S> {
    pub listeners: [Option<S>; PORTS],
    pub clients: [Option<Client<S>>; PORTS],
}

/// The open sockets in one piece.
pub(crate) struct Sockets<S> {
    pub owners: [Owner; 2 * PORTS],
    pub polls: [Poll<S>; 2 * PORTS],
    pub len: usize,
}

impl<S: Copy> Connections<S> {
    pub const fn new() -> Self {
        Self {
            listeners: [None; PORTS],
            clients: [None; PORTS],
        }
    }

    pub fn len(&self) -> usize {
        self.listeners.iter().flatten().count() + self.clients.iter().flatten().count()
    }

    fn iter(&self) -> impl Iterator<Item = (Owner, S)> {
        let listeners = self.listeners.iter().enumerate();
        let clients = self.clients.iter().enumerate();
        listeners
            .filter_map(|(port, socket)| Some((Owner::Listener(port), (*socket)?)))
            .chain(clients.filter_map(|(port, client)| {
                let client = client.as_ref()?;
                Some((Owner::Client(port), client.socket))
            }))
    }

    /// Everything to wait for, or `None` without a socket.
    pub fn sockets(&self) -> Option<Sockets<S>> {
        let (first, socket) = self.iter().next()?;
        let poll = |socket| Poll {
            socket,
            is_readable: false,
            is_broken: false,
        };
        let mut sockets = Sockets {
            owners: [first; _],
            polls: [poll(socket); _],
            len: self.len(),
        };
        for (index, (owner, socket)) in self.iter().enumerate() {
            sockets.owners[index] = owner;
            sockets.polls[index] = poll(socket);
        }
        Some(sockets)
    }

    /// Closes all sockets at once, whatever is still to be sent.
    #[doc(alias = "server_kill_connections")]
    pub fn abort(&mut self, platform: &impl Platform<Socket = S>) {
        self.iter().for_each(|(_, socket)| platform.abort(socket));
        *self = Self::new();
    }
}
