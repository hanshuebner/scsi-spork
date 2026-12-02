MEMORY {
    BOOT2 : ORIGIN = 0x10000000, LENGTH = 0x100
    /* The last 8 KiB of the 2 MiB flash hold the board configuration
     * (PLT-120, src/bcf.rs); nothing is linked there. */
    FLASH : ORIGIN = 0x10000100, LENGTH = 2048K - 0x100 - 8K
    RAM   : ORIGIN = 0x20000000, LENGTH = 256K
    SCRATCH_A : ORIGIN = 0x20040000, LENGTH = 4K
    SCRATCH_B : ORIGIN = 0x20041000, LENGTH = 4K
}


/* Core 1's stack (src/usb/core1.rs) fills the scratch bank SCRATCH_A. */
SECTIONS {
    .core1_stack (NOLOAD) : ALIGN(8)
    {
        KEEP(*(.core1_stack .core1_stack.*));
    } > SCRATCH_A
} INSERT BEFORE .uninit;
