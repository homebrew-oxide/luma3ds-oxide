// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Supervisor calls that change the memory of processes.

use core::arch::naked_asm;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use luma_abi::svc::{MAP_PROCESS_MEMORY_EX_MAGIC, MapFlags};
use luma_k11::mmu::small_page_with_all_access;
use luma_k11::objects::LinkedList;
use luma_k11::process::ProcessFlags;
use luma_k11::result::ResultCode;

use crate::cpu;
use crate::kernel::{
    call, flush_entire_data_cache, invalidate_entire_instruction_cache, kernel, version,
};
use crate::object::{Caller, ProcessMemory};
use crate::user;

use super::{SIGNALS, more_arguments, signal, with_output};

/// Memory states with the attributes that the kernel keeps for them.
mod memory_state {
    pub const PRIVATE: u32 = 0xBB05;
    pub const SHARED: u32 = 0x5806;
    pub const CONTINUOUS: u32 = 0x3907;
}

/// Permissions that the kernel adds for programs.
const USER: u32 = 0x18;
const READ_WRITE: u32 = 3;

const PAGE_SHIFT: u32 = 12;

more_arguments!(control_memory_entry => control_memory);
// Programs see the flag in r5 afterwards.
more_arguments!(control_memory_ex_entry "cmp r5, #0" "movne r5, #1" => control_memory_ex);
more_arguments!(control_memory_unchecked_entry => control_memory_unchecked);
more_arguments!(map_process_memory_entry => map_process_memory);

/// `ControlMemory` has an argument more than usual, because the first stage patches the kernel.
#[doc(alias = "ControlMemoryHook")]
extern "C" fn control_memory(
    operation: u32,
    address0: u32,
    address1: u32,
    size: u32,
    permissions: u32,
) -> u64 {
    const LOADER_ID: u32 = 1;
    let is_loader = Caller::new().process().id() == LOADER_ID;
    control_memory_ex(
        operation,
        address0,
        address1,
        size,
        permissions,
        is_loader.into(),
    )
}

#[doc(alias = "ControlMemoryEx")]
extern "C" fn control_memory_ex(
    operation: u32,
    address0: u32,
    address1: u32,
    size: u32,
    permissions: u32,
    is_loader: u32,
) -> u64 {
    let mut output = 0;
    // SAFETY: the kernel checks everything, and the variable is writable.
    let result = unsafe {
        call::control_memory(
            &mut output,
            address0,
            address1,
            size,
            operation,
            permissions,
            is_loader != 0,
        )
    };
    with_output(result, output)
}

/// Allocates or frees memory without the checks and limits of the kernel.
#[doc(alias = "ControlMemoryUnsafe")]
extern "C" fn control_memory_unchecked(
    output: u32,
    address: u32,
    size: u32,
    operation: u32,
    permissions: u32,
) -> ResultCode {
    const FREE: u32 = 1;
    const COMMIT: u32 = 3;
    const REGIONS: u32 = 0xF00;
    const LINEAR: u32 = 1 << 16;

    let caller = Caller::new();
    let process = caller.process().to_reference();
    let memory = process.get().memory().address();
    let page_count = size >> PAGE_SHIFT;
    match operation & 0xFF {
        // SAFETY: the process is alive. The program vouches for the range.
        FREE => unsafe { call::change_memory(memory, address, page_count, 0, 0, 0, 0, 0) },
        COMMIT => {
            let region = operation & REGIONS;
            let mut physical = 0;
            let mut state = memory_state::PRIVATE;
            if operation & LINEAR != 0 {
                let fcram = ptr::with_exposed_provenance_mut(kernel().symbols.fcram as usize);
                // SAFETY: the allocator is alive.
                let pages = unsafe { call::allocate_pages(fcram, page_count, 0, region) };
                if pages.is_null() {
                    return ResultCode::OUT_OF_MEMORY;
                }
                let kernel_address = pages.expose_provenance() as u32;
                // SAFETY: the pages are new and nobody has them yet. Only the first quarter becomes
                // zero, as programs know it.
                unsafe {
                    pages.write_bytes(0, (page_count << PAGE_SHIFT >> 2) as usize);
                    call::flush_data_cache(kernel_address, page_count << PAGE_SHIFT);
                }
                physical = kernel_address.wrapping_add(0x4000_0000);
                state = memory_state::CONTINUOUS;
            }
            let permissions = permissions & 7 | USER;
            // SAFETY: the process is alive. The program vouches for the range.
            let result = unsafe {
                call::change_memory(
                    memory,
                    address,
                    page_count,
                    physical,
                    state,
                    permissions,
                    0,
                    region,
                )
            };
            if !result.is_error() && output != 0 {
                // SAFETY: the program vouches for the address.
                unsafe { user::write_unchecked(output, address) };
            }
            result
        }
        _ => ResultCode::INVALID_OPERATION,
    }
}

/// Maps memory of one process to another. Older callers do not know the magic value, and their flags
/// are zero.
#[doc(alias = "MapProcessMemoryEx")]
extern "C" fn map_process_memory(
    target_or_magic: u32,
    address: u32,
    source: u32,
    source_address: u32,
    size: u32,
    flags: u32,
    target: u32,
) -> ResultCode {
    let (target, flags) = if target_or_magic == MAP_PROCESS_MEMORY_EX_MAGIC {
        (target, MapFlags::from_bits_retain(flags))
    } else {
        (target_or_magic, MapFlags::empty())
    };
    let caller = Caller::new();
    let target = match caller.process_by_handle(target) {
        Ok(target) => target,
        Err(error) => return error,
    };
    let map = || {
        let source = caller.process_by_handle(source)?;
        let source = source.get().memory();
        let target = target.get().memory();
        let state = if flags.contains(MapFlags::PRIVATE) {
            memory_state::PRIVATE
        } else {
            memory_state::SHARED
        };

        let mut blocks = LinkedList::default();
        let list = &raw mut blocks;
        // SAFETY: both processes are alive. The list stays at its place until it is empty again.
        let result = unsafe {
            // An empty list points to itself.
            (*list).first = (&raw const (*list).first).expose_provenance() as u32;
            (*list).last = (*list).first;
            let page_count = size >> PAGE_SHIFT;
            let mut result = call::list_blocks(source.address(), list, source_address, page_count);
            if !result.is_error() {
                result = call::check_state(target.address(), address, size, 0, 0);
                if result == ResultCode::SUCCESS {
                    let permissions = READ_WRITE | USER;
                    result =
                        call::map_blocks(target.address(), address, list, state, permissions, 0);
                }
            }
            call::clear_blocks(list);
            result
        };
        Ok::<_, ResultCode>(result)
    };
    let result = map().unwrap_or_else(|error| error);
    drop(target);
    invalidate_entire_instruction_cache();
    flush_entire_data_cache();
    result
}

/// `UnmapProcessMemory` without the limit of the size.
#[doc(alias = "UnmapProcessMemoryEx")]
pub extern "C" fn unmap_process_memory(process: u32, address: u32, size: u32) -> ResultCode {
    // The limit does not exist before system version 6.0.
    if version().minor() < 37 {
        // SAFETY: the kernel checks the arguments.
        return unsafe { call::unmap_process_memory_call(process, address, size) };
    }
    let process = match Caller::new().process_by_handle(process) {
        Ok(process) => process,
        Err(error) => return error,
    };
    let memory = process.get().memory();
    // SAFETY: the process is alive. The kernel checks the range.
    let result =
        unsafe { call::unmap_process_memory(memory.address(), address, size >> PAGE_SHIFT) };
    drop(process);
    invalidate_entire_instruction_cache();
    flush_entire_data_cache();
    result
}

/// Physical address, or zero. With 1 as second argument the kernel has to be able to write there.
#[doc(alias = "convertVAToPA")]
pub extern "C" fn convert_address(address: u32, for_write: u32) -> u32 {
    cpu::physical_address(address, for_write == 1)
}

/// Attributes of the memory that a core maps, with all rights.
#[doc(alias = "g_rwxState")]
static ATTRIBUTES: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

/// Runs when the kernel maps memory to a process. Can replace the attributes that `attributes`
/// points to.
#[doc(alias = "PatchDescriptorAccessControl")]
extern "C" fn before_mapping(memory: u32, attributes: &mut *const u32) {
    // SAFETY: the kernel calls this for a living process.
    let Some(process) = (unsafe { ProcessMemory::process_of(memory) }) else {
        return;
    };
    let flags = process.flags();
    if flags.contains(ProcessFlags::SIGNAL_MEMORY_CHANGES) {
        SIGNALS.fetch_or(signal::MEMORY_LAYOUT, Relaxed);
        process.insert_flags(ProcessFlags::MEMORY_CHANGED);
    }
    if flags.contains(ProcessFlags::ALL_ACCESS) {
        // SAFETY: the kernel passes a valid pointer.
        let old = unsafe { attributes.read_volatile() };
        if let Some(new) = ATTRIBUTES.get(cpu::core() as usize) {
            new.store(small_page_with_all_access(old), Relaxed);
            *attributes = new.as_ptr();
        }
    }
}

/// Code between the start of a function and its fourth instruction. The function has saved 13
/// registers, so that its fifth argument is at offset 0x34.
macro_rules! mapping_hook {
    ($(#[$attribute:meta])* $name:ident, $($replaced:literal),*) => {
        $(#[$attribute])*
        #[unsafe(naked)]
        pub unsafe extern "C" fn $name() {
            naked_asm!(
                "add r1, sp, #0x34",
                "str lr, [sp, #-4]!",
                "bl {}",
                "ldr lr, [sp], #4",
                "ldmia sp, {{r0-r4}}",
                $($replaced,)*
                "mov pc, lr",
                sym before_mapping,
            )
        }
    };
}

mapping_hook!(
    #[doc(alias = "KProcessHwInfo__MapL1Section_Hook")]
    map_sections_hook,
    "sub sp, sp, #0x14",
    "add r4, sp, #0x48",
    "mov r11, #0"
);
mapping_hook!(
    #[doc(alias = "KProcessHwInfo__MapL2Section_Hook")]
    map_pages_hook,
    "sub sp, sp, #0x4C",
    "mov r4, r1",
    "mov r6, r2"
);
