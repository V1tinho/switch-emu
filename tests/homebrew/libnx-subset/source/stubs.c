/* Partes do ambiente de execução que a libnx espera do devkitPro/newlib ou de
 * serviços que os testes não usam. Escrito para os homebrews de teste do
 * switch-emu (não vem da libnx). */
#include <string.h>
#include <stdlib.h>
#include "types.h"
#include "result.h"
#include "kernel/svc.h"
#include "kernel/event.h"
#include "sf/service.h"
#include "services/sm.h"
#include "services/applet.h"
#include "runtime/diag.h"

/* ---------------------------------------------------------------- libc */

void *memcpy(void *d, const void *s, size_t n) {
    unsigned char *p = d;
    const unsigned char *q = s;
    while (n--) *p++ = *q++;
    return d;
}
void *memmove(void *d, const void *s, size_t n) {
    unsigned char *p = d;
    const unsigned char *q = s;
    if (p < q) while (n--) *p++ = *q++;
    else { p += n; q += n; while (n--) *--p = *--q; }
    return d;
}
void *memset(void *d, int c, size_t n) {
    unsigned char *p = d;
    while (n--) *p++ = (unsigned char)c;
    return d;
}
int memcmp(const void *a, const void *b, size_t n) {
    const unsigned char *p = a, *q = b;
    for (; n; n--, p++, q++) if (*p != *q) return *p - *q;
    return 0;
}
size_t strlen(const char *s) { size_t n = 0; while (s[n]) n++; return n; }
char *strncpy(char *d, const char *s, size_t n) {
    size_t i = 0;
    for (; i < n && s[i]; i++) d[i] = s[i];
    for (; i < n; i++) d[i] = 0;
    return d;
}
int strcmp(const char *a, const char *b) {
    while (*a && *a == *b) { a++; b++; }
    return (unsigned char)*a - (unsigned char)*b;
}
int strncmp(const char *a, const char *b, size_t n) {
    for (; n; n--, a++, b++) { if (*a != *b || !*a) return (unsigned char)*a - (unsigned char)*b; }
    return 0;
}

/* Alocador simples sobre o heap do processo (svcSetHeapSize). Nunca libera. */
static u8 *g_heap, *g_heap_end;
static void *bump(size_t align, size_t n) {
    if (!g_heap) {
        void *addr = 0;
        if (R_FAILED(svcSetHeapSize(&addr, 0x2000000))) return 0;
        g_heap = addr;
        g_heap_end = g_heap + 0x2000000;
    }
    u8 *p = (u8 *)(((uintptr_t)g_heap + align - 1) & ~(uintptr_t)(align - 1));
    if (p + n > g_heap_end) return 0;
    g_heap = p + n;
    return p;
}
void *malloc(size_t n) { return bump(16, n); }
void free(void *p) { (void)p; }
void *__libnx_alloc(size_t n) { return bump(16, n); }
void *__libnx_aligned_alloc(size_t align, size_t n) { return bump(align, n); }
void __libnx_free(void *p) { (void)p; }

/* ---------------------------------------------------------------- sm */

static Service g_sm;

Result smInitialize(void) {
    Handle h;
    Result rc = svcConnectToNamedPort(&h, "sm:");
    if (R_SUCCEEDED(rc)) {
        serviceCreate(&g_sm, h);
        u64 pid = 0;
        rc = serviceDispatchIn(&g_sm, 0, pid, .in_send_pid = true);
    }
    return rc;
}
void smExit(void) { serviceClose(&g_sm); }
Result smGetServiceWrapper(Service *out, SmServiceName name) {
    Handle h = INVALID_HANDLE;
    Result rc = serviceDispatchIn(&g_sm, 1, name,
        .out_handle_attrs = { SfOutHandleAttr_HipcMove }, .out_handles = &h);
    if (R_SUCCEEDED(rc)) serviceCreate(out, h);
    return rc;
}

/* ---------------------------------------------------------------- applet (sem applet) */

AppletType appletGetAppletType(void) { return AppletType_None; }
u64 appletGetAppletResourceUserId(void) { return 0; }
Result appletCreateManagedDisplayLayer(u64 *out) { (void)out; return MAKERESULT(Module_Libnx, LibnxError_NotInitialized); }

/* ---------------------------------------------------------------- diag e eventos */

void NX_NORETURN diagAbortWithResult(Result res) {
    svcBreak(0, res, 0);
    for (;;) {}
}

void eventLoadRemote(Event *t, Handle handle, bool autoclear) {
    t->revent = handle;
    t->wevent = INVALID_HANDLE;
    t->autoclear = autoclear;
}
Result eventWait(Event *t, u64 timeout) {
    s32 idx;
    Result rc = svcWaitSynchronization(&idx, &t->revent, 1, timeout);
    if (R_SUCCEEDED(rc) && t->autoclear) svcResetSignal(t->revent);
    return rc;
}
void eventClose(Event *t) {
    if (t->revent != INVALID_HANDLE) svcCloseHandle(t->revent);
    if (t->wevent != INVALID_HANDLE) svcCloseHandle(t->wevent);
    t->revent = t->wevent = INVALID_HANDLE;
}
