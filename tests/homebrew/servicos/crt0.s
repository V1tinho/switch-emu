// Ponto de entrada no formato que o hbloader espera (mesmo layout do
// switch_crt0.s da libnx): branch, offset do MOD0, "HOMEBREW", e o código
// começando em 0x80 (0x10..0x80 é preenchido com o cabeçalho NRO pelo mknro.py).
    .section .crt0, "ax", %progbits
    .global _start
_start:
    b       1f
    .word   __nx_mod0 - _start
    .ascii  "HOMEBREW"
    .org    _start + 0x80
1:
    // Entrada de NRO: x0 = contexto do loader, x1 = -1, x30 = retorno.
    mov     x19, x0
    // Zera o BSS.
    adrp    x9, __bss_start__
    add     x9, x9, :lo12:__bss_start__
    adrp    x10, __bss_end__
    add     x10, x10, :lo12:__bss_end__
2:  cmp     x9, x10
    b.hs    3f
    str     xzr, [x9], #8
    b       2b
3:  mov     x0, x19
    bl      main
    svc     0x7                 // svcExitProcess

    .balign 4
__nx_mod0:
    .ascii  "MOD0"
    .word   0                   // sem seção dinâmica (nada a relocar)
    .word   __bss_start__ - __nx_mod0
    .word   __bss_end__ - __nx_mod0
    .word   0, 0, 0
