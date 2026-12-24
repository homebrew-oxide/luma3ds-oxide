// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Handlers for exceptions, and the crash dump.

use core::arch::{global_asm, naked_asm};
use core::mem::offset_of;
use core::ptr;

use luma_abi::crash::{DUMP_ADDRESS, DumpHeader, ExceptionType};
use luma_config::Options;
use luma_k11::crash;
use luma_k11::mmu::Permissions;
use luma_k11::symbols::Symbols;

use crate::cpu;
use crate::kernel::{KERNEL, Kernel, kernel};
use crate::object::{Caller, Object, Process, field};
use crate::scheduler::title_id;
use crate::start::parameters;

/// Bytes at the end of the stack for exceptions that the kernel uses itself.
const RESERVED_STACK: u32 = 0x100;

// Each handler asks whether the exception is fatal. If not, the kernel handles it.
global_asm!(
    ".section .text.exceptions, \"ax\", %progbits",
    ".arm",
    ".fpu vfpv2",
    ".balign 4",

    ".macro decide index, handler",
    "    ldr sp, ={kernel} + {stack_top}",
    "    ldr sp, [sp]",
    "    sub sp, sp, #{reserved_stack}",
    "    push {{r0-r12, lr}}",
    "    mrs r0, spsr",
    "    mov r1, sp",
    "    mov r2, #\\index",
    "    bl {is_fatal}",
    "    cmp r0, #0",
    "    pop {{r0-r12, lr}}",
    "    bne 0f",
    "    ldr sp, ={kernel} + {handlers} + 4 * \\handler",
    "    ldr sp, [sp]",
    "    bx sp",
    "0:",
    "    push {{r8, r9}}",
    "    mov r8, #\\index",
    "    b fatal_exception",
    ".endm",

    "die:",
    "    cpsid aif",
    "1:",
    "    wfi",
    "    b 1b",

    // r8 has the index of the exception. The stack has the real r8 and r9.
    "fatal_exception:",
    "    cpsid aif",
    "    push {{r0}}",
    "    ldr r0, =has_crashed",
    "    ldr r0, [r0]",
    "    cmp r0, #0",
    "    bne die",
    "    pop {{r0}}",
    "    ldr r9, =crash_registers",
    "    stmia r9, {{r0-r7}}",
    "    mov r1, r8",
    "    pop {{r8, r9}}",

    "    ldr r0, =has_crashed",
    "    mov r4, #1",
    "1:",
    "    ldrex r2, [r0]",
    "    strex r3, r4, [r0]",
    "    cmp r3, #0",
    "    bne 1b",

    "    push {{r1, r12, lr}}",
    "    adr r0, die",
    "    bl {stop_other_cores}",
    "    pop {{r1, r12, lr}}",

    "    mrs r2, spsr",
    "    mrs r3, cpsr",
    "    ldr r6, =crash_registers + 0x20",
    // The other registers are those of the mode that the exception comes from. User mode has the
    // same ones as system mode, but no way back.
    "    ands r4, r2, #0xF",
    "    moveq r4, #0xF",
    "    bic r5, r3, #0xF",
    "    orr r5, r5, r4",
    "    msr cpsr_c, r5",
    "    stmia r6!, {{r8-lr}}",
    "    msr cpsr_c, r3",
    "    str lr, [r6], #4",
    "    str r2, [r6], #4",
    "    mov r0, r6",

    "    mrc p15, 0, r4, c5, c0, 0", // DFSR
    "    mrc p15, 0, r5, c5, c0, 1", // IFSR
    "    mrc p15, 0, r6, c6, c0, 0", // FAR
    "    vmrs r7, fpexc",
    "    vmrs r8, fpinst",
    "    vmrs r9, fpinst2",
    "    bic r3, r7, #(1 << 31)", // An unfinished FPU exception would come up again.
    "    vmsr fpexc, r3",
    "    stmia r0, {{r4-r9}}",

    "    mov r0, #0",
    "    mcr p15, 0, r0, c7, c14, 0", // Write back and drop the data cache.
    "    mcr p15, 0, r0, c7, c10, 4",

    "    ldr r0, ={kernel} + {is_new_3ds}",
    "    ldrb r0, [r0]",
    "    cmp r0, #0",
    "    beq 2f",
    "    ldr r0, =0x97E10100", // Control register of the L2 cache.
    "    ldr r0, [r0]",
    "    tst r0, #1",
    "    beq 2f",
    "    ldr r0, =0xFFFF",
    "    ldr r2, =0x97E10730",
    "    str r0, [r2, #0x4C]", // Drop all ways.
    "1:",
    "    ldr r0, [r2]",
    "    tst r0, #1",
    "    bne 1b",
    "2:",

    // From here on a second data abort comes back to safecpy.
    "    msr cpsr_cxsf, #0xDF",
    "    ldr sp, ={kernel} + {stack_top}",
    "    ldr sp, [sp]",
    "    sub sp, sp, #{reserved_stack}",
    "    mov r0, #0",
    "    mcr p15, 0, r0, c7, c10, 5",
    "    ldr r0, =crash_registers",
    "    mrc p15, 0, r2, c0, c0, 5",
    "    bl {write_dump}",
    "    ldr r12, ={kernel} + {reboot}",
    "    ldr r12, [r12]",
    "    bx r12",

    ".balign 32",
    ".global undefined_instruction_handler",
    "undefined_instruction_handler:",
    // Mostly the first FPU instruction of a thread since it runs again.
    "    mrs sp, spsr",
    "    tst sp, #0x2F", // ARM code in user mode. Bit 4 is always set.
    "    bne 3f",
    "    ldr sp, [lr, #-4]",
    "    lsl sp, sp, #4",
    "    sub sp, sp, #0xC0000000",
    "    cmp sp, #0x30000000",
    "    bcs 3f",
    "    vmrs sp, fpexc",
    "    tst sp, #0x40000000",
    "    bne 3f",
    "    sub lr, lr, #4",
    "    srsdb sp!, #0x13",
    "    cps #0x13",
    "    stmdb sp, {{r0-r3, r11-lr}}^",
    "    sub sp, sp, #0x20",
    "    ldr r12, ={kernel} + {start_fpu}",
    "    ldr r12, [r12]",
    "    blx r12",
    "    ldmia sp, {{r0-r3, r11-lr}}^",
    "    nop",
    "    add sp, sp, #0x20",
    "    rfeia sp!",
    "3:",
    "    decide 1, 0",

    ".global prefetch_abort_handler",
    "prefetch_abort_handler:",
    "    ldr sp, ={break_program} + 3 * 4 + 4",
    "    cmp lr, sp",
    "    bne 3f",
    // Take the registers from the start of the supervisor call instead.
    "    sub sp, r0, #0x110",
    "    pop {{r0-r7, r12, lr}}",
    "    pop {{r8-r11}}",
    "    ldr lr, [sp, #8]!",
    "    ldr sp, [sp, #4]",
    "    msr spsr_cxsf, sp",
    "    tst sp, #0x20",
    "    addne lr, lr, #2",
    "3:",
    "    decide 2, 2",

    ".global data_abort_handler",
    "data_abort_handler:",
    "    ldr sp, ={kernel} + {stack_top}",
    "    ldr sp, [sp]",
    "    push {{r0-r12, lr}}",
    "    mrs r0, spsr",
    "    sub r1, lr, #8",
    "    bl {is_expected_abort}",
    "    cmp r0, #0",
    "    pop {{r0-r12, lr}}",
    "    beq 3f",
    // Go on behind the instruction with the condition flag and the register set for a failure.
    "    msr spsr_f, #(1 << 30)",
    "    mov r12, #0",
    "    subs pc, lr, #4",
    "3:",
    "    decide 3, 3",
    ".ltorg",
    ".purgem decide",
    ".fpu softvfp",

    ".section .bss.exceptions, \"aw\", %nobits",
    ".balign 4",
    "crash_registers: .skip {register_dump_size}",
    "has_crashed: .skip 4",
    ".text",
    kernel = sym KERNEL,
    stack_top = const offset_of!(Kernel, exception_stack_top),
    handlers = const offset_of!(Kernel, original_handlers),
    is_new_3ds = const offset_of!(Kernel, is_new_3ds),
    start_fpu = const offset_of!(Kernel, symbols) + offset_of!(Symbols, start_fpu),
    reboot = const offset_of!(Kernel, symbols) + offset_of!(Symbols, reboot),
    reserved_stack = const RESERVED_STACK,
    register_dump_size = const crash::REGISTER_DUMP_SIZE,
    is_fatal = sym is_exception_fatal,
    is_expected_abort = sym is_expected_data_abort,
    write_dump = sym write_dump,
    stop_other_cores = sym cpu::stop_other_cores,
    break_program = sym break_program,
);

unsafe extern "C" {
    pub fn undefined_instruction_handler();
    pub fn prefetch_abort_handler();
    pub fn data_abort_handler();
}

/// Crashes the program that makes the supervisor call, with its registers from before the call.
#[doc(alias = "Break")]
#[unsafe(naked)]
pub unsafe extern "C" fn break_program() -> ! {
    // The handler for prefetch aborts knows the address of the last instruction.
    naked_asm!(
        "bic r0, sp, #0xF00",
        "bic r0, r0, #0xFF",
        "add r0, r0, #0x1000",
        "bkpt 0xFFFF",
    )
}

/// Copies bytes until one cannot be read. Returns how many it has copied, at least one of them
/// without looking at `size`.
///
/// # Safety
///
/// `target` has to be writable.
#[doc(alias = "safecpy")]
#[unsafe(naked)]
unsafe extern "C" fn copy_readable(target: *mut u8, source: u32, size: u32) -> u32 {
    // A data abort in here goes on behind the instruction, with r12 set to zero.
    naked_asm!(
        "push {{r4, lr}}",
        "mov r3, #0",
        "mov r12, #1",
        "1:",
        "ldrb r4, [r1, r3]",
        "cmp r12, #0",
        "beq 2f",
        "strb r4, [r0, r3]",
        "add r3, r3, #1",
        "cmp r3, r2",
        "blo 1b",
        "2:",
        "mov r0, r3",
        "pop {{r4, pc}}",
    )
}

const COPY_READABLE_SIZE: u32 = 12 * 4;

const MODE_MASK: u32 = 0x1F;
const USER_MODE: u32 = 0x10;

/// Whether the address of a data abort is in code that expects it.
#[doc(alias = "isDataAbortExceptionRangeControlled")]
extern "C" fn is_expected_data_abort(spsr: u32, address: u32) -> bool {
    let symbols = &kernel().symbols;
    let copy_readable = (copy_readable as *const ()).expose_provenance() as u32;
    spsr & crash::THUMB == 0
        && spsr & MODE_MASK != USER_MODE
        && ((symbols.user_copy_start..symbols.user_copy_end).contains(&address)
            || (copy_readable..copy_readable + COPY_READABLE_SIZE).contains(&address))
}

/// Whether to show the crash screen instead of what the kernel does.
#[doc(alias = "isExceptionFatal")]
extern "C" fn is_exception_fatal(spsr: u32, registers: &[u32; 14], exception: u32) -> bool {
    let options = parameters().info.options;
    if options.contains(Options::DISABLE_ARM11_EXCEPTION_HANDLERS) {
        return false;
    }
    if spsr & MODE_MASK != USER_MODE {
        return true;
    }

    let caller = Caller::new();
    let process = caller.try_process();
    let handler_of_thread = caller
        .try_thread()
        .and_then(|thread| UserHandler::of(thread));
    if let Some(handler) = handler_of_thread {
        return process.is_none_or(|process| !handler.is_valid(process));
    }
    let Some(process) = process else {
        return true;
    };
    if process.is_debugged() {
        return false;
    }
    if let Some(handler) = process
        .main_thread()
        .and_then(|thread| UserHandler::of(thread))
    {
        return !handler.is_valid(process);
    }
    // The HOME menu has a bug that leads to this.
    let is_home_menu_bug = exception == ExceptionType::DataAbort as u32
        && process
            .try_code_set()
            .is_some_and(|code_set| field!(code_set, name).starts_with(b"menu\0"))
        && [registers[0], registers[2], registers[5], registers[7]] == [0x3FFF, 0, 2, 1];
    !is_home_menu_bug
}

/// What a program has set to handle its own exceptions.
struct UserHandler {
    function: u32,
    /// End of the stack, or 1 for the stack that the thread uses.
    stack: u32,
    /// Buffer for the registers, or 0 or 1 for the stack.
    buffer: u32,
}

impl UserHandler {
    /// The handler in the local storage of a thread.
    fn of(thread: Object<'_, luma_k11::objects::Thread>) -> Option<Self> {
        const OFFSET: u32 = 0x40;
        let storage = thread.local_storage();
        if storage == 0 {
            return None;
        }
        let storage: *const [u32; 3] = ptr::with_exposed_provenance((storage + OFFSET) as usize);
        // SAFETY: the kernel maps the local storage of a thread for as long as it lives.
        let [function, stack, buffer] = unsafe { storage.read_volatile() };
        (function != 0).then_some(Self {
            function,
            stack,
            buffer,
        })
    }

    #[doc(alias = "checkExceptionHandlerValidity")]
    fn is_valid(&self, process: Object<'_, Process>) -> bool {
        let memory = process.memory();
        let is_writable = |address| {
            let read_write = Permissions::READ | Permissions::WRITE;
            memory
                .query(address)
                .is_some_and(|permissions| permissions.contains(read_write))
        };
        let permissions = memory.user_permissions(self.function);
        (self.stack == 1 || is_writable(self.stack))
            && (self.buffer <= 1 || is_writable(self.buffer))
            && permissions.contains(Permissions::READ | Permissions::EXECUTE)
    }
}

/// Appends to the crash dump, which is in uncached memory. That only allows aligned access.
struct DumpWriter {
    next: *mut u8,
}

impl DumpWriter {
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            // SAFETY: nothing else is in this memory, and the dump is smaller.
            unsafe {
                self.next.write_volatile(*byte);
                self.next = self.next.add(1);
            }
        }
    }

    /// Copies up to `size` bytes, as far as they can be read. Returns how many.
    fn memory(&mut self, address: u32, size: u32) -> u32 {
        // SAFETY: as above.
        unsafe {
            let copied = copy_readable(self.next, address, size);
            self.next = self.next.add(copied as usize);
            copied
        }
    }
}

/// Writes the crash dump that the next start saves to a file.
#[doc(alias = "fatalExceptionHandlersMain")]
extern "C" fn write_dump(
    registers: &mut [u32; crash::REGISTER_COUNT],
    exception: u32,
    cpu_id: u32,
) {
    let cpsr = registers[16];
    let address = crash::faulting_address(registers[15], cpsr, exception);
    registers[15] = address;
    let stack = registers[13];

    let dump: *mut DumpHeader =
        ptr::with_exposed_provenance_mut(cpu::uncached(DUMP_ADDRESS) as usize);
    // SAFETY: the memory is free, see `DumpWriter`.
    let next = unsafe { dump.add(1).cast() };
    let mut writer = DumpWriter { next };
    for register in registers {
        writer.bytes(&register.to_le_bytes());
    }
    let code_dump_size = crash::code_dump_start(address, cpsr)
        .map_or(0, |start| writer.memory(start, crash::CODE_DUMP_SIZE));
    let stack_dump_size = writer.memory(stack, 0x1000 - (stack & 0xFFF));

    let mut additional_data_size = 0;
    let caller = Caller::new();
    if let Some(code_set) = caller
        .try_process()
        .and_then(|process| process.try_code_set())
    {
        writer.bytes(&field!(code_set, name));
        writer.bytes(&title_id(code_set).to_le_bytes());
        additional_data_size = 16;
    }

    let register_dump_size = crash::REGISTER_DUMP_SIZE as u32;
    let header = DumpHeader {
        magic: DumpHeader::MAGIC,
        version_minor: DumpHeader::VERSION_MINOR,
        version_major: DumpHeader::VERSION_MAJOR,
        processor: 11,
        core: cpu_id as u16 & 0xF,
        exception,
        total_size: size_of::<DumpHeader>() as u32
            + register_dump_size
            + code_dump_size
            + stack_dump_size
            + additional_data_size,
        register_dump_size,
        code_dump_size,
        stack_dump_size,
        additional_data_size,
    };
    // SAFETY: as above, and the address is aligned.
    unsafe { dump.write_volatile(header) };
}
