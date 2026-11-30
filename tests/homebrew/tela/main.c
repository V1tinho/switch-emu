// Teste da etapa 2 (imagem na tela) com a pilha de display da própria libnx:
// vi (camada), binder/IGraphicBufferProducer, nvdrv/nvmap e framebuffer.
// Desenha 3 quadros conhecidos e imprime uma soma de verificação de cada um.
#include <string.h>
#include "types.h"
#include "result.h"
#include "arm/tls.h"
#include "kernel/svc.h"
#include "runtime/hosversion.h"
#include "services/vi.h"
#include "display/native_window.h"
#include "display/framebuffer.h"
#include "internal.h"

Result smInitialize(void);
NWindow *nwindowGetDefault(void);
void __nx_win_init(void);
void __nx_win_exit(void);

static void print(const char *s) { svcOutputDebugString(s, strlen(s)); }
static void print_u64(u64 v) {
    char buf[24];
    int i = sizeof buf;
    do { buf[--i] = (char)('0' + v % 10); v /= 10; } while (v);
    svcOutputDebugString(buf + i, sizeof buf - i);
}
static void print_hex(u64 v) {
    char buf[18] = "0x";
    int n = 2;
    for (int sh = 60; sh >= 0; sh -= 4) {
        unsigned d = (v >> sh) & 0xF;
        if (d || n > 2 || sh == 0) buf[n++] = "0123456789abcdef"[d];
    }
    svcOutputDebugString(buf, n);
}
static int failures;
static void check(const char *what, Result rc) {
    print(R_SUCCEEDED(rc) ? "  ok    " : "  FALHA ");
    print(what);
    if (R_FAILED(rc)) { print(" rc="); print_hex(rc); failures++; }
    print("\n");
}

#define W 320
#define H 240

// Cor do pixel (x, y) no quadro f: degradê + 3 quadrados + um quadrado que anda.
static u32 pixel(u32 x, u32 y, u32 f) {
    u32 r = x * 255 / (W - 1), g = y * 255 / (H - 1), b = 64;
    if (y >= 20 && y < 80) {
        if (x >= 20 && x < 80) { r = 255; g = 0; b = 0; }
        else if (x >= 120 && x < 180) { r = 0; g = 255; b = 0; }
        else if (x >= 220 && x < 280) { r = 0; g = 0; b = 255; }
    }
    u32 mx = 20 + f * 100;
    if (y >= 140 && y < 200 && x >= mx && x < mx + 60) { r = g = b = 255; }
    return 0xFF000000u | (b << 16) | (g << 8) | r; // RGBA8888 em memória: R, G, B, A
}

int main(void *ctx) {
    const u32 *entry = ctx;
    for (; entry[0] != 0; entry += 6) {
        if (entry[0] == 1) getThreadVars()->handle = entry[2];
        if (entry[0] == 16) hosversionSet(entry[2]);
    }
    print("== tela (pilha de display da libnx) ==\n");
    check("smInitialize", smInitialize());

    __nx_win_init(); // vi:m, OpenDefaultDisplay, CreateStrayLayer, binder, conexão
    print("  ok    __nx_win_init (vi + camada + janela nativa)\n");

    Framebuffer fb;
    check("framebufferCreate (nvdrv, nvmap, 2 buffers)",
          framebufferCreate(&fb, nwindowGetDefault(), W, H, PIXEL_FORMAT_RGBA_8888, 2));
    check("framebufferMakeLinear", framebufferMakeLinear(&fb));

    for (u32 f = 0; f < 3; f++) {
        u32 stride;
        u32 *px = framebufferBegin(&fb, &stride);
        u64 sum = 0;
        for (u32 y = 0; y < H; y++) {
            u32 *row = (u32 *)((u8 *)px + y * stride);
            for (u32 x = 0; x < W; x++) {
                u32 c = pixel(x, y, f);
                row[x] = c;
                sum += c * (u64)(x + 1) + y;
            }
        }
        framebufferEnd(&fb); // converte para block-linear e entrega (QueueBuffer)
        print("  quadro ");
        print_u64(f);
        print(" entregue, soma ");
        print_hex(sum);
        print("\n");
    }

    framebufferClose(&fb);
    __nx_win_exit();
    print(failures ? "RESULTADO: FALHOU\n" : "RESULTADO: OK\n");
    return failures;
}
