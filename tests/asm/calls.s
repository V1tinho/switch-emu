// Programa de teste: só usa instruções implementadas até agora
// (MOVZ, ADD, SUB, B, BL, RET, LDR, STR, SVC).
// Saída esperada: "ok\n" e exit code 42.
    .text
    .global _start
_start:
    movz    x19, #5
    // Salva LR e x19 na pilha (prólogo com pré-índice).
    str     x30, [sp, #-16]!
    str     x19, [sp, #8]
    add     x0, x19, #0        // (não "mov x0, x19": esse é ORR, ainda não implementado)
    bl      triple             // x0 = 15
    bl      add_eleven         // x0 = 26
    ldr     x19, [sp, #8]
    ldr     x30, [sp], #16     // epílogo com pós-índice
    add     x0, x0, x19, lsl #2  // 26 + 20 = 46
    sub     x0, x0, #4           // 42
    // Guarda o resultado num buffer e relê (LDR/STR de 32 bits)
    ldr     x1, =buf
    str     w0, [x1]
    ldr     w20, [x1]
    // write(1, msg, 3)
    movz    x0, #1
    ldr     x1, =msg
    movz    x2, #3
    movz    x8, #64
    svc     #0
    // exit(w20)
    add     x0, x20, #0
    movz    x8, #93
    svc     #0

triple:                        // x0 = x0 * 3 usando shift
    add     x0, x0, x0, lsl #1
    ret

add_eleven:
    add     x0, x0, #11
    ret

    .ltorg
    .data
msg:
    .ascii  "ok\n"
    .balign 8
buf:
    .quad   0
