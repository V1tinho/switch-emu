# switch-emu

Emulador **clean-room** de Nintendo Switch 1 (Tegra X1 / Cortex-A57 / AArch64), escrito em Rust para aprender.

> Este projeto não contém e não aceita código vazado, chaves (`prod.keys`), firmware ou jogos comerciais.
> Ele é testado apenas com programas de teste próprios e homebrew open source.

## Estrutura

| Crate        | Papel                                          | Status        |
|--------------|------------------------------------------------|---------------|
| `emu-cpu`    | Interpretador AArch64                          | Fase 1        |
| `emu-mem`    | Memória virtual paginada (4 KiB, R/W/X)        | Fase 2        |
| `emu-loader` | NRO / NSO (LZ4)                                | Fase 3        |
| `emu-kernel` | HLE do Horizon (SVCs, IPC)                     | Fase 4        |
| `emu-gpu`    | GPU Maxwell → Vulkan                           | futuro        |
| `emu-cli`    | Binário `switch-emu`                           | —             |

## Requisitos

- Rust estável (`rustup`), com `rustfmt` e `clippy`
- Para os programas de teste: `clang`, `ld.lld`, `llvm-objcopy`
- Para comparação: `qemu-aarch64` (pacote `qemu-user`)

```bash
cargo test --workspace          # testes unitários e de instrução
tests/asm/compare_qemu.sh       # programas AArch64: emulador vs. qemu-aarch64
```

Rodar um binário flat (só para testar a CPU; syscalls fake `write`/`exit` no estilo Linux):

```bash
cargo run -p emu-cli -- run-bin tests/asm/build/calls.bin --trace
```

## Status

- [x] Fase 0: workspace, CI (fmt, clippy, test, comparação com qemu)
- [ ] Fase 1: CPU AArch64 (em andamento)
  - [x] Estado: X0–X30, SP, PC, NZCV, V0–V31 (V ainda sem instruções)
  - [x] Decoder por tabela máscara/padrão, com teste de que não há sobreposição entre entradas
  - [x] `MOVZ`
  - [x] `ADD`/`ADDS`/`SUB`/`SUBS` (imediato e registrador com shift; `CMP`/`CMN` como aliases)
  - [x] `B`, `BL`, `BR`, `BLR`, `RET`
  - [x] `LDR`/`STR` (B/H/W/X): offset sem sinal, `LDUR`/`STUR`, pré/pós-índice, literal
  - [x] `SVC` (trap para o chamador)
  - [ ] Lógicas (`AND`/`ORR`/`EOR`, imediato bitmask), `MOVK`/`MOVN`, `B.cond`, `CBZ`/`CBNZ`,
        `LDP`/`STP`, `ADR`/`ADRP`, `MUL`/`DIV`, extended register, FP/SIMD
  - [ ] Critério de pronto: fibonacci impresso via syscall fake

## O que aprendi até aqui (Fase 1)

- **Registrador 31 tem dois significados.** Em `ADD` imediato, `Rd`/`Rn` = 31 é o `SP`; em `ADDS`
  (que define flags) o `Rd` = 31 é o `XZR`, e é assim que `CMP` existe sem opcode próprio. Em
  registrador com shift, é sempre `XZR`. Por isso o estado tem `x()` e `x_or_sp()` separados.
- **Escrever em `Wn` zera os 32 bits altos de `Xn`**, inclusive em loads de 32 bits.
- **`SUB` é `a + !b + 1`** (`AddWithCarry` do ARM ARM): o carry de uma subtração é o
  "não houve empréstimo", ao contrário do x86.
- **`BLR x30`** precisa ler o alvo antes de escrever o LR.
- **Codificações reservadas e UNPREDICTABLE**: `MOVZ` de 32 bits com `hw` ≥ 2, shift `ROR` em
  `ADD`, `imm6` ≥ 32 com `sf=0`, e load/store com writeback e `Rn == Rt`. Para este último, o ARM
  ARM permite várias escolhas ("CONSTRAINED UNPREDICTABLE"); este emulador escolhe UNDEFINED.
- **Fault antes do writeback**: o acesso à memória acontece antes de atualizar a base, para a
  instrução poder ser reexecutada depois de um fault.
- **`SVC`** retorna com o PC já na instrução seguinte (o "preferred return address"), então o
  kernel HLE só trata a chamada e continua.
- `mov x0, x19` é na verdade `ORR x0, xzr, x19`. Os programas de teste usam `add x0, x19, #0`
  até `ORR` existir.

### Ainda não implementado / sem documentação consultada

- Checagem de alinhamento de SP (`SCTLR_EL1.SA0`) e de acessos desalinhados.
- Extensões além de ARMv8.0 (PAC, LSE etc.): o Cortex-A57 é ARMv8.0-A.
