// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2016-2020 Aurora Wright, TuxSH
//! Entry point of the first stage.

use core::ptr;

use luma_arm9_hw::soc::Model;
use luma_boot::{BootRomStatus, InvalidLoader, Launch, Loader};
use luma_crypto::{Keys, set_up_boot_rom_key_slots};

core::arch::global_asm!(
    ".section .text.start, \"ax\", %progbits",
    ".arm",
    ".global _start",
    "_start:",
    // Supervisor mode without interrupts.
    "    msr cpsr_cxsf, #0xD3",
    // The boot ROM passes no arguments. It leaves r0 to r2 at zero and its own MPU regions, which
    // tell it apart from every other loader.
    "    cmp r0, #0",
    "    cmpeq r1, #0",
    "    cmpeq r2, #0",
    "    ldreq r4, =0x20000035",
    "    mrceq p15, 0, r5, c6, c0, 0",
    "    cmpeq r4, r5",
    "    mrceq p15, 0, r5, c6, c5, 0",
    "    ldreq r4, =0x07FF801D",
    "    cmpeq r4, r5",
    "    mrceq p15, 0, r5, c6, c7, 0",
    "    ldreq r4, =0x1FFFE019",
    "    cmpeq r4, r5",
    "    ldreq r2, =0xB002",
    "    mov r9, r0",
    "    mov r10, r1",
    "    mov r11, r2",
    "    ldr sp, =__stack_top__",
    // Turn off the DTCM, both caches and the MPU.
    "    mrc p15, 0, r4, c1, c0, 0",
    "    bic r4, r4, #(1 << 16)",
    "    bic r4, r4, #(1 << 12)",
    "    bic r4, r4, #(1 << 2)",
    "    bic r4, r4, #(1 << 0)",
    "    mcr p15, 0, r4, c1, c0, 0",
    // Drop what is in the caches and drain the write buffer.
    "    mov r4, #0",
    "    mcr p15, 0, r4, c7, c5, 0",
    "    mcr p15, 0, r4, c7, c6, 0",
    "    mcr p15, 0, r4, c7, c10, 4",
    // Allow every access in all regions.
    "    ldr r0, =0x33333333",
    "    mcr p15, 0, r0, c5, c0, 2",
    "    mcr p15, 0, r0, c5, c0, 3",
    "    ldr r0, =0xFFFF001D", // 32 KiB, boot ROM
    "    ldr r1, =0xFFF0001B", // 16 KiB, DTCM
    "    ldr r2, =0x01FF801D", // 32 KiB, ITCM
    "    ldr r3, =0x08000027", // 1 MiB, memory of the ARM9
    "    ldr r4, =0x10000029", // 2 MiB, registers
    "    ldr r5, =0x20000035", // 128 MiB, FCRAM
    "    ldr r6, =0x1FF00027", // 1 MiB, DSP memory and AXI WRAM
    "    ldr r7, =0x1800002D", // 8 MiB, VRAM
    "    mcr p15, 0, r0, c6, c0, 0",
    "    mcr p15, 0, r1, c6, c1, 0",
    "    mcr p15, 0, r2, c6, c2, 0",
    "    mcr p15, 0, r3, c6, c3, 0",
    "    mcr p15, 0, r4, c6, c4, 0",
    "    mcr p15, 0, r5, c6, c5, 0",
    "    mcr p15, 0, r6, c6, c6, 0",
    "    mcr p15, 0, r7, c6, c7, 0",
    // Regions 0, 3 and 5 are cached and buffered.
    "    mov r8, #0x29",
    "    mcr p15, 0, r8, c3, c0, 0",
    "    mcr p15, 0, r8, c2, c0, 0",
    "    mcr p15, 0, r8, c2, c0, 1",
    "    ldr r1, =0xFFF0000A",
    "    mcr p15, 0, r1, c9, c1, 0",
    // Turn on ITCM, DTCM, high exception vectors, both caches and the MPU.
    "    mrc p15, 0, r0, c1, c0, 0",
    "    orr r0, r0, #(1 << 18)",
    "    orr r0, r0, #(1 << 16)",
    "    orr r0, r0, #(1 << 13)",
    "    orr r0, r0, #(1 << 12)",
    "    orr r0, r0, #(1 << 2)",
    "    orr r0, r0, #(1 << 0)",
    "    mcr p15, 0, r0, c1, c0, 0",
    "    ldr r0, =__bss_start__",
    "    ldr r1, =__bss_end__",
    "    mov r2, #0",
    "1:",
    "    cmp r0, r1",
    "    strlo r2, [r0], #4",
    "    blo 1b",
    "    mov r0, r9",
    "    mov r1, r10",
    "    mov r2, r11",
    "    b {main}",
    "    .ltorg",
    ".text",
    main = sym main,
);

/// Gets the arguments of the loader and a number that says which kind of loader it was.
extern "C" fn main(argument_count: i32, arguments: *const *const u8, magic: u32) -> ! {
    // SAFETY: the loader keeps its promises about the arguments that come with the magic number.
    let launch = unsafe { read_arguments(argument_count, arguments, magic) };
    // Other loaders set the keys, or only start us after another one did.
    let is_from_boot_rom = magic == 0xB002 && launch.is_ok();
    let keys = if is_from_boot_rom {
        set_up_boot_rom_key_slots(&Keys::BUILT_IN, Model::detect())
    } else {
        Ok(())
    };
    // The arguments may be in the ITCM, so this comes after them.
    //
    // SAFETY: nothing uses the ITCM yet.
    unsafe { load_itcm() };
    crate::run(launch, keys)
}

/// # Safety
///
/// The arguments must be those that [`Loader::detect`] expects with `magic`.
unsafe fn read_arguments(
    argument_count: i32,
    arguments: *const *const u8,
    magic: u32,
) -> Result<Launch, InvalidLoader> {
    // SAFETY: registers of the boot ROM in the AXI WRAM, which nothing has overwritten yet.
    let status = unsafe {
        BootRomStatus {
            media: ptr::with_exposed_provenance::<[u8; 4]>(BootRomStatus::MEDIA_ADDRESS)
                .read_volatile(),
            partitions: ptr::with_exposed_provenance::<[u32; 2]>(BootRomStatus::PARTITIONS_ADDRESS)
                .read_volatile(),
        }
    };
    // SAFETY: the caller promises that the loader passed what belongs to `magic`.
    unsafe {
        Ok(match Loader::detect(argument_count, magic)? {
            Loader::Payload => Launch::from_payload_loader(until_zero(*arguments), &status),
            Loader::Firmware => {
                let title = (*arguments.add(1)).cast::<[u16; 8]>().read_unaligned();
                let title = title.map(|unit| unit as u8);
                Launch::from_firmware(until_zero((*arguments).cast()), title)
            }
            Loader::BootRom => Launch::from_boot_rom(&status),
        })
    }
}

/// # Safety
///
/// Everything from `start` up to the first zero must be readable.
unsafe fn until_zero<T: Copy + Default + PartialEq>(start: *const T) -> impl Iterator<Item = T> {
    (0..)
        // SAFETY: forwarded to the caller. The iterator ends at the zero.
        .map(move |index| unsafe { start.add(index).read() })
        .take_while(|value| *value != T::default())
}

/// Fills the ITCM from its image and zeroes the rest.
///
/// # Safety
///
/// No code or data in the ITCM may be in use.
unsafe fn load_itcm() {
    unsafe extern "C" {
        #[link_name = "__itcm_start__"]
        static mut START: u32;
        #[link_name = "__itcm_lma__"]
        static IMAGE: u32;
        #[link_name = "__itcm_bss_start__"]
        static mut BSS_START: u32;
        #[link_name = "__itcm_end__"]
        static mut END: u32;
    }
    let (start, bss_start, end) = (&raw mut START, &raw mut BSS_START, &raw mut END);
    let words = |start: *mut u32, end: *mut u32| (end.addr() - start.addr()) / 4;
    // SAFETY: the linker script puts the symbols at the borders of the image and of the ITCM.
    unsafe {
        ptr::copy_nonoverlapping(&raw const IMAGE, start, words(start, bss_start));
        ptr::write_bytes(bss_start, 0, words(bss_start, end));
    }
}

/// The compiler calls this for each fence. The ARM9 has one core, so there is nothing to wait for.
#[unsafe(no_mangle)]
extern "C" fn __sync_synchronize() {}
