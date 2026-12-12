MEMORY {
    BOOT2 : ORIGIN = 0x10000000, LENGTH = 0x100
    /* The main firmware region ends at 1,664 KiB (PLT-120, OQ-PLT-16):
     * the ROM drive (src/romdrive.rs) and the board configuration in the
     * last 8 KiB (src/bcf) follow; the link fails when the image outgrows
     * the region. */
    FLASH : ORIGIN = 0x10000100, LENGTH = 1664K - 0x100
    RAM   : ORIGIN = 0x20000000, LENGTH = 252K - 512
    PERSIST : ORIGIN = 0x2003EE00, LENGTH = 512
    /* The top 4 KiB of the main RAM and the scratch banks SCRATCH_A and
     * SCRATCH_B above it, contiguous: statics of .scratch_data. Core 1's
     * stack needs more than these 12 KiB (13 KiB measured with WiFi and
     * NTP), and PERSIST below them stays where it is, so the stack is a
     * static in RAM (src/usb/core1.rs). */
    SCRATCH : ORIGIN = 0x2003F000, LENGTH = 12K
}

/* Records kept across a restart and a firmware update (TGT-42a): the top
 * 512 bytes of the main RAM, at the same address in every firmware
 * version, whatever the size of its static data. The main stack starts
 * below them. Nothing initialises them; each record carries its own
 * magic and CRC. */
SECTIONS {
    .persist (NOLOAD) : ALIGN(4)
    {
        /* The agreements first: their address is fixed (TGT-42b). */
        KEEP(*(.persist.agreements));
        KEEP(*(.persist .persist.*));
    } > PERSIST
} INSERT BEFORE .uninit;

/* Statics in the 12 KiB above PERSIST, initialised like .data: the
 * pre-init hook (__wrap___pre_init in src/main.rs) copies their load
 * image, which comes last in the flash. Not right after .data:
 * cortex-m-rt sets __edata behind the sections inserted there and would
 * copy .data's image over all the RAM up to here, .bss included; and not
 * after .uninit, where the stack's end is taken. */
SECTIONS {
    .scratch_data : ALIGN(8)
    {
        __sscratch_data = .;
        *(.scratch_data .scratch_data.*);
        . = ALIGN(4);
        __escratch_data = .;
    } > SCRATCH AT > FLASH
    __siscratch_data = LOADADDR(.scratch_data);
} INSERT BEFORE .bss;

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

/* The identification record (src/update.rs, PLT-114a) after the vector
 * table, within the first 4 KiB. */
SECTIONS {
    .spork_id : ALIGN(16)
    {
        KEEP(*(.spork_id));
    } > FLASH
} INSERT AFTER .vector_table;

/* After the image's last byte: .scratch_data's load image comes last in
 * the flash, after .data's (tools/release-image.py checks it against the
 * ELF). */
__spork_image_end = LOADADDR(.scratch_data) + SIZEOF(.scratch_data);
__spork_image_len = ABSOLUTE(__spork_image_end - 0x10000000);

/* The firmware update's installer (src/update/installer.rs, PLT-115):
 * copied into RAM and run there, so its code stays together. */
SECTIONS {
    .spork_installer : ALIGN(4)
    {
        __spork_installer_start = .;
        KEEP(*(.spork_installer .spork_installer.*));
        . = ALIGN(4);
        __spork_installer_end = .;
    } > FLASH
} INSERT AFTER .text;
