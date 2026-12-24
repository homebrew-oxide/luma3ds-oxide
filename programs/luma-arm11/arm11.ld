/* SPDX-License-Identifier: GPL-3.0-or-later */
/* Copyright (C) 2016-2020 Aurora Wright, TuxSH */

OUTPUT_ARCH(arm)
ENTRY(_start)

PHDRS
{
    main PT_LOAD;
}

__stack_top__ = 0x1FFFE000;
__stack_bottom__ = 0x1FFFD000;

SECTIONS
{
    . = 0x1FF80000;

    .text :
    {
        KEEP(*(.text.start))
        *(.text .text.*)
        . = ALIGN(32);
    } :main

    .rodata :
    {
        *(.rodata .rodata.*)
        . = ALIGN(8);
    }

    .data :
    {
        *(.data .data.*)
        . = ALIGN(32);
    }

    .bss (NOLOAD) :
    {
        . = ALIGN(32);
        __bss_start__ = ABSOLUTE(.);
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(8);
        __bss_end__ = ABSOLUTE(.);
    } :NONE

    /DISCARD/ :
    {
        *(.ARM.exidx .ARM.exidx.* .ARM.extab .ARM.extab.*)
        *(.eh_frame .eh_frame_hdr .comment .note .note.* .group)
    }
}

ASSERT(__bss_end__ <= __stack_bottom__, "the program reaches its stack")
