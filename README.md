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
| `emu-frontend` | Launcher gráfico (biblioteca + controle)     | em andamento  |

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

## Launcher (interface gráfica)

```bash
cargo run --release -p emu-frontend
```

- **Biblioteca:** em Configurações, adicione pastas com seus homebrews (`.nro`) e os dumps que você
  mesmo fez do seu console (`.nsp`/`.xci`). Nome, autor, versão e ícone dos NROs vêm do próprio arquivo.
  NSP/XCI aparecem pelo nome do arquivo até existir a descriptografia com o seu `prod.keys`.
- **Baixar homebrew:** adicione projetos open source do GitHub (`dono/repositorio`). O launcher consulta a
  release mais recente e baixa os `.nro` anexados para a primeira pasta da biblioteca. O launcher não
  busca nem baixa jogos comerciais, chaves ou firmware.
- **Controle do Xbox One** (no Windows via XInput; no Linux via evdev, que exige `libudev`):

  | Botão | Ação |
  |---|---|
  | Direcional / analógico esquerdo | mover a seleção (segurar repete) |
  | A | abrir / confirmar |
  | B | voltar |
  | X | remover fonte ou pasta |
  | Y | recarregar a biblioteca |
  | LB / RB | trocar de aba |
  | View | tela cheia |

  Teclado: setas, Enter, Esc, Q/E, Delete, F5 e F11.
- **Jogar:** ainda não abre nada, porque o emulador só tem a CPU. O launcher mostra quais fases faltam.

## Status

- [x] Fase 0: workspace, CI (fmt, clippy, test, comparação com qemu)
- [x] Launcher: biblioteca, homebrew do GitHub, controle do Xbox One (adiantado da Fase 6)
- [ ] Fase 3 (parcial): metadados de NRO e NACP já são lidos; falta carregar e executar
- [x] Fase 1: CPU AArch64, parte inteira. **Critério de pronto atingido:** `tests/asm/fib.s`
      (assembly) e `tests/asm/fib_c.c` (C com `clang -O2`) calculam Fibonacci e imprimem via
      syscall fake, com saída idêntica à do `qemu-aarch64`. O `fib.s` também roda dentro do `cargo test`.
  - [x] Estado: X0–X30, SP, PC, NZCV, V0–V31
  - [x] Decoder por tabela máscara/padrão, com teste de que nenhuma entrada se sobrepõe a outra
  - [x] Move wide: `MOVZ`, `MOVN`, `MOVK`
  - [x] Aritmética: `ADD`/`ADDS`/`SUB`/`SUBS` (imediato, shifted e extended register)
  - [x] Lógicas: `AND`/`ORR`/`EOR`/`BIC`/`ORN`/`EON`/`ANDS`/`BICS` (registrador e imediato bitmask)
  - [x] Shifts e bitfield: `SBFM`/`BFM`/`UBFM` (e os aliases `LSL`/`LSR`/`ASR`/`UBFX`/`SBFX`/`BFI`/`UXT*`/`SXT*`),
        `EXTR`/`ROR`, `LSLV`/`LSRV`/`ASRV`/`RORV`
  - [x] Desvios: `B`, `BL`, `BR`, `BLR`, `RET`, `B.cond`, `CBZ`/`CBNZ`, `TBZ`/`TBNZ`
  - [x] Condicionais: `CSEL`/`CSINC`/`CSINV`/`CSNEG` (e `CSET`/`CINC`/`CNEG`), `CCMP`/`CCMN`
  - [x] Load/store: `LDR`/`STR` B/H/W/X, `LDRSB`/`LDRSH`/`LDRSW`; offset imediato, `LDUR`/`STUR`,
        pré/pós-índice, literal e offset em registrador; `LDP`/`STP`/`LDPSW`; `PRFM` como NOP
  - [x] `ADR`/`ADRP`
  - [x] `MUL`/`MADD`/`MSUB`, `SMULL`/`UMULL`/`*MADDL`/`*MSUBL`, `SMULH`/`UMULH`, `UDIV`/`SDIV`
  - [x] `SVC` (trap para o chamador) e hints (`NOP`, `YIELD`, BTI/PAC) como NOP
  - [ ] FP/SIMD básico (V0–V31 existem, mas nenhuma instrução os usa)
  - [ ] Faltam para homebrew de verdade (Fases 3–4): `MRS`/`MSR` (`TPIDRRO_EL0` para TLS, `CNTVCT_EL0`),
        exclusivos `LDXR`/`STXR`/`LDAXR`/`STLXR` (mutex), barreiras (`DMB`/`DSB`/`ISB`), `CLZ`/`RBIT`/`REV`,
        `ADC`/`SBC`, `LDTR`/`STTR`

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
- **Aliases escondem a codificação real.** `mov x0, x19` é `ORR x0, xzr, x19`; `mov x0, sp` é
  `ADD x0, sp, #0`; `lsl`/`lsr`/`asr` com imediato são `UBFM`/`SBFM`; `cset` é `CSINC` com a condição
  invertida; `cmp` é `SUBS` com destino `XZR`. Implementar a instrução base cobre vários mnemônicos.
- **O imediato das lógicas não é um número comum.** É um padrão de 2, 4, ..., 64 bits com uma faixa de
  bits 1, rotacionado e repetido (`DecodeBitMasks`). Por isso `and x0, x1, #3` existe e `and x0, x1, #5`
  não existe. O mesmo `DecodeBitMasks` gera as máscaras do bitfield.
- **Dividir por zero não gera exceção no AArch64**: o resultado é 0. `INT_MIN / -1` dá `INT_MIN`.
- **O compilador não usa `UDIV` para dividir por constante.** O `x / 10` vira `UMULH` por um número
  mágico seguido de shift, então `UMULH` é essencial mesmo em código simples.
- **Instruções com mais de um acesso à memória** (`LDP`) leem tudo antes de escrever qualquer
  registrador, para um fault no segundo acesso não deixar o estado pela metade.

### Ainda não implementado / sem documentação consultada

- Checagem de alinhamento de SP (`SCTLR_EL1.SA0`) e de acessos desalinhados.
- Extensões além de ARMv8.0 (PAC, LSE etc.): o Cortex-A57 é ARMv8.0-A.
