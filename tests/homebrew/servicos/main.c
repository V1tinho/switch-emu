// Teste dos serviços time e fsp-srv, fazendo as mesmas chamadas que os
// clientes da libnx (services/time.c e services/fs.c) via sf/service.h.
#include "types.h"
#include "result.h"
#include "arm/tls.h"
#include "arm/counter.h"
#include "kernel/svc.h"
#include "sf/service.h"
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
static int memcmp_(const void *a, const void *b, unsigned long n) {
    const unsigned char *p = a, *q = b;
    for (; n; n--, p++, q++) if (*p != *q) return *p - *q;
    return 0;
}

static void print_n(const char *s, u64 n) { svcOutputDebugString(s, n); }
static u64 strlen_(const char *s) { u64 n = 0; while (s[n]) n++; return n; }
static void print(const char *s) { print_n(s, strlen_(s)); }
static void print_u64(u64 v) {
    char buf[24];
    int i = sizeof buf;
    do { buf[--i] = (char)('0' + v % 10); v /= 10; } while (v);
    print_n(buf + i, sizeof buf - i);
}
static void print_2(u64 v) { if (v < 10) print("0"); print_u64(v); }
static void print_hex(u64 v) {
    char buf[18] = "0x";
    int n = 2;
    for (int sh = 60; sh >= 0; sh -= 4) {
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

static Service g_sm;

static Result get_service(Service *out, const char *name) {
    u64 n = 0;
    memcpy(&n, name, strlen_(name));
    Handle h = 0;
    Result rc = serviceDispatchIn(&g_sm, 1, n,
        .out_handle_attrs = { SfOutHandleAttr_HipcMove },
        .out_handles = &h,
    );
    if (R_SUCCEEDED(rc)) serviceCreate(out, h);
    return rc;
}

// ------------------------------------------------------------------ time

typedef struct { s64 base_time; Uuid source_id; } SteadyType;
typedef struct { s64 offset; s64 time_point; Uuid source_id; } SystemClockContext;

#define SHMEM_ADDR 0x5000000000ul

// Igual a _timeReadSharedmemObj da libnx.
static void read_shared(void *out, u64 offset, u64 size) {
    volatile u32 *counter = (volatile u32 *)(SHMEM_ADDR + offset);
    u8 *data = (u8 *)(SHMEM_ADDR + offset + 8);
    u32 cur;
    do {
        cur = *counter;
        memcpy(out, data + (cur & 1) * size, size);
    } while (cur != *counter);
}

static void test_time(void) {
    print("time:\n");
    Service time, user_clock, steady, tz;
    check("sm: GetServiceHandle(\"time:u\")", get_service(&time, "time:u"));
    check("GetStandardUserSystemClock", serviceDispatch(&time, 0, .out_num_objects = 1, .out_objects = &user_clock));
    check("GetStandardSteadyClock", serviceDispatch(&time, 2, .out_num_objects = 1, .out_objects = &steady));
    check("GetTimeZoneService", serviceDispatch(&time, 3, .out_num_objects = 1, .out_objects = &tz));

    Handle shmem = 0;
    check("GetSharedMemoryNativeHandle", serviceDispatch(&time, 20,
        .out_handle_attrs = { SfOutHandleAttr_HipcCopy }, .out_handles = &shmem));
    check("svcMapSharedMemory", svcMapSharedMemory(shmem, (void *)SHMEM_ADDR, 0x1000, Perm_R));

    // timeGetCurrentTime pela memória compartilhada (como a libnx faz no 6.0.0+).
    SteadyType st;
    SystemClockContext ctx;
    read_shared(&st, 0x00, sizeof st);
    read_shared(&ctx, 0x38, sizeof ctx);
    int same_source = memcmp_(&st.source_id, &ctx.source_id, sizeof(Uuid)) == 0;
    print(same_source ? "  ok    " : "  FALHA ");
    print("relógio steady e contexto com a mesma fonte\n");
    if (!same_source) failures++;
    u64 ticks = armGetSystemTick();
    u64 now_shm = ctx.offset + (st.base_time + (s64)(ticks * 625 / 12)) / 1000000000L;

    // E pelo comando IPC GetCurrentTime.
    u64 now_ipc = 0;
    check("ISystemClock GetCurrentTime", serviceDispatchOut(&user_clock, 0, now_ipc));
    u64 diff = now_ipc > now_shm ? now_ipc - now_shm : now_shm - now_ipc;
    print(diff <= 1 ? "  ok    " : "  FALHA ");
    print("memória compartilhada e IPC concordam\n");
    if (diff > 1) failures++;

    struct { u16 year; u8 month, day, hour, minute, second, pad; u32 wday, yday; char tz[8]; u32 dst; s32 offset; } cal;
    check("ToCalendarTimeWithMyRule", serviceDispatchInOut(&tz, 101, now_ipc, cal));
    print("    agora: ");
    print_u64(cal.year); print("-"); print_2(cal.month); print("-"); print_2(cal.day);
    print(" "); print_2(cal.hour); print(":"); print_2(cal.minute); print(" (");
    cal.tz[7] = 0; print(cal.tz); print(")\n");

    serviceClose(&tz);
    serviceClose(&steady);
    serviceClose(&user_clock);
    serviceClose(&time);
}

// ------------------------------------------------------------------ fs

typedef struct { char name[0x301]; u8 pad[3]; s8 type; u8 pad2[3]; s64 file_size; } DirEntry;

static Result path_cmd(Service *fs, u32 cmd, const char *path) {
    char p[0x301] = {0};
    memcpy(p, path, strlen_(path));
    return serviceDispatch(fs, cmd,
        .buffer_attrs = { SfBufferAttr_HipcPointer | SfBufferAttr_In },
        .buffers = { { p, sizeof p } });
}

static void test_fs(void) {
    print("fsp-srv:\n");
    Service fsp, fsp2, sd, file, dir;
    // fsInitialize: sessão em domínio + SetCurrentProcess, e clones (sessionmgr).
    check("sm: GetServiceHandle(\"fsp-srv\")", get_service(&fsp, "fsp-srv"));
    check("serviceConvertToDomain", serviceConvertToDomain(&fsp));
    u64 pid = 0;
    check("SetCurrentProcess", serviceDispatchIn(&fsp, 1, pid, .in_send_pid = true));
    check("serviceClone (sessão do mesmo domínio)", serviceClone(&fsp, &fsp2));
    check("OpenSdCardFileSystem (pelo clone)", serviceDispatch(&fsp2, 18, .out_num_objects = 1, .out_objects = &sd));

    path_cmd(&sd, 4, "/switch-emu-teste"); // limpa resto de execução anterior
    check("CreateDirectory", path_cmd(&sd, 2, "/switch-emu-teste"));
    Result rc = path_cmd(&sd, 2, "/switch-emu-teste");
    print(rc == 0x402 ? "  ok    " : "  FALHA ");
    print("criar de novo dá PathAlreadyExists\n");
    if (rc != 0x402) failures++;

    const char msg[] = "Olá, cartão SD!\n";
    char path[0x301] = "/switch-emu-teste/nota.txt";
    struct { u32 option; u32 pad; u64 size; } create_in = { 0, 0 };
    check("CreateFile", serviceDispatchIn(&sd, 0, create_in,
        .buffer_attrs = { SfBufferAttr_HipcPointer | SfBufferAttr_In }, .buffers = { { path, sizeof path } }));
    u32 mode = 2 | 4; // Write | AllowAppend
    check("OpenFile (escrita)", serviceDispatchIn(&sd, 8, mode,
        .buffer_attrs = { SfBufferAttr_HipcPointer | SfBufferAttr_In }, .buffers = { { path, sizeof path } },
        .out_num_objects = 1, .out_objects = &file));
    struct { u32 option; u32 pad; s64 offset; u64 size; } wr = { 1, 0, 0, sizeof msg - 1 };
    check("Write", serviceDispatchIn(&file, 1, wr,
        .buffer_attrs = { SfBufferAttr_HipcMapAlias | SfBufferAttr_In }, .buffers = { { msg, sizeof msg - 1 } }));
    serviceClose(&file);

    mode = 1; // Read
    check("OpenFile (leitura)", serviceDispatchIn(&sd, 8, mode,
        .buffer_attrs = { SfBufferAttr_HipcPointer | SfBufferAttr_In }, .buffers = { { path, sizeof path } },
        .out_num_objects = 1, .out_objects = &file));
    s64 size = 0;
    check("GetSize", serviceDispatchOut(&file, 4, size));
    char back[64] = {0};
    u64 nread = 0;
    struct { u32 option; u32 pad; s64 offset; u64 size; } rd = { 0, 0, 0, sizeof back };
    check("Read", serviceDispatchInOut(&file, 0, rd, nread,
        .buffer_attrs = { SfBufferAttr_HipcMapAlias | SfBufferAttr_Out }, .buffers = { { back, sizeof back } }));
    int same = nread == sizeof msg - 1 && memcmp_(back, msg, nread) == 0;
    print(same ? "  ok    " : "  FALHA ");
    print("conteúdo lido = conteúdo escrito: ");
    print_n(back, nread);
    if (!same) failures++;
    serviceClose(&file);

    u32 dir_mode = 3; // diretórios e arquivos
    check("OpenDirectory", serviceDispatchIn(&sd, 9, dir_mode,
        .buffer_attrs = { SfBufferAttr_HipcPointer | SfBufferAttr_In },
        .buffers = { { "/switch-emu-teste", 0x301 } }, .out_num_objects = 1, .out_objects = &dir));
    static DirEntry entries[4];
    s64 count = 0;
    check("IDirectory Read", serviceDispatchOut(&dir, 0, count,
        .buffer_attrs = { SfBufferAttr_HipcMapAlias | SfBufferAttr_Out }, .buffers = { { entries, sizeof entries } }));
    print("    "); print_u64(count); print(" entrada: ");
    if (count > 0) { print(entries[0].name); print(" ("); print_u64(entries[0].file_size); print(" bytes)"); }
    print("\n");
    serviceClose(&dir);

    rc = path_cmd(&sd, 1, "/../fora.txt");
    print(rc == 0x2EE402 ? "  ok    " : "  FALHA ");
    print("caminho que sai da raiz é recusado (InvalidPath)\n");
    if (rc != 0x2EE402) failures++;

    check("DeleteDirectoryRecursively", path_cmd(&sd, 4, "/switch-emu-teste"));
    serviceClose(&sd);
    serviceClose(&fsp2);
    serviceClose(&fsp);
}

int main(void *ctx) {
    const u32 *entry = ctx;
    for (; entry[0] != 0; entry += 6)
        if (entry[0] == 1) getThreadVars()->handle = entry[2];

    print("== servicos (time + fsp-srv) ==\n");
    Handle sm;
    check("svcConnectToNamedPort(\"sm:\")", svcConnectToNamedPort(&sm, "sm:"));
    serviceCreate(&g_sm, sm);
    u64 placeholder = 0;
    check("sm: RegisterClient", serviceDispatchIn(&g_sm, 0, placeholder, .in_send_pid = true));
    test_time();
    test_fs();
    print(failures ? "RESULTADO: FALHOU\n" : "RESULTADO: OK\n");
    return failures;
}
