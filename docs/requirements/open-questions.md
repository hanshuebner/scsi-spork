# Open questions

Questions raised while implementing, with the source that resolved them.

- OQ-ACSI-1 (sasi-acsi ACS-): The Atari ACSI/DMA Integration Guide
  and the SH204/Megafile and SLM804 technical documentation are not on
  bitsavers. Sources needed for ACSI timing (CS/ACK pulse widths, IRQ
  response time) and the SLM printer protocol.
- OQ-TGT-4 (target-core TGT-38): the RP2350 Fast-20 floor. The reference
  value in TGT-38 is period 21 (84 ns) at 155.25 MHz. An AHA-2940UW (AIC-7880)
  cannot run at 84 ns and falls back to its next slower step, 100 ns, which
  capped reads at 9.6 MB/s. The v2 PHY at 150 MHz offers period 18 (72 ns):
  on the 2940UW, 25 rounds of 256 KiB write/read compare equal and reads run
  at 12.6 MB/s; period 15 (60 ns) also passed 20 rounds (14.1 MB/s). Resolve
  with logic-analyzer measurements of data setup and hold at 72 and 60 ns,
  then set the floor to the shortest period with margin. Until then the
  floor is period 18 (72 ns). The floor is only the fastest period this
  target accepts: SDTR settles each initiator on the slower of its own
  request and the floor, so hosts with coarser period steps (the 2940UW's
  next step below 100 ns is 72 ns or faster) get their own fastest step
  that the floor allows.
- OQ-PLT-8 (platform PLT-160, target-core TGT-38): PLT-160
  asks for at least 10.2 MB/s on an RP2040 v2 board at 125 MHz, but the
  TGT-38 Fast-20 floor for that board is period 30 (120 ns), and one SDTR
  agreement covers both directions, so an 8-bit bus tops out at 8.3 MB/s.
  The RP2350 figures agree (period 21, 11.9 MB/s, target 10.8 MB/s).
  Resolve from the first synchronous measurements on the board: either the
  RP2040 meets a shorter period than TGT-38 lists, or the PLT-160 target
  for the RP2040 becomes the measured value. The integration rig reports
  throughput against both until then. Deferred with the RP2040 validation
  (product owner, 2026-12-01).
- OQ-TGT-2 (target-core TGT-139): MODE SELECT(10) allows parameter lists
  up to 65535 bytes, and TGT-139 sets no upper bound. Resolved from SCSI-2
  8.2.8 and 8.3.3: the longest list a direct-access device accepts is the
  header, one block descriptor and its mode pages, well below 512 bytes.
  A parameter list length above 512 bytes ends the command before the data
  phase with CHECK CONDITION `5/24/00` (INVALID FIELD IN CDB, the parameter
  list length field).
- OQ-TGT-3 (target-core TGT-128): page 3Fh under the PC-9801-55 quirk
  "returns only pages 01h, 03h, 04h plus device pages"; the preset turns
  SCSI-2 off, but `EnableSCSI2=Yes` can turn it back on. Resolved: the
  all-pages response under the quirk leaves out 07h, 08h, 0Ah and 0Ch as
  well, matching the page list TGT-128 states; requested individually they
  follow the SCSI-2 mode rule of TGT-136.
- OQ-TAP-2 (tape TAP-30, TAP-50): a raw tape file whose size is not a whole
  number of blocks (a `.gz` archive in a folder tape). Resolved from SCSI-2
  10.1 (a logical block is the unit of transfer, fixed-length in fixed
  block mode): the file ends in one full block whose missing tail reads as
  zero bytes. Block counts round up, data-byte counts for `TapeCapacityMB`
  use the file size, and data written behind the short block starts at the
  next block boundary.
- OQ-TAP-3 (tape TAP-82, TAP-105): TAP-82 places the COPY function code in
  header byte 0 bits 7–3 (SCSI-2 8.2.3, function code 01h = 08h), while
  TAP-105 calls byte 0 bits 4–0 reserved for the TDC 3820, which would
  refuse every restore. Resolved by the product owner (2026-12-01): COPY
  as TAP-82 specifies it works with TAMOS; it takes the function code from
  bits 7–3 and ignores the other header bits. The TDC 3820 does the same,
  and TAP-105 checks no reserved header bits.
- OQ-TAP-4 (tape TAP-12, TAP-102): TAP-12 resets the selected density on
  bus reset, TAP-102 keeps the TDC 3820's selected density until the tape
  is reloaded. Resolved from the TDC 4000 specification (423042, load
  sequence: the density code is updated when a cartridge is loaded): the
  density belongs to the loaded cartridge, so the TDC 3820 keeps it across
  bus reset and BUS DEVICE RESET; buffered mode and block mode reset as
  TAP-12 states.
- OQ-TAP-5 (tape TAP-104, target-core TGT-78): TAP-104 returns no data for
  a TDC 3820 REQUEST SENSE with allocation length 0, while TGT-78 returns 4
  bytes in SCSI-1 mode. Resolved from SCSI-2 8.2.14 and TGT-78: the host
  mode decides, as for every other device; a SCSI-2 host (selection with
  ATN) gets no data, a SCSI-1 host 4 bytes.
- OQ-TAP-6 (tape TAP-3, target-core TGT-75): a tape drive without a tape
  answers TEST UNIT READY with `NOT READY` / `3A 00` (medium not present),
  the SCSI-2 sense tape drivers expect for an empty drive, where TGT-75
  gives `04 02` for other device types. Decided by the product owner
  (2026-12-01).
- OQ-CDR-1 (block-and-optical CDR-4): the disc LBA of a cue sheet time
  adds "all unstored pregaps of earlier tracks", while the start LBA of
  the second and later files already lies behind those pregaps. Resolved
  from the cue sheet format: `PREGAP` is silence on the disc that no data
  file holds, and each data file follows the previous file's last sector
  on the disc. Pregaps accumulate within a file; the start of a later
  file carries the pregaps of the files before it.
- OQ-CDR-2 (block-and-optical CDR-4): `POSTGAP` is not listed. Resolved
  from the cue sheet format: it is silence after the track's data that
  no data file holds. It moves every later LBA like a `PREGAP`, reads as
  zero-filled sectors (CDR-15) and plays as silence.
- OQ-CDR-3 (block-and-optical CDR-4): a track with both `INDEX 00` and
  `PREGAP`, and the first track of a file whose `INDEX 01` lies behind
  the file start without `INDEX 00`. Resolved from the cue sheet format:
  the unstored pregap comes first, then the stored sectors from the
  track's `INDEX 00` (or `INDEX 01`) on; the sectors before the first
  track's index in a file are that track's stored pregap.
- OQ-CDR-4 (block-and-optical CDR-56, CDR-58): READ CD-DA reads at file
  offset (LBA − file start LBA) × 2352, which addresses the wrong sectors
  behind an unstored pregap or in a file that also holds 2048-byte data
  sectors. Resolved from the CDR-4 layout: READ CD-DA reads each LBA
  through its track's sector mapping, which equals the formula for files
  of 2352-byte sectors without unstored gaps. Unstored gaps return
  silence; tracks without 2352-byte sectors and images without a cue
  sheet fail with `05/6400`.
- OQ-CDR-5 (block-and-optical CDR-56, CDR-58): the Apple quirk and
  `VendorExtensions` bit 0 both define D8h. Resolved: the per-device
  setting is the explicit choice, so D8h follows the Plextor layout when
  the bit is set; D9h stays Apple READ CD-DA MSF under the quirk.
- OQ-CDR-6 (block-and-optical CDR-11, CDR-37): a block size other than
  2048 set by MODE SELECT on a cue-sheet CD. Resolved from CDR-11 and
  CDR-37: reads of a cue-sheet CD return 2048 bytes of user data per
  block and its capacity stays the lead-out LBA; the block size governs
  images without a cue sheet (DSK-53) and is what READ CAPACITY and the
  block descriptor report.
- OQ-CDR-7 (block-and-optical CDR-43, CDR-44): play requests whose start
  lies at or beyond the lead-out, before 00:02:00, or behind their end.
  Resolved from SCSI-2 14.2.2 to 14.2.5: a start beyond the lead-out is
  not found and fails with `05/2100`; an MSF start before 00:02:00 plays
  from LBA 0; a start MSF behind the end MSF fails with `05/2400`; an end
  track beyond the last plays to the end of the disc.

- OQ-TAP-7 (tape TAP-96): default size of the early-warning zone.
  Resolved from SCSI-2 10.2.14 note 154 and what a host writes after the
  first warning: VMS BACKUP finishes the records it has in flight (up to
  a few 32 KiB save set blocks), then writes its end-of-volume labels
  (80-byte records) and filemarks, well under 1 MiB. The default is 1 MiB
  or 1 % of `TapeCapacityMB`, whichever is larger, so the zone grows with
  hosts that buffer more on large cartridges, and at most half the
  capacity, so a small test tape keeps room before early warning. A
  BACKUP that spans two volumes on a VMS host confirms the size.
- OQ-TAP-8 (tape TAP-97): capacities and INQUIRY strings of the DEC SCSI
  tape drives. Resolved from DEC documents for capacities and density
  codes: TK50/TZ30 94.5 MB formatted (TK50 Technical Manual
  EK-0TK50-TM-002, specifications; DEC FS Notes 42 ch. 22 table 22-1:
  TZ30 95 MB); TZK10 up to 525 MB, TLZ04 1.2 GB, TZ85 2.6 GB (InfoServer
  1000 Installation and Owner's Guide EK-INFLC-OM, table 1-1; FS Notes
  table 22-1); TZ86 6.0 GB (EK-TZ86M-IN-A01, EK-TF857-SM-004); TZ87 10 GB
  (EK-XTZ87-IN.A01); density codes 0Ah, 11h, 13h and 17h from SCSI-2
  table 198, 18h and 19h for TZ86 and TZ87 from the Tru64 tz(7) manual
  page. Identity: Ultrix `scsi_data.c` matches the TZ30 by device type
  qualifier 30h without strings, and the TZK10 and TLZ04 by the prefixes
  `DEC     TZK10` and `DEC     TLZ04`; Tru64 `ddr.dbase` matches `DEC` with
  `TZ85` and `TZ86`; a SunOS boot log shows `DEC` / `TZ87 (C) DEC` (spaces
  collapsed in the archive) and a
  Tru64 listing `TZ89     (C) DEC` and `TLZ10    (C) DEC`, DEC's layout of
  the model in 9 characters followed by `(C) DEC`. The presets use that
  layout for every model. Open: the full product strings of the TZK10,
  TLZ04, TZ85 and TZ86 (only their prefixes are documented, which is what
  Ultrix and Tru64 match), their revisions, and whether a host needs the
  SCSI-1 INQUIRY of the TZ30 (no strings, version 1) rather than the
  SCSI-2 data with qualifier 30h. The TK50Z (TZK50, qualifier 50h, which
  the InfoServer 1000 lists) has no preset.
- OQ-TAP-9 (tape TAP-98): creating the next volume automatically.
  Resolved: creation needs no setting to be safe, because it happens only
  when a full volume (recorded up to early warning) is unloaded and no
  image follows it, which is the multi-volume case and leaves ordinary
  unloads to cycle through the directory (CFG-092). It is on by default;
  `TapeCreateVolumes = No` turns it off for users who keep a fixed set of
  prepared images, and the tape then stays unloaded after the last one
  (TAP-99). Only a volume the host wrote counts as full: reading the
  last volume of a set that ends early creates nothing.
- OQ-TAP-10 (tape TAP-99, TAP-94): what VMS and the InfoServer send while
  they wait for the next volume of a save set. Observed on another
  firmware with a VMS host reading volume 1 of a two-volume BACKUP save
  set from a TPC image through an InfoServer: after the end-of-volume
  labels the host unloaded the tape; the emulated drive reported
  `NOT READY` / `3A 00` for about 0.6 s and then presented the same image
  again, and the host went into a loop of several hundred mount attempts
  in three minutes (REWIND, MODE SELECT, label reads at block 0, LOAD
  UNLOAD), with MODE SENSE and TEST UNIT READY polls about once per
  second in between, until it was cancelled. TAP-99 keeps the tape
  unloaded instead. Open: whether VMS or the InfoServer sends LOAD UNLOAD
  with LOAD set by itself while it waits (which loads the same volume
  again, TAP-75, as on a drive that holds the unloaded cartridge), and
  which operator request VMS shows; check on the VMS host.
- OQ-TGT-5 (target-core TGT-99): the VMS quirk serves an INQUIRY allocation
  length of 255 as 254. The firmware returns min(data, allocation length)
  bytes (OQ-TGT-1), so the cut applies only to responses of 255 bytes or
  more; the 254 suggests that VMS or the InfoServer mishandles odd transfer
  lengths. The TDC 3820 INQUIRY is 51 bytes. Check with a VMS host whether
  odd-length data phases (INQUIRY, REQUEST SENSE of 29 or 51 bytes) work.
- OQ-TGT-6 (target-core TGT-117, TGT-121): which bits of the status byte
  the OMTI and Xebec quirks set. Resolved from the controller manuals:
  both carry the LUN of the command in bits 6-5 (OMTI 5000 Series
  Reference 7.3 and 8.2.2; Xebec S1420 manual Figure 4-6, "d = 0 to 3"),
  so the OMTI status takes the LUN, and the Xebec status takes CDB byte 1
  bits 6-5, which address the two hard disks (bit 5) and the two floppy
  drives (bit 6) of an S1420.
- OQ-TGT-7 (target-core TGT-8): a user report on a board of the original
  design: an Adaptec AHA-154x under SINIX-Z 5.42 aborts reads at random
  with host adapter error 0x13 (unexpected bus free) after commands the
  target completed without error; `BusFreeDelay = 50` (50 µs) let three
  whole disks read, and 400 MB write, without errors. scsi-spork has the
  same default (0 µs once the host shows SCSI-2 behavior), so the same
  host presumably needs `bus-free-delay = 50`. Open: confirm on an
  AHA-154x, find the smallest delay that works, and whether other
  Adaptec adapters (AHA-1520/1540 family, AIC-6x60 chips) need it.

- OQ-TGT-8 (target-core TGT-42a): after a power-up of the board while the
  host keeps running, the host still transfers synchronously with the
  agreement it made before, and the target, asynchronous after power-up,
  loses the first byte of a DATA OUT (seen on the rig with an AHA-2940 and
  a firmware restart before TGT-42a: MODE SELECT data arrived one byte
  short, a tape label was written without its first byte; DATA IN was
  correct). TGT-42a covers restarts and TGT-42b updates to another
  firmware version; a power-up has no agreements to keep.
  Open: why an asynchronous DATA OUT drops the byte (the handshake on a
  host that sends with synchronous ACK pulses, measured on the bus), and
  whether the target should report power-on unit attention `29 00` even
  with `no-unit-attention`, or not answer data-out commands until the
  host renegotiates, so that the host learns the agreement ended.
  Finding (2026-12-10, RP2040 with a Tekram DC-395UW, period 148 ns,
  offset 8, the target asynchronous after QRK-204's case): the
  asynchronous receive program samples the data 16 PIO cycles (160 ns at
  100 MHz) after the ACK edge (TGT-26), and a host sending with
  synchronous ACK pulses of a shorter period has put the next byte on the
  bus by then. Each byte is stored as the one after it, so the first byte
  is lost and the last one is whatever the bus holds afterwards; PIO0
  showed the asynchronous receive program running during the write.
  Finding (2026-12-15, RP2350 with an AHA-2940UW at Fast-20): the
  agreements of TGT-42a survive a restart by the firmware (web, console,
  watchdog, an update through the web page), but not a reset through
  the debug probe, a power-up of the board or an update through BOOTSEL
  with a UF2 file: the record at the top of SRAM9 reads zero afterwards.
  The host keeps sending synchronously, and every DATA OUT then arrived
  shifted by one byte with GOOD status, until the host negotiated again.
  Decided: the asynchronous receive takes the sample from just before
  the ACK edge (TGT-26), which is the byte for a compliant asynchronous
  initiator and for one that still sends with synchronous ACK pulses;
  the transfer is then correct and runs at asynchronous speed until the
  host negotiates again.
- OQ-TGT-9 (quirks QRK-204, target-core TGT-44): which initiators besides
  the Linux driver dc395x negotiate SDTR before WDTR and keep their
  synchronous agreement after the WDTR exchange. The Linux driver comes
  from Tekram's own code and has a build switch for this order
  (`SYNC_FIRST`), so Tekram's DOS, Windows and OS/2 drivers and the card
  BIOS may do the same. Open: the negotiation of those drivers, measured
  with a DC-395 card under each system against a board with the debug
  log on (the SDTR and WDTR lines of the command trace show the order
  and whether the agreement was kept). Related, and not covered by
  QRK-204: dc395x also forgets its agreement when Linux removes a device
  and sends the first INQUIRY of the next scan asynchronously without an
  SDTR, while the target still holds the synchronous agreement (TGT-42);
  the host sees an unexpected bus free and the device does not attach.

- OQ-SAS-1 (sasi-acsi SAS-1a, SAS-8): how a card selects a SASI controller
  personality for one ID. Resolved: the personalities are device presets,
  as the Tandberg TDC 3820 personality is (TAP-100), so `device =
  "xebec-s1410"` in `[device.<id>]` selects one; the key already exists,
  the web form lists the presets with their device type, and a preset is
  the place where a device's identity and behaviour come together. A
  `bluescsi.ini` name is left out because that format has no SASI
  personalities.
- OQ-SAS-2 (sasi-acsi SAS-3a): where the geometry a host sets is stored.
  The Xebec S1420 and the ACB-4000 write their parameters to the drive
  (cylinder 0, or the format), so a host expects them to survive a power
  cycle. Resolved: a text file next to the image, `<image>.geometry.txt`,
  written when the host sets the geometry. A file keeps the image itself
  byte for byte the host's data, moves with the image when it is copied,
  and can be read and edited on the card; the `.txt` extension keeps
  discovery from taking it for an image (CFG-076).
- OQ-SAS-3 (sasi-acsi SAS-2): the DTC 520, Emulex MD21 and Emulex MT02
  personalities. The DTC 520A specification and the MD21 manual in
  `manuals/` are image scans without text; the MT02 is a tape controller
  and belongs to the tape personality. Recommendation: OCR the two scans
  and add the personalities with SAS-4 (the DTC 520 serves floppies as
  LUNs) and the tape work.

- OQ-CFG-1 (configuration-files SCF-1): resolved: `spork.toml` is TOML v1.0
  without date and time values, for typed values, arrays for quirks and
  image lists, nested tables for devices and LUNs, comments, and a format
  many users and editors know. The reader in `spork-config` (`toml`) is
  `no_std` without an allocator and decodes escaped strings in the file's
  buffer. Format-preserving edits (SCF-41) come with the web interface.
- OQ-CFG-2 (configuration-files SCF-21, SCF-22): resolved: `[system] quirks`
  is the complete set for the system and replaces the preset's profile;
  `quirks` in `[defaults]` and then `[device.<id>]` add to and remove from
  the set they inherit. A quirk added in a device table replaces an
  inherited quirk of the same status or sense format without a log line;
  within one array the replacement is logged (SCF-23).
- OQ-CFG-3 (configuration-files SCF-10): resolved: a key given twice in one
  table is logged and its first value is used, as in `bluescsi.ini`
  (CFG-003); a table header given twice continues the table. A syntax
  error skips its statement (to the end of the line it is found on); a
  table header with an error skips the keys up to the next header.
- OQ-CFG-4 (configuration-files SCF-12): resolved: durations and sizes as
  strings are whole numbers of the key's unit (`tape-capacity` in MiB,
  `tape-early-warning` in KiB, `selection-delay` in ms); for the delays
  whose CFG- value 0 is automatic (`phase-change-delay`,
  `data-phase-delay`, `bus-free-delay`) both `0` and `"auto"` are
  automatic, and `selection-delay = "auto"` is the CFG- value 255. An empty
  string leaves a key unset; an empty first entry of `images` keeps an
  image directory's own first image (CFG-090, CFG-091).
- OQ-CFG-5 (configuration-files SCF-11, TGT-2): resolved:
  `[device.<id>.lun.0]` is the device table of that ID; tables of other
  LUNs are read, checked and kept, and not served while only LUN 0 is
  served (SCF-70, SCF-71).
- OQ-CFG-6 (configuration-files SCF-70): resolved: a LUN table takes every device key it
  does not set from `[device.<id>]`, its image source excepted (SCF-70).
- OQ-CFG-7 (configuration-files SCF-63, CFG-077): resolved: in native mode the ROM drive is programmed by
  an explicit, confirmed action on a chosen file, in the web interface
  and on the console (SCF-63); programming flash is a one-off act. The
  file keeps its name: the rename of DSK-44 stops a name from programming
  again at the next load, and in native mode names program nothing.
- OQ-CFG-8 (configuration-files SCF-63, CFG-071, CFG-122): resolved: `[device.sca]` configures the SCA drive and
  takes the ID the SCA connector gives, so the drive keeps working in
  any backplane slot (SCF-63).
- OQ-CFG-9 (configuration-files SCF-55, SCF-71, CFG-074): resolved: once LUNs are served, a LUN digit d in a
  compatible-mode name gives LUN d, and the load logs it (SCF-71).
- OQ-TGT-10 (target-core TGT-2, configuration-files SCF-71): resolved:
  LUNs 1 to 7 are served from the target slots the IDs leave free and a
  pool of 4 LUN tables, so serving them adds no RAM; only disk types are
  served there, since tapes and CD-ROMs keep per-ID state in the media
  slots (PLT-155).
- OQ-CFG-10 (configuration-files SCF-61, SCF-82): resolved: an `images` entry may be an inline table with
  its own `block-size`; the images of an `image-dir` take the device's
  (SCF-61, SCF-82).
- OQ-CFG-11 (configuration-files SCF-83, SCF-88): resolved: the names of SCF-83 and SCF-88 stand: the
  generated base `scsi<id>-<type>`, `-2`, `-3` for collisions, and a
  leading `_` that hides a file from discovery.
- OQ-CFG-12 (configuration-files SCF-83, CDR-2): resolved: a `.bin` named by a cue sheet keeps its name,
  and so does the cue sheet; cue sheets are user files (SCF-83).
- OQ-CFG-13 (configuration-files SCF-81, SCF-85, SCF-91, BCF-48):
  resolved by SCF-91. The first conversion code kept the whole plan in
  RAM (24,608 bytes of plan with paths of 128 bytes in fixed slots, the
  configuration on the card, its parsed copy, the new configuration, its
  parsed copy and the journal, 16 KiB each but the journal) and ran on
  the 64 KiB region of BCF-48. Measured from the firmware built with
  `-Zemit-stack-sizes` (2026-12-04): the RP2040 main stack has 86,020
  bytes (static data 176,124 bytes); the main task's frames down to a
  web job take 36,632 of them (main task 12,592, `web::service::serve`
  9,112, `web::files::serve` 14,928), which leaves a job about 49 KiB.
  The RP2350 plan needed 52 KiB of stack (`plan_into` 36,456 bytes of
  frame with its fixed-size lists, plus the settings), against the
  32 KiB of the PHY's chunk buffers a job runs on. Settings take 9,000
  bytes of stack while they are read and 5 to 8 KiB as a value;
  discovery through the card takes about 7 KiB. SCF-91 sets the budget
  from these figures: the plan's lists become byte arenas in the work
  area, the configuration passes through one 16 KiB buffer and the card
  (`spork-convert.cfg`), the plan lives on the card as
  `spork-convert.new`, and the run reads the journal per step.
  Measured the same way after the change (2026-12-04): the plan's
  deepest path takes 19,632 bytes of stack on the RP2350, of the
  32 KiB of chunk buffers it runs on, and 21,088 bytes on the RP2040,
  where the web request's path to it takes 63.3 KB of the 85,796-byte
  main stack (start-up takes more); the settings' frame (7.2 KB),
  discovery into the work area (3.3 KB) and the SD card's directory
  read (4.5 KB) are its largest parts. The work area holds the text
  buffer, the plan and a discovery's result in 32 KiB. Static data
  grows by 416 bytes on the RP2040 (the run's state between steps).
  The firmware logs the stack the plan left unused (`Conversion plan:
  … never used`); TODO on the board: those figures for both
  directions, from the page and the console.
- OQ-CFG-14 (configuration-files SCF-95 to SCF-98): the SCSI2SD sector
  layout. Open: where a SCSI2SD card keeps its configuration (on the
  card or in the device's own flash, by firmware version), the format
  of that configuration (devices, their first sector and size, block
  size, device type, identity), how a reader tells such a card from an
  empty or FAT card, and whether a card holds a FAT file system beside
  the device areas. Sources: SCSI2SD's public documentation and
  measurements of cards written by real SCSI2SD devices; its source
  code is not a source (clean-room rule). Until this is resolved,
  SCF-95 to SCF-98 cover the layout of `bluescsi.ini` cards alone.
  Decided 2026-12-19 for those: a range applies when `SectorSDEnd` is
  above 0 and the ID has no image directory or list; a range over the
  file system volume is refused, since a preset's range (`ST32430N`,
  sectors 0 to 4397055) would otherwise put a disk over the card's own
  partition table and files; and the card's files stay writable beside
  the ranges (SCF-97).
- OQ-CFG-15 (CFG-105, PLT-057b): kiosk restore and the board's own
  restarts. The requirement came from a firmware that restarted only
  at power-up or on request; here applying a configuration, a
  conversion and a card change restart the board, and a restore at
  each of them would undo the host's writes after any setting change.
  Decided (2026-12-13): kiosk restore runs at the first start after
  power-up only; watchdog scratch register 2 marks it done until power
  goes off. A restart the user asks for (console `r`, the web page's
  restart) does not restore either; a power cycle does.
- OQ-WEB-1 (web-interface WEB-20): resolved by the USB network spike
  (`docs/research/usb-network-spike.md`): CDC-NCM works without drivers on
  macOS and Windows 11; no CDC-ECM alternate configuration. Windows 10
  (the oldest build with the in-box NCM driver) and Linux are checked
  when the link is in the firmware.
- OQ-WEB-2 (WEB-23): the default USB link subnet. `10.83.0.0/24` collides
  with any network the computer already has in that range (company VPNs
  use 10/8 widely), and two devices on one computer get the same subnet.
  Options: a fixed subnet with the collision documented; a subnet derived
  from the board ID (unique, but not memorable, leaving mDNS as the only
  name); or the device picks a free subnet at plug-in. Resolve with the
  spike's `subnet-from-id` build: measure what each host OS does with two
  devices on the same subnet and with a colliding VPN route. Not yet
  measured.
- OQ-WEB-3 (WEB-31, WEB-32): resolved 2026-12-19: no access-point mode.
  An open access point would let anyone in radio range edit the
  configuration, and a WPA2 passphrase derived from the board ID is only
  readable over the console or the card, which already set up WiFi
  without it. First-time setup goes over the card, the USB console or the
  USB link (WEB-31).
- OQ-WEB-4 (WEB-40): multicast DNS resolution of `.local` names in Firefox
  on Windows 10/11 over the USB link, and whether hosts send mDNS queries
  on an interface without a router. The spike shows that macOS sends mDNS
  queries on the link and resolves both names; Firefox on Windows is not
  yet measured. The launch drive (WEB-45) and the numeric address reach
  the device without mDNS.
- OQ-WEB-5 (WEB-20, PLT-100): resolved: all builds use one VID/PID with
  the network interface added on RP2350 boards and on RP2040 boards while
  the USB network link runs (PLT-100, WEB-25); the PID itself is
  OQ-PLT-13.
- OQ-WEB-7 (WEB-42): browsers upgrade a bare `spork.local` typed into the
  address bar to HTTPS. The device refuses port 443 at once, and Firefox
  on macOS still shows "can't connect" instead of falling back to HTTP;
  `http://spork.local/` works. No certificate authority issues
  certificates for `.local` names, and a self-signed certificate replaces
  the error with a certificate warning. Open: whether Chrome, Edge and
  Safari fall back, and whether any device-side behavior on port 443
  makes Firefox fall back. Until then every shown URL carries `http://`.
- OQ-WEB-6 (WEB-45): resolved: the composite device carries a small
  read-only "launch" drive with `OPEN-SPORK.html` (WEB-45), so users open
  the page from a file on a drive that appears by itself.
- OQ-WEB-8 (WEB-150, BCF-40): how the RAM disk is configured. Resolved by
  the product owner (2026-12-02): the RAM disk is board configuration
  (`[ramdisk]`, BCF-40 to BCF-44), off by default, with the card's device
  keys for its ID applying to it (BCF-33). The hardware-in-the-loop rig
  writes it at ID 3 over the debug probe (TST-7).
- OQ-WEB-9 (WEB-74, PLT-058): resolved: while a card answers, the slot
  is checked every second while the bus is free on every build (a status
  read, CMD13, takes well under a millisecond); the two-failure rule of
  PLT-058 stays. While no card answers, the mount attempt stays at every
  5 s: an attempt on an empty slot takes about 100 ms of command
  timeouts, which every second would hold off a host using the RAM disk.
  Boards with a card-detect switch (HW-31) use it.
- OQ-WEB-10 (WEB-83, TGT-35 to TGT-44): the target engine keeps one
  synchronous agreement per target, while SCSI-2 (6.6.21) makes each
  agreement one per initiator and target pair. With two hosts on the bus,
  one host's negotiation changes the other's transfers. Recommended: keep
  the agreement per initiator in the target core (period, offset and width
  for each of up to 16 initiators), reset per initiator as TGT-40 to
  TGT-44 say; the status view then shows one line per initiator. Until
  then it shows the one agreement and the initiator that made it.
- OQ-WEB-11 (WEB-13, WEB-51): validation in the card-reader fallback, the
  `spork-config.html` on the card opened without a device. The
  device-served page uses the firmware's parser (WEB-101), which the
  fallback does not have. Options: `spork-config` compiled to WebAssembly
  inside the card copy only, where flash size does not limit it; or the
  fallback offers the text view without checks. Recommended: the card
  copy carries the WebAssembly build behind the same interface the page
  uses for the firmware's check and model, so both give the same
  messages.
- OQ-WEB-12 (WEB-84, WEB-80): the activity counters and the hosts seen
  are counted "since power-up", but the target core keeps them per
  target, and applying a configuration or inserting a card sets the
  card's targets up anew. Recommended: the hosts seen stay since
  power-up (the status keeps their union); the counters of a target that
  is set up again start at zero, and the page says so only through the
  counts. Counting across reloads would need a per-ID store outside the
  targets, which the status view does not need.
- OQ-WEB-13 (WEB-35, WEB-34, BCF-48): the RAM the RP2040 WiFi build
  takes. Estimate: 30 to 45 KiB for the CYW43439 driver with its packet
  buffers and the network stack with three sockets, plus the 8 KiB
  mailbox and the two HTTP workers' buffers, inside the 64 KiB region.
  TODO: measure on a Pico W (static allocation from the linker map,
  stack high-water marks of both cores with the page open) and record
  the figures here, with the main stack headroom of the WEB-56 table.
  First-time setup goes over the console and `spork-board-import.toml`
  (no access-point mode, WEB-31).
  Measured from the linker output (2026-12-02, RP2040 build with the
  WiFi web interface): static data 173,524 bytes (`.data` 7,196,
  `.bss` 165,304 with the 64 KiB region, `.uninit` 1,024), against
  163,904 bytes before; with the hot path in RAM (OQ-WEB-15, 48,608
  bytes) the main stack has the remaining 40,012 bytes.
  Core 1's stack is the 8 KiB of the two scratch banks. Everything of the
  WiFi link that grows with it lives in the region: the driver state, the
  network stack with four sockets, two HTTP workers' buffers (3 KiB
  each), the mDNS buffers, the 8 KiB mailbox and the futures of the
  driver, the stack, mDNS and the workers; outside it remain about
  2 KiB of task storage and the 4 KiB status snapshot. TODO on a
  Pico W: the region's use, which the log reports as `WiFi: <n> of 65536
  bytes of the WiFi region in use`, and the stack high-water marks
  (`main_stack_unused`, `core1_stack_unused` in `/api/status`) with
  the page open.
  Measured for the USB network link on a Pico W (2026-12-02, WEB-25,
  WEB-26): static data 174,460 bytes (`.data` 7,204, `.bss` 166,232,
  `.uninit` 1,024), which leaves the main stack 87,680 bytes; start-up
  and serving left 22,956 of them unused. The link takes 40,276 of the
  48 KiB of the region in front of core 1's stack; of that 16 KiB stack
  10,196 bytes stayed unused after 900 requests and a 35-minute run with
  the page's polling (ping every 1 s, status every 2 s, an event request
  always waiting), so core 1 peaks at about 6 KiB. The lowest 32 bytes
  of core 1's stack are the guard region `spawn_core1` sets up in the
  memory protection unit; `core1_stack_unused` counts above them, since
  core 1 faults on any access to the guard.
  Measured for the start-up scan on the same Pico W (2026-12-03,
  WEB-155a, PLT-162): the chip's driver state and the scan's futures
  take 18,380 of the 39,928 bytes between the SD measurement's 8 KiB and
  the list's 1,032 bytes; afterwards the USB link takes 40,308 of the
  remaining 48,120 bytes. Static data grows by 216 bytes, and the main
  stack's unused bytes drop by the same 216 (22,940 to 22,724), so its
  peak is unchanged; core 1 kept 10,236 bytes of its stack unused. The
  targets were ready at 158 to 166 ms after power-up with the scan and
  152 to 165 ms without it. The scan takes 2.66 s (firmware load, the
  chip's configuration with its fixed waits of about 0.7 s, a passive
  scan of about 1.5 s) and found 4 to 6 networks; the USB network link
  comes up at 2.67 s instead of 0.18 s.
- OQ-WEB-14 (WEB-16, WEB-73): two HTTP workers on the RP2040. The event
  request holds one; a browser's speculative connection can hold the
  other until the 3 s header timeout, and the page's next request is
  refused meanwhile. Options: a shorter header timeout on the RP2040
  (1 s); a third TCP socket if the budget of OQ-WEB-13 allows; the page
  retrying a refused request as WEB-16 says. Recommended: measure with
  Chrome, Firefox and Safari on a Pico 2 W built with two workers, and
  set the RP2040 header timeout to 1 s if refusals show up.
- OQ-WEB-15 (WEB-36, WEB-37, PLT-153, PLT-160): SCSI throughput with
  WiFi active on the RP2040, and the RAM the SCSI hot path takes. TODO:
  measure card-image reads and writes with WiFi off, and with WiFi on
  and the page open and polling; record both and their ratio here
  (requirement: at least 80 %). Measure the size of the hot path from
  the linker map and where its RAM comes from beside the 64 KiB region.
  Recommended: move the hot path to RAM on the RP2040 build regardless
  of WiFi, since the measured RP2040 rates are limited by code running
  from the XIP cache, and measure with core 1 idle first to separate the
  two effects.
  Measured on a Pico W (2026-12-02): start-up uses up to 64.7 KB of the
  main stack (settings and image discovery with the card's directory
  reads, on top of the boot task), while 48,608 bytes of hot path in RAM
  leave 40 KB. The RP2040 build therefore runs all code from the flash
  (`.ram_text` is empty in `memory/rp2040.x`), which leaves 88 KB of main
  stack. The hot path returns to RAM on the RP2040 once start-up runs in
  less stack (settings and discovery on a borrowed stack as on the
  RP2350, or smaller frames); its 48,608 bytes then come from the main
  stack. TODO with a Pico on the rig: PLT-160 reads and writes of a card
  image with the code in flash and in RAM, core 1 idle; and on a Pico W,
  the same with WiFi on and the page open (WEB-36).
- OQ-WEB-16 (WEB-38, PLT-152): the CYW43439 gSPI program on PIO 0. The
  SCSI programs use about 23 of the 32 instructions, leaving 9; PIO 1 is
  full with the SDIO programs. TODO: count the exact instruction use of
  the SCSI programs and of the gSPI program. Fallback options when it
  does not fit: shrink the SCSI programs (shared instructions, a program
  loaded per phase); load the gSPI program into PIO 0 only while the bus
  is free; drive gSPI from the CPU on core 1 at a lower clock.
  Recommended: shrink the SCSI programs first; CPU-driven gSPI as the
  last resort. Initiator mode needs PIO 0 as well (PLT-152) and is
  checked against the same budget when it comes.
  Resolved by count (2026-12-02): it fits without a fallback. The
  target programs of `spork_pio::v2_desktop::target` take 23
  instructions (send 4, receive 6, select 7, sync REQ 2, sync ACK 4),
  all loaded at start-up, on state machines 0 to 2. The gSPI program of
  `cyw43-pio` 0.10 takes 8 instructions at a PIO clock up to 100 MHz
  (its 9-instruction variant runs only above 100 MHz); at divider 2 the
  RP2040 at 200 MHz and the RP2350 at 150 MHz run it at 100 and 75 MHz
  (gSPI clock 50 and 37.5 MHz). PIO 0 then holds 31 of 32 instructions,
  with the gSPI program on state machine 3 and PIO 0 IRQ flag 0, which
  the SCSI programs do not use. DMA: the PHY uses channels 0 and 1, the
  SD card 2 to 4; the driver moves transmit and receive one after the
  other on one channel, channel 5. One free instruction remains for
  initiator mode.
- OQ-WEB-17 (WEB-39): telling that the board runs from TERMPWR alone.
  The v2 Desktop board has no TERMPWR measurement; the Pico reports USB
  VBUS (GPIO24, or CYW43 GPIO 2 on W modules, PLT-022), and the
  scsi-spork board measures TERMPWR (HW-22). Recommended: on the v2
  Desktop board treat "no VBUS" as "powered from the bus" once its
  schematic (`hardware/`) confirms there is no other supply input, and
  log the WEB-39 warning then; on the scsi-spork board use HW-22.
  Finding (2026-12-02): the v2 Desktop schematic has two supply inputs
  besides TERMPWR, the Berg floppy connector J3 and EPWR J8, joined to
  +5V through diodes, and nothing that tells which one is live; the HIL
  rig runs from the floppy connector. "No VBUS" therefore does not mean
  TERMPWR, and the v2 Desktop board logs no WEB-39 warning. Open for
  the scsi-spork board (HW-22).
- OQ-WEB-18 (WEB-32): how a request carries the WiFi password. Resolved
  (2026-12-02): HTTP Basic authentication (RFC 7617). Over WiFi every
  request without the password of `[web] password` gets `401
  Unauthorized` with a `WWW-Authenticate: Basic` challenge; the browser
  asks once per site and sends the password with every request of the
  page, so the page needs no login view. The user name is not checked.
  The password crosses the network in clear text, as all of HTTP does
  (OQ-WEB-7).
- OQ-WEB-19 (WEB-1, BCF-41, BCF-48): RAM for WiFi on the RP2350. Its
  static data leaves about 29 KiB for the main stack, of which the stack
  uses about 13 KiB; the WiFi link needs about 30 KiB for the driver,
  the network stack and its buffers. Resolved 2026-12-02: on every board
  with WiFi, WiFi takes its RAM from the RAM disk buffer (BCF-48). The RAM
  disk is a test and diagnostic device (BCF-40): it gives a disk without
  the SD card for measuring the bus apart from the card and for the HIL
  suite, and its 64 to 128 KiB hold no useful user data. A board runs
  either the RAM disk or WiFi; with both configured, WiFi stays off and
  the log says why.

- OQ-WEB-20 (web-interface WEB-170): resolved: an upload resumes within one power-up; after a
  restart it starts again (WEB-170).
- OQ-WEB-21 (web-interface WEB-167, WEB-170, WEB-171): resolved: no throughput floor is required; the figures
  measured per link once transfers are built are recorded here.
  Pico W over WiFi, one 1.56 GiB upload from a Mac: 73 KiB/s with one
  7.5 KiB piece per request; 432 KiB/s with streamed requests over a kept
  connection (reception and card writing one after the other). Receive
  window and receive frames with the double-buffered mailbox: an 8 KiB
  window per worker bounds the rate at 8 KiB per round trip, 1.6 to
  4 MB/s at 2 to 5 ms, above the 700 KiB/s aimed at; each further KiB of
  window costs 2 KiB of the region (two workers). Frames beyond the
  driver's four-frame queue wait in the chip (`rx_held`), so further
  queue slots (about 1.5 KiB each) only shorten that wait. Measured with
  the double buffer: 691 KiB/s, the advertised window mostly 4 to 7 KiB
  and about three segments in flight, so the window is the limit. Both
  workers take the same window (a browser picks either connection, and
  the listening sockets take connections in no order the server sets),
  so the window grows to 11 KiB (+6 KiB of the region) and the driver's
  transmit queue shrinks from four frames to three (-1.5 KiB): the
  region keeps about 1.2 KiB free. The mDNS buffers (6.2 KiB) keep
  their size, since mDNS packets of other hosts reach 1.5 KiB.
  Downloads and the page (2026-12-06, Pico W, ping 2 to 100 ms): a send
  buffer of 1 KiB, less than one segment, holds one segment in flight,
  and each waits for the receiver's delayed acknowledgement: 22 KB/s for
  a 4 MiB download, 2.4 s for the 58 KB page. Each worker's 12 KiB split
  9 KiB receive, 3 KiB send (two segments in flight, acknowledged at
  once): 36 to 39 KB/s down, 125 to 139 KB/s up (150 with 11 + 1 on the
  same link); 8 + 4: 44 to 48 down, 115 to 123 up. On a link with 2 to
  5 ms round trips the 9 KiB window bounds an upload at about 9/11 of
  the 691 KiB/s above.
- OQ-BCF-1 (board-configuration BCF-7, PLT-151): a sector erase takes
  up to 400 ms by the flash datasheets (about 45 ms typical), and while
  XIP is off code from flash cannot run. A selection during the erase
  waits for it, beyond the 250 ms selection timeout SCSI-2 recommends.
  Recommended: save only after the bus has been free for 1 s, measure
  the erase time on the supported flash chips, and keep the selection
  path in SRAM (PLT-153) so that it runs during the erase on builds where
  the erase is issued from SRAM with interrupts on. Implemented: saves
  wait until the bus has been free for 1 s and combine the changes of
  that second. Measured on the rig's Pico 2 (2026-12-02, HIL check
  "board configuration save"): erasing a sector that held a copy 33.6 ms,
  an erased one 1.5 ms; programming a 300-byte copy 1.3 ms. Interrupts
  are off for those times (embassy-rp's flash driver); a selection in
  that window waits at most about 35 ms, well inside 250 ms. A save waits
  for the free bus at most 5 s after the change, then runs at the next
  moment between commands; after 10 s it runs even while SEL or RST stay
  asserted (no bus connected, no terminator power), since such a bus
  brings no selection. Console line commands wait for a free bus at most
  200 ms, so they answer within a second in every case. The export to
  `spork-board.toml` (BCF-61) follows as a main-loop step of its own,
  and the main loop looks for a selection after every step (PLT-161).
- OQ-BCF-2 (BCF-70): the BOOTSEL reset needs a button the firmware can
  read. Pico-family modules have one; the Ultra boards and the scsi-spork
  board are not yet checked. Recommended: a user button on the
  scsi-spork board (docs/hardware/new-board-requirements.md) that resets
  the board configuration when held at power-up, and the
  `spork-board-reset` file on every board. On the Pico modules reading
  BOOTSEL means driving the flash's chip select as an input with XIP
  off, both cores held and interrupts off for each sample, while the
  firmware runs from flash (the RP2040 entirely, the RP2350's core 1 and
  start-up code). Implemented for now: the reset file and `:reset-board`
  on every board; the BOOTSEL hold waits for a sampling routine that
  runs from RAM with core 1 paused, tested on a board with someone at
  the button.
- OQ-BCF-3 (BCF-2, BCF-62): secrets are stored as plain text in flash,
  readable with a debug probe or `picotool`. Recommended: accept, since
  whoever holds the board can also reset it; state it in the user
  documentation.
- OQ-BCF-4 (PLT-120, BCF-1): the region's place follows the flash size
  from the JEDEC ID. The RP2040 build reads it through the flash driver;
  the RP2350 driver has no JEDEC read, and reading the ID there means
  issuing a command through the QMI with XIP off. Resolved: RP2350
  builds use the 4 MiB of the Pico 2 and Pico 2 W, which their linker
  layout assumes too; a board with another flash size gets its own
  build.

- OQ-USB-1 (platform USB-32, USB-33): how hosts react to the change
  cycle. To verify on macOS, Windows 10/11 and Linux (udisks desktop
  automount and a plain `mount`): whether the drive is mounted again
  with the new snapshot's content after the cycle; whether macOS shows
  its "disk not ejected properly" notice for the absent phase; whether
  UNIT ATTENTION 28h without the absent phase makes any of them re-read
  the volume; how often each polls with TEST UNIT READY; whether a user
  eject keeps the drive away as USB-33 intends. Until measured, the
  cycle of USB-32 applies.
- OQ-USB-2 (USB-40): writing configuration through the drive. Options
  under evaluation:
  - (a) A content-recognized drop file: the host copies a file whose
    every sector carries a marker (as UF2 does), so the firmware
    recognizes the sectors among the host's writes without reading the
    file system.
  - (b) FAT-aware import: the firmware keeps the host's writes to its
    small volume in a sparse RAM buffer (FAT, directory and data
    sectors, up to a cap), waits until the writes have settled, follows
    the directory entry and cluster chain of a file with a known name,
    checks its size, an end-marker line and a TOML parse, then applies
    it and reports the result in a file on the drive.
  Resolved: the drive stays read-only (USB-3, USB-40). Configuration
  reaches a board without the web interface through `spork-board-import.toml`
  on the SD card (BCF-63..66) and the console `:` commands.

- OQ-PLT-9 (platform PLT-073): when the log is written to the card.
  The target engine sends STATUS and MESSAGE IN back to back, so an SD
  write inside the STATUS phase stretches the command, and selections
  are answered in software, so a long write after a command delays the
  answer to the next selection; a slow card append takes up to about
  1 s, beyond the initiator's 250 ms selection timeout. Resolved: the
  log is written while the bus is free, one sector per step, with a look
  for a selection after each step (PLT-073, PLT-073a).
- OQ-PLT-10 (PLT-073): with debug off, the log is also flushed after 2 s
  without a command, so the start-up log reaches the card when no host
  command ever arrives. Resolved: flush when idle in both modes.
- OQ-PLT-11 (PLT-071): number formats. Values shown as hex (manufacturer
  IDs, serial numbers, CDB and data bytes, status words) follow PLT-071;
  SCSI IDs, counts and sizes print in decimal for readability. Resolved
  that way.

- OQ-PLT-12 (PLT-040): the RP2350's base clock. At 155.25 MHz the
  Fast-20 period 18 (72 ns) is 11.2 PIO cycles; REQ timing rounds up to
  12 cycles (77 ns) and 256 KiB reads on the 2940UW drop from 12.5 to
  12.2 MB/s, while SD reads gain 3 % (25.9 MHz). At 150 MHz period 18 is
  exactly 11 cycles. Resolved: the RP2350 runs at 150 MHz; the RP2040 runs
  at 200 MHz (OQ-PLT-14).
- OQ-PLT-13 (PLT-100): the USB product ID. The device uses VID 0x1209
  (pid.codes) with PID 0xA711; an application for a PID assigned to
  scsi-spork is pending. Once it is granted, PLT-100 names the assigned
  PID.
- OQ-PLT-15 (PLT-001, BRD-2, PLT-120, WEB-1): the CYW43439 firmware
  (about 230 KB) in the RP2040 image. PLT-001 lists separate Pico and
  Pico W builds, while BRD-2 asks for one image per chip family that
  detects the W module at boot (PLT-010). Flash budget for one image:
  today's RP2040 firmware is about 540 KiB, plus the CYW43439 firmware,
  the gzipped page (at most 256 KiB, WEB-10) and the network driver and
  stack code, about 1.1 MiB against the 1,273,856 bytes of the main
  firmware region (PLT-120). Options: one RP2040 image that always
  carries the CYW43439 firmware and starts WiFi only on a detected W
  module; or a separate Pico W build. Recommended: one image, as BRD-2
  says, so users cannot pick the wrong file; PLT-001's Pico and
  Pico_DaynaPORT rows become one build. A separate Pico W build follows
  only if the measured image exceeds the main firmware region.
  Measured (2026-12-02): the RP2040 image with the web interface over
  WiFi takes 1,244,700 bytes of flash (code 872,508, read-only data
  95,760, in-place data 268,788: the CYW43439 firmware 231,077, its CLM
  984 and NVRAM 742, the gzipped page 30,841 and schema 5,137), against
  571,736 before, which leaves 29,156 bytes of the 1,273,856-byte main
  firmware region. One image it is; the margin is small, so further
  RP2040 features count against it.

- OQ-PLT-16 (platform PLT-120, PLT-121, PLT-122, DSK-44): where the ROM
  drive region starts. PLT-120 gave the main firmware 1,273,856 bytes;
  the RP2040 image now takes about 1,525 KiB (the WiFi driver and its
  firmware, the page, conversions), the RP2350 image about 2,480 KiB
  (its code is loaded 1 MiB into the flash). A region that starts at the
  end of the running image would move with every update, and an update
  that grows would overwrite the drive's data under a valid header.
  Resolved: the main firmware region has a fixed size per chip, which
  the link enforces: 1,664 KiB on the RP2040 (376 KiB of ROM drive on a
  2 MiB flash, 139 KiB of growth for the firmware), 3 MiB on the RP2350
  (1,016 KiB on the 4 MiB flash of a Pico 2). The header carries no
  checksum: programming writes it last (PLT-122), and the fixed region
  keeps firmware updates out of the data.

- OQ-PLT-17 (platform PLT-154, PLT-153, OQ-CFG-13): the main stack's
  room and its deepest path. Measured 2026-12-04 with
  `tools/stack-depth.py` over direct calls (its prologue frames equal the
  `.stack_sizes` of `-Zemit-stack-sizes` builds of both chips for every
  function). The start-up of 3a21c76 on the RP2040 overflowed the main
  stack with any card: settings and discovery took 79,144 bytes
  (main task 14,960, `boot::run_load` 14,472, `boot::plan` 23,248 with
  the settings and the discovery's result in its frame, `boot::discover`
  10,792, the directory scan 8,560 and 4,072, the SD read about 1,500)
  against 77,216 bytes of room, and the excess overwrote the top of
  `.bss` (the RTT buffer, core 1's USB executor and class state, the time
  driver); at 2f0d64a the same path took 74,080 of 84,416. Opening a CD
  image took about 75 KB more (`cdroms::disc` 38,376 bytes of frame).
  Resolved by building the large values in place (PLT-154): the settings
  and the discovery's result in 10 KiB after the configuration texts,
  the plan in the caller's place, the cue sheet parser and the disc in a
  work area of the idle region (the RP2040's whole region, the RP2350's
  transfer buffer), from which the disc moves into the drive by a swap.
  Now: RP2040 main stack 80,328 bytes, deepest path 48,504 (the main
  task down to `:convert` on the console; the start-up 46,840, opening a
  CD 15,304 with `cdroms::disc` 6,216). RP2350 main stack 42,896 bytes,
  deepest path 28,240; settings and discovery 26,280 on their 34,816
  bytes; opening a CD 14,608 on the 32 KiB of chunk buffers. Open, no
  25 % on the RP2350's chunk buffers: opening a tape 32,744 bytes
  (`tapes::load` 23,536 with the tape's insertion future of 15,800);
  on 2026-12-09 28,384 (`tapes::load` 19,864), after the insertion
  holds the tape's folder once instead of once per async level,
  the next tape 30,064, `:convert` from the console 28,184, the card
  listing of the page 27,584; CI checks these against the whole
  32,768. Recommended: the tape's medium built in place as the CD's is.
  TODO on the board: the `Stack: … never used` lines of the log after
  start-up, a web conversion retry and a slot reload, for both chips.

- OQ-PLT-19 (PLT-119, WEB-172a, WEB-172j, BCF-21 `[web] update-feed`):
  where the update feed and the images are hosted. The page reads them
  from the browser, so they need `Access-Control-Allow-Origin: *`.
  Measured on 2026-12-09: the Forgejo instance sends no such header on
  its API or its release downloads; GitHub's API sends it for the
  release list, but its release asset downloads do not. Resolved by the
  user: the project's own server, set up in the `netzhansa-infra`
  repository: a static directory served by Caddy with the header, which
  the release build fills over SSH with a key whose forced command only
  accepts the release's files, and a script that counts boards (by
  update id) and versions per day from Caddy's access log. GitHub Pages
  stays a possible mirror. The host is `updates.netzhansa.com`
  (`netzhansa-infra`, `docs/updates-site.md`); its access log keeps no
  addresses or headers and is kept without a deletion date, as its privacy statement
  (`/datenschutz.html`) says.
- OQ-PLT-21 (PLT-114b, PLT-119): where the release signing key lives.
  The Forgejo instance, its CI orchestrator and the update host share
  one server (outpost), so a key kept as an Actions secret falls with
  that server. Decided for now: the key is an Actions secret of the
  release workflow, separate from the update host's deploy key. That
  keeps releases automatic and protects against a read password on the
  WiFi link and against a break-in limited to the update host's files.
  Open: signing on a machine apart from outpost (the owner's computer,
  or a hardware token) for protection against a break-in into the
  server itself, at the cost of a manual step per release.
- OQ-PLT-20 (PLT-113 to PLT-116, PLT-120): the update package's
  bootloader. The firmware described a 128 KiB bootloader at the start
  of flash that installs a `.bin` from the card at every reset; the
  flash layout (PLT-120) has the main firmware from offset 0 and no
  room for it on a 2 MiB flash beside the ROM drive. Resolved: the
  firmware installs the image itself with an installer run from RAM
  (PLT-115); writing the first flash sector last makes an interrupted
  installation fall back to the boot ROM's USB bootloader (PLT-116), so
  no bootloader region is needed. On the project's own board (HW-1,
  16 MB flash) a second image slot can replace this later.
- OQ-PLT-22 (PLT-115, WEB-172c): the status LED during an installation
  on a module with WiFi. PLT-115 flashes the LED fast while the
  installer writes, but on a Pico W or Pico 2 W the LED is on the WiFi
  chip, which the installation turns off first; the installer has no
  driver for it. Resolved: the LED stays dark there, and the question
  before the installation tells the user to keep the power on until the
  page reports the board back. Measured on 2026-12-09 on a Pico W over
  WiFi: 33 to 46 s from "Install" until the page shows the new version.
- OQ-PLT-23 (PLT-115, PLT-116): a flash chip that stopped answering.
  On 2026-12-09, after a debug build of the installer that halts
  instead of restarting, and a reset over the debug probe's SWD rescue
  port, the RP2040's flash chip answered its JEDEC ID with 00 until a
  power cycle; the image had been written correctly. It did not happen
  in any installation that ended with the watchdog reset. Open: whether
  the halt left the flash chip in a state (deep power-down, continuous
  read mode) that the rescue reset does not clear; it matters only for
  debugging the installer.
- OQ-PLT-26 (PLT-101 to PLT-107, PLT-057b): card-reader mode as a
  start-up mode. Decided:
  - The mode runs from a start of its own, like a conversion: the
    console's `m` (PLT-102) and the first start after power-up that
    finds the settings asking for it and a host enumerating the device
    within `USBMassStorageWaitPeriod` both write the magic to watchdog
    scratch register 0 and restart. The next start loads the card as
    usual and starts USB with the console and the mass-storage
    interface, without the network functions, the launch drive or WiFi.
    Exiting (every LUN ejected, the card gone, a console restart)
    restarts the board, so "the full initialization again" (PLT-106) is
    the normal start.
  - "Once per power-up": watchdog scratch register 1 marks the
    decision; it survives the board's restarts and is cleared by
    power-on. A probe reset that keeps the register also counts as the
    same power-up.
  - In card-reader mode the USB device enumerates after the card load,
    not from the start of boot (PLT-101): the LUN count is known
    before the host asks for it, so the device never re-attaches for a
    changed count (PLT-105).
  - VBUS (PLT-103) is read on GPIO24 of a module without WiFi. On a W
    module it is on the WiFi chip, which runs only with WiFi; there the
    enumeration wait alone decides, so a W module powered without a
    USB host waits `USBMassStorageWaitPeriod` once per power-up.
  - The status LED of a W module stays dark in card-reader mode: WiFi
    does not run, and with it the chip that drives the LED.
  - The log file stays closed while the host owns the card's file
    system; the console shows the log.
  - Unknown commands fail with ILLEGAL REQUEST, invalid command
    operation code (PLT-106); a phase disagreement between the host's
    length and the command answers phase error with the data padded
    or dropped, and a short data-in phase ends with a short or
    zero-length packet (no endpoint stall).
  - `EnableUSBMassStorage` defaults to off (decided 2026-12-13): with
    it on, a board that a computer powers over USB while it serves the
    SCSI bus would enter card-reader mode at every power-up. The
    console's `m` works whatever the setting.
- OQ-PLT-25 (PLT-054): the SD clock above 25 MHz in High Speed on v2.
  Measured on 2026-12-12 on the RP2040 board (200 MHz, CLK 6 cycles,
  33.3 MHz): a SanDisk SL08G and a 32 GB "NCard" (manufacturer 0x83)
  timed out on CMD18 and CMD12 in multi-block reads, and a SanDisk SS04G
  refused written blocks now and then (CRC status token 101); single
  4 KiB reads worked. The same cards read and write without errors at
  25 MHz (CLK 8 cycles), with the receive loops sampling at the same
  4 cycles after the rising edge, so the sampling point alone does not
  explain it; candidates are the 2-cycle CLK high time (10 ns) and the
  card's output hold before the next edge. Open: which of them limits,
  and which waveform runs above 25 MHz on every card; until then the
  firmware stays at 25 MHz (about 15 % less throughput on large reads
  on the RP2040).
  Measured on 2026-12-15 on the RP2040 board with the "NCard": at
  33.3 MHz the card reports COM_CRC_ERROR (bit 23 of the card status)
  for commands it received, does not answer CMD12 during a multi-block
  read and stays in its sending state; moving the receive samples to
  the next rising edge changes nothing, CLK high for 3 of 6 cycles or
  slow 4 mA pads make it worse, 40 MHz fails at start-up. The command
  state machine takes CMD over at any point of the clock, so its first
  wait for CLK can complete late in a high phase and the start bit then
  changes one cycle late (the SDIO simulator in
  `crates/spork-pio/tests/sd.rs` shows it at phase 5 of 6), one cycle
  before the card samples it: the card misses the start bit and reads a
  shifted frame. Data blocks start with seven idle nibbles and do not
  show it. Commands now start with 32 idle bits, so the first change on
  CMD is the start bit in step (`sd::CMD_LEAD_BITS`); with CLK past the
  input synchronizer in high speed the lines change 2 cycles plus the
  pad's round trip after the edge, which keeps at least 2 cycles of
  setup and hold at 6 cycles per clock for a round trip of up to 2
  cycles.
- OQ-PLT-24 (PLT-197, WEB-158a, BCF-55 `[time] timezone`): IANA zone
  names or POSIX TZ strings. An IANA name (`Europe/Berlin`) follows
  rule changes and is what users know, but the board would need the
  time zone database in flash and an update whenever a country changes
  its rules; a POSIX TZ string is self-contained and parsed in a few
  hundred bytes of code (`crates/spork-time`). Decided for now: the
  key stays a POSIX TZ string, and the web page derives it from the
  browser's zone (WEB-158a). Consequences: a board keeps its rule when
  the law changes (the page offers the new string the next time the
  browser's rules differ); zones whose changes no `Mm.w.d` rule
  describes in every year (Morocco's breaks around Ramadan) get no
  suggestion and are entered by hand. Rules that need a time beyond
  24 h or below 0 (Israel's `M3.4.4/26`, Greenland's `M3.5.0/-1`) are
  found by the page and parsed by the board. Open: whether the board
  should warn when the browser's offset now differs from the board's
  zone's offset, which shows a rule that has changed.
- OQ-PLT-18 (platform PLT-081, PLT-083, NET-14): the status LED of a
  wireless module after initialization, and the timeline of a blink
  code. PLT-081 asked for the CYW43 LED to go off after initialization,
  because accessing it from the core that runs the bus delays the bus.
  Here core 1 owns the CYW43 driver and core 0 only records the LED's
  state, so the access costs the bus nothing. Resolved: on a wireless
  module the LED shows activity and the patterns as GPIO25 does,
  updated by core 1 at most every 20 ms while its WiFi link waits;
  during a join or a scan it keeps its level (PLT-081, NET-14). The
  chip runs only when the RAM region goes to WiFi and a network is set
  (WEB-39, BCF-48); otherwise a wireless module shows no status LED.
  PLT-083's "n pulses of 250 ms on and 250 ms off, the first starting
  250 ms after the code begins, then 1250 ms off" is read as 250 ms
  off, n × (250 ms on, 250 ms off), 1250 ms off. Open: the crash
  indication of PLT-135 needs core 1 running on a wireless module and a
  fault handler (PLT-WDG) on the others; neither shows it yet.

## Product decisions

Decided 2026-12-01: each recommendation below is adopted. Questions whose
recommendation is a measurement or a check are resolved by doing that check
before implementing the affected requirement.

### OQ-TGT-1: INQUIRY padding to the allocation length
- OQ-PLT-14 (PLT-040, PLT-041): 203.2 MHz from the 12 MHz crystal needs a
  4 MHz PLL reference (VCO 1016 MHz, post dividers 5 and 1); the datasheet
  minimum is 5 MHz, and no legal divider set reaches 203.2 MHz. The RP2040
  base clock is 200 MHz (reference 12 MHz, VCO 1200 MHz, 1.15 V), measured
  working on hardware 2026-12-02. Decided 2026-12-19: S/PDIF is not
  planned (PLT-140), so nothing needs 203.2 MHz. The I2S output takes a
  16.8 fractional divider from any clock (PLT-046); on the scsi-spork
  board 200.4 MHz (reference 6 MHz) divides to 44.1 kHz within 0.01 %.
  `AudioSPDIF`, `AudioI2S` and `Base203` keep the base clock.
- Document: target-core.md (TGT-98)
- Question: INQUIRY returns exactly allocation-length bytes, zero-padded beyond the INQUIRY data. SCSI-2 8.2.5 ends the data phase at min(allocation length, available data). No host that needs the padding is known.
- Options: a) return min(allocation length, data length) as the standard says; b) keep the zero padding for all hosts; c) pad only under a quirk once a host that needs it is identified.
- Decision (adopted recommendation): a), and add c) when a host turns out to depend on the padding.

### OQ-DSK-1: Supported block size range
- Document: block-and-optical.md (DSK-94), tape-printer-network.md (TAP-13), configuration-files.md (CFG-012, CFG-075, `BlockSize`)
- Question: Block sizes from file names are accepted from 8 to 65536 bytes, MODE SELECT accepts 64 to 8192, and the data path must handle whatever is accepted. Which single range applies to file names, the `BlockSize` key and MODE SELECT?
- Options: a) 64–8192 everywhere; b) 256–8192 everywhere; c) 64–32768 or larger, if a host needs blocks above 8 KiB.
- Decision (adopted recommendation): a), one range for all three sources, widened only for a host that needs it.

### OQ-DSK-2: Further removable-disk identities
- Document: block-and-optical.md (DSK-1), configuration-files.md (CFG-050)
- Question: Should Iomega Zip 250, Jaz and SyQuest drives get device types with their own INQUIRY identities and vendor pages, like Zip 100?
- Options: a) add them as device types; b) leave them to `Vendor`/`Product` configuration of a removable disk.
- Decision (adopted recommendation): b) until a host is known that checks more than the INQUIRY strings; track candidates in `docs/research/device-support-survey.md`.

### OQ-DSK-3: Cue sheet parser implementation
- Document: block-and-optical.md (CDR-4)
- Question: CDR-4 describes the semantics of the MIT-licensed CUEParser library. Should the firmware port that library or implement CDR-4 independently?
- Options: a) independent Rust implementation from CDR-4 and the cue sheet format; b) port of the MIT library.
- Decision (adopted recommendation): a), which keeps the clean-room boundary simple; CDR-4 is complete enough to implement from.

### OQ-DSK-4: Overlays in the RP2040's RAM
- Document: block-and-optical.md (DSK-100, DSK-105, DSK-106, DSK-108)
- Question: How many overlays does a board serve at a time, how does the overlay file grow, and what happens to it after a consolidation at load?
- Options: a) an overlay per ID, each with 4 table and 4 bitmap sectors cached (DSK-106's limit), the file grown a chunk at a time; b) a fixed pool of overlay states: 2 table sectors and 4 bitmaps cached (DSK-106 allows up to 4), 2 states on the RP2350 and 1 on the RP2040, the file grown in doubling steps of at least 1 MiB so a run of new chunks does not resize the file each time.
- Decision (adopted recommendation): b). On the RP2040 the card load's stack (PLT-057b) and the main stack leave room for one state (about 3.9 KB, 1.9 KB per state); a further ID with `overlay = true` loads write-protected and logs that the board serves no more overlays. Growing per chunk costs a directory update per new 64 KiB; doubling bounds that to a logarithmic count. The chunk no entry names after a power loss (DSK-105) is reused by the next append instead of cut off the file, which is equivalent for the host. A consolidation finished at load (DSK-108) empties the overlay file instead of deleting it: the ID still has `overlay = true`, so DSK-101 would create it again at once.

### OQ-DSK-5: Overlay actions as start-up work
- Document: block-and-optical.md (DSK-107, DSK-109, DSK-110, DSK-111), web-interface.md (WEB-175)
- Question: Discard and consolidate take the ID offline with NOT READY and end with the unit attention 06/2800; consolidating into a new file runs while the ID serves, with progress and cancel like an upload. On the RP2040 the RAM holds one overlay state, which the served ID uses. How are the actions carried out?
- Options: a) as DSK-111 and WEB-174 describe, on the running board; b) as start-up work, like a card conversion (PLT-057b): the page writes the request to the card (`spork-overlay.req`) and the board restarts, and the start-up carries it out before the card is loaded, when no target has the image or its overlay open.
- Decision (adopted recommendation): b). The restart takes every ID offline for the duration, and the hosts see the power-on unit attention 06/2900, which covers 06/2800. The copy has no cancel; the log reports its progress in tenths, and the new file is `<name>.part` until it is complete. An overlay the start-up cannot use (a dynamic VHD for a consolidation, a changed image) stays as it is and the log says why. The Images sub-tab shows the blocks of an overlay a target has open; for one that no target serves it shows "not served", since counting its blocks reads its whole table.


### OQ-DSK-6: Kiosk mode as an overlay

- **Context:** kiosk restore (CFG-105) copies every `<name>.ori` over
  `<name>` at each power-up. That copies the whole image at every start,
  keeps a second full copy on the card, and rewrites the card each time.
- **Options:** (a) keep only `.ori`; (b) a device key that empties an
  overlay at power-up; (c) replace `.ori` by (b).
- **Decision:** (b), decided 2026-12-15: `kiosk = true` (DSK-113). The
  overlay is emptied by deleting its file, which takes no time and
  writes no image. `.ori` stays for cards made for BlueSCSI and for more
  kiosk disks than the board has overlays (one on the RP2040, two on the
  RP2350, OQ-DSK-4).

### OQ-TAP-1: Disconnect during COPY
- Document: tape-printer-network.md (TAP-107, TGT-7)
- Question: A real TDC 3820 disconnects after receiving the COPY parameter list and reselects the host when the copy ends (manual appendix A); this personality holds the bus for the whole copy. Does TAMOS time out on long copies without disconnect?
- Options: a) keep holding the bus; b) disconnect and reselect for COPY, using the reselection support of the mixed initiator/target work (MIX-3).
- Decision (adopted recommendation): a) until a long TAMOS backup shows a timeout, then b).

### OQ-DRV-1: Saved mode page values of a personality
- Document: drive-library.md (DRV-62)
- Question: MODE SELECT with SP = 1 saves pages on a real drive across power cycles. Where does the emulation keep saved values of an ID with a personality?
- Options: a) until the board restarts only; b) in a file next to the image (`<image>.mode.toml`), so they belong to the image; c) in the board configuration per ID.
- Decision (2026-12-09): b). Saved values belong to the image and move with the card: `<image>.mode.toml` holds the saved pages of the personality (DRV-62a).

### OQ-NET-1: WiFi vendor commands on a network device that uses Ethernet
- Document: tape-printer-network.md (NET-30 to NET-37, NET-49)
- Question: Host software for the WiFi variant of the DaynaPORT (scan, join, info) may run against a device whose link is Ethernet. What does it see?
- Options: a) INFO reports one entry with the SSID `Ethernet`, the controller's MAC as BSSID, RSSI 0 and channel 0 while the cable is in, SCAN returns that one entry, JOIN is accepted and ignored; b) the vendor commands answer as on a board without WiFi (unknown opcode, GOOD without data); c) the vendor commands drive the RM2 module when one is present, while frames go over Ethernet.
- Open: check what the Mac and Amiga WiFi tools do with each answer on the rig.

### OQ-NET-2: CDB length of the DaynaPORT commands 40h and 80h
- Document: tape-printer-network.md (NET-21, NET-24)
- Question: 40h (set MAC) lies in command group 2 (10-byte CDBs) and 80h (set mode) in group 4 (16-byte CDBs). Does the host's driver send CDBs of those lengths, or 6 bytes?
- Options: a) the group lengths of SCSI-2 (10 and 16 bytes); b) 6 bytes for both, as a personality's own length.
- Decision for now: a), the target asks for the group's length as for every other device. Open: trace the Mac DaynaPORT driver's 40h and 80h on the rig's bus analyzer.

### OQ-NET-3: DHCP servers that key leases on the hardware address
- Document: tape-printer-network.md (NET-51, NET-52)
- Question: The board and the host behind a network device send DHCP requests with the same hardware address. A server that ignores the client identifier (option 61) gives both the same address. What does the board do?
- Options: a) nothing: the host takes a static address, or the board one (`[web] wifi-address`); b) the board notices an ARP reply or request from its own MAC for its address coming from the host's queue side and logs the clash.
- Open: check the lab access point's dnsmasq and a home router.

### OQ-PNL-1: Front panel on the scsi-spork board
- Document: front-panel.md (PNL-004b), new-board-requirements.md (HW-65)
- Question: The board is master of its I²C bus, and the ESP32 panel of v0.5.0 is always a bus master. Which panel does the new board support?
- Options: a) the ESP32 panel with a slave mode, which needs a change to the panel firmware and protocol; b) a panel of this project driven by the board: a display and buttons on the I²C bus and the expanders, no ESP32.
- Open: both cost no GPIO; decide when the board's first revision is laid out.

### OQ-PLT-1: First ID for image names without an ID character
- Document: configuration-files.md (CFG-073)
- Question: Image names whose third character is not a valid ID character get IDs from a counter starting at 0, while a bare two-character name gets ID 1. ID 0 often collides with a host's internal disk.
- Options: a) keep the counter at 0; b) start the counter at 1; c) assign the lowest ID not yet claimed by any image.
- Decision (adopted recommendation): c), so unnamed images never displace explicitly numbered ones; keep the log line naming the chosen ID.

### OQ-PLT-2: Front panel SPI chip-select framing and header-to-data gap
- Document: front-panel.md (PNL-020, PNL-022)
- Question: Does the panel assert CS once per transaction or once per phase (header, data), and how long does it wait between the header and the data phase, i.e. how much time does the board have to arm the data-phase DMA?
- Options: a) measure the pinned panel firmware v0.5.0 on a logic analyzer; b) define the framing in the protocol and change the panel firmware to match.
- Decision (adopted recommendation): a), then specify the board to accept both framings and state the minimum gap it needs.

### OQ-PLT-3: Ultra Wide front panel SPI pins
- Document: platform.md (PLT-030), front-panel.md (PNL-020)
- Question: The panel CS is on GPIO41 while RX/SCK/TX are on 44/46/47, and GPIO44 is also listed as reserved for a future eject button. Which wiring does the BlueSCSI Ultra Wide board actually have?
- Options: a) confirm GPIO41/44/46/47 from the board schematic and drop the eject-button reservation of GPIO44; b) move one of the functions if the schematic differs.
- Decision (adopted recommendation): a), check the Ultra Wide schematic in `hardware/` and update the pin table to match it.

### OQ-PLT-4: I2C front panel during initiator commands
- Document: front-panel.md (PNL-018, PNL-100)
- Question: The I2C panel interrupt is suspended from selection to bus free in initiator mode (the panel sees NACKs), while the SPI panel stays active at about 1 % throughput cost. Should I2C stay active too?
- Options: a) keep suspending I2C during initiator commands; b) keep it active like SPI.
- Decision (adopted recommendation): a) until a measurement on RP2040 shows the I2C interrupt does not disturb initiator transfer timing.

### OQ-PLT-5: RST output in initiator mode on v2 boards (resolved)
- Document: initiator.md (INI-018), platform.md (PLT-020)
- Resolution: the BlueSCSI v2 Desktop netlist has no RST driver. The bus RST line connects only to the reset switch and the RST receiver; GPIO 22 drives the I/O driver input and receives the I/O receiver. A v2 board cannot assert RST. In initiator mode on v2 the firmware logs that it cannot reset the bus and recovers from a hung target by releasing all its signals and waiting for bus free; boards with an RST driver (Ultra, the new board) pulse RST.

### OQ-PLT-6: File offset for InitiatorStartSector
- Document: initiator.md (INI-055, INI-070)
- Question: With `InitiatorStartSector` = s, should the data of LBA s land at file offset 0 (a partial dump) or at offset s × sector size (an image with the same layout as the disk, usable to resume an interrupted copy)?
- Options: a) file offset 0, file shorter than the disk; b) file offset s × sector size, the preceding range left as zeros or as already present in an existing file.
- Decision (adopted recommendation): b), and make it resume into an existing file of that name instead of creating a numbered copy (INI-042).

### OQ-PLT-7: Repeated failure to create an initiator output file
- Document: initiator.md (INI-044)
- Question: When the output file cannot be created, the target is retried on every pass without limit. Should it be skipped after repeated failures?
- Options: a) retry forever, logging each failure; b) retry forever but log only the first failure per target; c) skip the target (panel skip reason) after a fixed number of consecutive failures.
- Decision (adopted recommendation): b), because the cause (write-protected or full card) can be fixed by the user without a reboot.

### OQ-PLT-27: Size of an initiator image on FAT32 while it is written
- Document: initiator.md (INI-044, INI-050)
- Question: On FAT32 the image is not preallocated, so an interrupted copy can't pass for a complete image. Grown per batch, every batch updates the cluster chain, both FATs, the free count and the directory entry: on the RP2040 rig these single-sector writes held the copy at about 820 kB/s. How is the file kept short without these writes?
- Options: a) grown per batch, the size always at the data; b) grown in steps of 1 MiB, cut to the data when closed; c) the whole cluster chain allocated at the start, the directory entry showing size 0 until the file is closed, then cut to the data with its size recorded.
- Decision (user, 2026-12-14): c). An interrupted file shows size 0 and is never taken for an image; deleting it frees its whole chain, which is followed from the first cluster. A tape image, whose length is not known ahead, grows in steps of 1 MiB.

### OQ-PLT-28: The initiator's hardware receive path
- Document: initiator.md (INI-016, INI-103)
- Question: The observed accelerator runs on state machine 0 alone, needs Wi-Fi off, and confirms a phase change for about 10 ms before it aborts. What should ours do, with Wi-Fi on and the target state machines idle?
- Options: a) as observed; b) two state machines in step beside Wi-Fi's: one moves the bytes (four per word, as they lie in memory), the other the parity bits (32 per word), both at the full system clock, each stopping on the REQ that comes with C/D asserted, without an ACK, for the CPU path to take over.
- Decision (adopted recommendation): b). The phase lines are stable before REQ (SCSI-2 5.1.2), so the REQ that comes with C/D asserted is a phase change and no confirmation is needed; the CPU path acknowledges or rejects that byte with the phase it reads. On the RP2040 rig the 64 MiB copy took 38.1 s (about 1,760 kB/s, image identical) against 60.9 s on the CPU path and 58.3 s for the reference firmware.

### OQ-PLT-29: Progress lines while imaging
- Document: initiator.md (INI-050)
- Question: The observed firmware logs a progress line after every batch. A 64 MiB copy writes over 2,000 of them, which push the start of the run out of the log file and the console replay. How often should progress be logged?
- Options: a) every batch, as observed; b) at most once per whole percent; c) once per second.
- Decision (user, 2026-12-14): b). The imaging view (WEB-176) shows the progress continuously; every batch is still flushed.

### OQ-PLT-30: RAM for the RP2350 initiator's copy loop
- Document: initiator.md (INI-037, INI-050, INI-103)
- Question: The targets' idle transfer RAM is 64 KiB on the RP2350, so a READ carried 61 sectors while INI-037 allows 64 KiB. Each command costs a fixed time at the target (selection, reading the card before the first byte): imaging the Pico's 64 MiB disk took 46.6 s with 61-sector and 60.2 s with 30-sector commands, at the same 2.05 MB/s while the data moved. Where does a larger buffer come from?
- Options: a) none, 61 sectors; b) the end of the RAM region, which Wi-Fi fills to 57,304 of 131,072 bytes.
- Decision (user, 2026-12-14): b). In initiator mode 64 KiB plus the parity area come off the region's end before Wi-Fi gets the remaining 62,464 bytes. With 128-sector commands the copy took 37.7 s instead of 42.3 s (both with the corrected busy waits), image identical.

### OQ-PLT-31: Instruction slots for the Basic board's reselection program
- Document: new-board-requirements.md (HW-15a), basic-board-requirements.md (HWB-3)
- Question: The arbitration and reselection program of `spork_pio::basic::arbitration` takes 29 instructions; the target programs take 23. Both drive the data pins, which belong to one PIO block. How does the firmware run them?
- Options: a) load the reselection program into the target programs' block for each reselection and the target programs back after it; while it is loaded no selection is latched, and a selection by another device ends the arbitration as lost (the initiator holds its selection until the target answers, within 250 ms); b) the reselection program in a block of its own, the data pins and the role pins switched to that block for the reselection and back after; the target's selection program keeps watching; c) a shorter program that fits beside the target programs, the CPU doing the steps after the win.
- Recommendation: a). Reselection happens with the target disconnected, when its programs are idle. Measured on the Pico 2 at 150 MHz (2026-12-20, 100 rounds, instruction memory written directly): the reselection program with its two patches and the state machine start in 1.0 µs (5.0 µs in the first round, cold cache), the target programs back in 0.6 µs; through embassy's `load_program` 4.9 µs and 13.2 µs. No bus timing runs through that window: before the arbitration nothing waits for the target, an initiator holds a selection until it is answered (up to 250 ms), and after the win the target paces the transfer. Open for the Basic board: the pins' levels across the hand-over from the reselection program to the target programs, on a logic analyzer. b) needs every switched pin's level carried over between the blocks without a glitch; c) puts the CPU into the reselection timing that HW-15a keeps out of it.

## Network backup

Raised with the draft of `network-backup.md`, decided 2026-12-16 except
OQ-BAK-4, which waits for backup on the RP2040.

### OQ-BAK-1: RAM on the RP2040
- Document: network-backup.md (BAK-12, BAK-30)
- Question: A session needs 4 KiB for the chunks written during a round, and recording needs at least one cached 512-byte sector of the change set per disk. The RP2040's WiFi region has 132 bytes left. Where does the RAM come from, or does the RP2040 go without backup?
- Options: a) RP2350 only; b) larger chunks on the RP2040, so that the bitmaps shrink (512 bytes at 4096 chunks, 512 KiB per chunk for a 2 GiB disk); c) the round's bitmap on the card, at the cost of a card write for each chunk first written in a round.
- Decision (user, 2026-12-16): a) for the first version. The RP2040 follows with b) once its RAM is measured.

### OQ-BAK-2: Hosts that never stop writing
- Document: network-backup.md (BAK-32, BAK-33)
- Question: A host that writes all the time (a multi-user system, a logger) may never give a round without writes. How does it get a version?
- Options: a) none, the server reports the missing version (BAK-62); b) a frozen state: a second overlay takes the writes during the session and is merged afterwards; c) the board holds up write commands during a short last round.
- Decision (user, 2026-12-16): a). c) is added when a host needs it, with a limit on the delay from that host's command time-out.

### OQ-BAK-3: Hash for the comparison
- Document: network-backup.md (BAK-40)
- Question: Which hash tells whether a chunk differs? The RP2350 has SHA-256 in hardware, the RP2040 computes it in software.
- Options: a) SHA-256 on both; b) CRC-32 on both, where about one changed chunk in 4 billion goes unnoticed; c) no hashes, a comparison fetches the whole disk.
- Decision (user, 2026-12-16): a). It is computed in hardware on the RP2350, the only chip with backup for now (OQ-BAK-1).

### OQ-BAK-4: Connections on the RP2040
- Document: network-backup.md (BAK-52), web-interface.md (WEB-16)
- Question: The RP2040 has two HTTP workers, and an open page uses both at times. A backup session with a kept connection takes one of them. Who waits?
- Options: a) the server closes its connection after each chunk and retries when refused; b) the board refuses sessions while a page is connected; c) a third worker.
- Deferred with backup on the RP2040 (OQ-BAK-1). Recommendation: a).

### OQ-BAK-5: Access right of the backup server
- Document: network-backup.md (BAK-53, BAK-61)
- Question: The web password lets the backup server change the configuration and delete files. Does backup get a password of its own?
- Options: a) the web password; b) a second password in the board configuration that only opens `/api/backup`.
- Decision (user, 2026-12-16): b). The password lies in a file on the server and crosses the network with every request.

### OQ-BAK-6: More than one backup server
- Document: network-backup.md (BAK-34, BAK-37)
- Question: The board keeps one change set per disk, so two servers would each force the other into a comparison. Is a second server supported?
- Options: a) one server per disk; a second copy is made from the server's store; b) a change set per server.
- Decision (user, 2026-12-16): a).

### OQ-BAK-7: Language and store of the backup server
- Document: network-backup.md (BAK-60, BAK-63, BAK-64)
- Question: What is the program written in, and how does it store versions?
- Options: a) Rust, in this workspace, sharing the API types with the firmware, with a chunk store of its own; b) Rust, writing one raw image per disk and leaving versions to the file system's snapshots or a backup program; c) Python, standard library only.
- Decision (user, 2026-12-16): a).
