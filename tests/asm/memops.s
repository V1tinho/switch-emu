// Programa de teste: STRB com pós-índice, LDRH, LDUR, BLR/BR, W-regs.
// Saída esperada: "Hi!\n" e exit code 200.
    .text
    .global _start
_start:
    ldr     x9, =buf
    add     x10, x9, #0
    // Monta "Hi!\n" byte a byte com pós-índice
    movz    w0, #'H'
    strb    w0, [x10], #1
    movz    w0, #'i'
    strb    w0, [x10], #1
    movz    w0, #'!'
    strb    w0, [x10], #1
    movz    w0, #'\n'
    strb    w0, [x10], #1
    // write(1, buf, x10 - x9)
    sub     x2, x10, x9
    add     x1, x9, #0
    movz    x0, #1
    movz    x8, #64
    svc     #0

    // Chamada indireta com BLR
    ldr     x11, =helper
    movz    x0, #50
    blr     x11                 // x0 = 150
    // W-regs: 32 bits truncam e zeram a parte alta
    movz    x3, #0xffff, lsl #48
    movz    w4, #0xffff, lsl #16
    add     w3, w4, w3          // w3 = 0xffff0000 (alto de x3 some)
    sub     w3, w3, #0xfff, lsl #12  // 0xffff0000 - 0xfff000 = 0xff001000
    // LDRH e LDUR sobre dados
    ldr     x12, =data
    ldrh    w5, [x12, #2]       // 0x0032 = 50
    ldur    x6, [x12, #-8]      // valor antes de data = 0 (pad)
    add     x0, x0, x5          // 200
    add     x0, x0, x6
    // Desvio indireto com BR para o fim
    ldr     x13, =finish
    br      x13
    movz    x0, #1              // nunca executa

helper:
    add     x0, x0, #100
    ret

finish:
    movz    x8, #93
    svc     #0

    .ltorg
    .data
    .balign 8
pad:
    .quad   0
data:
    .hword  0x1111, 0x0032, 0x3333, 0x4444
buf:
    .space  16
