// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Which service or port each session belongs to.

use core::mem;

/// Name of a service or port, up to its zero, filled up with zero bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct ServiceName([u8; Self::SIZE]);

impl ServiceName {
    /// Longest name with its zero.
    pub const SIZE: usize = 12;

    /// Takes the bytes before the first zero, at most 11.
    pub const fn new(name: &[u8]) -> Self {
        let mut bytes = [0; Self::SIZE];
        let mut index = 0;
        while index < Self::SIZE - 1 && index < name.len() && name[index] != 0 {
            bytes[index] = name[index];
            index += 1;
        }
        Self(bytes)
    }

    /// The name and one zero.
    pub fn with_zero(&self) -> &[u8] {
        let length = self.0.iter().take_while(|byte| **byte != 0).count();
        self.0.get(..=length).unwrap_or(&self.0)
    }

    pub fn starts_with(&self, start: &[u8]) -> bool {
        self.0.starts_with(start)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionInfo {
    /// Address of the session object.
    pub session: u32,
    pub name: ServiceName,
}

/// The known sessions, sorted by address.
pub struct SessionTable {
    count: usize,
    sessions: [SessionInfo; Self::CAPACITY],
}

impl SessionTable {
    /// As many sessions as the kernel can have.
    #[doc(alias = "MAX_SESSION")]
    pub const CAPACITY: usize = 345;

    pub const fn new() -> Self {
        const EMPTY: SessionInfo = SessionInfo {
            session: 0,
            name: ServiceName([0; ServiceName::SIZE]),
        };
        Self {
            count: 0,
            sessions: [EMPTY; Self::CAPACITY],
        }
    }

    fn used(&self) -> &[SessionInfo] {
        self.sessions.get(..self.count).unwrap_or(&[])
    }

    /// Index of `session`, or the place where it belongs.
    #[doc(alias = "SessionInfo_FindClosestSlot")]
    fn slot(&self, session: u32) -> usize {
        self.used().partition_point(|info| info.session < session)
    }

    /// The entry of `session`. For a session that is not in the table this is the entry of the one
    /// behind it, as programs have always got it.
    #[doc(alias = "SessionInfo_Lookup")]
    pub fn closest(&self, session: u32) -> Option<SessionInfo> {
        self.used().get(self.slot(session)).copied()
    }

    /// The session with the lowest address that belongs to `name`.
    #[doc(alias = "SessionInfo_FindFirst")]
    pub fn first_of(&self, name: ServiceName) -> Option<SessionInfo> {
        self.used().iter().find(|info| info.name == name).copied()
    }

    /// Adds a session, unless it is there already or the table is full.
    #[doc(alias = "SessionInfo_Add")]
    pub fn insert(&mut self, session: u32, name: ServiceName) {
        let slot = self.slot(session);
        if self
            .used()
            .get(slot)
            .is_some_and(|info| info.session == session)
        {
            return;
        }
        let Some(tail) = self.sessions.get_mut(slot..self.count + 1) else {
            return;
        };
        let mut info = SessionInfo { session, name };
        for entry in tail {
            mem::swap(entry, &mut info);
        }
        self.count += 1;
    }

    /// Removes the entry that [`Self::closest`] finds. A full table stays as it is.
    #[doc(alias = "SessionInfo_Remove")]
    pub fn remove(&mut self, session: u32) {
        let slot = self.slot(session);
        if self.count == Self::CAPACITY || slot == self.count {
            return;
        }
        let mut info = SessionInfo::default();
        for entry in self
            .sessions
            .get_mut(slot..self.count)
            .into_iter()
            .flatten()
            .rev()
        {
            mem::swap(entry, &mut info);
        }
        self.count -= 1;
    }
}

impl Default for SessionTable {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: ServiceName = ServiceName::new(b"srv:");
    const B: ServiceName = ServiceName::new(b"cfg:u\0garbage");

    #[test]
    fn names_end_at_the_first_zero() {
        assert_eq!(B, ServiceName::new(b"cfg:u"));
        assert_eq!(B.with_zero(), b"cfg:u\0");
        assert_eq!(
            ServiceName::new(b"abcdefghijklmno").with_zero(),
            b"abcdefghijk\0"
        );
        assert!(ServiceName::new(b"APT:U").starts_with(b"APT:"));
        assert!(!ServiceName::new(b"APT").starts_with(b"APT:"));
    }

    #[test]
    fn stays_sorted() {
        let mut table = SessionTable::new();
        assert_eq!(table.closest(1), None);
        for session in [50, 10, 30, 40, 20] {
            table.insert(session, if session < 30 { A } else { B });
        }
        table.insert(30, A);
        assert!(table.used().is_sorted_by_key(|info| info.session));
        assert_eq!(table.used().len(), 5);
        assert_eq!(table.closest(30).unwrap().name, B);
        assert_eq!(table.closest(31).unwrap().session, 40);
        assert_eq!(table.closest(51), None);
        assert_eq!(table.first_of(B).unwrap().session, 30);
        assert_eq!(table.first_of(ServiceName::new(b"x")), None);

        table.remove(30);
        assert_eq!(table.first_of(B).unwrap().session, 40);
        table.remove(60);
        assert_eq!(table.used().len(), 4);
        assert_eq!(table.sessions[4], SessionInfo::default());
        for session in [10, 20, 40, 50] {
            table.remove(session);
        }
        assert_eq!(table.used(), []);
    }

    #[test]
    fn full_table_does_not_change() {
        let mut table = SessionTable::new();
        for session in 0..SessionTable::CAPACITY as u32 {
            table.insert(session * 2, A);
        }
        table.insert(1, B);
        table.remove(4);
        assert_eq!(table.first_of(B), None);
        assert_eq!(table.closest(4).unwrap().session, 4);
    }
}
