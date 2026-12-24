@ SPDX-License-Identifier: GPL-3.0-or-later
@ Copyright (C) 2016-2025 Aurora Wright, TuxSH
@ Code originally by delebile and mid-kid.
@
@ The first half runs in Process9 with these registers:
@   r0: file handle of the file object that Process9 has on its stack. The object starts 8 bytes
@       before it with a table of functions, and the one at 0x28 reads the file.
@   r1: path of the wanted firmware title, with its ID in UTF-16 at 0x1A.
@ The second half is called by the kernel in supervisor mode.

.section .large_patch.reboot, "aw", %progbits
.arm
.balign 16

.equ stub_stack_top, 0x01FFB800
.equ stub_stack_bottom, 0x01FFA800
.equ stub_address, 0x01FF9000
.equ argv_address, stub_stack_bottom - 0x100
.equ path_address, stub_stack_bottom - 0x200
.equ title_address, stub_stack_bottom - 0x300
.equ firm_address, 0x20001000
.equ firm_max_size, 0x07FFF000

.global luma_launch_patch
luma_launch_patch:
    sub r7, r0, #8
    mov r8, r1

    @ Waits until the ARM11 is ready.
.Lreceive:
    ldr r2, =0x44846
    ldr r0, =0x10008000
.Lreceive_empty:
    ldrh r1, [r0, #4]
    lsls r1, #0x17
    bmi .Lreceive_empty
    ldr r0, [r0, #0xC]
    cmp r0, r2
    bne .Lreceive

    add r0, r7, #8
    adr r1, luma_launch_patch_path
    mov r2, #1
    adr r6, luma_launch_patch_open
    ldr r6, [r6]
    orr r6, #1
    blx r6
    cmp r0, #0
    bne .Lpanic

    mov r0, r7
    adr r1, .Lbytes_read
    ldr r2, =firm_address
    ldr r3, =firm_max_size
    ldr r6, [r7]
    ldr r6, [r6, #0x28]
    blx r6

    @ Both arguments of the new start: the path and the low half of the title ID.
    ldr r0, =title_address
    add r1, r8, #0x1A
    mov r2, #0x10
    bl .Lcopy_halfwords
    ldr r0, =path_address
    adr r1, luma_launch_patch_path
    mov r2, #82
    bl .Lcopy_halfwords
    ldr r0, =argv_address
    ldr r1, =path_address
    ldr r2, =title_address
    stmia r0, {r1, r2}

    @ KernelSetState
    mov r0, #0
    mov r1, #0
    mov r2, #0
    mov r3, #0
    svc 0x7C

    @ Backdoor
.Lstart:
    ldr r0, .Lkernel_code_distance
    add r0, pc
    svc 0x7B

.Lhang:
    b .Lhang

.Lcopy_halfwords:
    cmp r2, #0
    bxeq lr
    add r2, r0, r2
.Lcopy_next_halfword:
    ldrh r3, [r1], #2
    strh r3, [r0], #2
    cmp r0, r2
    blo .Lcopy_next_halfword
    bx lr

    @ svcBreak
.Lpanic:
    mov r1, r0
    mov r0, #0
    svc 0x3C
    b .Lhang

.Lkernel_code_distance:
    .word .Lkernel_code - .Lstart - 12
.Lbytes_read:
    .word 0
.global luma_launch_patch_open
luma_launch_patch_open:
    .word 0
.ltorg

.global luma_launch_patch_path
luma_launch_patch_path:
    .skip 2 * (80 + 1)
.balign 4

.Lkernel_code:
    msr cpsr_cxsf, #0xD3
    ldr sp, =stub_stack_top

    ldr r0, =stub_address
    adr r1, .Lstub
    mov r2, #(.Lstub_end - .Lstub)
    bl .Lcopy_words

    @ MPU and caches off, ITCM on, high exception vectors.
    ldr r0, =0x42078
    mcr p15, 0, r0, c1, c0, 0
    bl .Lflush_caches
    ldr r0, =stub_address
    bx r0

    @ Runs in the ITCM, because the sections overwrite the kernel.
.Lstub:
    ldr r4, =firm_address
    mov r5, #0
.Lload_section:
    add r3, r4, #0x40
    add r3, r5, lsl #5
    add r3, r5, lsl #4
    ldmia r3, {r6-r8}
    cmp r8, #0
    movne r0, r7
    addne r1, r4, r6
    movne r2, r8
    blne .Lcopy_words
    add r5, #1
    cmp r5, #4
    blo .Lload_section

    mov r0, #2
    ldr r1, =argv_address
    ldr r2, =0xBABE

    @ The ARM11 waits for its entry point there.
    mov r5, #0x20000000
    ldr r6, [r4, #0x08]
    str r6, [r5, #-4]

    ldr lr, [r4, #0x0C]
    bx lr

.Lcopy_words:
    add r2, r0, r2
.Lcopy_next_word:
    ldr r3, [r1], #4
    str r3, [r0], #4
    cmp r0, r2
    blo .Lcopy_next_word
    bx lr
.ltorg
.Lstub_end:

.Lflush_caches:
    mov r1, #0
.Lflush_segment:
    mov r0, #0
.Lflush_line:
    orr r2, r1, r0
    mcr p15, 0, r2, c7, c14, 2
    add r0, #0x20
    cmp r0, #0x400
    bne .Lflush_line
    add r1, #0x40000000
    cmp r1, #0
    bne .Lflush_segment
    mcr p15, 0, r1, c7, c10, 4
    mcr p15, 0, r1, c7, c5, 0
    bx lr
.ltorg
.balign 4
.global luma_launch_patch_end
luma_launch_patch_end:

.section .text, "ax", %progbits
