# Subconjunto da libnx

Arquivos copiados sem alteração de [switchbrew/libnx](https://github.com/switchbrew/libnx)
(licença ISC, veja `LICENSE.md`), usados só pelos homebrews de teste:

- `include/switch/`: `types.h`, `result.h`, `arm/tls.h`, `arm/counter.h`, `arm/thread_context.h`,
  `kernel/svc.h`, `kernel/mutex.h`, `kernel/condvar.h`, `sf/hipc.h`, `sf/cmif.h`, `sf/service.h`
- `source/kernel/`: `svc.s`, `mutex.c`, `condvar.c`

Escritos para cá (substituem partes do devkitPro/newlib): `include/sys/lock.h`, `include/assert.h` e
`source/internal.h` (só o `ThreadVars`).

## Pilha de display (etapa 2)

Também copiados da libnx: `display/` (parcel, binder, buffer producer, native window,
framebuffer, default window), `services/vi.c`, `services/nv.c`, `nvidia/` (map, fence, ioctls
de nvmap e nvhost-ctrl), `kernel/tmem.c`, `runtime/hosversion.c`, `arm/cache.s` e os headers
correspondentes.

Única alteração em arquivo da libnx: em `source/display/buffer_producer.c`, o array de tamanho
variável dentro de uma struct (extensão que só o GCC aceita) virou um array fixo de 0x80
inteiros (o máximo que a própria função valida), serializado com o mesmo tamanho de antes.

Escritos para cá: `include/switch/services/applet.h` (só o que vi.c e nv.c usam; os testes
rodam sem applet), `include/string.h`, `include/stdlib.h` e `source/stubs.c` (libc mínima,
alocador simples sobre o heap, cliente do `sm:`, eventos e `diagAbortWithResult`).
