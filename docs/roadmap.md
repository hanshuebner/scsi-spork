# Roadmap

Current state and the order of work. Update this file when a milestone
lands.

## Done

- Requirements (`docs/requirements/`), with open product questions decided.
- Hardware analysis and requirements for the new board (`docs/hardware/`).
- Workspace: `scsi-core` (protocol vocabulary), `scsi-target` (target engine
  with messages, generic commands, sense, unit attention, linked commands),
  firmware skeleton for RP2040 and RP2350, CI.
- Hardware-in-the-loop smoke suite on the lab PC on every push to `main`
  (`docs/testing/hil-runner.md`).

## Gaps and the memory budget (2026-12-12)

What the requirements specify and the firmware does not do yet, checked
against the code, with whether it fits the Pico boards.

The budget on the RP2040, measured on 882f288 (2026-12-13, after the
card load moved onto the region's stack and the transfer buffer grew to
16 KiB):

- RAM, 252 KiB below the persistent records: about 201 KiB are static
  (the 64 KiB region of BCF-48, which WiFi fills to 65,284 bytes; the
  transfer buffers; the 16 KiB log ring; the targets; two media slots);
  the main stack gets the remaining 50.6 KiB. Its deepest path while
  serving takes 34.7 KiB, so with the 25 % reserve of PLT-154 about
  7 KiB of new static data fit.
- The card load runs on the 64 KiB region before the region goes to its
  use and takes 51.4 of the 52.4 KiB it may use: code that deepens the
  load (LUNs, overlays, VHD images) keeps its frames small.
- Core 1 (WiFi, web, NTP) uses 13.0 of its 16.9 KiB stack.
- Flash: about 330 KiB free in the 1,664 KiB firmware region (the
  CYW43439 firmware and the web page take 227 KiB).
- The RP2350 has a 128 KiB region, a 26.1 KiB main stack and room in
  its flash.

Ways to make room: modes that exclude target mode (initiator, USB card
reader) borrow the transfer buffer and the targets' RAM; the log ring
and the second media slot can shrink; the CYW43439 firmware can be
stored compressed; the firmware region can grow into the ROM drive's
area. Moving the SCSI hot path into RAM (WEB-37, OQ-WEB-15) competes for
the same RAM.

Measured with `:profile cache` (BCF-84, a build with `profile-cache`)
on the Pico, 2026-12-13: the flash cache hits 93 to 98 % of accesses in
every stage of a connection, and
the card, not the code from the flash, sets the pace of reads. Each card
read of a piece costs its command, the card's access time to the first
block (about 250 µs) and the stop, so the piece size counts: with 8 KiB
pieces (16 KiB transfer buffer, taken from the main stack's reserve)
128 KiB reads went from 3.9 to 5.0 MB/s. A card read that stays open
across pieces would pay the access time once per command, but it needs
the clock to stop between blocks while the bus drains the other half;
CLK comes from a free-running PWM slice and the three state machines
take all 32 instructions of their PIO, so that is a redesign of the SD
bus program. The other levers are the card clock above 25 MHz once the
cause of OQ-PLT-25 is found, and per connection about 0.7 ms of phases
and engine work outside the card read at 4 KiB, where code in RAM can
help.

Done since 2026-12-12: initiator mode (INI-001 to INI-106, waiting for
its hardware test) with its web sub-tab (WEB-106c), NTP (PLT-191,
PLT-192), kiosk restore (CFG-105), the printer (PRN-1 to PRN-13), supply
voltage monitoring (PLT-077), the console `c` key (SCF-4, PLT-102), card
conversion and card loading as start-up run modes (PLT-057b), the bus
path profile (BCF-84), NTP servers, tape density, the SASI geometry file,
dynamic VHD images, the LUN pool, copy-on-write overlays with their web
actions, USB card-reader mode (OQ-PLT-26), the launch drive's
`OPEN-SPORK.html` and `README.TXT` (WEB-45).

### Toward feature completeness (2026-12-17)

Checked against what the firmware reads, in this order:

1. Done: keys the firmware acts on but the web form still left to the
   text view (WEB-100a): `map-luns-to-ids` and the USB mass-storage keys.
2. Done: start-up delays `init-pre-delay` / `init-post-delay` (TGT-34;
   the `MPC3000` preset sets 700 ms) and `use-fat-alloc-size` (DSK-25),
   measured on the Pico 2.
3. Done: the launch drive's status and configuration files (USB-1 to
   USB-51) on both chips: snapshots and change cycles (`spork-launch`),
   `README.TXT`, `OPEN-SPORK.html` with the offline page, `STATUS.TXT`,
   `spork-board.toml`, the card configuration and `LOG-TAIL.TXT`,
   checked with Linux. Open: the behavior of macOS and Windows on a
   change cycle (OQ-USB-1).
4. DaynaPORT (NET-), RP2350 first: its receive queue does not fit beside
   WiFi in the RP2040's region (NET-54).
   - Done: crate `spork-net` (the command set, the receive ring with
     CRC, the split of frames between the board and the host by IP
     address, NET-51, and the scan list), the device on the Pico 2 W
     with its rings in the WiFi region and a tap between the CYW43439's
     driver and the network stack; `hil/dayna.sh` on the rig.
     The board names itself to DHCP with its own client identifier
     beside a network device (NET-52; vendor/smoltcp and
     vendor/embassy-net carry the change, RP2350 only).
     The Amiga network device (NET-40 to NET-44, `AM` images) shares
     the link: batch READ and WRITE, the padded alternate read, the
     limits of 1Ch/0Bh.
   - Open: a trace of the Mac driver's
     40h and 80h CDBs (OQ-NET-2), a Mac on the rig. The suite runs in
     CI after the CD-ROM suite.
5. `SpeedGrade` and the custom timing file (CFG-140 to CFG-143), after a
   measurement against the 2940.
   - Measured (2026-12-18, smoke suite at each clock): on the RP2040, 250
     MHz beats the 200 MHz base in every figure, 133 and 150 MHz only
     lose; on the RP2350, every clock above 150 MHz drops from Fast-20 to
     108 ns (PLT-040b).
   - Done: `[system] speed-grade` of the board configuration reclocks at
     start-up (PLT-040, `embassy_rp::clocks::reclock_sys` in
     vendor/embassy-rp); a card's `SpeedGrade` is named in the log
     (PLT-040a); `Custom` and the 4 MHz-reference grades keep the base
     clock (CFG-140, OQ-PLT-14).
   - Open: the SCSI PIO programs at clocks above 156 MHz on the RP2350;
     above 150 MHz the Pico 2's USB device answers the host's first
     descriptor reads after a restart late (error -62 on labrick), in the
     measurement builds as with the grade.
6. Log over UART (PLT-075a), for boards before 2023_09a.
   - Done: a board whose GPIO16 and GPIO17 lack the I2C pull-ups
     (PLT-011) sends the log to UART0 TX on GPIO16 at 115200 baud, 8N1,
     from core 0's main loop into the UART's FIFO, and logs that its bus
     pin map (PLT-021) is not served; newer boards log `I2C Supported`.
     No rig board has a pre-09a UART: the build with
     `SPORK_UART_LOOPBACK` loops the output back inside the UART, and
     the probe reads the divisors and the received bytes.
   - Not planned: the pre-09a pin map in the PHY and the option-switch
     buttons (PLT-021).
7. Not planned: WiFi access-point mode (WEB-31, decided 2026-12-19); the
   card, the USB console and the USB link set up WiFi.
8. CD audio output (CDR-41 to CDR-55, PLT-140 to PLT-144, `max-volume`):
   I2S for the scsi-spork board's DAC (HW-42), the playback engine
   between commands, and the Pico 2 loopback build that plays on GPIO 16
   and 17 and reads its output back; the CD audio suite runs it on the
   rig. S/PDIF is not planned (decided 2026-12-19). Open: the sound
   itself on a scsi-spork board sample, through a sound card's CD input.
9. Sector-format cards (SCF-95 to SCF-98): done for the layout of
   `bluescsi.ini` cards, `SectorSDBegin`/`SectorSDEnd` and
   `sector-sd-begin`/`sector-sd-end`, checked by the card mode suite on
   a range in the card's alignment gap before the file system. Open: the
   SCSI2SD layout (OQ-CFG-14), which needs cards written by SCSI2SD
   devices.

Hardware tests of features that exist: initiator mode on a bus without
another host, Atari ACSI through an ICD adapter (ACS-1), the Linux USB
network link.

New board only: native ACSI (ACS-), mixed initiator/target (MIX-), bus
tracing and diagnostics beyond a small SRAM ring (TRC-, DIA-), the
exerciser (EXR-), the drive library (DRV-), mechanics and sound (MEC-,
SND-), Ethernet, power and RTC features, network backup (BAK-). The front
panel (PNL-002) is excluded on wireless RP2040 builds.

## Throughput against BlueSCSI (2026-12-15)

First the SD card survey (TST-16, `docs/testing/sd-card-survey.md`,
2026-12-16): the card sets the pace of single requests, so the cards are
ranked on a Mac and the best go into the rig before the work below goes
on.

The comparison of TST-15 (`docs/manual/src/introduction.md`) leaves these
gaps, in this order:

1. The SD clock above 25 MHz (OQ-PLT-25): commands start with idle bits
   since 2026-12-15, and the card on each rig board then runs cleanly at
   40 MHz (RP2040) and 30 MHz (RP2350); more cards are to be tried before
   the limit rises (`SPORK_SD_HS_CYCLES`, `SPORK_SD_CLK_BYPASS` and the
   other build variables in `firmware/src/sdio.rs`).
2. Large reads on the RP2040: the card delivers 9.7 MB/s at 40 MHz, the
   bus 6.1 MB/s, BlueSCSI 9.2 MB/s; the card's reads and the bus
   transfers overlap too little.
3. The RP2040's bus code runs from the flash through the 16 KiB XIP
   cache, and where a change puts it moves the speed: a build laid out
   like DSK-99a's but behaving as before read 512-byte blocks 5 % slower
   than the build before it (1.53 against 1.44 ms per command, the
   synchronous burst 123 against 81 µs). Grouping the hot code so its
   place stays the same keeps the floors of TST-14 meaningful. The
   launch drive's commits moved 512-byte writes in the smoke suite from
   0.34 to 0.31 MB/s in most runs (0.34 in others, the same build), while
   a plain benchmark gives 0.334 MB/s before and after; the floor went to
   0.30 MB/s until the hot code is grouped.
4. Large writes on the RP2350: 6.3 MB/s against BlueSCSI's 7.2 MB/s.

## Milestones

1. **Bus PHY for the BlueSCSI v2 Desktop board, target mode.** PIO programs and DMA
   implementing `TargetPhy`: selection detection (SEL on GPIO 18 with the
   board's target-mode jumpering), asynchronous REQ/ACK transfers with
   parity, synchronous transfers up to the board's floor (TGT-38), ATN
   sampling, bus reset sensing modes (BRD-1a). Measure handshake timing
   with a logic analyzer.
   - In place (`firmware/src/phy.rs`; runs on the v2 2023.10a board with a
     Pico 2 W, where Linux on an AHA-2940UW attaches the RAM disk on ID 3
     and reads back written data): selection latch in PIO, BSY response with ATN sampling and
     SEL-release timeout, asynchronous send and receive with parity through
     PIO and DMA, phase-line switching, RST sensing with glitch filter in
     all three BRD-1a modes, 5 s no-progress timeout. `firmware/src/ramdisk.rs`
     is a 32 KiB RAM disk on ID 3 for bring-up. The PIO programs live in
     `crates/spork-pio` and are tested in the PIO simulator (`crates/pio-sim`)
     for byte and parity transfer, data setup before REQ, sampling after
     ACK, handshake order, FIFO starvation and selection latching. The
     host delays of TGT-8, TGT-23 and TGT-24 are applied, and a transfer
     timeout (TGT-30) ends in the bus reset procedure. Synchronous DATA
     IN/OUT runs from the Fast-20 floor of 72 ns (OQ-TGT-4) to Fast-5 with
     offset 8, DMA-paced so the offset holds, and passes data checks on the
     2940UW at 72, 100 and 200 ns. On the RP2350 the code runs from RAM;
     DATA IN streams across calls. From the RAM image, O_DIRECT reads reach
     12.3–12.6 MB/s with 256 KiB requests (PLT-160: 10.8 MB/s) and writes
     10.7 MB/s; DATA OUT streams through three buffers with the decoder in
     the pinned XIP cache. The start-up and the work between commands run
     from flash, which leaves the main stack 42,896 bytes for a deepest
     path of 28,240; CI checks the deepest paths of both builds
     (PLT-154, OQ-PLT-17).
   - RP2040 (Pico on the v2 board, 125 MHz, code from flash): ACK keeps
     its input synchronizer, so DATA OUT samples up to 24 ns after the
     ACK edge. On the 2940UW, 20 rounds of 64 KiB write/read compare equal
     at 72, 100 and 200 ns on the RAM disk and on the card image, and short
     synchronous MODE SENSE (12 and 80 bytes) is clean at 72 and 200 ns.
     RAM disk (64 KiB) with 32 KiB requests at 72 ns: reads 5.9 MB/s,
     writes 3.5 MB/s; card image reads 3.3 MB/s, writes 2.4 MB/s with
     256 KiB requests. The CPU limits it: encoding runs at 10 MB/s and
     decoding at 7 MB/s from the XIP cache (PLT-160: 10.2 MB/s). SD high
     speed runs at 20.8 MHz (6 cycles per clock), raw reads 8.1 MB/s.
   - Deferred: logic-analyzer measurements (selection response, data
     setup before REQ, sampling after ACK, the RP2040 floors of TGT-38).
   - Open: a logic-analyzer check of the Xebec selection timings
     (TGT-120: 1 ms delay, SEL held up to 10 ms), which the PHY applies
     from `[system] quirks`; the Fast-10 and Fast-5 floors of `MaxSyncSpeed` below
     20 (TGT-37), which come with the configuration.
2. **SD card and configuration.** SDIO driver, FAT access, `spork.toml`
   (SCF-) and `bluescsi.ini` (CFG-), image discovery and naming (CFG-060 to
   CFG-110, DSK-21 to DSK-47), logging.
   - In place (`crates/spork-config`, host-tested): `spork.toml`
     (`docs/manual/src/configuration.md`): a `no_std` TOML reader without an allocator
     (SCF-40) with line and column in its errors, the tables and keys of
     SCF-11 to SCF-13 with unknown names reported with the closest known
     one (SCF-10), quirk sets per scope (SCF-20 to SCF-25), and the
     conversion of `bluescsi.ini` and `bluescsi_timings.ini` (SCF-30),
     tested to give the same settings for every CFG- key (SCF-31); ini
     syntax, typed settings with system and device presets and the
     CFG-010 precedence,
     INQUIRY identity defaults and formatting, image name rules, create
     commands, image discovery with image directories, image lists, scan
     directories, RAW fallback and eject order. `crates/spork-fs`
     (host-tested on card images from the macOS drivers): MBR and GPT
     partitions, FAT12/16/32 and exFAT mounting, directories in on-disk
     order with long names and attributes, files mapped to extents with
     byte-offset reads and writes, file creation with long names and
     contiguous preallocation, zero fill and the exFAT valid data length,
     removal, directory growth (FAT chains with both FAT copies and
     FSInfo, the exFAT bitmap; checked with `fsck_msdos`/`fsck_exfat`),
     discovery's `Fs` with create commands (CFG-101) and `CLEAR_ROM`
     removal (CFG-071), and the `ImageStore`s for files (read-only
     attribute, VHD data area) and `RAW:` ranges.
     `crates/spork-sd` (host-tested against a simulated card): CRCs,
     commands, CID/CSD/SSR/CMD6, card initialization (PLT-051) with the
     high-speed switch (PLT-054), block reads and writes. The 4-bit SDIO
     programs in `spork-pio` (tested in `pio-sim` against a card model at
     the pads) and the firmware driver on PIO1 with CLK from PWM: on the
     v2 board a SanDisk 4 GB class-4 card initializes, switches to high
     speed at 25 MHz and mounts as exFAT; reads of 32 KiB run at 9.8 MB/s.
     At start-up and on card insertion the firmware reads `spork.toml`, or
     converts `bluescsi.ini` in RAM when there is no `spork.toml` (SCF-2),
     logs each configuration message, the effective quirks per ID
     (SCF-25), runs discovery and
     serves each disk image (file, `RAW:` range or the RAW fallback) as a
     target; all disks share one transfer buffer. The RAM disk keeps ID 3
     for the test rig. The image reads the next piece while the bus sends
     the current one, the bus receives the next while the image writes,
     and SD writes stay one open multi-block write per SCSI command. On a
     Kioxia 64 GB card a file image reads at 9.6 MB/s and writes at
     6.4 MB/s through SCSI (256 KiB requests); the HIL suite checks it as
     ID 4. While the bus is free the slot is checked every 5 s: removal
     drops the card's targets, insertion loads settings and images again
     (PLT-057/058; removal and insertion not yet tried on the board).
     Text log (PLT-070 to PLT-074, `crates/spork-log` and the firmware's
     `textlog`): user-facing lines and, with `Debug = Yes`, the engine's
     command trace go into a 16 KiB RAM ring buffer with CRLF lines and
     the PLT-071 formats, and to RTT; `log.txt` in the card's root is
     renamed to `lastlog.txt` on the first open after power-up and
     appended to after reinsertion, not written with a RAW mapping.
     Lines go to the card after a command, at most once a second with
     debug off and after every command with debug on, and after 2 s of
     idle bus. Checked on the board: rotation across boots, boot without
     a card, simulated removal and reinsertion; bus throughput unchanged
     with debug off.
   - Open: high speed above 25 MHz (PLT-054, OQ-PLT-25: both chips stay
     at 25 MHz since 2026-12-12; at 33.3 MHz the RP2040 lost commands and
     written blocks on several cards, and at 30 MHz the RP2350 got
     corrupted commands); reads that
     stay open across pieces (needs the clock stopped between them); the
     firmware's `CardHooks` for image creation (LED, watchdog, speed log);
     kiosk restore (CFG-105) on top of
     `spork-fs`; the CFG-008 settings log, the custom timing file
     (CFG-140) and `[timing]`; format-preserving edits of `spork.toml`
     (SCF-41) and writing the conversion to the card (SCF-4, console `c`
     and web interface); per-quirk behavior in the TGT-, DSK-, CDR- and
     TAP- code (the units act on the profile that stands for each
     device's quirk set); log output to USB and UART (PLT-075,
     PLT-075a), the bootloader log hand-over (PLT-076), supply voltage monitoring
     (PLT-077), the DEBUG switch and USB `d` command of PLT-074.
   - Later: sector format cards (SCF-95 to SCF-98), a card mode of their
     own for cards in the `bluescsi.ini` sector layout and the SCSI2SD
     layout, imported read-only and never converted; the SCSI2SD layout
     waits for OQ-CFG-14.
3. **Disk personality.** DSK- requirements for fixed disks: READ/WRITE/VERIFY,
   READ CAPACITY, MODE SENSE/SELECT pages, FORMAT UNIT. First boot of a real
   host from an emulated disk.
   - In place (host-tested): the MODE SENSE/SELECT framework in
     `scsi-target` (TGT-131 to TGT-144) with the common pages, SCSI-1 and
     SCSI-2 page forms, changeable values and the Apple and PC-9801-55
     variations; REPORT LUNS, RESERVE/RELEASE and
     SEND/RECEIVE DIAGNOSTIC with address translation in the engine.
     `crates/spork-disk` holds the disk unit for fixed, removable, floppy,
     MO and Zip 100 types over a byte-addressed `ImageStore`: all
     READ/WRITE/VERIFY forms with 64-bit range checks, parity and image
     failures with the failing LBA, write protection, READ CAPACITY 10/16,
     FORMAT UNIT, SEEK, PREVENT ALLOW, READ DEFECT DATA, START STOP UNIT,
     eject and reinsert with medium-change unit attention, mode pages 05h
     and 2Fh, INQUIRY data, Zip, OMTI and Xebec vendor commands (DSK-1 to
     DSK-11, DSK-48 to DSK-98), read-ahead after a READ into the transfer
     buffer (DSK-99), WRITE SAME with LBdata (TGT-167). Geometry, VHD
     footer validation and the Mac image check are functions over bytes.
     The engine serves READ BUFFER and WRITE BUFFER on the transfer buffer
     of the unit (TGT-107 to TGT-110), REQUEST SENSE in the Xebec S1420
     and OMTI 5000 layouts with the address of the failing command
     (TGT-84, TGT-84a, TGT-85, TAP-22), and SASI target mode, which the
     `X68000-SASI` preset selects: SCSI-1 host mode, COMMAND COMPLETE
     after every status, the 4-byte non-extended sense (SAS-1, SAS-1a,
     SAS-6).
   - In place (firmware): removable disks take the next image of their
     image directory, ID prefix or `IMGn` list on eject and log their
     `Events`; eject buttons on GPIO17 and GPIO16 with `DisableI2C`
     (PLT-090 to PLT-093, DSK-84, DSK-85).
   - In place (firmware): fixed VHD images are checked from their footer
     and served as their data area, with the footer's geometry and serial
     number (DSK-35 to DSK-39).
   - In place: the status LED with the eject blink and the blink codes
     (DSK-80, PLT-083; `firmware/src/led.rs`, `crates/spork-led`).
   - Open: the AS/400 target-core section (TGT-154 to TGT-170: custom
     INQUIRY and VPD data, the START delay, page 3Fh; only tag
     acceptance, the 29/01 unit attention and the CmdQue rule are in);
     dynamic VHD images (DSK-36b); copy-on-write overlays (DSK-100 to
     DSK-112); first boot of a real host.
   - In place (host-tested): the OMTI, Xebec, X68000 and EWSD quirks of
     the target core: the LUN in the status byte, OMTI links, the Xebec
     status byte and selection, TEST UNIT READY 28h/03h, the EWSD status
     delay, its one unit attention and 22-byte sense (TGT-117, TGT-118,
     TGT-120, TGT-121, TGT-123 to TGT-127).
   - In place (host-tested): the target core follows SCSI-2 with the
     quirks of `quirks.md` sections 1 to 4 and 8 selectable, and the
     compatible card mode applies `original-defaults` (QRK-1a). Open: the
     selection check before BSY (TGT-12, TGT-16a) and the SCSI-2
     synchronous minimums (TGT-28) measured on the board; a Mac Plus and
     a SCSI-1 sampler in native mode.
4. **Core-load measurement** (`docs/research/core-allocation.md`), before
   adding work to core 1.
5. **Tape**, including the Tandberg TDC 3820 personality and COPY (TAP-),
   verified with TAMOS on the Nixdorf 8870.
   - In place (host-tested, `crates/spork-tape`): the sequential-access
     unit over `TapeImage` (an `ImageStore` that grows and truncates) and
     `TapeFolder`; raw single-file and folder tapes with blank tapes, cut
     at the head, new tape files and their names (TAP-30 to TAP-37); SIMH
     TAP and TPC detection, padding variants, erase gaps, bad records and
     reverse motion over TPC through a position cache (TAP-40 to TAP-47);
     READ, WRITE, WRITE FILEMARKS, SPACE, VERIFY, LOCATE, READ POSITION,
     READ BLOCK LIMITS, ERASE, REWIND, LOAD UNLOAD with filemark, end of
     data, beginning of tape, ILI and capacity sense (TAP-50 to TAP-75);
     MODE SENSE/SELECT density, buffered mode, block mode and page 10h
     (TAP-12 to TAP-17); COPY and COPY AND VERIFY in both directions with
     PAD (TAP-80 to TAP-87); the TDC 3820 INQUIRY, density and block
     length rules, 30-byte sense data, catenated segments and COPY error
     sense (TAP-100 to TAP-107). The engine gained unit-encoded REQUEST
     SENSE data and a whole-list MODE SELECT check.
   - In place (firmware): discovery slots of type Tape are served as tape
     targets beside the disks (one tape at a time, in a RAM slot sharing
     the disks' transfer buffer): tape image files on the card that grow
     and are cut (`Volume::set_size`, `TapeFileStore`), folder tapes
     (`CardTape`), COPY over the disk targets of the device, log lines for
     the `Events`; `Device = TDC3820` with its density default and the
     build date in its INQUIRY data. Tested on the lab PC with the Linux
     `st` driver: raw single-file and folder tapes in fixed and variable
     mode, SIMH TAP records, filemarks, spacing, LOCATE, `tar`, MODE
     SENSE/SELECT round trips, the TAP-94 label read, COPY both ways
     between the tape and the RAM disk and from a file image.
   - In place: tape end and multi-volume sets (TAP-96 to TAP-98). Early
     warning `TapeEarlyWarningKB` in front of `TapeCapacityMB` on raw,
     folder and record images, with EOM on writes and filemarks in the
     zone, VOLUME OVERFLOW at the end, the EOP bit of READ POSITION, and
     REW in page 10h for READ and SPACE (OQ-TAP-7); DEC presets `TZ30`,
     `TZK10`, `TLZ04`, `TZ85`, `TZ86`, `TZ87` (OQ-TAP-8); LOAD UNLOAD
     loads the next image of an image directory or of the `TPn` prefix
     scan, creates the next volume after a full last one
     (`TapeCreateVolumes`, OQ-TAP-9) and posts NOT READY TO READY CHANGE.
     Host-tested with a simulated VMS BACKUP volume switch; tested on the
     lab PC with `st` on a 2 MB SIMH TAP tape: EOM at early warning (`dd`
     stops there, the data reads back), VOLUME OVERFLOW with the
     information field at the end, `mt offline` creating and loading
     `TP5_001.tap`, writing on it, and the next unload wrapping to
     `TP5.tap`.
   - In place: `IMGn` image lists cycle on unload, the eject buttons
     unload a tape (TAP-9, TAP-11).
   - In place: two tapes or CD-ROMs at a time on the RP2040, one on the
     RP2350 (PLT-155, media slots of 6,664 bytes each).
   - Open: the first write to an
     empty tape image file takes about 3 s on the card; verification with
     TAMOS on the Nixdorf 8870 (OQ-TAP-1, OQ-TAP-3), SunOS and VMS
     (TAP-91, TAP-92, a BACKUP spanning two volumes for OQ-TAP-7); the
     open identity details of OQ-TAP-8.
6. **CD-ROM** (CDR-), removable and MO, floppy, SASI personalities (SAS-).
   - In place (host-tested, `crates/spork-cdrom`): the CD-ROM unit over
     `CdFiles` (the data files of a disc, opened one at a time) with
     `SingleImage` for `.iso`/`.bin`; cue sheets parsed in chunks with
     FILE, TRACK modes, INDEX, PREGAP, POSTGAP and up to 99 tracks on
     several files, the disc layout and lead-out (CDR-1 to CDR-8,
     OQ-CDR-1 to OQ-CDR-3); READ with user data from 2048- and 2352-byte
     sectors and silent gaps, READ CD/READ CD MSF with sector types, main
     channel selections and the Q sub-channel, VERIFY, write protection
     (CDR-11 to CDR-21, CDR-40); READ TOC formats 0–2 with the Apple
     variants, READ HEADER, READ DISC/TRACK INFORMATION, GET
     CONFIGURATION, GET EVENT STATUS NOTIFICATION, MECHANISM STATUS,
     READ CAPACITY, SEEK (CDR-22 to CDR-39); the play state of PLAY
     AUDIO(10/12), MSF and TRACK/INDEX, PAUSE/RESUME, STOP and READ
     SUB-CHANNEL with the sectors for an audio output and the port gains
     (CDR-41 to CDR-55); Apple and Plextor READ CD-DA (CDR-56 to CDR-58);
     tray, removal lock, reinsertion, host-selected images, StartEjected,
     reset handling and media events (CDR-60 to CDR-67); mode pages 0Dh,
     0Eh and 2Ah (CDR-68 to CDR-72). The engine lets device pages report
     their own changeable and default values.
   - In place (firmware): discovery slots of type CD are served as CD-ROM
     targets in the media slot the tapes use (one tape or CD-ROM at a
     time): `CdFiles` on the card (`spork_fs::open_cd`) for single images,
     `.bin`/`.cue` pairs with the CDR-6 name check, cue sheets and cue
     folders; the next image on eject, the first after a reset, a web
     apply mounting another image as a newly selected disc (CDR-64), the
     eject buttons and the log lines of the `Events`. PLAY AUDIO ends with
     `05/0000` on these boards (no audio output, CDR-42). Run against
     the Linux host in the CD-ROM suite (TST-10): ISO images, a cue sheet
     with audio tracks, eject and the next disc of an image directory.
   - Open: a CD-ROM beside a tape; removable, MO and
     floppy; the SASI
     geometry file next to the image, read at mount and written on the
     disk's `geometry_set` event (SAS-3a); several drives as LUNs (SAS-4,
     which needs the engine to serve LUNs other than 0); the DTC 520, MD21
     and MT02 personalities (OQ-SAS-3); SASI imaging as initiator (SAS-7).
   - In place (host-tested): the SASI controller personalities as device
     presets (`sasi`, `xebec-s1410`, `xebec-s1420`, `omti-5000`,
     `dtc-510`, `sa1400`, `wd1002-shd`, `acb-4000`) with their command
     sets, status bytes and sense layouts, and the geometry a host sets
     with the parameter command limiting the capacity (SAS-2, SAS-3,
     SAS-8 to SAS-17); the firmware puts each such ID in SASI target
     mode.
7. **USB** mass storage and console; firmware update from SD.
   - Next: the generated drive with status and configuration files on
     both chips (USB-1 to USB-51): the RP2040 gets the drive interface
     beside its console, the RP2350's launch drive (WEB-45) grows into
     it; `README.TXT`, `OPEN-SPORK.html` (the offline page with the
     console help and the `spork-board-import.toml` form on the RP2040),
     `STATUS.TXT`, `spork-board.toml`, the card configuration copy and
     `LOG-TAIL.TXT`; snapshots and change cycles, checked on macOS,
     Windows and Linux (OQ-USB-1).
8. **Web interface** (WEB-, RP2350 first, WEB-1) on core 1: the USB network link
   and HTTP server first, on the design the USB network spike confirmed
   (`docs/research/usb-network-spike.md`); then WiFi with DaynaPORT
   emulation (NET-) in station mode (no access-point mode, WEB-31).
   - Done (first version, `docs/testing/web-interface.md`): the USB
     composite device (CDC-NCM, CDC ACM console with the text log and
     `i`, launch drive), DHCP server, mDNS with IPv6 link-local, and an
     HTTP server with four workers, all on core 1 in its own executors
     (the USB device task in an interrupt executor) and running from the
     flash through the XIP cache, of which 2 KiB stay pinned for the PHY's
     hot loops. Core 0 publishes a status snapshot and serves the
     requests that need the card or the log ring between SCSI commands.
     The page shows status, the RAM log and `log.txt`, and edits
     `spork.toml` with save and apply (reload as on card insertion).
   - Next, the configuration and status UI (WEB-55 to WEB-163), in this
     order:
     1. Layout and live updates: tab bar above the content, connection
        state, the event request with generation and boot identifier,
        the no-card views (WEB-60 to WEB-76); slot check interval
        (OQ-WEB-9).
     2. Status view: "This board", devices sorted by ID with media in
        words, transfer per initiator, activity counters (WEB-80 to
        WEB-86; OQ-WEB-10 for per-initiator agreements in the target
        core).
     3. Board configuration (BCF-): the flash store with two copies
        (BCF-1 to BCF-7), the `spork-board.toml` format and keys
        (BCF-10 to BCF-22), precedence against the card (BCF-30 to
        BCF-34), console line commands (BCF-80 to BCF-83); the RAM disk
        moves from the built-in ID 3 to `[ramdisk]` (BCF-40 to BCF-44)
        and the HIL runner sets it over the console (TST-7); SD card
        passthrough and the changed RAW fallback (BCF-45 to BCF-47,
        CFG-110, CFG-111; the test `cfg_110_raw_fallback_unless_initiator`
        gains the passthrough setting); `[web]` and `[wifi]` from the
        board (BCF-50 to BCF-53, NET-3); export, import and reset
        (BCF-60 to BCF-71). The RP2040 builds get the same store and
        console commands.
     4. `spork-config`: format-preserving edit operations (SCF-41,
        WEB-115), the model with value sources (WEB-102), the cross-key
        checks (WEB-126), the schema generated from the key tables
        (WEB-100), conversion written to the card (SCF-4).
     5. Firmware endpoints: schema, model, check, edit, save with
        revision and `spork.new` (WEB-116, WEB-130), apply limited to
        changed targets (WEB-132), restart (WEB-134).
     6. The form with its card and board groups, quirks editor, text view
        and validation display (WEB-103 to WEB-129), apply classes
        (WEB-131), source-file cases (WEB-140 to WEB-143), the board
        sections (WEB-150 to WEB-153).
     7. Images: listing, picker, discovery notes, blank image creation in
        pieces (WEB-160 to WEB-163).
   - Open: eight listening sockets (WEB-16), the
     application on the card (WEB-50, OQ-WEB-11), the Linux link on the
     lab PC (`docs/testing/web-interface.md`).
   - In place: card modes and the Images sub-tab (SCF-50 to SCF-90,
     WEB-144 to WEB-146, WEB-164 to WEB-171). `spork-config` reads
     `[system] card-mode` with the native rules (no names, `[defaults]`,
     `scan` and `dirs` reported, `images` entries with their own block
     size, LUN tables kept and not served, `[device.sca]`), and its
     `mode_convert` computes conversion plans both ways (renames with
     collisions, cue sheets, `.ori` copies, prefix cycles, `[defaults]`
     folded, quirks by name, discovery run on the renamed card with `_`
     for files outside the mapping), writes the journal and runs it one
     file operation per step with undo; the completion after a power loss
     is tested at every step. The firmware logs the mode at each load,
     completes a journal before anything else reads the card, runs
     conversions between SCSI commands, and has the console commands
     `:mode`, `:convert native|compatible` and `:rom`. spork-fs renames
     files and folders new-name-first, makes and removes folders. The
     web API (plan, run, retry; file listing with the mapping column,
     ranged download, resumable upload through `<name>.part`, rename with
     the configuration's references, delete, new folder) is in the
     firmware and the simulator. The page has the Card mode group and
     the conversion dialog, ID sub-tabs per mode, the LUN row and the
     Images sub-tab, tested in `page-test.cjs` and against the simulator.
   - Conversions run on every board in a fixed 32 KiB work area of the
     idle transfer RAM (SCF-91, OQ-CFG-13): the plan lives on the card
     as `spork-convert.new` and `spork-convert.cfg`, the run reads the
     journal per step, and the page reads the plan in pages.
   - Deletion removes the card configuration's references to what goes
     through a journal of no renames, and folders go at any depth, one
     entry per step in spork-fs (`RemoveTree`), 5 ms per request with the
     page repeating it (WEB-171). "Add LUN" writes the empty LUN table
     (WEB-104c, SCF-70), the mapping column marks the working copy's
     uses "after save" (WEB-165), and the picker offers "Assign by its
     name" in compatible mode (WEB-104a).
   - In place: the ROM drive (DSK-44 to DSK-46, PLT-120 to PLT-122,
     OQ-PLT-16) between a fixed main firmware region (1,664 KiB RP2040,
     3 MiB RP2350, enforced by the link) and the board configuration.
     `spork-config::rom_drive` has the header, its checks, the activation
     and the programming in sector steps (compare, erase, program, verify,
     header erased first and written last), tested against a NOR flash
     that loses power at every step. The firmware serves the drive
     read-only from XIP, with and without a card, programs `.rom` files
     found by name (compatible) and from `:rom` and "Program into ROM
     drive" between commands, erases the header for `CLEAR_ROM`, and
     shows content and progress in the status; the simulator mirrors it.
   - Open: transfer rates per link for OQ-WEB-21; all of it waits for
     tests on the board.
   - Done (0.1.5): firmware update from the web interface on both chips
     (WEB-172 to WEB-172j): the opt-in version check against the release
     feed on `updates.netzhansa.com` (PLT-119, OQ-PLT-19), signed images
     (PLT-114b), the image sent to the card and installed from RAM
     (PLT-115).
   - Later: trace and initiator job control (WEB-173).
   - WiFi on the RP2040, step 1: the web interface over WiFi on the
     Pico W (WEB-1, WEB-34 to WEB-39), the same page and API as on the
     RP2350:
     1. The WiFi path on the Pico 2 W: CYW43439 driver on core 1, station
        mode joined at boot from `[wifi] ssid` (BCF-52), DHCP with host
        name, mDNS and DNS-SD, the HTTP server over WiFi with the
        password of WEB-32.
     2. The RP2040 region of BCF-48: RAM disk or WiFi chosen at boot,
        the rejections and messages of BCF-49 on the console, the web
        page and the import report.
     3. The CYW43439 gSPI program on PIO 0 beside the SCSI programs
        (WEB-38, OQ-WEB-16); the CYW43439 firmware in the RP2040 image
        (OQ-PLT-15).
     4. The RP2040 build with two HTTP workers, one event request, the
        8 KiB mailbox and the page's request pacing (WEB-16, WEB-56,
        WEB-73, OQ-WEB-14); RAM measured into OQ-WEB-13.
     5. The SCSI hot path in RAM on the RP2040 (WEB-37) and the
        throughput comparison with WiFi on and off (WEB-36, OQ-WEB-15).
     6. The TERMPWR warning (WEB-39, OQ-WEB-17); the generated drive's
        `OPEN-SPORK.html` and `README.TXT` with the WiFi URL (USB-10,
        USB-11).

     Done (2026-12-02, waiting for hardware tests): steps 1 to 5 and the
     TERMPWR finding of step 6 (the v2 Desktop board cannot tell; OQ-WEB-17).
     The CYW43439 driver is vendored with its panics turned into errors
     (`vendor/cyw43/PATCHES.md`), so a chip fault leaves WiFi off and the
     rest running (WEB-39a). The WiFi state is in `/api/status`, on the
     console's `i` key and in the RP2350 launch drive's `README.TXT`.
     Uploads stream requests of up to 1 MiB through the two halves of
     the mailbox, core 1 reading one piece while core 0 writes the other,
     over a kept connection, core 0 keeps the `.part` file open,
     and the WiFi driver holds frames in the chip while its receive queue
     is full (WEB-170); 432 KiB/s measured before the double buffer
     (OQ-WEB-21).
     Since 2026-12-10 both rig boards carry wireless modules (Pico W on
     the AHA-2940, Pico 2 W on the AHA-2940UW) and CI runs the WiFi
     suite on both. The RP2040's WiFi region is full (65,404 of 65,536
     bytes in use).
     Open: the RP2040 has no generated USB drive yet (USB-1 to USB-51),
     so `OPEN-SPORK.html` and `README.TXT` with the WiFi URL wait for it.
   - Later, on the same base (not yet specified): the network device
     (NET-) on the Pico 1 W, NTP time.
9. **Initiator mode** on the v2 board (INI-), then tracing (TRC-) and
   diagnostics (DIA-).
10. **New board**: schematic and layout from `docs/hardware/new-board-requirements.md`,
    then mixed initiator/target (MIX-) and native ACSI (ACS-).
11. **Network backup** (BAK-, RP2350): change recording in the disk layer
    and its file, the session API, and the backup server, tested against
    the web simulator.

The host-side bus simulator (TST-2) grows alongside milestones 1–3, so
protocol work can be tested without hardware.
