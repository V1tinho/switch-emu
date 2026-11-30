#!/usr/bin/env bash
# Compila os homebrews de teste em tests/homebrew/*.nro.
# Requer: clang, ld.lld, llvm-objcopy, llvm-nm, python3 com Pillow.
set -euo pipefail
cd "$(dirname "$0")"
OUT=build
mkdir -p "$OUT"
CFLAGS=(--target=aarch64-none-elf -Qunused-arguments -mcpu=cortex-a57 -O2 -ffreestanding -fno-builtin
        -nostdlib -mgeneral-regs-only -fPIE -fno-stack-protector -ffunction-sections)

LIBNX=libnx-subset
LIBNX_FLAGS=(-I "$LIBNX/include/switch" -I "$LIBNX/include" -I "$LIBNX/source" -D__SWITCH__ -Wno-everything)

# build NOME TÍTULO AUTOR VERSÃO COR [libnx]
build() {
    local name=$1 title=$2 author=$3 version=$4 color=$5 uses_libnx=${6:-}
    local objs=("$OUT/$name-crt0.o" "$OUT/$name-main.o")
    local extra=()
    [ -n "$uses_libnx" ] && extra=("${LIBNX_FLAGS[@]}")
    clang "${CFLAGS[@]}" -c "$name/crt0.s" -o "$OUT/$name-crt0.o"
    clang "${CFLAGS[@]}" "${extra[@]}" -c "$name/main.c" -o "$OUT/$name-main.o"
    if [ -n "$uses_libnx" ]; then
        local srcs=(kernel/svc.s kernel/mutex.c kernel/condvar.c)
        [ "$uses_libnx" = display ] && srcs+=(stubs.c arm/cache.s kernel/tmem.c runtime/hosversion.c
            display/parcel.c display/binder.c display/buffer_producer.c display/native_window.c
            display/framebuffer.c display/default_window.c services/vi.c services/nv.c
            nvidia/map.c nvidia/fence.c nvidia/ioctl/nvmap.c nvidia/ioctl/nvhost-ctrl.c)
        for src in "${srcs[@]}"; do
            local o="$OUT/$name-libnx-${src//\//_}.o"
            clang "${CFLAGS[@]}" "${extra[@]}" -c "$LIBNX/source/$src" -o "$o"
            objs+=("$o")
        done
    fi
    ld.lld -T "$name/link.ld" -static --gc-sections -e _start "${objs[@]}" -o "$OUT/$name.elf"
    python3 mknro.py "$OUT/$name.elf" "$name.nro" \
        --title "$title" --author "$author" --version "$version" --icon-color "$color"
}

build ola-mundo "Olá Mundo (switch-emu)" "switch-emu" "1.0" 3DA5FF
build ipc-threads "Teste de IPC e threads" "switch-emu" "1.0" 9B59B6 libnx
build servicos "Teste de time e cartão SD" "switch-emu" "1.0" 1ABC9C libnx
build tela "Teste de imagem na tela" "switch-emu" "1.0" E67E22 display
