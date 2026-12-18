OUTPUT_ARCH(riscv)
ENTRY(_start)
SECTIONS
{
  . = 0x40000000;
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
  .bss (NOLOAD) : ALIGN(16) {
    *(.bss .bss.*)
    *(.sbss .sbss.*)
    *(COMMON)
  }
  /DISCARD/ : {
    *(.eh_frame*)
    *(.comment)
    *(.note*)
    *(.riscv.attributes)
  }
}
