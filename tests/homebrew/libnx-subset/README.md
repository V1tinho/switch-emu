# Subconjunto da libnx

Arquivos copiados sem alteração de [switchbrew/libnx](https://github.com/switchbrew/libnx)
(licença ISC, veja `LICENSE.md`), usados só pelos homebrews de teste:

- `include/switch/`: `types.h`, `result.h`, `arm/tls.h`, `arm/counter.h`, `arm/thread_context.h`,
  `kernel/svc.h`, `kernel/mutex.h`, `kernel/condvar.h`, `sf/hipc.h`, `sf/cmif.h`, `sf/service.h`
- `source/kernel/`: `svc.s`, `mutex.c`, `condvar.c`

Escritos para cá (substituem partes do devkitPro/newlib): `include/sys/lock.h`, `include/assert.h` e
`source/internal.h` (só o `ThreadVars`).
