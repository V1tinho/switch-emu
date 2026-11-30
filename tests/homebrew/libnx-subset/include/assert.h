/* Substituto mínimo do <assert.h> (o service.h da libnx só usa static_assert). */
#pragma once
#define static_assert _Static_assert
#define assert(x) ((void)0)
