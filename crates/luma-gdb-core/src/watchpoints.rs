// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Watchpoints, which stop a process when it accesses memory.
//!
//! The processor has two of them, and all debugged processes share these.

use ctru_sys::RawHandle;

use crate::Errno;
use crate::context::Session;
use crate::platform::Platform;

/// Which kind of access stops the process.
#[doc(alias = "WatchpointKind")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Access {
    #[default]
    None = 0,
    Read,
    Write,
    Any,
}

#[derive(Clone, Copy, Debug, Default)]
struct Watchpoint {
    address: u32,
    access: Access,
    /// The process that it belongs to.
    debug: RawHandle,
}

#[doc(alias = "WatchpointManager")]
pub(crate) struct Watchpoints([Watchpoint; 2]);

impl Watchpoints {
    pub const fn new() -> Self {
        const NONE: Watchpoint = Watchpoint {
            address: 0,
            access: Access::None,
            debug: RawHandle(0),
        };
        Self([NONE; 2])
    }

    /// Turns the watchpoints of the processor off. This is needed for software breakpoints to stop
    /// a process too.
    #[doc(alias = "GDB_ResetWatchpoints")]
    pub fn reset(&mut self, platform: &impl Platform) {
        platform.enable_watchpoints();
        for index in 0..self.0.len() {
            platform.disable_watchpoint(index);
        }
        *self = Self::new();
    }

    fn free(&self) -> Option<usize> {
        self.0
            .iter()
            .position(|watchpoint| watchpoint.access == Access::None)
    }

    /// What the watchpoint at `address` reacts to.
    #[doc(alias = "GDB_GetWatchpointKind")]
    pub fn access(&self, debug: RawHandle, address: u32) -> Access {
        self.0
            .iter()
            .find(|watchpoint| watchpoint.address == address && watchpoint.debug == debug)
            .map_or(Access::None, |watchpoint| watchpoint.access)
    }

    /// Turns a watchpoint off. Like in the original, this is the first one with either the same
    /// address or the same process.
    fn remove(
        &mut self,
        platform: &impl Platform,
        debug: RawHandle,
        address: u32,
        access: Access,
    ) -> Result<(), Errno> {
        let matches =
            |watchpoint: &Watchpoint| watchpoint.address == address || watchpoint.debug == debug;
        let index = self.0.iter().position(matches).ok_or(Errno::Invalid)?;
        if self.0[index].access != access {
            return Err(Errno::Invalid);
        }
        platform.disable_watchpoint(index);
        self.0[index] = Watchpoint::default();
        Ok(())
    }

    /// Turns off what belongs to a process.
    pub fn remove_all(&mut self, platform: &impl Platform, debug: RawHandle) {
        for (index, watchpoint) in self.0.iter_mut().enumerate() {
            if watchpoint.access != Access::None && watchpoint.debug == debug {
                platform.disable_watchpoint(index);
                *watchpoint = Watchpoint::default();
            }
        }
    }
}

impl<P: Platform> Session<'_, P> {
    #[doc(alias = "GDB_AddWatchpoint")]
    pub fn add_watchpoint(&self, address: u32, size: u32, access: Access) -> Result<(), Errno> {
        const ENABLED: u32 = 1;
        const USER_MODE: u32 = 2 << 1;
        /// The breakpoint register with the context ID has to match as well.
        const IS_LINKED: u32 = 1 << 20;
        /// First breakpoint register that can compare context IDs.
        const CONTEXT_REGISTER: u32 = 4;

        let mut watchpoints = self.server.watchpoints.lock();
        let index = watchpoints.free().ok_or(Errno::Busy)?;
        let offset = address % 4;
        if size == 0 || size > 4 - offset {
            return Err(Errno::Invalid);
        }
        let debug = self.debug_id();
        // The kernel does not tell which of two watchpoints with the same address was reached.
        if watchpoints.access(debug, address) != Access::None {
            return Err(Errno::Invalid);
        }
        let context = self
            .debug()
            .and_then(|debug| self.platform.context_id(debug))
            .map_err(|_| Errno::Invalid)?;
        let bytes = ((1 << size) - 1) << offset;
        let control = IS_LINKED
            | (CONTEXT_REGISTER + index as u32) << 16
            | bytes << 5
            | (access as u32) << 3
            | USER_MODE
            | ENABLED;
        self.platform
            .set_watchpoint(index, address, control, context);
        watchpoints.0[index] = Watchpoint {
            address,
            access,
            debug,
        };
        Ok(())
    }

    #[doc(alias = "GDB_RemoveWatchpoint")]
    pub fn remove_watchpoint(&self, address: u32, access: Access) -> Result<(), Errno> {
        let mut watchpoints = self.server.watchpoints.lock();
        watchpoints.remove(self.platform, self.debug_id(), address, access)
    }
}
