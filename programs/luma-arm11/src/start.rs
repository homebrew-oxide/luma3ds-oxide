// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Entry point of the helper on the ARM11.

use core::sync::atomic::{AtomicU32, Ordering};

use luma_abi::arm11::{
    ENTRY_ADDRESS, FIRMLAUNCH_STUB_ADDRESS, Framebuffers, InitScreens, Operation,
    PARAMETERS_ADDRESS,
};

use crate::lcd::{self, Bus};

core::arch::global_asm!(
    ".section .text.start, \"ax\", %progbits",
    ".arm",
    ".global _start",
    "_start:",
    "    b 1f",
    // The ARM9 writes its requests here, see `luma_abi::arm11::OPERATION_ADDRESS`.
    ".global arm11_operation",
    "arm11_operation:",
    "    .word 0",
    "1:",
    // Supervisor mode without interrupts.
    "    cpsid aif, #0x13",
    // Turn off the MMU and both caches.
    "    ldr r0, =0x54078",
    "    mcr p15, 0, r0, c1, c0, 0",
    // Turn on instruction folding, branch prediction and the return stack.
    "    mov r0, #0xF",
    "    mcr p15, 0, r0, c1, c0, 1",
    // Drop what is in the caches and wait for the memory.
    "    mov r0, #0",
    "    mcr p15, 0, r0, c7, c5, 4",
    "    mcr p15, 0, r0, c7, c7, 0",
    "    mcr p15, 0, r0, c7, c10, 4",
    "    ldr sp, =__stack_top__",
    "    mov fp, #0",
    "    ldr r0, =__bss_start__",
    "    ldr r1, =__bss_end__",
    "    mov r2, #0",
    "2:",
    "    cmp r0, r1",
    "    strlo r2, [r0], #4",
    "    blo 2b",
    "    b {main}",
    "    .ltorg",
    ".text",
    main = sym main,
);

// What the ARM11 runs while the sections of the next firmware overwrite this program. It says that
// it is done, waits for the entry point and jumps there. It has to work at any address.
core::arch::global_asm!(
    ".section .text.firmlaunch_stub, \"ax\", %progbits",
    ".arm",
    ".global firmlaunch_stub",
    ".global firmlaunch_stub_end",
    "firmlaunch_stub:",
    "    str r0, [r1]",
    "    mov r0, #{fcram_end}",
    "1:",
    "    ldr r1, [r0, #-4]",
    "    cmp r1, #0",
    "    beq 1b",
    "    bx r1",
    "firmlaunch_stub_end:",
    ".text",
    fcram_end = const ENTRY_ADDRESS + 4,
);

unsafe extern "C" {
    #[link_name = "arm11_operation"]
    safe static OPERATION: AtomicU32;
    static firmlaunch_stub: u32;
    static firmlaunch_stub_end: u32;
}

struct Registers;

impl Bus for Registers {
    fn read(&mut self, address: u32) -> u32 {
        // SAFETY: `lcd` only reads registers of the screens and of the GPU.
        unsafe { core::ptr::without_provenance::<u32>(address as usize).read_volatile() }
    }

    fn write(&mut self, address: u32, value: u32) {
        // SAFETY: `lcd` only writes registers of the screens and of the GPU. The only memory that
        // those reach are the frames, which the ARM9 gives.
        unsafe { core::ptr::without_provenance_mut::<u32>(address as usize).write_volatile(value) }
    }
}

/// The argument of the current request.
fn parameter<T: Copy>() -> T {
    // SAFETY: the ARM9 has written the argument before the request and waits. The memory is aligned,
    // and every bit pattern is a value of the types that this is used with.
    unsafe { core::ptr::without_provenance::<T>(PARAMETERS_ADDRESS as usize).read_volatile() }
}

/// Moves the waiting code out of the way of the next firmware and stays there.
fn prepare_for_firmlaunch() -> ! {
    let start = &raw const firmlaunch_stub;
    let end = &raw const firmlaunch_stub_end;
    let target = core::ptr::without_provenance_mut::<u32>(FIRMLAUNCH_STUB_ADDRESS as usize);
    let words = (end.addr() - start.addr()) / 4;
    // SAFETY: the words between the symbols are the stub. The target is free memory behind the
    // parameters, the entry point is the last word of the FCRAM, and the caches are off, so the
    // copy can run right away.
    unsafe {
        for index in 0..words {
            target
                .add(index)
                .write_volatile(start.wrapping_add(index).read_volatile());
        }
        core::ptr::without_provenance_mut::<u32>(ENTRY_ADDRESS as usize).write_volatile(0);
        let stub: extern "C" fn(u32, &AtomicU32) -> ! =
            core::mem::transmute(FIRMLAUNCH_STUB_ADDRESS as usize);
        stub(Operation::Ready as u32, &OPERATION)
    }
}

extern "C" fn main() -> ! {
    let bus = &mut Registers;
    OPERATION.store(Operation::Ready as u32, Ordering::Release);
    loop {
        let Some(operation) = Operation::from_raw(OPERATION.load(Ordering::Acquire)) else {
            // Upstream takes an unknown number for done too.
            OPERATION.store(Operation::Ready as u32, Ordering::Release);
            continue;
        };
        match operation {
            Operation::Ready => continue,
            Operation::InitScreens => lcd::init(bus, &parameter::<InitScreens>()),
            Operation::SetupFramebuffers => {
                lcd::set_framebuffers(bus, &parameter::<[Framebuffers; 2]>());
            }
            Operation::ClearScreens => lcd::clear(bus, &parameter::<Framebuffers>()),
            Operation::SwapFramebuffers => lcd::swap(bus, parameter::<u8>() != 0),
            Operation::UpdateBrightness => lcd::set_brightness(bus, parameter::<u32>()),
            Operation::DeinitScreens => lcd::deinit(bus),
            Operation::ZeroFillBacklightRegisters => lcd::zero_fill_backlight(bus),
            Operation::PrepareForFirmlaunch => prepare_for_firmlaunch(),
        }
        OPERATION.store(Operation::Ready as u32, Ordering::Release);
    }
}
