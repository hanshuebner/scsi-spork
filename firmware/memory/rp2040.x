MEMORY {
    BOOT2 : ORIGIN = 0x10000000, LENGTH = 0x100
    /* The last 8 KiB of the 2 MiB flash hold the board configuration
     * (PLT-120, src/bcf.rs); nothing is linked there. */
    FLASH : ORIGIN = 0x10000100, LENGTH = 2048K - 0x100 - 8K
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
