# Código de terceiros

O switch-emu é distribuído sob a GPL-3.0-or-later (veja `LICENSE`). Partes dele são portadas
(traduzidas para Rust) de outros emuladores open source. Cada arquivo portado indica a origem
no topo; esta lista resume.

## Ryujinx / Ryubing — MIT

Copyright (c) Ryujinx Team and Contributors. Licença MIT: o aviso de copyright e o texto da
licença precisam acompanhar o código portado (reproduzidos abaixo).

> Permission is hereby granted, free of charge, to any person obtaining a copy of this software
> and associated documentation files (the "Software"), to deal in the Software without
> restriction, including without limitation the rights to use, copy, modify, merge, publish,
> distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
> Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or
> substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING
> BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
> NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
> DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## yuzu / Eden — GPL

Copyright yuzu Emulator Project e Eden Emulator Project. Os arquivos do Eden são
GPL-2.0-or-later ou GPL-3.0-or-later (indicado em cada um por `SPDX-License-Identifier`); ambos
podem ser incorporados num projeto GPL-3.0-or-later.

## Arquivos portados

| Arquivo no switch-emu | Origem |
|---|---|
| `crates/emu-kernel/src/lib.rs` (ArbitrateLock/Unlock, WaitProcessWideKeyAtomic, SignalProcessWideKey) | Eden `src/core/hle/kernel/k_condition_variable.cpp` (GPL-3.0-or-later) |
| `crates/emu-kernel/src/services/sm.rs` (tabela de comandos e códigos de erro) | Eden `src/core/hle/service/sm/sm.cpp` (GPL-3.0-or-later) |
| `crates/emu-kernel/src/services/fs.rs` (códigos de erro, DirectoryEntry, regras de modo de abertura) | Eden `src/core/file_sys/errors.h`, `fs_directory.h`, `fs_file.h` (GPL-3.0-or-later) |
| `crates/emu-kernel/src/services/vi.rs` (tabela de comandos, NativeWindow, protocolo do IGraphicBufferProducer) | Eden `src/core/hle/service/vi/application_display_service.cpp`, `manager_display_service.cpp`, `vi_types.h`, `nvnflinger/buffer_queue_producer.cpp` (GPL-3.0-or-later) |
| `crates/emu-kernel/src/services/nvdrv.rs` (nvmap e nvhost-ctrl) | Eden `src/core/hle/service/nvdrv/devices/nvmap.cpp`, `nvhost_ctrl.cpp` (GPL-3.0-or-later) |
| `crates/emu-kernel/src/display.rs` (fila de buffers simplificada) | Eden `src/core/hle/service/nvnflinger/buffer_queue_*.cpp` (GPL-3.0-or-later) |
| `crates/emu-gpu/src/lib.rs` (ordem dos setores do GOB) | libnx `display/framebuffer.c` (ISC), operação inversa |
| `crates/emu-kernel/src/services/set.rs` | Eden `src/core/hle/service/set/settings_server.cpp`, `settings_types.h` (GPL-3.0-or-later) |

## libnx — ISC

`tests/homebrew/libnx-subset/` contém arquivos da libnx (switchbrew) sem alteração, usados só
para compilar homebrews de teste. Licença ISC em `tests/homebrew/libnx-subset/LICENSE.md`.
