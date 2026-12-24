/* SPDX-License-Identifier: GPL-3.0-or-later */
/* Copyright (C) 2016-2020 Aurora Wright, TuxSH */

/* Loaded to the VRAM. The extension moves itself to the memory of the system and
   maps itself to its address from there. */

OUTPUT_ARCH(arm)
ENTRY(_start)

MEMORY
{
    /* The system modules of the FIRM follow. */
    vram : ORIGIN = 0x18000000, LENGTH = 0x18180000 - 0x18000000
    main : ORIGIN = 0x70000000, LENGTH = 1M
}

PHDRS
{
    main PT_LOAD;
}

__start__ = ORIGIN(main);

SECTIONS
{
    .text :
    {
        KEEP(*(.text.start))
        *(.text .text.*)
        . = ALIGN(32);
    } >main AT>vram :main

    .rodata :
    {
        *(.rodata .rodata.*)
        . = ALIGN(8);
    } >main AT>vram

    .data :
    {
        *(.data .data.*)
        . = ALIGN(32);
    } >main AT>vram

    .bss (NOLOAD) :
    {
        . = ALIGN(32);
        __bss_start__ = ABSOLUTE(.);
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(0x1000);
        __bss_end__ = ABSOLUTE(.);
        __end__ = ABSOLUTE(.);
    } >main :NONE

    /DISCARD/ :
    {
        *(.ARM.exidx .ARM.exidx.* .ARM.extab .ARM.extab.*)
        *(.eh_frame .eh_frame_hdr .comment .note .note.* .group)
    }
}
