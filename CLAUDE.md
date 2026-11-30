# Projeto: Emulador de Nintendo Switch (clean-room), em Rust

## Objetivo
Construir do zero um emulador de Nintendo Switch 1 (Tegra X1, ARM Cortex-A57, AArch64), com foco em aprender. Switch 2 (Nvidia T239) fica como meta futura: ainda não há documentação pública suficiente.

## Regras (obrigatórias)
* Clean-room: não usar código vazado da Nintendo nem de SDK oficial. Usar só documentação pública (ARM Architecture Reference Manual, SwitchBrew, specs públicas).
* Sem chaves e sem firmware no repositório. O usuário fornece o próprio `prod.keys` e os próprios dumps. `*.keys`, `*.nsp`, `*.xci`, `*.nca` estão no `.gitignore`.
* Testar com homebrew open source (NRO/NSO próprios ou de projetos livres), nunca com jogos comerciais.
* Commits pequenos, um por funcionalidade, com testes.
* Antes de cada fase: explicar o plano em poucas linhas. Depois: rodar os testes e mostrar o resultado.

## Stack
* Rust (workspace Cargo), `clap` para CLI, `thiserror`/`anyhow` para erros.
* Crates: `emu-cpu`, `emu-mem`, `emu-loader`, `emu-kernel`, `emu-gpu` (futuro), `emu-cli`.
* Testes: `cargo test` + programas AArch64 de teste compilados com `aarch64-linux-gnu-gcc` / `clang --target=aarch64` (bare-metal, sem libc).

## Fases
### Fase 0: Setup
* Criar o workspace, `.gitignore`, `README.md`, CI simples (`cargo fmt`, `clippy`, `test`).
* Verificar/instalar: `rustup`, `aarch64-linux-gnu-gcc` (ou clang), `qemu-aarch64` (para comparar resultados).

### Fase 1: CPU AArch64 (interpretador)
* Registradores X0–X30, SP, PC, PSTATE (NZCV), V0–V31 (SIMD/FP).
* Decoder em tabela de máscaras/padrões por classe de instrução.
* Ordem: aritmética/lógica imediata e registrador, shifts, branch (B, BL, BR, RET, B.cond, CBZ), load/store (LDR/STR, LDP/STP, modos pré/pós-índice), move wide (MOVZ/MOVK), ADR/ADRP, mul/div, depois FP/SIMD básico.
* Teste: cada instrução com testes unitários; comparar com `qemu-aarch64` em programas de teste.
* Critério de pronto: rodar um programa de teste que calcula fibonacci e imprime via "syscall" fake.

### Fase 2: Memória
* Espaço de endereçamento virtual com páginas de 4 KiB, permissões R/W/X, mapeamento/desmapeamento.
* Erros de acesso viram faults tratáveis (não panic).

### Fase 3: Loader
* Parser de NRO (homebrew) primeiro, depois NSO (com decompressão LZ4).
* Carregar segmentos text/rodata/data/bss, aplicar relocações, preparar pilha e TLS.

### Fase 4: Kernel (Horizon)
* Trap de `SVC` e implementação gradual das syscalls (consultar SwitchBrew): memória, threads, mutex/sync, `svcOutputDebugString`, `svcSendSyncRequest` etc.
* Serviços IPC mínimos (sm:, fsp-srv básico, hid fake) só quando o homebrew de teste pedir.
* Critério de pronto: um homebrew "hello world" imprime texto no log do emulador.

### Fase 5: Vídeo (longo prazo)
* Janela com `winit` + framebuffer simples primeiro.
* Depois estudar a GPU Maxwell (NVN/NVDEC/nvservices) e traduzir para Vulkan (`wgpu` ou `ash`). Esta fase é a mais difícil; tratar como projeto à parte.

### Fase 6: Áudio e entrada
* Saída de áudio (`cpal`), controles via teclado/gamepad (`gilrs`).

## Como trabalhar comigo (Claude Code)
* Uma fase por vez; não pule etapas.
* Sempre rodar `cargo test` e `cargo clippy` antes de dizer que terminou.
* Se faltar documentação para algo, diga o que falta em vez de inventar comportamento.
* Ao fim de cada fase, atualizar o `README.md` com o status e o que foi aprendido.

## Notas do ambiente
* Programas de teste: `clang --target=aarch64-none-elf` + `ld.lld` (não é preciso gcc cruzado).
* Comparação: `tests/asm/compare_qemu.sh` roda cada `.s` no `qemu-aarch64` e no `emu-cli` e compara o exit code.
