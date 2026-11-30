// Fibonacci e outros cálculos em C, compilados com clang -O2 (bare-metal,
// sem libc). Exercita o código que um compilador gera de verdade.
typedef unsigned long u64;
typedef long i64;

static i64 sys(i64 n, i64 a, i64 b, i64 c) {
    register i64 x8 __asm__("x8") = n;
    register i64 x0 __asm__("x0") = a;
    register i64 x1 __asm__("x1") = b;
    register i64 x2 __asm__("x2") = c;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x8), "r"(x1), "r"(x2) : "memory");
    return x0;
}

static void write_str(const char *s, u64 n) { sys(64, 1, (i64)s, (i64)n); }

static void print_i64(i64 v) {
    char buf[24];
    int i = sizeof buf;
    buf[--i] = '\n';
    u64 u = v < 0 ? -(u64)v : (u64)v;
    do {
        buf[--i] = (char)('0' + u % 10);
        u /= 10;
    } while (u);
    if (v < 0) buf[--i] = '-';
    write_str(buf + i, sizeof buf - i);
}

static u64 fib_rec(unsigned n) { return n < 2 ? n : fib_rec(n - 1) + fib_rec(n - 2); }

static int isqrt(int x) {
    int r = 0;
    while ((r + 1) * (r + 1) <= x) r++;
    return r;
}

__attribute__((noinline)) static int count_primes(int limit) {
    static unsigned char composite[1000];
    int count = 0;
    for (int i = 2; i < limit; i++) {
        if (composite[i]) continue;
        count++;
        for (int j = i * i; j < limit; j += i) composite[j] = 1;
    }
    return count;
}

__attribute__((noinline)) static void sort(int *a, int n) {
    for (int i = 1; i < n; i++) {
        int k = a[i], j = i - 1;
        while (j >= 0 && a[j] > k) {
            a[j + 1] = a[j];
            j--;
        }
        a[j + 1] = k;
    }
}

void _start(void) {
    write_str("fib:\n", 5);
    u64 a = 0, b = 1;
    for (int i = 0; i <= 92; i++) { // F(92) é o maior que cabe em i64
        print_i64((i64)a);
        u64 t = a + b;
        a = b;
        b = t;
    }
    write_str("fib_rec(20):\n", 13);
    print_i64((i64)fib_rec(20));

    write_str("primos < 1000:\n", 15);
    print_i64(count_primes(1000));

    int v[] = {5, -3, 99, 0, -42, 7, 7, 1 << 30, -(1 << 30), 12};
    sort(v, 10);
    write_str("ordenado:\n", 10);
    for (int i = 0; i < 10; i++) print_i64(v[i]);

    write_str("misc:\n", 6);
    print_i64(isqrt(1000000));
    print_i64((i64)0x8000000000000000ul / -3);
    print_i64((i64)(((unsigned)-7) >> 1));
    print_i64(-(i64)(-12345 % 100));

    sys(93, 0, 0, 0);
    __builtin_unreachable();
}
