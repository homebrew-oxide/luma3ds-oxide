// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! The memory of a plugin.
#![allow(unsafe_code)]

use core::{ptr, slice};

use ctru_sys::svc::{self, MemoryOperation, Permission};
use ctru_sys::{RawHandle, Result};
use luma_abi::svc::{MapFlags, SystemInfo};
use luma_menu::system;
use luma_mmio::Reg;

use crate::events::uncached;
use crate::parameters::PluginHeader;

/// Where the program of the plugin lies, in the game and in Rosalina. Here, the heap follows.
const ADDRESS: u32 = 0x0700_0000;
/// Memory at this address keeps the memory of the plugin from the part that others will use.
const RESERVE_ADDRESS: u32 = 0x3000_0000;
/// Heaps of plugins start in this MiB of the game.
const HEAP_ADDRESS: u32 = 0x0600_0000;

/// The kernel uses larger pages if the physical address is a multiple of this.
#[doc(alias = "PLUGIN_BLOCK_ALIGN")]
const ALIGNMENT: u32 = 0x1_0000;

/// Linear memory at [`ADDRESS`]. It has to be [freed](Self::free).
#[doc(alias = "MemoryBlock")]
#[derive(Debug)]
pub struct Block {
    region: MemoryOperation,
    size: u32,
}

/// Addresses and sizes in the game.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub program_size: u32,
    pub heap_address: u32,
    pub heap_size: u32,
}

impl From<&PluginHeader> for Layout {
    fn from(header: &PluginHeader) -> Self {
        Self {
            program_size: header.program_size,
            heap_address: header.heap_address,
            heap_size: header.heap_size,
        }
    }
}

impl Block {
    /// Takes the memory from the game, or else from the system. It holds zeros.
    #[doc(alias = "MemoryBlock__IsReady")]
    pub fn allocate(size: u32, from_game: bool) -> Result<Self> {
        let region = if from_game {
            allocate_from_game(size)?;
            MemoryOperation::REGION_APPLICATION
        } else {
            allocate_from_system(size)?;
            MemoryOperation::REGION_SYSTEM
        };
        let mut block = Self { region, size };
        block.as_mut_slice().fill(0);
        Ok(block)
    }

    #[doc(alias = "MemoryBlock__Free")]
    pub fn free(self) -> Result {
        let operation = self.region.with(MemoryOperation::FREE);
        // SAFETY: the block is gone, and nothing keeps its address.
        unsafe {
            luma_svc::control_memory_unchecked(operation, ADDRESS, self.size, Permission::empty())
        }
    }

    /// Only for the time when the game does not use the memory.
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        let data = ptr::with_exposed_provenance_mut(ADDRESS as usize);
        // SAFETY: the pages belong to this value and stay mapped until it is freed.
        unsafe { slice::from_raw_parts_mut(data, self.size as usize) }
    }

    /// Writes the content back from the cache.
    #[doc(alias = "svcFlushDataCacheRange")]
    pub fn flush(&self) {
        // SAFETY: the pages are mapped.
        unsafe { luma_svc::flush_data_cache_range(ADDRESS, self.size) };
    }

    /// Splits the memory into program and heap. The heap starts at the same offset in a MiB as in
    /// physical memory, so that the kernel can use large pages for it.
    ///
    /// # Panics
    ///
    /// If the program is larger than the block.
    pub fn layout(&self, program_size: u32) -> Layout {
        assert!(program_size <= self.size);
        let heap = luma_svc::physical_address(ADDRESS + program_size, false).unwrap_or(0);
        Layout {
            program_size,
            heap_address: HEAP_ADDRESS | heap & 0xF_FFFF,
            heap_size: self.size - program_size,
        }
    }

    /// Nanoseconds from the header, which the plugin may have changed.
    pub fn reply_timeout(&self) -> i64 {
        // SAFETY: the header lies in the block. The plugin may write to it at the same time.
        unsafe { (&raw const (*header(ADDRESS)).wait_for_reply_timeout).read_volatile() }
    }

    /// Whether the plugin wants to know about the HOME menu.
    pub fn wants_home_events(&self) -> bool {
        // The plugin may use another mapping, so this goes around the cache.
        let header = header(uncached(ADDRESS));
        // SAFETY: as in `reply_timeout`.
        unsafe { (&raw const (*header).notify_home_event).read_volatile() != 0 }
    }

    #[doc(alias = "MemoryBlock__MountInProcess")]
    pub fn map_program(&self, process: RawHandle, layout: Layout, is_private: bool) -> Result {
        self.map(process, ADDRESS, 0, layout.program_size, is_private)
    }

    #[doc(alias = "MemoryBlock__MountInProcess")]
    pub fn map_heap(&self, process: RawHandle, layout: Layout, is_private: bool) -> Result {
        let offset = layout.program_size;
        self.map(
            process,
            layout.heap_address,
            offset,
            layout.heap_size,
            is_private,
        )
    }

    fn map(
        &self,
        process: RawHandle,
        address: u32,
        offset: u32,
        size: u32,
        is_private: bool,
    ) -> Result {
        let own = RawHandle::CURRENT_PROCESS;
        let flags = if is_private {
            MapFlags::PRIVATE
        } else {
            MapFlags::empty()
        };
        // SAFETY: the target is another process. While it runs, only `reply_timeout` and
        // `wants_home_events` read the memory.
        unsafe {
            luma_svc::map_process_memory(process, address, own, ADDRESS + offset, size, flags)
        }
    }

    /// Takes the memory from the game again.
    #[doc(alias = "MemoryBlock__UnmountFromProcess")]
    pub fn unmap(process: RawHandle, layout: Layout) {
        // SAFETY: the game is another process. It ends, or its threads that use the memory stand
        // still.
        unsafe {
            let _ = luma_svc::unmap_process_memory(process, ADDRESS, layout.program_size);
            let _ = luma_svc::unmap_process_memory(process, layout.heap_address, layout.heap_size);
        }
    }
}

const fn header(address: u32) -> *const PluginHeader {
    ptr::with_exposed_provenance(address as usize)
}

fn allocate_from_game(size: u32) -> Result {
    /// What the configuration memory says about the memory for games.
    const GAME_MEMORY_SIZE: u32 = 0x1FF8_0040;
    let region = MemoryOperation::REGION_APPLICATION;

    // SAFETY: a word of the configuration memory that games read.
    let game_size: Reg<u32> = unsafe { Reg::new(uncached(GAME_MEMORY_SIZE) as usize) };
    let region_size = system::info(SystemInfo::APPLICATION_MEMORY_SIZE) as u32;
    let used = svc::system_info(0, 1).unwrap_or(0) as u32;
    if game_size.read() == region_size {
        game_size.write(region_size.wrapping_sub(size));
    }

    // The game gets the part before, so that its heap stays where it is without a plugin.
    let reserve = region_size.wrapping_sub(used).wrapping_sub(size);
    allocate(region, RESERVE_ADDRESS, reserve)?;
    allocate(region, ADDRESS, size)?;

    let excess = excess();
    if excess != 0 && reserve > excess {
        free(ADDRESS, size);
        free(RESERVE_ADDRESS, reserve);
        // The memory is given out from below, so the block moves down by this much.
        let smaller = reserve - excess;
        let result = allocate(region, RESERVE_ADDRESS, smaller).and_then(|()| {
            allocate(region, ADDRESS, size).inspect_err(|_| free(RESERVE_ADDRESS, smaller))
        });
        if result.is_ok() {
            return release(RESERVE_ADDRESS, smaller);
        }
        allocate(region, RESERVE_ADDRESS, reserve)?;
        allocate(region, ADDRESS, size)?;
    }
    release(RESERVE_ADDRESS, reserve)
}

fn allocate_from_system(size: u32) -> Result {
    let region = MemoryOperation::REGION_SYSTEM;
    allocate(region, ADDRESS, size)?;

    let excess = excess();
    if excess != 0 {
        let padding = ALIGNMENT - excess;
        free(ADDRESS, size);
        let has_padding = allocate(region, RESERVE_ADDRESS, padding).is_ok();
        let result = allocate(region, ADDRESS, size);
        if has_padding {
            free(RESERVE_ADDRESS, padding);
        }
        if result.is_err() {
            allocate(region, ADDRESS, size)?;
        }
    }
    Ok(())
}

/// How far the block is behind a multiple of [`ALIGNMENT`].
fn excess() -> u32 {
    uncached(ADDRESS) % ALIGNMENT
}

fn allocate(region: MemoryOperation, address: u32, size: u32) -> Result {
    let operation = region.with(MemoryOperation::ALLOC_LINEAR);
    let permission = Permission::READ | Permission::WRITE;
    // SAFETY: only this module uses the addresses, and it frees them before it uses them again.
    unsafe { luma_svc::control_memory_unchecked(operation, address, size, permission) }
}

fn release(address: u32, size: u32) -> Result {
    let operation = MemoryOperation::FREE;
    // SAFETY: only memory that `allocate` gave out before, and that holds no data yet.
    unsafe { luma_svc::control_memory_unchecked(operation, address, size, Permission::empty()) }
}

fn free(address: u32, size: u32) {
    // Later steps fail if this does.
    let _ = release(address, size);
}
