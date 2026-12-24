@ SPDX-License-Identifier: MIT OR GPL-2.0-or-later
@ What the processes of the tests do. The words are in program.rs.
    .arm
    .equ data, 0x104000

_start:                         @ 0x100000
    mov     r4, #0
    ldr     r5, =data
loop:
    add     r4, r4, #1
    str     r4, [r5]            @ 0x10000c
    bl      work
    cmp     r4, #3
    blt     loop
    adr     r0, text            @ 0x10001c, OutputDebugString
    mov     r1, #6
    svc     0x3d
    mov     r0, #0x30           @ 0x100028, CreateThread
    adr     r1, worker
    mov     r2, #7
    ldr     r3, =data + 0x2000
    svc     0x08
    mov     r0, #0              @ 0x10003c, SleepThread
    mov     r1, #0
    svc     0x0a
    adr     r0, request         @ 0x100048, OutputDebugString with a request
    mov     r1, #0
    svc     0x3d
    ldr     r0, =0x1234         @ 0x100054, SendSyncRequest
    svc     0x32
    b       _start
work:                           @ 0x100060
    push    {r4, lr}
    mul     r6, r4, r4
    str     r6, [r5, #4]
    pop     {r4, pc}
worker:                         @ 0x100070
    ldr     r5, =data
    str     r0, [r5, #8]
    svc     0x09                @ ExitThread

undefined:                      @ 0x10007c
    udf     #0
fault:                          @ 0x100080
    mov     r0, #0
    ldr     r0, [r0]
break:                          @ 0x100088
    mov     r0, #2
    svc     0x3c
wait:                           @ 0x100090
    svc     0x24
busy:                           @ 0x100094
    b       busy
exit:                           @ 0x100098
    svc     0x03
unknown:                        @ 0x10009c
    svc     0xf0
    svc     0xff                @ 0x1000a0

    .ltorg
text:
    .ascii  "hello\n"
    .align  3
request:
    .ascii  "GDB\0"
    .word   0x10000
    .asciz  "open"
    .space  12
    .asciz  "sii"
    .space  5
    .align  3
    .word   text, 0
    .word   0x601, 0
    .word   0x1a4, 0
    .space  40
    .word   5
    .space  28
    .space  16
