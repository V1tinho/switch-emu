// Teste do kernel do switch-emu usando código da própria libnx (subconjunto em
// ../libnx-subset): IPC CMIF com sm: e set (incluindo domínio e buffer de
// saída), threads, mutex, variável de condição, eventos e timeout.
#include "types.h"
#include "result.h"
#include "arm/tls.h"
#include "kernel/svc.h"
#include "kernel/mutex.h"
#include "kernel/condvar.h"
#include "sf/cmif.h"
#include "internal.h"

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

static void print_n(const char *s, u64 n) { svcOutputDebugString(s, n); }
static void print(const char *s) {
    u64 n = 0;
    while (s[n]) n++;
    print_n(s, n);
}
static void print_u64(u64 v) {
    char buf[24];
    int i = sizeof buf;
    do { buf[--i] = (char)('0' + v % 10); v /= 10; } while (v);
    print_n(buf + i, sizeof buf - i);
}
static void print_hex(u64 v) {
    char buf[10] = "0x";
    int n = 2;
    for (int sh = 28; sh >= 0; sh -= 4) {
        unsigned d = (v >> sh) & 0xF;
        if (d || n > 2 || sh == 0) buf[n++] = "0123456789abcdef"[d];
    }
    print_n(buf, n);
}
static int failures;
static void check(const char *what, Result rc) {
    print(R_SUCCEEDED(rc) ? "  ok    " : "  FALHA ");
    print(what);
    if (R_FAILED(rc)) { print(" rc="); print_hex(rc); failures++; }
    print("\n");
}

static void setup_thread_vars(Handle h) {
    ThreadVars *tv = getThreadVars();
    tv->magic = THREADVARS_MAGIC;
    tv->handle = h;
}

// ------------------------------------------------------------------ IPC

static Result send_request(Handle h, u32 cmd, const void *in, u32 in_size, bool pid, u32 object_id) {
    CmifRequest req = cmifMakeRequest(armGetTls(), (CmifRequestFormat){
        .object_id = object_id, .request_id = cmd, .data_size = in_size, .send_pid = pid,
    });
    if (in_size) memcpy(req.data, in, in_size);
    return svcSendSyncRequest(h);
}

static void test_ipc(void) {
    print("IPC:\n");
    Handle sm;
    check("svcConnectToNamedPort(\"sm:\")", svcConnectToNamedPort(&sm, "sm:"));

    u64 placeholder = 0;
    CmifResponse res;
    Result rc = send_request(sm, 0, &placeholder, 8, true, 0);
    if (R_SUCCEEDED(rc)) rc = cmifParseResponse(&res, armGetTls(), false, 0);
    check("sm: RegisterClient", rc);

    u64 name = 0;
    memcpy(&name, "set", 3);
    Handle set = 0;
    rc = send_request(sm, 1, &name, 8, false, 0);
    if (R_SUCCEEDED(rc)) rc = cmifParseResponse(&res, armGetTls(), false, 0);
    if (R_SUCCEEDED(rc)) set = cmifResponseGetMoveHandle(&res);
    check("sm: GetServiceHandle(\"set\")", rc);

    rc = send_request(set, 0, 0, 0, false, 0);
    u64 lang = 0;
    if (R_SUCCEEDED(rc)) rc = cmifParseResponse(&res, armGetTls(), false, 8);
    if (R_SUCCEEDED(rc)) lang = *(u64 *)res.data;
    check("set: GetLanguageCode", rc);
    print("    idioma: ");
    print((const char *)&lang);
    print("\n");

    // GetAvailableLanguageCodes2: buffer de saída tipo B (HipcMapAlias).
    u64 codes[64] = {0};
    CmifRequest req = cmifMakeRequest(armGetTls(), (CmifRequestFormat){
        .request_id = 5, .num_out_buffers = 1,
    });
    cmifRequestOutBuffer(&req, codes, sizeof codes, HipcBufferMode_Normal);
    rc = svcSendSyncRequest(set);
    s32 count = 0;
    if (R_SUCCEEDED(rc)) rc = cmifParseResponse(&res, armGetTls(), false, 4);
    if (R_SUCCEEDED(rc)) count = *(s32 *)res.data;
    check("set: GetAvailableLanguageCodes2", rc);
    print("    ");
    print_u64(count);
    print(" idiomas, o último é ");
    print((const char *)&codes[count - 1]);
    print("\n");

    // Converte a sessão em domínio e chama pelo id do objeto.
    u32 object_id = 0;
    check("cmifConvertCurrentObjectToDomain", cmifConvertCurrentObjectToDomain(set, &object_id));
    rc = send_request(set, 4, 0, 0, false, object_id);
    u32 region = 99;
    if (R_SUCCEEDED(rc)) rc = cmifParseResponse(&res, armGetTls(), true, 4);
    if (R_SUCCEEDED(rc)) region = *(u32 *)res.data;
    check("set (domínio): GetRegionCode", rc);
    print("    região: ");
    print_u64(region);
    print("\n");

    cmifMakeCloseRequest(armGetTls(), object_id);
    check("fechar objeto do domínio", svcSendSyncRequest(set));
    check("svcCloseHandle(set)", svcCloseHandle(set));
    check("svcCloseHandle(sm)", svcCloseHandle(sm));
}

// ------------------------------------------------------------------ threads

#define WORKERS 3
#define ITERATIONS 200

static Mutex g_mutex;
static CondVar g_cond;
static u64 g_counter;
static int g_done;
static Handle g_handles[WORKERS];
static Handle g_event_w, g_event_r;
static u8 g_stacks[WORKERS][0x4000] __attribute__((aligned(16)));

static void worker(void *arg) {
    u64 idx = (u64)arg;
    setup_thread_vars(g_handles[idx]);
    for (int i = 0; i < ITERATIONS; i++) {
        mutexLock(&g_mutex);
        u64 v = g_counter;
        svcSleepThread(0); // cede a vez dentro da seção crítica: força disputa
        g_counter = v + 1;
        mutexUnlock(&g_mutex);
    }
    mutexLock(&g_mutex);
    g_done++;
    condvarWakeAll(&g_cond);
    mutexUnlock(&g_mutex);
    if (idx == 0) svcSignalEvent(g_event_w);
    svcExitThread();
}

static void test_threads(void) {
    print("Threads:\n");
    mutexInit(&g_mutex);
    condvarInit(&g_cond);
    check("svcCreateEvent", svcCreateEvent(&g_event_w, &g_event_r));

    Result rc = svcWaitSynchronizationSingle(g_event_r, 1000);
    print(rc == 0xEA01 ? "  ok    " : "  FALHA ");
    print("espera com timeout num evento não sinalizado\n");
    if (rc != 0xEA01) failures++;

    for (u64 i = 0; i < WORKERS; i++) {
        check("svcCreateThread", svcCreateThread(&g_handles[i], (void *)worker, (void *)i,
                                                 g_stacks[i] + sizeof g_stacks[i], 0x2C, -2));
    }
    for (u64 i = 0; i < WORKERS; i++) check("svcStartThread", svcStartThread(g_handles[i]));

    mutexLock(&g_mutex);
    while (g_done < WORKERS) condvarWait(&g_cond, &g_mutex);
    mutexUnlock(&g_mutex);
    print("  ok    condvarWait acordou com todas as threads prontas\n");

    s32 idx = -1;
    check("evento sinalizado pela thread 0", svcWaitSynchronization(&idx, &g_event_r, 1, UINT64_MAX));
    check("svcResetSignal", svcResetSignal(g_event_r));
    for (int i = 0; i < WORKERS; i++)
        check("esperar a thread terminar", svcWaitSynchronizationSingle(g_handles[i], UINT64_MAX));

    print("  contador = ");
    print_u64(g_counter);
    print(" (esperado ");
    print_u64(WORKERS * ITERATIONS);
    print(")\n");
    if (g_counter != WORKERS * ITERATIONS) failures++;
}

int main(void *ctx) {
    // Primeira ConfigEntry do hbloader: handle da thread principal.
    const u32 *entry = ctx;
    Handle main_handle = 0;
    for (; entry[0] != 0; entry += 6)
        if (entry[0] == 1) main_handle = entry[2];
    setup_thread_vars(main_handle);

    print("== ipc-threads (libnx) ==\n");
    test_ipc();
    test_threads();
    print(failures ? "RESULTADO: FALHOU\n" : "RESULTADO: OK\n");
    return failures;
}
