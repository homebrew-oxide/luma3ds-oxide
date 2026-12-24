// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Handler for supervisor calls, and the table with all of them.

mod handle;
mod info;
mod memory;
mod process;
mod request;
mod service;
pub mod state;

use core::arch::global_asm;
use core::mem::offset_of;
use core::ptr;
use core::sync::atomic::{AtomicU8, AtomicU32, Ordering::Relaxed};

use luma_abi::svc::{RosalinaState, hooked, number};
use luma_k11::process::ProcessFlags;
use luma_k11::symbols::Symbols;
use luma_k11::syscall_filter::SyscallFilters;

use crate::kernel::{
    KERNEL, Kernel, call, flush_entire_data_cache, invalidate_entire_instruction_cache, kernel,
};
use crate::object::Caller;
use crate::scheduler;

pub use memory::{map_pages_hook, map_sections_hook};

/// Address of the function for each supervisor call. Zero for calls that do not exist.
#[doc(alias = "alteredSvcTable")]
static TABLE: [AtomicU32; 0x100] = [const { AtomicU32::new(0) }; 0x100];

/// Reasons to do more than the call itself, see [`signal`].
#[doc(alias = "svcSignalingEnabled")]
static SIGNALS: AtomicU8 = AtomicU8::new(0);

/// Bits of [`SIGNALS`].
mod signal {
    /// A debugger wants to know about some calls.
    pub const DEBUGGER: u8 = 1 << 0;
    /// A program wants to know about changes of its memory layout.
    pub const MEMORY_LAYOUT: u8 = 1 << 1;
}

static FILTERS: SyscallFilters = SyscallFilters::new();

/// Functions with any arguments. The handler only jumps to them.
#[repr(transparent)]
struct Function(*const ());

// SAFETY: the address of a function is the same on all cores.
unsafe impl Sync for Function {}

macro_rules! functions {
    ($($number:expr => $function:expr,)*) => {
        [$(($number as u8, Function($function as *const ()))),*]
    };
}

static HOOKS: [(u8, Function); 26] = functions![
    hooked::CONTROL_MEMORY => memory::control_memory_entry,
    hooked::EXIT_PROCESS => process::exit_process,
    hooked::GET_HANDLE_INFO => info::handle_info_entry,
    hooked::GET_SYSTEM_INFO => info::system_info_entry,
    hooked::GET_PROCESS_INFO => info::process_info_entry,
    hooked::GET_THREAD_INFO => info::thread_info_entry,
    hooked::CONNECT_TO_PORT => service::connect_to_port,
    hooked::SEND_SYNC_REQUEST => request::send_sync_request,
    hooked::BREAK => process::break_process,
    hooked::SET_GPU_PROT => state::set_gpu_protection,
    hooked::SET_WIFI_ENABLED => state::set_wifi_enabled,
    hooked::TERMINATE_PROCESS => process::terminate_process,
    hooked::BACKDOOR => state::backdoor,
    hooked::KERNEL_SET_STATE => state::kernel_set_state,
    number::CUSTOM_BACKDOOR => state::custom_backdoor,
    number::CONVERT_VA_TO_PA => memory::convert_address,
    number::FLUSH_ENTIRE_DATA_CACHE => flush_entire_data_cache,
    number::INVALIDATE_ENTIRE_INSTRUCTION_CACHE => invalidate_entire_instruction_cache,
    number::MAP_PROCESS_MEMORY_EX => memory::map_process_memory_entry,
    number::UNMAP_PROCESS_MEMORY_EX => memory::unmap_process_memory,
    number::CONTROL_MEMORY_EX => memory::control_memory_ex_entry,
    number::CONTROL_MEMORY_UNSAFE => memory::control_memory_unchecked_entry,
    number::CONTROL_SERVICE => service::control_service,
    number::COPY_HANDLE => handle::copy_handle,
    number::TRANSLATE_HANDLE => handle::translate_handle,
    number::CONTROL_PROCESS => process::control_process,
];

/// Fills the table with the calls of the kernel and those of the extension.
#[doc(alias = "buildAlteredSvcTable")]
pub fn install() {
    let set = |number: u32, address| {
        if let Some(entry) = TABLE.get(number as usize) {
            entry.store(address, Relaxed);
        }
    };
    let symbols = &kernel().symbols;
    let original: *const u32 = ptr::with_exposed_provenance(symbols.syscall_table as usize);
    for number in 0..Symbols::SYSCALL_COUNT {
        // SAFETY: the table of the kernel has as many entries.
        set(number, unsafe {
            original.add(number as usize).read_volatile()
        });
    }
    for (number, function) in &HOOKS {
        set((*number).into(), function.0.expose_provenance() as u32);
    }
    if kernel().is_new_3ds {
        let create_thread = process::create_thread_entry as *const ();
        set(
            hooked::CREATE_THREAD,
            create_thread.expose_provenance() as u32,
        );
    }
    set(number::FLUSH_DATA_CACHE_RANGE, symbols.flush_data_cache);
    set(
        number::INVALIDATE_INSTRUCTION_CACHE_RANGE,
        symbols.invalidate_instruction_cache,
    );
}

// The stack of a thread for supervisor calls ends below its context, 0xC8 bytes before the end of
// the page. The kernel looks for these there, counted from the end of the page:
//   -0xEC: null if the registers of the program are to be restored from below
//   -0xB8: scheduling flags, whether debugging is allowed, unused, number of the call
global_asm!(
    ".section .text.syscall_handler, \"ax\", %progbits",
    ".arm",
    ".balign 32",
    ".global syscall_handler",
    "syscall_handler:",
    "    srsdb sp!, #0x13",
    "    stmdb sp, {{r8-r11, sp, lr}}^",
    "    sub sp, sp, #0x18",
    "    mrs r9, spsr",
    "    ands r9, r9, #0x20",
    "    ldrbne r9, [lr, #-2]",
    "    ldrbeq r9, [lr, #-4]",
    "    mov lr, #0",
    "    push {{r0-r7, r12, lr}}",
    "    mov r10, #1",
    "    strb r9, [sp, #0x5B]",
    "    strb r10, [sp, #0x59]",
    "    ldr r8, ={table}",
    "    ldr r8, [r8, r9, lsl #2]",
    "    cmp r8, #0",
    "    beq 2f",
    "    ldr r10, ={signals}",
    "    ldrb r10, [r10]",
    "    cmp r10, #0",
    "    bne 7f",
    "    cpsie i",
    "    blx r8",
    "    cpsid i",
    "1:",
    "    ldrb lr, [sp, #0x58]",
    "    b 3f",

    // No such call, or call 0xFF, which debuggers use to stop a program.
    "2:",
    "    mov r0, r9",
    "    ldr r8, ={kernel} + {unknown_syscall}",
    "    ldr r8, [r8]",
    "    blx r8",
    "    mov lr, #0",
    "3:",
    "    ldr r8, [sp, #0x24]",
    "    cmp r8, #0",
    "    addeq sp, sp, #0x24",
    "    popne {{r0-r7, r12}}",
    "    add sp, sp, #4",
    "    ldr r10, ={signals}",
    "    ldrb r10, [r10]",
    "    cmp r10, #0",
    "    bne 8f",
    "4:",
    "    mov r8, #0",
    "    strb r8, [sp, #0x33]",
    "5:",
    "    ldmia sp, {{r8-r11, sp, lr}}^",
    "    nop",
    "    cmp lr, #0",
    "    bne 6f",
    "    add sp, sp, #0x18",
    "    rfeia sp!",

    // The scheduler has work to do before the program goes on.
    "6:",
    "    mov lr, #0",
    "    push {{r0-r7, r12, lr}}",
    "    push {{r0-r3}}",
    "    bl {postprocess}",
    "    pop {{r0-r3}}",
    "    ldrb lr, [sp, #0x58]",
    "    ldr r8, [sp, #0x24]",
    "    cmp r8, #0",
    "    addeq sp, sp, #0x24",
    "    popne {{r0-r7, r12}}",
    "    add sp, sp, #4",
    "    b 5b",

    "7:",
    "    push {{r0-r3, r12, lr}}",
    "    mov r0, r9",
    "    cpsie i",
    "    bl {before}",
    "    pop {{r0-r3, r12, lr}}",
    "    blx r8",
    "    cpsid i",
    "    b 1b",

    "8:",
    "    push {{r0-r3, r12, lr}}",
    "    mov r0, r9",
    "    cpsie i",
    "    bl {after}",
    "    cpsid i",
    "    pop {{r0-r3, r12, lr}}",
    "    b 4b",
    ".ltorg",
    ".text",
    table = sym TABLE,
    signals = sym SIGNALS,
    kernel = sym KERNEL,
    unknown_syscall = const offset_of!(Kernel, symbols) + offset_of!(Symbols, unknown_syscall),
    postprocess = sym postprocess,
    before = sym before_debugged_call,
    after = sym after_debugged_call,
);

unsafe extern "C" {
    #[doc(alias = "svcHandler")]
    pub fn syscall_handler();
}

/// Tells the debugger of the process about a call.
///
/// The debug events for calls do not wait for the debugger, so an output string with a size that no
/// string has takes their place.
fn signal_debugger(info: u32, number: u32) {
    const OUTPUT_STRING: u32 = 11;
    let caller = Caller::new();
    if number != 0xFF && FILTERS.contains(caller.process().id(), number as u8) {
        // SAFETY: the event only takes values.
        unsafe { call::signal_debug_event(OUTPUT_STRING, info, number) };
    }
}

#[doc(alias = "signalSvcEntry")]
extern "C" fn before_debugged_call(number: u32) {
    if Caller::new().process().is_debugged() {
        signal_debugger(0xFFFF_FFFE, number);
    }
}

#[doc(alias = "signalSvcReturn")]
extern "C" fn after_debugged_call(number: u32) {
    let caller = Caller::new();
    let process = caller.process();
    let flags = process.flags();
    if SIGNALS.load(Relaxed) & signal::DEBUGGER != 0 {
        signal_debugger(0xFFFF_FFFF, number);
    }
    if flags.contains(ProcessFlags::SIGNAL_MEMORY_CHANGES | ProcessFlags::MEMORY_CHANGED) {
        process.remove_flags(ProcessFlags::MEMORY_CHANGED);
        // SAFETY: the call only takes a handle.
        unsafe { call::signal_event(process.memory_change_event().load(Relaxed)) };
        SIGNALS.fetch_and(!signal::MEMORY_LAYOUT, Relaxed);
    }
}

#[doc(alias = "postprocessSvc")]
extern "C" fn postprocess() {
    let groups = RosalinaState::LOCK_APPLICATIONS | RosalinaState::LOCK_INPUT;
    scheduler::lock_current_thread(state::rosalina_state() & groups);
    // SAFETY: this is the place where the kernel calls it.
    unsafe { call::postprocess_syscall() };
}

/// Entry for a call with more than four arguments. It passes r4 to r6 on the stack.
macro_rules! more_arguments {
    ($name:ident $($instruction:literal)* => $function:path) => {
        #[unsafe(naked)]
        pub unsafe extern "C" fn $name() {
            core::arch::naked_asm!(
                $($instruction,)*
                "push {{r4-r6, lr}}",
                "bl {}",
                "add sp, sp, #12",
                "pop {{pc}}",
                sym $function,
            )
        }
    };
}
use more_arguments;

/// Result code for r0 and a value for r1.
const fn with_output(result: luma_k11::result::ResultCode, output: u32) -> u64 {
    (output as u64) << 32 | result.0 as u64
}
