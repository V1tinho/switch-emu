# switch-emu

Emulador de Nintendo Switch 1 (Tegra X1 / Cortex-A57 / AArch64), escrito em Rust para aprender.
Licença GPL-3.0-or-later; partes portadas do Ryujinx (MIT) e do yuzu/Eden (GPL), veja `THIRD_PARTY.md`.

> Este projeto não contém e não aceita código vazado, chaves (`prod.keys`), firmware ou jogos comerciais.
> Ele é testado apenas com programas de teste próprios e homebrew open source.

## Estrutura

| Crate        | Papel                                          | Status        |
|--------------|------------------------------------------------|---------------|
| `emu-cpu`    | Interpretador AArch64                          | Fase 1        |
| `emu-mem`    | Memória virtual paginada (4 KiB, R/W/X)        | pronto        |
| `emu-loader` | NRO (pronto), NSO (falta)                      | parcial       |
| `emu-kernel` | HLE do Horizon (SVCs básicas; IPC falta)       | parcial       |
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
- **Jogar:** executa homebrews `.nro` no kernel HLE e mostra o que eles imprimem. NSP/XCI ainda não.

## Status

- [x] Fase 0: workspace, CI (Linux, comparação com qemu e Windows)
- [x] Fase 1: CPU AArch64, parte inteira (FP/SIMD ainda não)
- [x] Fase 2: memória virtual com páginas de 4 KiB, permissões R/W/X, faults tratáveis (`emu-mem`)
- [x] Fase 3 (NRO): metadados (ícone/NACP) e carregamento com permissões por segmento (`emu-loader`)
  - [ ] NSO (LZ4), NSP/XCI (exigem o `prod.keys` do usuário)
- [x] Fase 4 (básico): kernel HLE e SVCs de memória, info, log e saída (`emu-kernel`).
      **Critério de pronto atingido:** `tests/homebrew/ola-mundo.nro` imprime no log.
- [ ] Etapa 1 (homebrew com libnx), em andamento:
  - [x] Várias threads, escalonador por prioridade, sono e relógio
  - [x] Mutex e variável de condição (ArbitrateLock/WaitProcessWideKeyAtomic, semântica do Eden),
        eventos, WaitSynchronization com timeout e cancelamento
  - [x] IPC CMIF: requisições, controle, domínios (inclusive clones), buffers A/B/X/C, handles
  - [x] Memória compartilhada (svcMapSharedMemory)
  - [x] Serviços: `sm:`, `set`, `time:u/a/s` (fuso fixo de São Paulo), `fsp-srv` (cartão SD = pasta do PC)
  - [x] Testado com código da própria libnx (`tests/homebrew/ipc-threads`, `tests/homebrew/servicos`)
  - [ ] `hid`, `applet`/`am` completos, `set:sys`, RomFS e saves
  - [ ] Rodar um homebrew real compilado com o devkitPro (não dá para baixar o toolchain deste
        ambiente: o servidor do devkitPro recusa downloads automatizados)
- [x] Etapa 2 (imagem na tela): `vi:m/s/u` (display, camada avulsa), binder com o protocolo
      IGraphicBufferProducer, `nvdrv` (`/dev/nvmap`, `/dev/nvhost-ctrl`), memória block-linear
      convertida para linear (`emu-gpu`). **Pronto:** a pilha de display da própria libnx
      (`tests/homebrew/tela`) desenha e o quadro mostrado é idêntico pixel a pixel. O launcher
      mostra a tela enquanto o homebrew roda; a CLI salva o quadro com `--screenshot`.
- [ ] Fase 5: GPU 3D (Maxwell → Vulkan) ainda não iniciada; hoje só framebuffer por software
- [ ] Fase 6: áudio (não iniciado); controle do Xbox One já funciona no launcher
- [x] Launcher: biblioteca, homebrew do GitHub, controle, "Jogar" executa NROs e mostra o console

### Executar um homebrew

```bash
cargo run --release -p emu-cli -- run-nro tests/homebrew/ola-mundo.nro --verbose
```

Homebrews feitos com a libnx ainda param cedo: a libnx pede serviços IPC (`sm:`) logo na
inicialização. O emulador para e diz exatamente o que faltou.

### Homebrew de teste

`tests/homebrew/ola-mundo/` tem um homebrew em C sem libnx (`crt0.s` próprio, só SVCs).
`tests/homebrew/build.sh` compila com clang e empacota com `mknro.py` (ícone + NACP).

### Windows

O CI gera o pacote `switch-emu-windows` (launcher, CLI e o homebrew de teste) a cada push.
Para compilar do Linux: `cargo build --release --target x86_64-pc-windows-gnu -p emu-frontend -p emu-cli`
(precisa de `gcc-mingw-w64-x86-64`).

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
