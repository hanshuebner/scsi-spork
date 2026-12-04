MEMORY {
    BOOT2 : ORIGIN = 0x10000000, LENGTH = 0x100
    /* The main firmware region ends at 1,664 KiB (PLT-120, OQ-PLT-16):
     * the ROM drive (src/romdrive.rs) and the board configuration in the
     * last 8 KiB (src/bcf) follow; the link fails when the image outgrows
     * the region. */
    FLASH : ORIGIN = 0x10000100, LENGTH = 1664K - 0x100
    RAM   : ORIGIN = 0x20000000, LENGTH = 256K
    /* The scratch banks SCRATCH_A and SCRATCH_B, contiguous. */
    SCRATCH : ORIGIN = 0x20040000, LENGTH = 8K
}


/* Core 1's stack (src/usb/core1.rs) fills both scratch banks. */
SECTIONS {
    .core1_stack (NOLOAD) : ALIGN(8)
    {
        KEEP(*(.core1_stack .core1_stack.*));
    } > SCRATCH
} INSERT BEFORE .uninit;

/* Read-only data the code reads from the flash in place: the web page,
 * the configuration schema and the CYW43439 firmware (WEB-10, WEB-38). */
SECTIONS {
    .flash_rodata : ALIGN(4)
    {
        *(.flash_rodata .flash_rodata.*);
    } > FLASH
} INSERT AFTER .rodata;

/* Code that runs from RAM: the reset handler copies .ram_text from its
 * load address before __pre_init (--wrap=__pre_init, __wrap___pre_init in
 * src/main.rs). On the RP2040 the RAM goes to the main stack, which start-
 * up needs up to 65 KB of (settings, discovery and the card's directory
 * reads, OQ-WEB-15), so the code runs from the flash and the section is
 * empty. */
SECTIONS {
    .ram_text : ALIGN(4)
    {
        __sram_text = .;
        . = ALIGN(4);
        __eram_text = .;
    } > RAM AT > FLASH
    __siram_text = LOADADDR(.ram_text);
} INSERT BEFORE .text;

/* .text follows the load image of .ram_text in the flash. */
_stext = ALIGN(LOADADDR(.ram_text) + SIZEOF(.ram_text), 16);
