@ SPDX-License-Identifier: GPL-3.0-or-later
@ Copyright (C) 2016-2020 Aurora Wright, TuxSH
@ Hooks mainly written by Stary, after a first version by Shiny Quagsire.

@ All of this has to lie in one page, because only its first physical address is known.
.pushsection .data.luma_redirection, "aw", %progbits
.balign 0x200
.arm

@ Takes the place of a request of hid to cdc:HID for touch screen and circle pad. r3 is the address
@ of luma_redirection_input.
.global luma_redirection_read_input
luma_redirection_read_input:
    push    {r4-r6, lr}
    push    {r3}
    mov     r5, r1
    mrc     p15, 0, r4, c13, c0, 3
    mov     r1, #0x10000
    str     r1, [r4, #0x80]!
    ldr     r0, [r0]
    svc     0x32
    mov     r12, r0
    pop     {r3}

    @ Keeps the state of the console and answers with the one from below.
    cmp     r12, #0
    bne     1f
    ldrd    r0, r1, [r4, #8]
    strd    r0, r1, [r3, #12]
    ldrd    r0, r1, [r3, #4]
    strd    r0, r1, [r5]
1:
    mov     r0, r3

    @ Each register comes from the network, or from the console if nothing happens there.
    ldr     r1, =0x1EC46000
    ldr     r3, =0xFFF
    ldr     r1, [r1]
    ldr     r2, [r0, #20]
    cmp     r2, r3
    movne   r1, r2
    str     r1, [r0]

    cmp     r12, #0
    mov     r3, #0x2000000
    ldreq   r1, [r0, #12]
    movne   r1, r3
    ldr     r2, [r0, #24]
    cmp     r2, r3
    movne   r1, r2
    str     r1, [r0, #4]

    cmp     r12, #0
    ldr     r3, =0x7FF7FF
    ldreq   r1, [r0, #16]
    movne   r1, r3
    ldr     r2, [r0, #28]
    cmp     r2, r3
    movne   r1, r2
    str     r1, [r0, #8]

    ldr     r0, [r4, #4]
    pop     {r4-r6, pc}
.ltorg

@ Reads the additional controls for ir. r0 and r1 are arguments of the function that does it. The
@ address of this function lies behind the call, so it returns to the word after that.
.global luma_redirection_read_ir_input
luma_redirection_read_ir_input:
    add     lr, lr, #4
    push    {r4-r5, lr}
    mov     r4, r1
    mov     r2, #17
    mov     r3, #5
    ldr     r12, luma_redirection_i2c_read
    blx     r12

    @ Without input on the console, the one from the network counts. Bit 8 is not set before the
    @ first movement.
    ldr     r1, =0x80800081
    cmp     r0, #0
    ldreq   r2, [r4]
    tsteq   r2, #0x100
    movne   r2, r1
    cmp     r1, r2
    ldreq   r0, luma_redirection_network_ir_input
    streq   r0, [r4]
    mov     r0, #0
    pop     {r4-r5, pc}
.ltorg

.global luma_redirection_i2c_read
luma_redirection_i2c_read:
    .word   0
.global luma_redirection_network_ir_input
luma_redirection_network_ir_input:
    .word   0x80800081

@ Waits in ir like the original, but goes on as if the interrupt had come.
.global luma_redirection_wait
luma_redirection_wait:
    ldr     r0, [r0]
    svc     0x24
    mov     r0, #0
    ldr     pc, luma_redirection_after_wait
.global luma_redirection_after_wait
luma_redirection_after_wait:
    .word   0

@ Buttons, touch and circle pad three times: for hid, from the console, and from the network. There
@ is no place for the buttons of the console.
.balign 8
.global luma_redirection_input
luma_redirection_input:
    .word   0xFFF, 0x2000000, 0x7FF7FF
    .word   0, 0
.global luma_redirection_network_input
luma_redirection_network_input:
    .word   0xFFF, 0x2000000, 0x7FF7FF

@ Fails if all of this is larger. No other data shares a line of the cache with it.
.org luma_redirection_read_input + 0x200
.popsection
