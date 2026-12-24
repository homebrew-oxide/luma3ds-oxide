// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Header of the extension, see `luma_abi::kext::header`, and the hooks for the start of the kernel.

use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::ptr;

use luma_abi::kext::{BASE_ADDRESS, LOAD_ADDRESS, Parameters};
use luma_k11::KernelVersion;
use luma_k11::objects::FcramLayout;
use luma_k11::process::ProcessLayout;
use luma_k11::result::ResultCode;
use luma_k11::symbols::{KernelMemory, Patch, Symbols};

use crate::cpu;
use crate::exceptions::{
    data_abort_handler, prefetch_abort_handler, undefined_instruction_handler,
};
use crate::kernel::{CONFIGURATION, Configuration, KERNEL, call, kernel};
use crate::scheduler::debug_reschedule;
use crate::syscall::{self, map_pages_hook, map_sections_hook, state, syscall_handler};

global_asm!(
    ".section .text.start, \"ax\", %progbits",
    ".arm",
    ".global _start",
    "_start:",
    "    b 1f",
    "    b 2f",
    "    b 3f",
    "    b {configuration_hook}",
    "    b {undefined_instruction}",
    "    b {syscall}",
    "    b {prefetch_abort}",
    "    b {data_abort}",
    "    .word __end__",
    "    .word {parameters}",
    "    .word 1",
    "    b {debug_reschedule}",

    // Only core 0 gets here, the other ones wait. The first instruction is the one that the hook
    // replaces.
    "1:",
    "    str r1, [r4, #8]",
    "    push {{r0-r12, lr}}",
    "    sub r0, r4, #8",
    "    sub r1, r8, #0x8000",
    "    bl {start}",
    "    pop {{r0-r12, pc}}",

    // All cores, at physical addresses. The last instruction but one is the one that the hook
    // replaces.
    "2:",
    "    push {{r0-r12, lr}}",
    "    mrc p15, 0, r0, c0, c0, 5",
    "    and r0, r0, #3",
    "    mov r1, r2",
    "    bl {relocate}",
    "    pop {{r0-r12, lr}}",
    "    mov r12, #0x20000000",
    "    bx lr",

    "3:",
    "    push {{r0-r12, lr}}",
    "    bl {bind_core_interrupt}",
    "    pop {{r0-r12, pc}}",
    ".text",
    configuration_hook = sym configuration_hook,
    undefined_instruction = sym undefined_instruction_handler,
    syscall = sym syscall_handler,
    prefetch_abort = sym prefetch_abort_handler,
    data_abort = sym data_abort_handler,
    parameters = sym PARAMETERS,
    debug_reschedule = sym debug_reschedule,
    start = sym start,
    relocate = sym relocate,
    bind_core_interrupt = sym bind_core_interrupt,
);

#[repr(transparent)]
struct SharedParameters(UnsafeCell<Parameters>);
// SAFETY: the first stage and `relocate` write them before anything else in the extension runs.
unsafe impl Sync for SharedParameters {}

// They belong to the image, because the first stage fills them in before the extension clears its
// zeroed data.
#[unsafe(link_section = ".data.parameters")]
static PARAMETERS: SharedParameters = SharedParameters(UnsafeCell::new(Parameters {
    base_address: 0x1234_5678,
    // SAFETY: the type is `Zeroable`.
    ..unsafe { core::mem::zeroed() }
}));

pub fn parameters() -> &'static Parameters {
    // SAFETY: nothing changes them any more.
    unsafe { &*PARAMETERS.0.get() }
}

unsafe extern "C" {
    static __bss_start__: u8;
    static __end__: u8;
}

/// Bytes in memory, with zeroed data.
pub fn extension_size() -> u32 {
    (&raw const __end__).addr() as u32 - BASE_ADDRESS
}

/// Moves the extension to its place and maps it.
///
/// This runs with the MMU off at the address that the boot ROM has loaded the extension to, or that
/// it has moved to. Its code must not use absolute addresses, so it does without `match` and calls
/// of functions that are not inline.
#[doc(alias = "relocateAndSetupMMU")]
unsafe extern "C" fn relocate(core: u32, first_level: *mut u32) {
    /// Small extended page with all rights for the kernel. Outer cache: write-through, no allocate
    /// on write. Inner cache: write-back, allocate on write.
    const PAGE: u32 = 0x596;
    /// Strongly ordered shared supersection with all rights for everyone.
    const UNCACHED_SECTION: u32 = 0x4_0C02;
    const TABLE: u32 = 1;

    #[repr(C, align(1024))]
    struct SecondLevel(UnsafeCell<[u32; 256]>);
    // SAFETY: only core 0 writes to it, before the other cores go on.
    unsafe impl Sync for SecondLevel {}
    #[doc(alias = "g_L2Table")]
    static SECOND_LEVEL: SecondLevel = SecondLevel(UnsafeCell::new([0; 256]));

    let at = |address: usize, base: u32| address as u32 - BASE_ADDRESS + base;
    let word = |address: u32| ptr::with_exposed_provenance_mut::<u32>(address as usize);
    let loaded = at((&raw const PARAMETERS).addr(), LOAD_ADDRESS);
    let loaded: *mut Parameters = ptr::with_exposed_provenance_mut(loaded as usize);
    // SAFETY: the memory at both addresses belongs to the extension, and nothing else runs. The
    // table belongs to this core.
    unsafe {
        let done = &raw mut (*loaded).done;
        let base = (&raw const (*loaded).base_address).read_volatile();
        let second_level = at((&raw const SECOND_LEVEL).addr(), base);
        if core == 0 {
            let image_size = at((&raw const __bss_start__).addr(), 0);
            let size = at((&raw const __end__).addr(), 0);
            let mut offset = 0;
            while offset < image_size {
                let value = word(LOAD_ADDRESS + offset).read_volatile();
                word(base + offset).write_volatile(value);
                offset += 4;
            }
            while offset < size {
                word(base + offset).write_volatile(0);
                offset += 4;
            }
            let mut offset = 0;
            while offset < size {
                let entry = word(second_level + offset / 0x1000 * 4);
                entry.write_volatile((base + offset) | PAGE);
                offset += 0x1000;
            }
            done.write_volatile(1);
            cpu::synchronize_data();
            cpu::flush_prefetch_buffer();
            cpu::send_event();
        } else {
            while {
                cpu::wait_for_event();
                done.read_volatile() == 0
            } {}
            cpu::synchronize_data();
            cpu::flush_prefetch_buffer();
        }

        let mut section = 0;
        while section < 0x300 {
            let entry = first_level.add(cpu::uncached(section << 20) as usize >> 20);
            entry.write_volatile(section >> 4 << 24 | UNCACHED_SECTION);
            section += 1;
        }
        first_level
            .add(BASE_ADDRESS as usize >> 20)
            .write_volatile(second_level | TABLE);

        let moved = at((&raw const PARAMETERS).addr(), base);
        let moved: *mut Parameters = ptr::with_exposed_provenance_mut(moved as usize);
        let tables = (&raw mut (*moved).mmu_tables).cast::<u32>();
        tables
            .add(core as usize)
            .write_volatile(first_level.addr() as u32);
        cpu::synchronize_data();
        cpu::flush_prefetch_buffer();
    }
}

struct Memory;

impl KernelMemory for Memory {
    fn word(&self, address: u32) -> u32 {
        let pointer: *const u32 = ptr::with_exposed_provenance(address as usize);
        // SAFETY: the search only looks at the code and the constants of the kernel, as long as it
        // finds what it looks for.
        unsafe { pointer.read_volatile() }
    }
}

fn apply(patch: Patch) {
    // SAFETY: a place in the code of the kernel that nothing runs now.
    unsafe { cpu::uncached_pointer::<u32>(patch.address).write_volatile(patch.instruction) };
}

/// Runs when the kernel has decided about its regions of memory.
#[doc(alias = "main")]
unsafe extern "C" fn start(layout: &mut FcramLayout, cores: u32) {
    const EXCEPTION_STACKS: u32 = 0xFFFF_2000;
    const FIRM_PROCESS_COUNT: u32 = 26;

    layout.system_size -= parameters().stolen_system_memory;

    // SAFETY: nothing else of the extension runs yet, and the reference ends before the first use.
    let data = unsafe { &mut *KERNEL.as_ptr() };
    data.translation_control = cpu::translation_control();
    data.exception_stack_top = EXCEPTION_STACKS + (4 << (12 - data.translation_control));
    data.core_count = cpu::core_count();
    data.is_new_3ds = data.core_count == 4;
    data.cores = cores;
    data.fcram_layout = *layout;
    data.original_handlers = parameters().original_handlers;
    data.symbols
        .find(&Memory, &data.original_handlers, data.exception_stack_top);

    let symbols = &kernel().symbols;
    apply(symbols.fatal_error_patch);
    for (function, hook) in [
        (symbols.map_sections, map_sections_hook as *const ()),
        (symbols.map_pages, map_pages_hook as *const ()),
    ] {
        let hook = hook.expose_provenance() as u32;
        for patch in Symbols::mmu_hook(function, hook) {
            apply(patch);
        }
    }
    syscall::install();
    state::set_led_brightness_override(parameters().info.led_brightness_override.0);

    let mut count = 0;
    // SAFETY: the variable is writable. No reference to the data exists here any more.
    unsafe {
        call::system_info(&mut count, FIRM_PROCESS_COUNT, 0);
        (*KERNEL.as_ptr()).built_in_modules = count as u32;
    }
    cpu::synchronize_data();
    cpu::flush_prefetch_buffer();
}

/// Connects the interrupt that [`cpu::run_on_all_cores`] uses, on every core.
#[doc(alias = "bindSGI0Hook")]
extern "C" fn bind_core_interrupt() {
    let event = (&raw const cpu::CORE_EVENT).expose_provenance() as u32;
    // SAFETY: the event never goes away.
    let result = unsafe {
        let manager = kernel().symbols.interrupt_manager;
        call::map_interrupt(manager, event, 0, cpu::core(), 0, false, false)
    };
    if result != ResultCode::SUCCESS {
        // SAFETY: ends in the handler for prefetch aborts.
        unsafe { asm!("bkpt #0xDEAD", options(noreturn)) };
    }
}

/// Runs when the kernel has filled in its configuration page.
#[doc(alias = "configHook")]
unsafe extern "C" fn configuration_hook(page: *mut u32) {
    let layout = &kernel().fcram_layout;
    let is_development_unit = kernel().symbols.is_development_unit as usize;
    // SAFETY: the page is writable for the kernel. No other core or thread uses the extension yet.
    unsafe {
        let version = KernelVersion(page.read_volatile());
        let sizes = page.byte_add(0x40);
        sizes.write_volatile(layout.application_size);
        sizes.add(1).write_volatile(layout.system_size);
        sizes.add(2).write_volatile(layout.base_size);
        // Turns the debugging functions on.
        ptr::with_exposed_provenance_mut::<u8>(is_development_unit).write_volatile(1);
        CONFIGURATION.set(Configuration {
            page: page.expose_provenance() as u32,
            version,
            process: *ProcessLayout::new(kernel().is_new_3ds, version),
        });
    }
}
