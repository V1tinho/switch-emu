/* Um único segmento RWX começando em 0x400000, alinhado em página no arquivo,
   para que o binário flat (objcopy -O binary) tenha o mesmo layout que o ELF. */
ENTRY(_start)
PHDRS { all PT_LOAD FILEHDR PHDRS FLAGS(7); }
SECTIONS {
    . = 0x400000;
    .text : { *(.text*) } :all
    .rodata : { *(.rodata*) } :all
    .data : { *(.data*) } :all
    .bss : { *(.bss*) *(COMMON) } :all
}
