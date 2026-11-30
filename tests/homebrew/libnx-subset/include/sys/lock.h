/* Substituto mínimo do <sys/lock.h> do newlib do devkitPro (tipos usados por kernel/mutex.h). */
#pragma once
#include <stdint.h>
typedef uint32_t _LOCK_T;
typedef struct {
    _LOCK_T lock;
    uint32_t thread_tag;
    uint32_t counter;
} _LOCK_RECURSIVE_T;
