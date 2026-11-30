/* <stdlib.h> mínimo para os homebrews de teste (sem newlib). */
#pragma once
#include <stddef.h>
void *malloc(size_t n);
void free(void *p);
