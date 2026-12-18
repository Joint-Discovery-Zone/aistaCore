OUTPUT_ARCH(riscv)
ENTRY(_start)
SECTIONS
{
  . = 0x80200000;
  .text : {
    KEEP(*(.text.init))
    *(.text .text.*)
  }
  .rodata : {
    *(.rodata .rodata.*)
    *(.srodata .srodata.*)
  }
  .data : {
    *(.data .data.*)
    *(.sdata .sdata.*)
  }
  .bss (NOLOAD) : ALIGN(4096) {
    __bss_start = .;
    *(.bss.stack)
    *(.bss .bss.*)
    *(.sbss .sbss.*)
    *(COMMON)
    . = ALIGN(8);
    __bss_end = .;
  }
  /DISCARD/ : {
    *(.eh_frame*)
    *(.comment)
    *(.note*)
    *(.riscv.attributes)
  }
}
