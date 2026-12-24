// SPDX-License-Identifier: MIT
// Copyright (c) 2016-2020 TuxSH
//! The processes that the process manager knows.

use ctru_services::fs::MediaType;
use ctru_sys::RawHandle;

const SLOTS: usize = 0x40;

pub(crate) const NOTIFY_TERMINATION: u8 = 1 << 0;
pub(crate) const KIP: u8 = 1 << 1;
pub(crate) const DEPENDENCIES_LOADED: u8 = 1 << 2;
pub(crate) const AUTOLOADED: u8 = 1 << 3;
pub(crate) const NOTIFY_TERMINATION_TERMINATED: u8 = 1 << 4;
pub(crate) const NORMAL_APPLICATION: u8 = 1 << 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Status {
    #[default]
    Running,
    NotificationSent,
    NotificationFailed,
    Terminated,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Process {
    pub handle: RawHandle,
    pub pid: u32,
    pub title_id: u64,
    pub program: u64,
    pub launch_flags: u32,
    pub flags: u8,
    pub notification_variation: u8,
    pub status: Status,
    pub references: u8,
    pub media_type: MediaType,
}

impl Process {
    const EMPTY: Self = Self {
        handle: RawHandle::NULL,
        pid: 0,
        title_id: 0,
        program: 0,
        launch_flags: 0,
        flags: 0,
        notification_variation: 0,
        status: Status::Running,
        references: 0,
        media_type: MediaType(0),
    };

    pub fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    /// Only processes that were loaded as a dependency are counted.
    pub fn add_references(&mut self, amount: u32) {
        if self.has(AUTOLOADED) {
            let references = u32::from(self.references) + amount;
            self.references = u8::try_from(references).expect("too many users of a process");
        }
    }
}

/// A slot of the list. It stays valid after its process left, and then holds what the process
/// last was until another one takes it.
pub(crate) type Id = usize;
/// An [`Id`] where many of them sit on a small stack.
pub(crate) type Slot = u8;

/// Some of the slots, in order.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ids {
    ids: [u8; SLOTS],
    len: usize,
}

// Moves single slots, because nothing else in the module needs the code of `memmove`.
impl Ids {
    fn remove(&mut self, id: Id) {
        if let Some(at) = self.ids[..self.len]
            .iter()
            .position(|&x| usize::from(x) == id)
        {
            self.len -= 1;
            for at in at..self.len {
                self.ids.swap(at, at + 1);
            }
        }
    }

    fn insert(&mut self, at: usize, id: Id) {
        self.ids[self.len] = id as u8;
        for at in (at..self.len).rev() {
            self.ids.swap(at, at + 1);
        }
        self.len += 1;
    }
}

impl IntoIterator for Ids {
    type Item = Id;
    type IntoIter =
        core::iter::Map<core::iter::Take<core::array::IntoIter<u8, SLOTS>>, fn(u8) -> Id>;

    fn into_iter(self) -> Self::IntoIter {
        self.ids.into_iter().take(self.len).map(usize::from)
    }
}

#[derive(Debug)]
pub struct ProcessList {
    slots: [Process; SLOTS],
    live: Ids,
    free: Ids,
    pub(crate) running_application: Option<Id>,
    /// The process that waits for a debugger before it runs.
    pub(crate) queued_for_debugger: Option<Id>,
}

impl ProcessList {
    #[doc(alias = "ProcessList_Init")]
    pub const fn new() -> Self {
        let mut ids = [0; SLOTS];
        let mut i = 0;
        while i < SLOTS {
            ids[i] = i as u8;
            i += 1;
        }
        Self {
            slots: [Process::EMPTY; SLOTS],
            live: Ids { ids, len: 0 },
            free: Ids { ids, len: SLOTS },
            running_application: None,
            queued_for_debugger: None,
        }
    }

    pub(crate) fn live(&self) -> Ids {
        self.live
    }

    pub(crate) fn get(&self, id: Id) -> &Process {
        &self.slots[id]
    }

    pub(crate) fn get_mut(&mut self, id: Id) -> &mut Process {
        &mut self.slots[id]
    }

    /// Takes a zeroed slot and puts it at the end of the list.
    #[doc(alias = "ProcessList_New")]
    pub(crate) fn add(&mut self) -> Id {
        assert!(self.free.len != 0, "too many processes");
        let id = usize::from(self.free.ids[0]);
        self.free.remove(id);
        self.slots[id] = Process::EMPTY;
        self.live.insert(self.live.len, id);
        id
    }

    #[doc(alias = "ProcessList_Delete")]
    pub(crate) fn delete(&mut self, id: Id) {
        self.live.remove(id);
        // Behind the first free slot, as in the original.
        self.free.insert(self.free.len.min(1), id);
    }

    fn find(&self, matches: impl Fn(&Process) -> bool) -> Option<Id> {
        self.live.into_iter().find(|&id| matches(&self.slots[id]))
    }

    #[doc(alias = "ProcessList_FindProcessById")]
    pub(crate) fn find_by_pid(&self, pid: u32) -> Option<Id> {
        self.find(|process| process.pid == pid)
    }

    #[doc(alias = "ProcessList_FindProcessByHandle")]
    pub(crate) fn find_by_handle(&self, handle: RawHandle) -> Option<Id> {
        self.find(|process| process.handle == handle)
    }

    /// Ignores the version in the low byte.
    #[doc(alias = "ProcessList_FindProcessByTitleId")]
    pub(crate) fn find_by_title(&self, title_id: u64) -> Option<Id> {
        self.find(|process| process.title_id & !0xff == title_id & !0xff)
    }
}

impl Default for ProcessList {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_slots_in_order() {
        let mut list = ProcessList::new();
        let ids = |ids: Ids, count| ids.ids[..count].to_vec();
        for id in 0..5 {
            assert_eq!(list.add(), id);
        }
        list.delete(1);
        list.delete(3);
        assert_eq!(ids(list.live, list.live.len), [0, 2, 4]);
        assert_eq!(ids(list.free, 5), [5, 3, 1, 6, 7]);

        assert_eq!([list.add(), list.add()], [5, 3]);
        assert_eq!(ids(list.live, list.live.len), [0, 2, 4, 5, 3]);
        assert_eq!(list.free.len, SLOTS - 5);
    }
}
