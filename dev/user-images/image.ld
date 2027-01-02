/* One fixed entry for all prototype images. The kernel supplies the mappings. */
SECTIONS {
    . = 0x40000000;
    .text : { KEEP(*(.kmiri_start)) *(.text .text.*) }
    .note.gnu.build-id : { *(.note.gnu.build-id) }
    .rodata : { *(.rodata .rodata.*) }
    . = ALIGN(4096);
    .data : { *(.data .data.*) }
    .tdata : { *(.tdata .tdata.*) }
    .tbss : { *(.tbss .tbss.*) }
    .bss : { *(.bss .bss.*) }
}
