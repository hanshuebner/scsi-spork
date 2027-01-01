MEMORY {
    FLASH : ORIGIN = 0x10000000, LENGTH = 1024K
    /* Up to the end of the 3 MiB main firmware region (PLT-120,
     * OQ-PLT-16): the ROM drive (src/romdrive.rs) and the board
     * configuration in the last 8 KiB (src/bcf) follow; the link fails
     * when the image outgrows the region. */
    RAM_TEXT_LOAD : ORIGIN = 0x10100000, LENGTH = 2048K
    /* 2 KiB of the XIP cache pinned as SRAM at the top of the XIP
     * address space, outside the QMI windows; code here is fetched over
     * the core's code bus, separate from data on the system bus. The
     * other 14 KiB cache the flash. */
    FAST_RAM : ORIGIN = 0x13FFC000, LENGTH = 2K
    /* SRAM0-7 and the two 4K banks SRAM8/9 above them, contiguous; the
     * stack starts below the persistent records at the top, in SRAM9. */
    RAM   : ORIGIN = 0x20000000, LENGTH = 520K - 512
    PERSIST : ORIGIN = 0x20081E00, LENGTH = 512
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
} INSERT AFTER .bi_entries;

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
/* Code that runs only at start-up stays in flash (through the part of
 * the XIP cache not pinned as FAST_RAM): the boot module, configuration
 * parsing and discovery, card initialization and mounting, dropping the
 * card's bus on removal, the Unicode tables of name handling. The tape
 * and CD-ROM personalities, their card adapters and the firmware's calls
 * into them (modules `tapes`, `cdroms`, `media`, `buttons`) run from
 * there too: a tape or CD-ROM command spends its time on the bus and the
 * card, little in its own code. Its sections
 * are named after the functions' paths (v0 mangling: length-prefixed
 * module names). It runs where it is loaded, 1 MB into the flash, ahead
 * of the load images of .ram_text and .fast_text. */
SECTIONS {
    .flash_text : ALIGN(4)
    {
        *(.text._R*4boot*)
        /* The start-up in `main` (`startup`, polled through `OutOfLine`). */
        *(.text._R*5spork7startup*)
        *(.text._R*9OutOfLine*7startup*)
        /* The bus loop's cold steps, polled through `OutOfLine`: the card
         * slot check once a second, the reload and the ROM drive's
         * programming step. */
        *(.text._R*9OutOfLine*4boot*)
        *(.text._R*9OutOfLine*8romdrive4step*)
        /* Set-up of the PIO programs at start-up, the CSD's capacity at
         * card start, and the PHY's reports of a failed or stalled
         * transfer (TGT-30a). */
        *(.text._R*5spork3phy9configure*)
        *(.text._R*5spork9rst_meter*3Rst3new*)
        *(.text._R*5spork4sdio9configure*)
        *(.text._R*5spork4sdio*9set_clock*)
        /* Commands a host sends rarely, whose time goes to the card or the
         * bus: VERIFY, READ CAPACITY, MODE SENSE and its mode pages. */
        *(.text._R*10spork_disk4disk*6verify*)
        *(.text._R*10spork_disk4disk*13read_capacity*)
        *(.text._R*11scsi_target4mode*11common_page*)
        *(.text._R*11scsi_target4mode10mode_sense*)
        *(.text._R*5spork4unit*13mode_page_for*)
        *(.text._R*5spork4unit*15mode_parameters*)
        *(.text._R*10embassy_rp3pio*12load_program*)
        *(.text._R*8spork_sd3reg11csd_sectors*)
        *(.text._R*5spork3phy12dump_engines*)
        *(.text._R*5spork3phy*11log_failure*)
        *(.text._R*5spork3phy*9log_stall*)
        *(.text._R*11scsi_target5stall*)
        /* The supply voltage reading every 10 ms (PLT-077). */
        *(.text._R*5spork6supply*)
        *(.text._R*5spork7profile*6report*)
        *(.text._R*5spork7profile*8Permille*)
        *(.text._R*9spork_log6supply*)
        *(.text._R*10embassy_rp3adc*)
        /* SASI sense in the OMTI format (SAS-2, SAS-3). */
        *(.text._R*9scsi_core5sense*7to_omti*)
        /* Text handling of formatting, configuration and panics. */
        *(.text._R*4core4char7methods*16escape_debug_ext*)
        *(.text._R*4core3str*12trim_matches*)
        *(.text._R*4core3str19slice_error_fail_rt*)
        *(.text._R*12spork_config*)
        /* Clones of arrays of heapless vectors: the strings of the board
         * configuration (BCF-). */
        *(.text._R*4core5array11try_from_fn*8heapless3vec*)
        *(.rodata.*12spork_config*)
        /* Strings of the configuration messages (`spork_config::flash!`). */
        *(.rodata.flash.*)
        /* Anonymous constants: string literals, format pieces, vtables
         * and other promoted constants. The SCSI path reads them at most
         * a few times per command, through the XIP cache. */
        *(.rodata..Lanon.*)
        /* Merged string constants: format templates and names, read by
         * the formatting and configuration code, which runs from here. */
        *(.rodata.str1.*)
        *(.text._R*7sd_card5probe*)
        *(.text._R*7sd_card8log_card*)
        *(.text._R*7sd_card10write_test*)
        *(.text._R*7sd_card13measure_reads*)
        *(.text._R*8spork_sd4card*4init*)
        /* The status query of the slot checks (PLT-058, PLT-104). */
        *(.text._R*8spork_sd4card*6status*)
        *(.text._R*9drop_glue*5spork4sdio4Sdio*)
        *(.text._R*8spork_fs6volume*)
        *(.text._R*8spork_fs3dir*)
        *(.text._R*8spork_fs9partition*)
        *(.text._R*10embassy_rp4init*)
        *(.text._R*10embassy_rp6clocks*)
        *(.text._R*8spork_fs5alloc*)
        *(.text._R*8spork_fs6create*)
        *(.text._R*8spork_fs6resize*)
        *(.text._R*8spork_fs4tape*)
        *(.text._R*10spork_tape*)
        *(.text._R*5spork5tapes*)
        *(.text._R*11spork_cdrom*)
        *(.text._R*5spork6cdroms*)
        *(.text._R*8spork_fs2cd*)
        *(.text._R*5spork5media*)
        *(.text._R*5spork7buttons*)
        *(.text._R*10spork_disk5eject*)
        /* Dynamic VHDs (DSK-36b): header and block table reads. */
        *(.text._R*10spork_disk3vhd*)
        /* Overlays (DSK-100): their file and table work, and the whole
         * firmware module; a read or write through an overlay costs a
         * table lookup per block from the flash. */
        *(.text._R*10spork_disk7overlay*)
        *(.text._R*5spork8overlays*)
        *(.text._R*OverlayState*OvlFile*)
        *(.rodata.*10spork_disk7overlay*)
        /* The overlay actions of the Images sub-tab (WEB-175) and their
         * trampolines onto the idle stack. */
        *(.text._R*5spork3web5files7overlay*)
        *(.text._R*5spork5stack8on_stack*8overlays*)
        *(.text._R*5spork7textlog*)
        /* The board configuration: start-up, console commands and saves.
         * The flash driver's routine that runs while XIP is off stays in
         * RAM (.data.ram_func). */
        *(.text._R*5spork3bcf*)
        *(.text._R*3bcf*)
        *(.text._R*5spork8cardfile*)
        /* Card conversions (their requests, and the plan and run in the
         * start-up, SCF-81, SCF-85) and ROM drive programming, a step at
         * a time between commands. */
        *(.text._R*5spork7convert*)
        /* Their trampolines onto the idle stack, named after spork::stack
         * and the conversion only by a back reference. */
        *(.text._R*5spork5stack8on_stack*7convert*)
        *(.text._R*5spork8romdrive5start*)
        *(.text._R*5spork8romdrive4step*)
        /* The flash driver's erase and write: they check the range, pad
         * the data and stop core 1, with XIP on; the routine that runs
         * while XIP is off stays in RAM (.data.ram_func). */
        *(.text._R*10embassy_rp5flash*14blocking_erase*)
        *(.text._R*10embassy_rp5flash*14blocking_write*)
        /* Used by the configuration and console code only. */
        *(.text._R*4core5slice5ascii*10trim_ascii*)
        *(.text._R*8heapless6string*)
        *(.text._R*12embassy_sync7channel*)
        *(.text._R*12embassy_sync6signal*)
        *(.text._R*5spork5stack8on_stack*7textlog*)
        *(.text._R*5spork5stack8on_stack*6cdroms*)
        *(.text._R*5spork5stack8on_stack*5media*)
        *(.text._R*8spork_fs4file*6Volume9open_file*)
        /* Initiator mode (INI-), which runs instead of the targets: its
         * code from the flash leaves the RAM to the main stack. Growing a
         * file is the initiator's and the tape writes' (INI-050). */
        *(.text._R*5spork9initiator*)
        *(.text._R*9OutOfLine*9initiator*)
        *(.text._R*15spork_initiator*)
        *(.text._R*8spork_fs4file*4grow*)
        *(.text._R*5spork3web4http15initiator_route*)
        *(.text._R*5spork3web7service13serve_imaging*)
        *(.text.spork_log)
        *(.text._R*9spork_log*)
        *(.text._R*8spork_fs4file*Kj8_E*)
        *(.text._R*3fmt5Debug3fmt*)
        *(.text._R*10spork_disk8geometry*)
        /* SASI personalities: parameter commands, vendor commands and the
         * geometry text, slow commands on old hosts (SAS-2, SAS-3). */
        *(.text._R*10spork_disk4sasi*)
        *(.rodata._R*10spork_disk4sasi*)
        *(.text._R*10spork_disk4disk*12sasi_command*)
        *(.text._R*10spork_disk4disk*16acb_mode_select*)
        /* Read-ahead between commands (DSK-99); the image read it calls
         * stays in RAM. */
        *(.text._R*5spork4unit10read_ahead*)
        *(.text._R*10spork_disk4disk*10read_ahead*)
        *(.text._R*4core3fmt*)
        *(.text._R*4core7unicode*)
        *(.rodata._R*4core7unicode*)
        *(.text._R*5defmt*)
        /* The status LED (module `led`, crate `spork_led`), looked at
         * between commands and by core 1; the bus loop's writes at the
         * selection and at bus free are inlined into it. */
        *(.text._R*5spork3led*)
        *(.text._R*9spork_led*)
        /* The web interface: core 1's USB device, network stack and HTTP
         * server, and core 0's service of its requests between commands
         * (module `web`), and the USB console (module `usb`). The
         * application page is read from here. */
        *(.text._R*5spork3web*)
        *(.text._R*_3web*)
        *(.text._R*5spork3usb*)
        *(.text._R*_3usb*)
        *(.rodata._R*5spork3usb*)
        *(.rodata._R*5spork3web*)
        *(.rodata._R*_3web*)
        *(.text._R*9spork_web*)
        *(.rodata._R*9spork_web*)
        *(.text._R*4core3str5lossy*)
        *(.text.USBCTRL_IRQ)
        *(.text._R*4core3net*)
        *(.text._R*4core3str7pattern*)
        *(.text._R*4core3str4iter*)
        *(.text._R*8spork_fs4file*Kj4_E*)
        *(.flash_rodata .flash_rodata.*)
        *(.text._R*10embassy_rp3usb*)
        *(.text._R*11embassy_usb*)
        *(.rodata._R*11embassy_usb*)
        *(.text._R*11embassy_net*)
        *(.text._R*18embassy_net_driver*)
        *(.text._R*26embassy_net_driver_channel*)
        *(.text._R*7smoltcp*)
        *(.rodata._R*7smoltcp*)
        *(.text._R*8edge_nal*)
        *(.text._R*16edge_nal_embassy*)
        *(.text._R*9edge_dhcp*)
        *(.text._R*9edge_mdns*)
        *(.text._R*8edge_raw*)
        *(.text._R*6domain*)
        *(.text._R*6octseq*)
        /* WiFi on W modules (module `wifi`): the CYW43439 driver, its
         * gSPI program's driver and the chip's firmware (.flash_rodata). */
        *(.text._R*5spork4wifi*)
        *(.text._R*_4wifi*)
        *(.rodata._R*5spork4wifi*)
        *(.text._R*5cyw43*)
        *(.rodata._R*5cyw43*)
        *(.text._R*9cyw43_pio*)
        /* Initiator mode (module `initiator`, crate `spork_initiator`):
         * the CPU drives the handshakes a byte at a time, as fast from
         * the XIP cache; the SRAM stays with the target path. */
        *(.text._R*5spork9initiator*)
        *(.text._R*_9initiator*)
        *(.text._R*15spork_initiator*)
        *(.rodata._R*15spork_initiator*)
        /* The clock's arithmetic and the NTP client's packets (crate
         * `spork_time`), and kiosk restore once at start-up (CFG-105). */
        *(.text._R*10spork_time*)
        *(.text._R*8spork_fs5kiosk*)
        /* Their file maps of 16 extents and the free space count of the
         * initiator's output. */
        *(.text._R*8spork_fs4file*Kj10_E*)
        *(.text._R*8spork_fs4free*)
        /* Card-reader mode (module `cardreader`, crate `spork_msc`): USB
         * full speed moves a block slower than the XIP cache reads its
         * code. */
        *(.text._R*5spork10cardreader*)
        *(.text._R*_10cardreader*)
        *(.text._R*9spork_msc*)
        *(.rodata._R*9spork_msc*)
        *(.rodata._R*5spork10cardreader*)
        /* The launch drive's layout and texts (crate `spork_launch`), read
         * at USB full speed as well. */
        *(.text._R*12spork_launch*)
        *(.rodata._R*12spork_launch*)
        *(.rodata..Lswitch.table._R*12spork_launch*)
        /* Printers (module `printers`, crate `spork_printer`): a page is
         * recorded at the speed of the card. */
        *(.text._R*5spork8printers*)
        *(.text._R*13spork_printer*)
        /* The CD audio output (module `audio`): a sector between
         * commands, played by DMA. */
        *(.text._R*5spork5audio*)
        /* PIO 2 raises no interrupts: the audio output runs it without. */
        *(.text.PIO2_IRQ_0)
        /* heapless vectors built from iterators: configuration and
         * discovery, never on the bus path. */
        *(.text._R*8heapless3vec*12FromIterator*)
        /* The start-up's line on why the chip started. */
        *(.text._R*5spork15log_start_cause*)
        /* The speed grade (module `speed`), once at start-up. */
        *(.text._R*5spork5speed*)
        *(.text._R*10embassy_rp6clocks11reclock_sys*)
        /* The network device (module `netdev`, crate `spork_net`): its
         * frames move at the speed of WiFi. */
        *(.text._R*5spork6netdev*)
        *(.text._R*_6netdev*)
        *(.text._R*9spork_net*)
        *(.rodata._R*9spork_net*)
        /* The firmware update (module `update`, crate `spork_update`):
         * the image check and its signature, a step at a time between
         * commands. */
        *(.text._R*5spork6update*)
        *(.text._R*12spork_update*)
        *(.rodata._R*12spork_update*)
        /* The time of day (module `clock`, crate `spork_time`): log line
         * prefixes, file stamps and the status page (PLT-071, PLT-191). */
        *(.text._R*5spork5clock*)
        *(.text._R*10spork_time*)
        *(.rodata._R*10spork_time*)
        /* Opening an image file when it is mounted, and renames in the
         * card's file system adapter. */
        *(.text._R*8spork_fs4file*Kj20_E4open*)
        *(.text._R*8spork_fs8adapters*10move_entry*)
        /* Unpacking the WiFi chip's firmware at its start (PLT-120). */
        *(.text._R*13spork_inflate*)
        *(.rodata._R*13spork_inflate*)
    } > RAM_TEXT_LOAD
} INSERT BEFORE .ram_text;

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


/* The identification record (src/update.rs, PLT-114a) after the vector
 * table, within the first 4 KiB. */
SECTIONS {
    .spork_id : ALIGN(16)
    {
        KEEP(*(.spork_id));
    } > FLASH
} INSERT AFTER .vector_table;

/* After the image's last byte: the latest of .data's load image in the
 * first megabyte and the load images of .ram_text and .fast_text beyond
 * it (tools/release-image.py checks it against the ELF). */
__spork_image_end = MAX(LOADADDR(.data) + SIZEOF(.data),
    MAX(LOADADDR(.ram_text) + SIZEOF(.ram_text), LOADADDR(.fast_text) + SIZEOF(.fast_text)));
__spork_image_len = ABSOLUTE(__spork_image_end - 0x10000000);
