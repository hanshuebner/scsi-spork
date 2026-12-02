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

/* The SCSI hot path runs from RAM (WEB-37, PLT-153), so that core 1
 * running the network stack from the flash does not evict it from the
 * 16 KiB XIP cache: the code that runs for every byte or block of a
 * transfer. The rest runs from the flash. The reset handler calls
 * __pre_init first; the link redirects that call (--wrap=__pre_init) to
 * __wrap___pre_init in src/main.rs, which copies .ram_text from its load
 * address and then calls the original __pre_init. */
SECTIONS {
    .ram_text : ALIGN(4)
    {
        __sram_text = .;
        /* The PHY's transfer loops, phase changes, bursts, parity and reset check. */
        *(.text._R*5spork3phy*9TargetPhy4send*)
        *(.text._R*5spork3phy*9TargetPhy7receive*)
        *(.text._R*5spork3phy*11enter_phase*)
        *(.text._R*5spork3phy*11start_burst*)
        *(.text._R*5spork3phy*12finish_burst*)
        *(.text._R*5spork3phy*12rst_asserted*)
        *(.text._R*5spork3phy6encode*)
        *(.text._R*5spork3phy6decode*)
        /* The data phases of READ and WRITE on a disk image. */
        *(.text._R*10spork_disk4disk*E4readINtNt*11scsi_target6engine7PhyData*)
        *(.text._R*10spork_disk4disk*E5writeINtNt*11scsi_target6engine7PhyData*)
        *(.text._R*5spork7storage*10ImageStore4read*)
        *(.text._R*5spork7storage*10ImageStore5write*)
        /* The SD card's block reads and writes and the file mapping under them. */
        *(.text._R*5spork4sdio*5SdBus4read*)
        *(.text._R*5spork4sdio*5SdBus5write*)
        *(.text._R*5spork4sdio*8start_rx*)
        *(.text._R*5spork4sdio*12command_sync*)
        *(.text._R*8spork_sd4card*4read*)
        *(.text._R*8spork_sd4card*5write*)
        *(.text._R*8spork_sd3crc*)
        *(.text._R*8spork_fs4file*E4read*)
        *(.text._R*8spork_fs4file*E5write*)
        /* Interrupt handlers, DMA and PIO waits, timers, the executor and memcpy. */
        *(.text.DMA_IRQ_0)
        *(.text.PIO0_IRQ_0)
        *(.text.PIO1_IRQ_0)
        *(.text.TIMER_IRQ_0)
        *(.text._R*17compiler_builtins3mem*)
        *(.text.__aeabi_mem*)
        *(.text._R*10embassy_rp3dma*)
        *(.text._R*10embassy_rp3pio*)
        *(.text._R*12embassy_time*)
        *(.text._R*16embassy_executor3raw*8Executor*)
        . = ALIGN(4);
        __eram_text = .;
    } > RAM AT > FLASH
    __siram_text = LOADADDR(.ram_text);
} INSERT BEFORE .text;

/* .text follows the load image of .ram_text in the flash. */
_stext = ALIGN(LOADADDR(.ram_text) + SIZEOF(.ram_text), 4);
