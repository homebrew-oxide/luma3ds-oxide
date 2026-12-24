// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2025 Aurora Wright, TuxSH
//! Kernel of the ARM11 in firmware that runs 3DS titles.

use luma_abi::kext::{BASE_ADDRESS, LOAD_ADDRESS, header};

use crate::code::{Code, back};
use crate::{PatchError, Result};

/// Address of the page with the exception vectors.
const EXCEPTION_PAGE: u32 = 0xFFFF_0000;
/// Bits of a branch instruction that hold the distance, as bytes.
const BRANCH_MASK: u32 = 0xFF_FFFF << 2;
const NOP: u32 = 0xE1A0_0000;
/// `ldr pc, [pc, #-4]`, which jumps to the address in the next word.
const JUMP: u32 = 0xE51F_F004;

/// `bl` from one address to another.
#[doc(alias = "MAKE_BRANCH_LINK")]
fn branch_link(from: u32, to: u32) -> u32 {
    let distance = (to.wrapping_sub(from) as i32 >> 2) - 2;
    0xEB00_0000 | distance as u32 & 0xFF_FFFF
}

/// Where an exception vector at `address` jumps to. The kernel is below the vectors.
fn vector_target(address: u32, instruction: u32) -> u32 {
    let distance = ((instruction & 0xFF_FFFF) << 2).wrapping_neg() & BRANCH_MASK;
    address.wrapping_sub(distance).wrapping_add(8)
}

/// Bytes that a function takes from the stack with `push` and `sub sp, sp, #size`.
#[doc(alias = "computeArmFrameSize")]
fn frame_size(code: &Code<'_>, function: usize) -> Result<u32> {
    let push = code.seek(function, |word| word >> 16 == 0xE92D)?;
    let registers = (code.word(push)? & 0xFFFF).count_ones();
    let subtract = code.seek(push, |word| word >> 8 == 0xE2_4DD0)?;
    Ok(4 * registers + (code.word(subtract)? & 0xFF))
}

/// The kernel, and what the patches need to know about it.
pub struct Kernel11<'a> {
    code: Code<'a>,
    /// Address of the first byte.
    base_address: u32,
    /// Offset of the page at [`EXCEPTION_PAGE`].
    exception_page: usize,
    /// Offset of the first unused word in the exception page.
    free_space: usize,
    /// Offset of the table with the functions of the system calls.
    system_calls: usize,
}

impl<'a> Kernel11<'a> {
    #[doc(alias = "getKernel11Info")]
    pub fn new(kernel: &'a mut [u8]) -> Result<Self> {
        let code = Code(kernel);
        let exception_page = back(code.find(&[0x00, 0xB0, 0x9C, 0xE5])?, 4 * 0xB)?;

        // The code at the vector for system calls ends with the address of the handler. It is
        // always in the first 64 KiB, which gives the base address.
        let entry = vector_target(EXCEPTION_PAGE + 8, code.word(exception_page + 8)?);
        let base_address = entry & 0xFFFF_0000;
        let handler = code.word((entry - base_address) as usize + 8)?;
        let handler = handler.wrapping_sub(base_address) as usize;
        // The table follows the handler and starts with zero, as there is no system call 0.
        let system_calls = code.seek(handler, |word| word == 0)?;

        let mut free_space = exception_page;
        while free_space < exception_page + 0x1000 && code.word(free_space)? != u32::MAX {
            free_space += 4;
        }

        Ok(Self {
            code,
            base_address,
            exception_page,
            free_space,
            system_calls,
        })
    }

    fn system_call(&self, number: usize) -> Result<usize> {
        let address = self.code.word(self.system_calls + 4 * number)?;
        Ok(address.wrapping_sub(self.base_address) as usize)
    }

    /// Puts a call to `target` at `offset`, both in the address space of the kernel.
    fn hook(&mut self, offset: usize, target: u32) -> Result {
        let address = self.base_address.wrapping_add(offset as u32);
        self.code.set_word(offset, branch_link(address, target))
    }

    /// Makes the kernel call its extension. Returns the addresses of the exception handlers that
    /// the extension replaces, for its parameters.
    #[doc(alias = "installK11Extension")]
    pub fn install_extension(&mut self) -> Result<[u32; 4]> {
        let veneers = self.free_space;
        let veneer_address = EXCEPTION_PAGE + (veneers - self.exception_page) as u32;
        let targets = [
            LOAD_ADDRESS + header::START_PHYSICAL,
            BASE_ADDRESS + header::START,
            BASE_ADDRESS + header::BIND_SGI0_HOOK,
            BASE_ADDRESS + header::CONFIG_HOOK,
        ];
        for (index, target) in targets.into_iter().enumerate() {
            self.code.set_word(veneers + 8 * index, JUMP)?;
            self.code.set_word(veneers + 8 * index + 4, target)?;
        }
        self.free_space += 8 * targets.len();

        // The setup of the MMU runs at physical addresses, where only the distance inside of the
        // section counts.
        let mmu = self.code.find(&[0x02, 0xC2, 0xA0, 0xE3, 0xFF])?;
        let call = branch_link(mmu as u32, veneers as u32);
        self.code.set_word(mmu, call)?;

        // Setup of the memory regions in the FCRAM.
        let layout = self.code.find(&[
            0x08, 0x00, 0xA4, 0xE5, 0x02, 0x10, 0x80, 0xE0, 0x08, 0x10, 0x84, 0xE5,
        ])?;
        self.hook(layout + 8, veneer_address + 8)?;

        // Two instructions before the kernel allows interrupts, there is a nop.
        let idle = self.code.find(&[
            0x00, 0x00, 0xA0, 0xE1, 0x03, 0xF0, 0x20, 0xE3, 0xFD, 0xFF, 0xFF, 0xEA,
        ])?;
        let interrupts = back(self.code.seek_back(idle, 0xF108_0080)?, 8)?;
        self.hook(interrupts, veneer_address + 16)?;

        // Four instructions after the next nop, the configuration memory is filled in.
        let configuration = self.code.seek(interrupts, |word| word == NOP)? + 16;
        self.hook(configuration, veneer_address + 24)?;

        let mut handlers = [0; 4];
        for (index, handler) in (0u32..).zip(&mut handlers) {
            let vector = 4 * (1 + index);
            let instruction = self.code.word(self.exception_page + vector as usize)?;
            let entry = vector_target(EXCEPTION_PAGE + vector, instruction);
            let literal = entry.wrapping_sub(self.base_address).wrapping_add(8) as usize;
            *handler = self.code.word(literal)?;
            let replacement = BASE_ADDRESS + header::EXCEPTION_HANDLERS + 4 * index;
            self.code.set_word(literal, replacement)?;
        }
        Ok(handlers)
    }

    /// Patches system calls and what the kernel does on errors.
    #[doc(alias = "patchKernel11")]
    pub fn patch(&mut self, new_3ds: bool) -> Result {
        // ControlMemory allows more to the process with the ID 1. Let an additional parameter
        // decide. Only the handler of the system call uses the function, and the extension
        // replaces it.
        let call = self.system_call(1)? + 20;
        let distance = (self.code.word(call)? << 8) as i32 >> 6;
        let function = call.wrapping_add_signed(distance as isize).wrapping_add(8);
        let check = self.code.seek_all(function, |[compare, set]| {
            compare & 0xFFF0_FFFF == 0xE350_0001 && set & 0xFFFF_0FFF == 0x13A0_0000
        })?;
        let load = back(check, 8)?;
        let register = self.code.word(load)? & 0xF000;
        let parameter = 8 + frame_size(&self.code, function)?;
        // ldr rX, [sp, #parameter]
        self.code
            .set_word(load, 0xE59D_0000 | register | parameter)?;

        // DebugActiveProcess: tst r1, #1 becomes movs r1, #1.
        let function = self.system_call(0x60)?;
        let test = self.code.seek(function, |word| word == 0xE311_0001)?;
        self.code.set_word(test, 0xE3B0_1001)?;

        // KernelSetState: type 6 works without its check.
        let function = self.system_call(0x7C)?;
        let words = [0xE5D0_0001, 0xE350_0000];
        let check = self.code.seek_all(function, |found| found == words)?;
        self.code.set_word(check + 8, NOP)?;

        // A panic stops at a breakpoint, bkpt 0xFFFE.
        let panic = self.code.find(&[0x02, 0x0B, 0x44, 0xE2])?;
        self.code.set_word(back(panic, 24)?, 0xE12F_FF7E)?;

        // Programs can always have exception handlers.
        let flag = self
            .code
            .seek(self.exception_page, |word| word == 0x0960_07F9)?;
        let replacement = BASE_ADDRESS + header::ENABLE_USER_EXCEPTION_HANDLERS;
        self.code.set_word(flag + 4, replacement)?;

        let reschedule = self.code.find(&[
            0x34, 0x20, 0xD4, 0xE5, 0x00, 0x00, 0x55, 0xE3, 0x80, 0x00, 0xA0, 0x13,
        ])?;
        let start = back(reschedule, 20)?;
        self.code.set_word(start, JUMP)?;
        self.code
            .set_word(start + 4, BASE_ADDRESS + header::DEBUG_RESCHEDULE)?;

        if new_3ds {
            // SetProcessIdealProcessor and CreateThread allow the two additional cores to all
            // programs, not only to those in the BASE memory region. A kernel without these checks
            // is no error.
            let mut offset = 0;
            for _ in 0..2 {
                let words = [0xE352_0C03, 0x0A00_0003];
                let Ok(check) = self.code.seek_all(offset, |found| found == words) else {
                    break;
                };
                self.code.set_word(check + 4, 0xEA00_0003)?;
                offset = check;
            }
        }
        Ok(())
    }
}

/// Tells the kernel the size and the number of the system modules that it starts.
#[doc(alias = "patchK11ModuleLoading")]
pub fn patch_module_loading(
    kernel: &mut [u8],
    old_size: u32,
    new_size: u32,
    module_count: u8,
) -> Result {
    let mut code = Code(kernel);
    let loading = code.find(&[0xE2, 0x05, 0x00, 0x57])?;
    code.write(loading + 1, &[module_count])?;

    let start = code.seek(back(loading, 3)?, |word| word == 0xE59F_0000)? + 8;
    code.set_word(start + 4, code.word(start)?.wrapping_add(new_size))?;
    let size = code.seek(start, |word| word == old_size)?;
    let rounded = new_size.checked_next_multiple_of(0x200).ok_or(PatchError)?;
    code.set_word(size, rounded)?;

    // GetSystemInfo returns the number too.
    let count = code.find(&[0x06, 0xA0, 0xE1, 0xF2])?;
    code.write(count + 0xB, &[module_count])
}
