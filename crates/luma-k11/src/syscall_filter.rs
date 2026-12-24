// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Supervisor calls that a debugger wants to hear about.

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// One bit for each supervisor call, from the highest bit of the first word on.
pub type SyscallMask = [u32; 8];

/// Masks of the debugged processes.
///
/// Readers need no lock. Only one thread at a time may change the masks.
#[derive(Default)]
pub struct SyscallFilters {
    count: AtomicU32,
    filters: [Filter; Self::CAPACITY],
}

#[derive(Default)]
struct Filter {
    process: AtomicU32,
    mask: [AtomicU32; 8],
}

impl Filter {
    const fn new() -> Self {
        Self {
            process: AtomicU32::new(0),
            mask: [const { AtomicU32::new(0) }; 8],
        }
    }

    fn copy_from(&self, other: &Self) {
        self.process.store(other.process.load(Relaxed), Relaxed);
        for (word, other) in self.mask.iter().zip(&other.mask) {
            word.store(other.load(Relaxed), Relaxed);
        }
    }
}

impl SyscallFilters {
    #[doc(alias = "MAX_DEBUG")]
    pub const CAPACITY: usize = 3;

    pub const fn new() -> Self {
        Self {
            count: AtomicU32::new(0),
            filters: [const { Filter::new() }; Self::CAPACITY],
        }
    }

    fn used(&self) -> &[Filter] {
        self.filters
            .get(..self.count.load(Relaxed) as usize)
            .unwrap_or(&[])
    }

    pub fn is_full(&self) -> bool {
        self.count.load(Relaxed) as usize == Self::CAPACITY
    }

    /// Adds a mask. The first mask of a process counts, and a full table does not change.
    pub fn insert(&self, process: u32, mask: &SyscallMask) {
        let count = self.count.load(Relaxed);
        if let Some(free) = self.filters.get(count as usize) {
            free.process.store(process, Relaxed);
            for (word, value) in free.mask.iter().zip(mask) {
                word.store(*value, Relaxed);
            }
            self.count.store(count + 1, Relaxed);
        }
    }

    /// Removes the first mask of `process`. Returns whether there was one.
    pub fn remove(&self, process: u32) -> bool {
        let used = self.used();
        let Some(index) = used
            .iter()
            .position(|filter| filter.process.load(Relaxed) == process)
        else {
            return false;
        };
        for (filter, next) in used.iter().zip(used.iter().skip(1)).skip(index) {
            filter.copy_from(next);
        }
        self.count.store(used.len() as u32 - 1, Relaxed);
        true
    }

    /// Whether to tell the debugger of `process` about `call`.
    #[doc(alias = "shouldSignalSyscallDebugEvent")]
    pub fn contains(&self, process: u32, call: u8) -> bool {
        self.used()
            .iter()
            .find(|filter| filter.process.load(Relaxed) == process)
            .and_then(|filter| filter.mask.get(usize::from(call / 32)))
            .is_some_and(|word| word.load(Relaxed) << (call % 32) >> 31 != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters() {
        let filters = SyscallFilters::new();
        assert!(!filters.contains(0, 0));
        filters.insert(5, &[0x8000_0001, 0, 0, 0, 0, 0, 0, 1]);
        filters.insert(6, &[0, 0x4000_0000, 0, 0, 0, 0, 0, 0]);
        assert!(!filters.is_full());
        filters.insert(5, &[!0; 8]);
        assert!(filters.is_full());
        filters.insert(9, &[!0; 8]);
        assert!(!filters.contains(9, 1));

        let filters = &filters;
        let calls = |process| (0..=255).filter(move |call| filters.contains(process, *call));
        assert!(calls(5).eq([0, 31, 255]));
        assert!(calls(6).eq([33]));

        assert!(filters.remove(5));
        assert!(filters.contains(6, 33));
        assert!(filters.contains(5, 77));
        assert!(filters.remove(5));
        assert!(!filters.contains(5, 77));
        assert!(!filters.remove(5));
        assert!(filters.remove(6));
        assert!(!filters.contains(6, 33));
    }
}
