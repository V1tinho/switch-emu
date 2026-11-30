// Homebrew de teste do switch-emu: só SVCs do Horizon, sem libnx.
// Saída via svcOutputDebugString (aparece no log do emulador).
typedef unsigned long u64;
typedef unsigned int u32;

#define CUR_PROCESS 0xFFFF8001ul

static u64 svc_output(const char *s, u64 len) {
    register u64 x0 __asm__("x0") = (u64)s;
    register u64 x1 __asm__("x1") = len;
    __asm__ volatile("svc 0x27" : "+r"(x0) : "r"(x1) : "memory");
    return x0;
}

static u64 svc_set_heap_size(u64 size, u64 *addr) {
    register u64 x0 __asm__("x0");
    register u64 x1 __asm__("x1") = size;
    __asm__ volatile("svc 0x1" : "=r"(x0), "+r"(x1) : : "memory");
    *addr = x1;
    return x0;
}

static u64 svc_get_info(u64 *out, u64 id0, u64 handle, u64 id1) {
    register u64 x0 __asm__("x0");
    register u64 x1 __asm__("x1") = id0;
    register u64 x2 __asm__("x2") = handle;
    register u64 x3 __asm__("x3") = id1;
    __asm__ volatile("svc 0x29" : "=r"(x0), "+r"(x1) : "r"(x2), "r"(x3) : "memory");
    *out = x1;
    return x0;
}

static u64 svc_get_system_tick(void) {
    register u64 x0 __asm__("x0");
    __asm__ volatile("svc 0x1E" : "=r"(x0) : : "memory");
    return x0;
}

// O compilador pode gerar chamadas a estas funções.
void *memset(void *d, int c, unsigned long n) {
    unsigned char *p = d;
    while (n--) *p++ = (unsigned char)c;
    return d;
}
void *memcpy(void *d, const void *s, unsigned long n) {
    unsigned char *p = d;
    const unsigned char *q = s;
    while (n--) *p++ = *q++;
    return d;
}

static u64 strlen_(const char *s) {
    u64 n = 0;
    while (s[n]) n++;
    return n;
}

static void print(const char *s) { svc_output(s, strlen_(s)); }

static void print_u64(u64 v) {
    char buf[24];
    int i = sizeof buf;
    do {
        buf[--i] = (char)('0' + v % 10);
        v /= 10;
    } while (v);
    svc_output(buf + i, sizeof buf - i);
}

static void print_hex(u64 v) {
    char buf[18] = "0x";
    for (int i = 0; i < 16; i++) buf[2 + i] = "0123456789abcdef"[(v >> (60 - 4 * i)) & 0xF];
    svc_output(buf, sizeof buf);
}

static u64 calls; // no BSS: precisa começar em zero

static u64 fib(u64 n) {
    calls++;
    return n < 2 ? n : fib(n - 1) + fib(n - 2);
}

int main(void) {
    print("Olá do switch-emu!\n");
    print("Este homebrew foi carregado como NRO e roda sobre o kernel HLE.\n\n");

    print("Fibonacci:");
    u64 a = 0, b = 1;
    for (int i = 0; i < 15; i++) {
        print(" ");
        print_u64(a);
        u64 t = a + b;
        a = b;
        b = t;
    }
    print("\nfib(20) recursivo = ");
    print_u64(fib(20));
    print(" (");
    print_u64(calls);
    print(" chamadas)\n");

    u64 heap = 0;
    if (svc_set_heap_size(0x200000, &heap) == 0) {
        u64 *arr = (u64 *)heap;
        u64 sum = 0;
        for (u64 i = 0; i < 1000; i++) arr[i] = i * i;
        for (u64 i = 0; i < 1000; i++) sum += arr[i];
        print("Heap de 2 MiB em ");
        print_hex(heap);
        print(", soma dos quadrados 0..999 = ");
        print_u64(sum);
        print("\n");
    } else {
        print("svcSetHeapSize falhou\n");
    }

    u64 tls;
    __asm__ volatile("mrs %0, tpidrro_el0" : "=r"(tls));
    print("TLS da thread em ");
    print_hex(tls);
    print("\n");

    u64 total = 0;
    svc_get_info(&total, 6, CUR_PROCESS, 0);
    print("Memória total anunciada: ");
    print_u64(total >> 20);
    print(" MiB\n");

    print("Instruções executadas até aqui: ");
    print_u64(svc_get_system_tick());
    print("\n\nTchau!\n");
    return 0;
}
