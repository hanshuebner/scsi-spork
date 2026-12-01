MEMORY {
    FLASH : ORIGIN = 0x10000000, LENGTH = 1024K
    RAM_TEXT_LOAD : ORIGIN = 0x10100000, LENGTH = 3072K
    /* The XIP cache pinned as SRAM at the top of the XIP address space,
     * outside the QMI windows; code here is fetched over the core's code
     * bus, separate from data on the system bus. */
    FAST_RAM : ORIGIN = 0x13FFC000, LENGTH = 16K
    /* SRAM0-7 and the two 4K banks SRAM8/9 above them, contiguous; the
     * stack starts at the top, in SRAM9. */
    RAM   : ORIGIN = 0x20000000, LENGTH = 520K
}

SECTIONS {
    /* Boot ROM image definition, within the first 4 KB of flash. */
    .start_block : ALIGN(4)
    {
        __start_block_addr = .;
        KEEP(*(.start_block));
        KEEP(*(.boot_info));
    } > FLASH
} INSERT AFTER .vector_table;

_stext = ADDR(.start_block) + SIZEOF(.start_block);

SECTIONS {
    .bi_entries : ALIGN(4)
    {
        __bi_entries_start = .;
        KEEP(*(.bi_entries));
        . = ALIGN(4);
        __bi_entries_end = .;
    } > FLASH
} INSERT AFTER .text;

SECTIONS {
    .end_block : ALIGN(4)
    {
        __end_block_addr = .;
        KEEP(*(.end_block));
    } > FLASH
} INSERT AFTER .uninit;

PROVIDE(start_to_end = __end_block_addr - __start_block_addr);
PROVIDE(end_to_start = __start_block_addr - __end_block_addr);

/* Code and read-only data run from RAM: the 16 KB XIP cache cannot hold
 * the code of one SCSI command, and each miss stalls on the flash. The
 * reset handler calls __pre_init first; the link redirects that call
 * (--wrap=__pre_init) to __wrap___pre_init, which stays in flash in .text
 * (section .HardFault.*), copies .ram_text from its flash load address and
 * then calls embassy-rp's __pre_init, already in RAM. */
SECTIONS {
    .ram_text : ALIGN(4)
    {
        __sram_text = .;
        *(.text .text.*);
        *(.rodata .rodata.*);
        . = ALIGN(4);
        __eram_text = .;
    } > RAM AT > RAM_TEXT_LOAD
    __siram_text = LOADADDR(.ram_text);
} INSERT BEFORE .text;

/* The flash image of .ram_text sits 1 MB into the flash, clear of the
 * sections cortex-m-rt places from the start of the flash. */
ASSERT(__end_block_addr <= ORIGIN(RAM_TEXT_LOAD), "flash image runs into the .ram_text load area")

/* Hot loops of the PHY (sections .fast_text.*) run from the pinned XIP
 * cache; main pins it and copies this section from its load address
 * (fast_ram_init in src/main.rs). */
SECTIONS {
    .fast_text : ALIGN(8)
    {
        __sfast = .;
        *(.fast_text .fast_text.*);
        . = ALIGN(8);
        __efast = .;
    } > FAST_RAM AT > RAM_TEXT_LOAD
    __sifast = LOADADDR(.fast_text);
} INSERT AFTER .ram_text;
