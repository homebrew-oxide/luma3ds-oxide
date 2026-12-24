// SPDX-License-Identifier: MIT
// Copyright (c) 2016 Yifan Lu
// Copyright (c) 2016-2020 AuroraWright, TuxSH
//! Memory that this module maps for programs and patches.

use core::{ptr, slice};

use ctru_services::exheader::Info;
use ctru_sys::os::{self, HEAP_AREA_BEGIN, MAP_AREA_BEGIN};
use ctru_sys::svc::{self, CodeSetHeader, MemoryOperation, MemoryRegion, Permission};
use ctru_sys::sync::Mutex;
use ctru_sys::{Handle, Result};
use luma_abi::IS_FOR_EXPLOIT_DEVELOPMENT;
use luma_module::{fail, require};
use luma_patcher::{PAGE_SIZE, memory_region, paslr};

/// Most of the free memory for applications that a patch gets.
const MAX_PATCH_MEMORY: u32 = 30 * 1024 * 1024;

/// Address space that is free again on drop, with what is still mapped there.
struct Mapping {
    address: u32,
    size: u32,
}

impl Mapping {
    /// Maps zeroed memory of `region` at `address`, which nothing else here may use.
    fn allocate(region: MemoryOperation, address: u32, size: u32) -> Result<Self> {
        let operation = MemoryOperation::ALLOC.with(region);
        // SAFETY: each caller has an area of its own and one mapping at a time.
        unsafe { svc::control_memory(operation, address, 0, size, Permission::READ_WRITE) }?;
        Ok(Self { address, size })
    }

    fn bytes(&mut self) -> &mut [u8] {
        let start = ptr::with_exposed_provenance_mut(self.address as usize);
        // SAFETY: the memory is mapped as long as `self` lives, holds initialized bytes and has
        // no other user.
        unsafe { slice::from_raw_parts_mut(start, self.size as usize) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let Self { address, size } = *self;
        let none = Permission::empty();
        // SAFETY: nothing borrows the memory anymore. The kernel has taken the pages of a program
        // that started, so this can fail.
        let _ = unsafe { svc::control_memory(MemoryOperation::FREE, address, 0, size, none) };
    }
}

/// Passes the free memory for applications to `work`.
#[doc(alias = "ScopedAppHeap")]
pub fn with_application_memory<T>(work: impl FnOnce(&mut [u8]) -> T) -> T {
    let free = require(os::memory_region_free(MemoryRegion::Application));
    let region = MemoryOperation::REGION_APPLICATION;
    let mut memory = require(Mapping::allocate(
        region,
        HEAP_AREA_BEGIN,
        free.min(MAX_PATCH_MEMORY),
    ));
    work(memory.bytes())
}

/// Memory in which a program is put together.
pub struct ProgramMemory(Mapping);

impl ProgramMemory {
    /// Allocates `pages` pages in the memory region that the program uses.
    #[doc(alias = "allocateProgramMemory")]
    pub fn allocate(program: &Info, pages: u32) -> Self {
        let Some(region) = memory_region(program) else {
            fail()
        };
        let size = require(pages.checked_mul(PAGE_SIZE).ok_or(()));
        let region = MemoryOperation(region);
        if IS_FOR_EXPLOIT_DEVELOPMENT && paslr::applies_to(program) {
            return Self(allocate_in_pieces(region, size));
        }
        Self(require(Mapping::allocate(region, MAP_AREA_BEGIN, size)))
    }

    pub fn image(&mut self) -> &mut [u8] {
        self.0.bytes()
    }

    /// Turns the memory into the code of a process. The address space is in use until the
    /// returned value drops.
    pub fn into_process(
        self,
        header: &CodeSetHeader,
        capabilities: &[u32],
    ) -> Result<(Handle, impl Sized)> {
        let text = self.0.address;
        let rodata = text + header.text_size * PAGE_SIZE;
        let data = rodata + header.rodata_size * PAGE_SIZE;
        // SAFETY: the three parts are the whole mapping, which nothing uses after this.
        let code_set = unsafe { svc::create_code_set(header, text, rodata, data) }?;
        let process = svc::create_process(code_set.raw(), capabilities)?;
        Ok((process, self.0))
    }
}

/// Allocates in random order, so that the physical addresses are random too.
fn allocate_in_pieces(region: MemoryOperation, size: u32) -> Mapping {
    static RANDOM: Mutex<paslr::Random> = Mutex::new(paslr::Random::new());

    let mut random = RANDOM.lock();
    for piece in paslr::pieces(size, |limit| random.next(svc::system_tick(), limit)) {
        let address = MAP_AREA_BEGIN + piece.start;
        let part = require(Mapping::allocate(region, address, piece.end - piece.start));
        // The mapping of everything takes its place.
        core::mem::forget(part);
    }
    Mapping {
        address: MAP_AREA_BEGIN,
        size,
    }
}
