/* SPDX-License-Identifier: GPL-3.0-or-later */
/* Copyright (C) 2016-2020 Aurora Wright, TuxSH */

/* Everything is loaded to the memory of the ARM9. The start of the program then
   copies the part for the ITCM, which stays when a firmware or a payload replaces
   the rest. The three segments have to follow each other without a gap, because a
   section of a FIRM is one block. */

OUTPUT_ARCH(arm)
ENTRY(_start)

PHDRS
{
    crt0 PT_LOAD;
    itcm PT_LOAD;
    main PT_LOAD;
}

MEMORY
{
    main : ORIGIN = 0x08006000, LENGTH = 0x080F0000 - 0x08006000
    /* The boot ROM leaves this part of the ITCM unused. */
    itcm : ORIGIN = 0x01FF8000, LENGTH = 0x01FFB800 - 0x01FF8000
}

__stack_top__ = 0x08100000;
__stack_bottom__ = 0x080F0000;
__itcm_stack_top__ = 0x01FFB800;
__itcm_stack_bottom__ = 0x01FFA800;

SECTIONS
{
    .crt0 :
    {
        KEEP(*(.text.start))
        . = ALIGN(32);
    } >main :crt0

    .itcm_loadable :
    {
        __itcm_start__ = ABSOLUTE(.);
        KEEP(*(.itcm.text.start))
        *(.itcm.text .itcm.text.*)
        *(.itcm.rodata .itcm.rodata.*)
        . = ALIGN(4);
        *(.itcm.data .itcm.data.*)
        . = ALIGN(32);
    } >itcm AT>main :itcm
    __itcm_lma__ = LOADADDR(.itcm_loadable);

    .itcm_bss (NOLOAD) :
    {
        . = ALIGN(32);
        __itcm_bss_start__ = ABSOLUTE(.);
        *(.itcm.bss .itcm.bss.*)
        . = ALIGN(32);
        __itcm_end__ = ABSOLUTE(.);
    } >itcm :NONE

    .text :
    {
        *(.text .text.*)
        . = ALIGN(8);
    } >main AT>main :main

    .rodata :
    {
        *(.rodata .rodata.*)
        . = ALIGN(8);
    } >main AT>main

    .data :
    {
        *(.data .data.*)
        /* Code that is copied into the firmware, after its variables are filled in. */
        KEEP(*(.large_patch .large_patch.*))
        . = ALIGN(32);
    } >main AT>main

    .bss (NOLOAD) :
    {
        . = ALIGN(32);
        __bss_start__ = ABSOLUTE(.);
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(8);
        __bss_end__ = ABSOLUTE(.);
    } >main :NONE

    /DISCARD/ :
    {
        *(.ARM.exidx .ARM.exidx.* .ARM.extab .ARM.extab.*)
        *(.eh_frame .eh_frame_hdr .comment .note .note.* .group)
    }
}

ASSERT(__itcm_end__ <= __itcm_stack_bottom__, "the code in the ITCM reaches its stack")
/* boot9strap leaves copies of both boot ROMs there, for the backup on the SD card. */
ASSERT(__bss_end__ <= 0x08080000, "the program covers the copies of the boot ROMs")
