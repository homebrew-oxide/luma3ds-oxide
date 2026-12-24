@ SPDX-License-Identifier: GPL-3.0-or-later
@ Copyright (C) 2016-2025 Aurora Wright, TuxSH
@ Code originally by Normmatt

.section .itcm.data.emunand, "awx", %progbits
.arm
.balign 16

@ Hooks for the driver of the SD card and the NAND in Process9. An object with the
@ device and the first sector of a transfer goes to the driver. The hooks change the
@ device to the SD card and move the sector. Accesses to the SD card stay as they are.

.global luma_emunand_released
luma_emunand_released:
    @ The code that the hook replaced.
    mov r4, r0
    mov r5, r1
    mov r7, r2
    mov r6, r3

    ldr r2, [r0, #4]                @ device
    ldr r1, luma_emunand_driver
    cmp r2, r1
    beq 1f

    str r1, [r0, #4]
    ldr r2, [r0, #8]                @ sector
    cmp r2, #0                      @ the header can be in another place
    ldr r3, luma_emunand_offset
    add r2, r3
    ldreq r3, luma_emunand_header
    addeq r2, r3
    str r2, [r0, #8]

1:
    mov r1, r5
    mov r2, r7
    mov r3, r6
    @ The address of the hook lies behind the call.
    mov r0, lr
    add r0, #4
    bx r0

.global luma_emunand_v243
luma_emunand_v243:
    push {r0-r3}

    ldr r2, [r0, #4]                @ device
    ldr r1, luma_emunand_driver
    cmp r2, r1
    beq 2f

    ldrb r2, [r1, #0xc]             @ whether the object for the SD card is set up
    cmp r2, #0
    beq 1f                          @ if not, the one for the NAND leads to the SD card
    str r1, [r0, #4]
1:
    ldr r2, [r0, #8]                @ sector
    cmp r2, #0
    ldr r3, luma_emunand_offset
    add r2, r3
    ldreq r3, luma_emunand_header
    addeq r2, r3
    str r2, [r0, #8]

2:
    pop {r0-r3}
    @ The code that the hook replaced.
    cmp r1, #3
    mov r12, r2
    add r0, r0, #4
    movne r1, #0
    moveq r1, #1
    @ The code after that sets r2.
    mov r2, lr
    pop {lr}
    add r2, #8
    bx r2

.macro identification_hook name, second
.global \name
\name:
    ldr r4, luma_emunand_driver
    cmp r0, r4
    beq 1f

    @ The number of the NAND, instead of the one of the SD card.
    adr r4, luma_emunand_identification
    ldr r2, [r4, #0]
    ldr r3, [r4, #4]
    ldr r5, [r4, #8]
    ldr r6, [r4, #0xc]
    str r2, [r1, #0]
    str r3, [r1, #4]
    str r5, [r1, #8]
    str r6, [r1, #0xc]
    @ Return from the function that has the hook.
    mov r0, #0
    pop {r4-r6, pc}

1:
    @ The code that the hook replaced.
    mov r4, r0
    ldr r0, [r0]
    mov \second, r1
    add lr, #4
    bx lr
.endm

identification_hook luma_emunand_identify, r5
identification_hook luma_emunand_identify_v1200, r6

.global luma_emunand_v238
luma_emunand_v238:
    push {r0-r3}

    ldr r2, [r4, #4]                @ device
    ldr r1, luma_emunand_driver
    cmp r2, r1
    beq 2f

    ldr r2, [r1, #0x24]             @ whether the object for the SD card is set up
    cmp r2, #0
    beq 1f                          @ if not, the one for the NAND leads to the SD card
    str r1, [r4, #4]
1:
    ldr r2, [r4, #8]                @ sector
    cmp r2, #0
    ldr r3, luma_emunand_offset
    add r2, r3
    ldreq r3, luma_emunand_header
    addeq r2, r3
    str r2, [r4, #8]

2:
    pop {r0-r3}
    @ The code that the hook replaced.
    cmp r0, #3
    movne r0, #0
    moveq r0, #1
    @ The code after that sets r1.
    mov r1, lr
    add r1, #4
    bx r1

.global luma_emunand_v1200
luma_emunand_v1200:
    push {r0-r3}

    ldr r2, [r4]                    @ device
    ldr r1, luma_emunand_driver
    cmp r1, r2
    beq 2f

    ldr r2, [r1, #0x24]             @ whether the object for the SD card is set up
    cmp r2, #0
    beq 1f                          @ if not, the one for the NAND leads to the SD card
    str r1, [r4]
1:
    ldr r2, [r4, #4]                @ sector
    cmp r2, #0
    ldr r3, luma_emunand_offset
    add r2, r3
    ldreq r3, luma_emunand_header
    addeq r2, r3
    str r2, [r4, #4]

2:
    pop {r0-r3}
    @ The code that the hook replaced.
    cmp r0, #3
    sub sp, sp, #0x14
    mov r7, #0
    @ The code after that sets r1.
    mov r1, lr
    add r1, #4
    bx r1

@ The same order as `Variables`.
.global luma_emunand_variables
luma_emunand_variables:
luma_emunand_driver:            .word 0
luma_emunand_offset:            .word 0
luma_emunand_header:            .word 0
luma_emunand_identification:    .word 0, 0, 0, 0
