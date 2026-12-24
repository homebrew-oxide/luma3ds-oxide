// SPDX-License-Identifier: MIT OR GPL-2.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Software breakpoints.

use crate::Errno;
use crate::context::Session;
use crate::platform::Platform;

#[doc(alias = "BREAKPOINT_INSTRUCTION_ARM")]
pub(crate) const ARM_BREAKPOINT: u32 = 0xef00_00ff;
#[doc(alias = "BREAKPOINT_INSTRUCTION_THUMB")]
pub(crate) const THUMB_BREAKPOINT: u32 = 0xdfff;

/// Most breakpoints that a process can have.
#[doc(alias = "MAX_BREAKPOINT")]
const BREAKPOINTS: usize = 64;

#[derive(Clone, Copy, Debug, Default)]
struct Breakpoint {
    address: u32,
    /// The instruction that was there before.
    instruction: u32,
    size: u8,
    /// It stays when the debugger detaches.
    is_persistent: bool,
}

/// The breakpoints of a process, ordered by address.
pub(crate) struct Breakpoints {
    all: [Breakpoint; BREAKPOINTS],
    len: usize,
}

impl Breakpoints {
    pub const fn new() -> Self {
        const NONE: Breakpoint = Breakpoint {
            address: 0,
            instruction: 0,
            size: 0,
            is_persistent: false,
        };
        Self {
            all: [NONE; BREAKPOINTS],
            len: 0,
        }
    }

    /// Index of the breakpoint at `address`, or where one would belong.
    #[doc(alias = "GDB_FindClosestBreakpointSlot")]
    fn find(&self, address: u32) -> Result<usize, usize> {
        self.all[..self.len].binary_search_by_key(&address, |breakpoint| breakpoint.address)
    }

    /// The instruction that the breakpoint at `address` replaced.
    #[doc(alias = "GDB_GetBreakpointInstruction")]
    pub fn instruction(&self, address: u32) -> Option<u32> {
        let index = self.find(address).ok()?;
        Some(self.all[index].instruction)
    }

    fn insert(&mut self, index: usize, breakpoint: Breakpoint) {
        self.all.copy_within(index..self.len, index + 1);
        self.all[index] = breakpoint;
        self.len += 1;
    }

    fn remove(&mut self, index: usize) {
        self.all.copy_within(index + 1..self.len, index);
        self.len -= 1;
    }
}

impl<P: Platform> Session<'_, P> {
    #[doc(alias = "GDB_AddBreakpoint")]
    pub fn add_breakpoint(
        &mut self,
        address: u32,
        is_thumb: bool,
        is_persistent: bool,
    ) -> Result<(), Errno> {
        if !is_thumb && !address.is_multiple_of(4) {
            return Err(Errno::Invalid);
        }
        let address = address & !1;
        let Err(index) = self.breakpoints.find(address) else {
            return Ok(());
        };
        if self.breakpoints.len == BREAKPOINTS {
            return Err(Errno::Busy);
        }

        let (instruction, size) = if is_thumb {
            (THUMB_BREAKPOINT, 2)
        } else {
            (ARM_BREAKPOINT, 4)
        };
        let mut saved = [0; 4];
        self.debug()
            .and_then(|debug| {
                self.platform
                    .read_memory(debug, address, &mut saved[..size])?;
                let instruction = &instruction.to_le_bytes()[..size];
                self.platform.write_memory(debug, address, instruction)
            })
            .map_err(|_| Errno::Fault)?;
        let breakpoint = Breakpoint {
            address,
            instruction: u32::from_le_bytes(saved),
            size: size as u8,
            is_persistent,
        };
        self.breakpoints.insert(index, breakpoint);
        Ok(())
    }

    #[doc(alias = "GDB_RemoveBreakpoint")]
    pub fn remove_breakpoint(&mut self, address: u32) -> Result<(), Errno> {
        let index = self.breakpoints.find(address & !1);
        let index = index.map_err(|_| Errno::Invalid)?;
        self.restore(index)?;
        self.breakpoints.remove(index);
        Ok(())
    }

    /// Writes the instruction back that the breakpoint replaced.
    #[doc(alias = "GDB_DisableBreakpointById")]
    fn restore(&self, index: usize) -> Result<(), Errno> {
        let breakpoint = &self.breakpoints.all[index];
        let instruction = &breakpoint.instruction.to_le_bytes()[..usize::from(breakpoint.size)];
        self.debug()
            .and_then(|debug| {
                self.platform
                    .write_memory(debug, breakpoint.address, instruction)
            })
            .map_err(|_| Errno::Fault)
    }

    /// Removes all breakpoints but the persistent ones, which stay in the process.
    pub fn remove_breakpoints(&mut self) {
        for index in 0..self.breakpoints.len {
            if !self.breakpoints.all[index].is_persistent {
                let _ = self.restore(index);
            }
        }
        self.breakpoints.len = 0;
    }
}
