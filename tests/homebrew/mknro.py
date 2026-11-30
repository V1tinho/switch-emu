#!/usr/bin/env python3
"""Empacota um ELF (linkado com um link.ld como o de ola-mundo/) num NRO com
ícone e NACP. Substitui o elf2nro do devkitPro para os nossos testes.

Layout (libnx nro.h / nacp.h): NroStart em 0x0, NroHeader em 0x10, segmentos
alinhados a 4 KiB, e a seção ASET (ícone JPEG + NACP) depois do executável.

uso: mknro.py ELF SAIDA --title T --author A --version V [--icon-color RRGGBB]
"""
import argparse, io, struct, subprocess, sys, tempfile, os

def symbols(elf):
    out = subprocess.run(["llvm-nm", elf], check=True, capture_output=True, text=True).stdout
    syms = {}
    for line in out.splitlines():
        parts = line.split()
        if len(parts) == 3:
            syms[parts[2]] = int(parts[0], 16)
    return syms

def align(v, a=0x1000):
    return (v + a - 1) // a * a

def make_icon(title, color):
    from PIL import Image, ImageDraw, ImageFont
    im = Image.new("RGB", (256, 256), color)
    d = ImageDraw.Draw(im)
    light = tuple(min(255, c + 40) for c in color)
    for i in range(0, 256, 32):
        d.ellipse((i - 40, 180 - i // 3, i + 80, 300 - i // 3), fill=light)
    try:
        f = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", 110)
    except OSError:
        f = ImageFont.load_default()
    d.text((128, 105), title[0].upper(), font=f, fill="white", anchor="mm")
    b = io.BytesIO()
    im.save(b, "JPEG", quality=90)
    return b.getvalue()

def make_nacp(title, author, version):
    b = bytearray(0x4000)
    for i in range(16):
        e = i * 0x300
        t, a = title.encode()[:0x1FF], author.encode()[:0xFF]
        b[e:e + len(t)] = t
        b[e + 0x200:e + 0x200 + len(a)] = a
    v = version.encode()[:0xF]
    b[0x3060:0x3060 + len(v)] = v
    return bytes(b)

def main():
    p = argparse.ArgumentParser()
    p.add_argument("elf"); p.add_argument("out")
    p.add_argument("--title", required=True); p.add_argument("--author", required=True)
    p.add_argument("--version", required=True); p.add_argument("--icon-color", default="3DA5FF")
    a = p.parse_args()

    s = symbols(a.elf)
    ro_off, data_off = s["__ro_start"], s["__data_start"]
    data_end, bss_start, bss_end = s["__data_end"], s["__bss_start__"], s["__bss_end__"]
    with tempfile.TemporaryDirectory() as td:
        flat = os.path.join(td, "flat.bin")
        subprocess.run(["llvm-objcopy", "-O", "binary", a.elf, flat], check=True)
        image = bytearray(open(flat, "rb").read())

    size = align(data_end) if data_end > data_off else data_off
    image = image[:size] + bytes(max(0, size - len(image)))
    if image[0x10:0x80] != bytes(0x70):
        sys.exit("0x10..0x80 precisa estar livre para o cabeçalho NRO (veja crt0.s)")
    bss_size = align(bss_end - size) if bss_end > size else 0

    hdr = b"NRO0" + struct.pack("<III", 0, size, 0)
    hdr += struct.pack("<IIIIII", 0, ro_off, ro_off, data_off - ro_off, data_off, size - data_off)
    hdr += struct.pack("<II", bss_size, 0) + bytes(0x20)  # bss, reservado, build id
    image[0x10:0x10 + len(hdr)] = hdr

    color = tuple(int(a.icon_color[i:i + 2], 16) for i in (0, 2, 4))
    icon, nacp = make_icon(a.title, color), make_nacp(a.title, a.author, a.version)
    aset_hdr_size = 8 + 3 * 16
    aset = b"ASET" + struct.pack("<I", 0)
    aset += struct.pack("<QQ", aset_hdr_size, len(icon))
    aset += struct.pack("<QQ", aset_hdr_size + len(icon), len(nacp))
    aset += struct.pack("<QQ", 0, 0)
    open(a.out, "wb").write(bytes(image) + aset + icon + nacp)
    print(f"{a.out}: text={ro_off:#x} ro={data_off - ro_off:#x} data={size - data_off:#x} "
          f"bss={bss_size:#x} assets={len(icon) + len(nacp)} bytes")

if __name__ == "__main__":
    main()
