/* Segmentos alinhados a 4 KiB, como o formato NRO exige. */
ENTRY(_start)
SECTIONS {
    . = 0;
    .text : { KEEP(*(.crt0)) *(.text .text.*) }
    . = ALIGN(0x1000);
    __ro_start = .;
    .rodata : { *(.rodata .rodata.*) }
    . = ALIGN(0x1000);
    __data_start = .;
    .data : { *(.data .data.*) }
    __data_end = .;
    . = ALIGN(8);
    .bss (NOLOAD) : { __bss_start__ = .; *(.bss .bss.* COMMON) . = ALIGN(8); __bss_end__ = .; }
    /DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
}
