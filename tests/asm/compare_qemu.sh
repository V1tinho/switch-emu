#!/usr/bin/env bash
# Monta cada tests/asm/*.s (e compila cada *.c com clang -O2), roda no qemu-aarch64 e no switch-emu (run-bin)
# e compara stdout e exit code. Requer: clang, ld.lld, llvm-objcopy, qemu-aarch64.
set -euo pipefail

cd "$(dirname "$0")"
ROOT=$(cd ../.. && pwd)
OUT=build
BASE=0x400000
mkdir -p "$OUT"

for tool in clang ld.lld llvm-objcopy qemu-aarch64; do
    command -v "$tool" >/dev/null || { echo "falta: $tool"; exit 2; }
done

cargo build -q --manifest-path "$ROOT/Cargo.toml" -p emu-cli
EMU="$ROOT/target/debug/switch-emu"

fail=0
CFLAGS=(--target=aarch64-none-elf -O2 -ffreestanding -nostdlib -fno-builtin
        -mgeneral-regs-only -fno-stack-protector -mcpu=cortex-a57)

for src in *.s *.c; do
    name=${src%.*}
    case "$src" in
        *.c) clang "${CFLAGS[@]}" -c "$src" -o "$OUT/$name.o" ;;
        *)   clang --target=aarch64-none-elf -c "$src" -o "$OUT/$name.o" ;;
    esac
    ld.lld -static -T link.ld "$OUT/$name.o" -o "$OUT/$name.elf"
    llvm-objcopy -O binary "$OUT/$name.elf" "$OUT/$name.bin"

    set +e
    q_out=$(qemu-aarch64 "$OUT/$name.elf"); q_rc=$?
    e_out=$("$EMU" run-bin --base $BASE "$OUT/$name.bin"); e_rc=$?
    set -e

    if [[ "$q_out" == "$e_out" && $q_rc -eq $e_rc ]]; then
        lines=$(printf '%s\n' "$e_out" | wc -l)
        sum=$(printf '%s' "$e_out" | sha256sum | cut -c1-12)
        echo "OK    $name (exit=$e_rc, $lines linhas, sha256 $sum)"
    else
        echo "FALHA $name"
        echo "  qemu: exit=$q_rc stdout=$(printf %q "$q_out")"
        echo "  emu:  exit=$e_rc stdout=$(printf %q "$e_out")"
        fail=1
    fi
done
exit $fail
