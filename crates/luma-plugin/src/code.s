@ SPDX-License-Identifier: GPL-3.0-or-later
@ Copyright (C) 2016-2025 Aurora Wright, TuxSH

@ Takes the place of the start of a game. Runs there, so it must not use other addresses of
@ Rosalina. Plugins get the address of luma_plugin_game_code in r0 and on the stack.
.pushsection .data.luma_plugin_game_start, "aw", %progbits
@ Has to lie in one page, because only its first physical address is known.
.balign 0x80
.arm
.global luma_plugin_game_start
luma_plugin_game_start:
    stmfd   sp!, {r0-r12}
    mrs     r0, cpsr
    stmfd   sp!, {r0}
    adr     r0, luma_plugin_game_code
    ldr     r1, =0x00100000
    ldr     r2, [r0]
    str     r2, [r1]
    ldr     r2, [r0, #4]
    str     r2, [r1, #4]
    svc     0x92
    svc     0x94

    adr     r0, luma_plugin_game_code
    push    {r0}
    ldr     r5, =0x07000100
    blx     r5
    add     sp, sp, #4

    ldmfd   sp!, {r0}
    msr     cpsr, r0
    ldmfd   sp!, {r0-r12}
    ldr     lr, =0x00100000
    mov     pc, lr

.global luma_plugin_game_code
luma_plugin_game_code:
    .word   0, 0
.ltorg
@ Fails if this is larger.
.org luma_plugin_game_start + 0x80
.popsection

@ Room for functions from plugins. They run in Rosalina, which cannot write here, so new code goes
@ to the physical address. Each function has 32 words, in the order that code.rs has.
.pushsection .text.luma_plugin_functions, "ax", %progbits
.balign 0x200
.arm
.global luma_plugin_functions
luma_plugin_functions:
.rept 3
    bx      lr
.rept 31
    .word   0xE320F000
.endr
.endr
    bx      lr
.popsection
