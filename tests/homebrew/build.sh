#!/usr/bin/env bash
# Compila os homebrews de teste em tests/homebrew/*.nro.
# Requer: clang, ld.lld, llvm-objcopy, llvm-nm, python3 com Pillow.
set -euo pipefail
cd "$(dirname "$0")"
OUT=build
mkdir -p "$OUT"
CFLAGS=(--target=aarch64-none-elf -mcpu=cortex-a57 -O2 -ffreestanding -fno-builtin
        -nostdlib -mgeneral-regs-only -fPIE -fno-stack-protector -ffunction-sections)

build() {
    local name=$1 title=$2 author=$3 version=$4 color=$5
    clang "${CFLAGS[@]}" -c "$name/crt0.s" -o "$OUT/$name-crt0.o"
    clang "${CFLAGS[@]}" -c "$name/main.c" -o "$OUT/$name-main.o"
    ld.lld -T "$name/link.ld" -static --gc-sections -e _start \
        "$OUT/$name-crt0.o" "$OUT/$name-main.o" -o "$OUT/$name.elf"
    python3 mknro.py "$OUT/$name.elf" "$name.nro" \
        --title "$title" --author "$author" --version "$version" --icon-color "$color"
}

build ola-mundo "Olá Mundo (switch-emu)" "switch-emu" "1.0" 3DA5FF
