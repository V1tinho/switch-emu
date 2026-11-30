// Critério de pronto da Fase 1: calcula Fibonacci e imprime via syscall fake.
// Imprime F(0)..F(93) (o maior que cabe em 64 bits), um por linha.
    .text
    .global _start
_start:
    mov     x19, #0             // F(n)
    mov     x20, #1             // F(n+1)
    mov     x21, #94            // quantos imprimir
1:
    mov     x0, x19
    bl      print_u64
    add     x22, x19, x20       // próximo
    mov     x19, x20
    mov     x20, x22
    subs    x21, x21, #1
    b.ne    1b
    mov     x0, #0
    mov     x8, #93             // exit(0)
    svc     #0

// print_u64(x0): escreve x0 em decimal seguido de '\n'.
print_u64:
    stp     x29, x30, [sp, #-48]!
    mov     x29, sp
    add     x1, sp, #47         // fim do buffer
    mov     w2, #'\n'
    strb    w2, [x1]
    mov     x3, #10
2:
    udiv    x4, x0, x3
    msub    x5, x4, x3, x0      // dígito = x0 - (x0/10)*10
    add     w5, w5, #'0'
    strb    w5, [x1, #-1]!
    mov     x0, x4
    cbnz    x0, 2b
    // write(1, x1, fim - x1 + 1)
    add     x2, sp, #48
    sub     x2, x2, x1
    mov     x0, #1
    mov     x8, #64
    svc     #0
    ldp     x29, x30, [sp], #48
    ret
