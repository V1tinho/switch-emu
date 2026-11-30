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
cargo test --workspace
```

## Status

- [x] Fase 0: workspace, CI (fmt, clippy, test)
- [ ] Fase 1: CPU AArch64
