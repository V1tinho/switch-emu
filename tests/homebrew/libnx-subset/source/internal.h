/* Versão reduzida do nx/source/internal.h da libnx: só o ThreadVars, que é
 * o que mutex.c e condvar.c usam. Layout idêntico ao original. */
#pragma once
#include "types.h"
#include "arm/tls.h"

typedef struct {
    u32 magic;
    Handle handle;
    void* thread_ptr;
    void* reent;
    void* tls_tp;
} ThreadVars;

#define THREADVARS_MAGIC 0x21545624 // !TV$

static inline ThreadVars* getThreadVars(void)
{
    return (ThreadVars*)((u8*)armGetTls() + 0x200 - sizeof(ThreadVars));
}
