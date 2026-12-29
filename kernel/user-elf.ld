OUTPUT_ARCH(riscv)
ENTRY(_start)

PHDRS
{
  text PT_LOAD FLAGS(5); /* PF_R | PF_X */
  data PT_LOAD FLAGS(6); /* PF_R | PF_W */
}

SECTIONS
{
  . = 0x40000000;
  .text : {
    KEEP(*(.text.init))
    *(.text .text.*)
  } :text
  .rodata : {
    *(.rodata .rodata.*)
    *(.srodata .srodata.*)
  } :text

  . = ALIGN(4096);
  .data : {
    *(.data .data.*)
    *(.sdata .sdata.*)
  } :data
  .bss : ALIGN(16) {
    *(.bss .bss.*)
    *(.sbss .sbss.*)
    *(COMMON)
  } :data

  /DISCARD/ : {
    *(.eh_frame*)
    *(.comment)
    *(.note*)
    *(.riscv.attributes)
  }
}
