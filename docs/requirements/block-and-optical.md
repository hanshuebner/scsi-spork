# Block and optical devices

Behavioral requirements for direct-access devices (fixed disks, removable
disks, Iomega Zip, floppy, magneto-optical, ROM drive) and CD-ROM drives,
including CD audio output. Prefixes: `DSK-` for direct-access devices and
image handling, `CDR-` for CD-ROM.

Conventions:

- Byte values are hexadecimal unless stated otherwise. "Sense K/ASC" means
  sense key K with additional sense code and qualifier ASC (e.g.
  `05/2400` = ILLEGAL REQUEST, INVALID FIELD IN CDB).
- "Block size" means the current logical block size of a target, initially the
  configured size and changeable by MODE SELECT.
- "Removable types" are: removable disk, Zip, floppy, magneto-optical, CD-ROM
  and tape. Tape is specified in the tape document; it is listed here only
  where it shares eject behavior.
- "Apple quirk" means the system-wide `Quirks` value 1 (CFG-020,
  CFG-130).
- "Quirk QRK-n" names a departure from the standards listed in
  `quirks.md`; without it the target behaves as the requirement states
  first.
- Generic target behavior (bus phases, REQUEST SENSE formats, unit attention
  delivery, reservations, INQUIRY EVPD pages) is specified in
  `target-core.md`; this document refers to it where block devices depend on it.
- Questions that the standards cannot settle are listed in
  `open-questions.md` and referenced as "open question OQ-DSK-n".

## 1. Device types and identification

- DSK-1: The firmware shall support these device types, selectable per target
  by the numeric `Type` key in `[SCSI]` or `[SCSIn]`: 0 fixed disk, 1 removable
  disk, 2 CD-ROM, 3 floppy, 4 magneto-optical, 5 tape, 6 network, 7 Iomega
  Zip 100, 8 Amiga network, 9 printer. Types 5, 6, 8 and 9 are specified
  elsewhere.
- DSK-2: The INQUIRY peripheral device type shall be 00 for fixed disk,
  removable disk, Zip and floppy, 05 for CD-ROM and 07 for magneto-optical.
  The removable bit (byte 1 bit 7) shall be set for removable disk, Zip,
  floppy, magneto-optical and CD-ROM, and clear for fixed disk. The low seven
  bits of byte 1 shall be the configured `TypeModifier` (default 0).
- Identity: the default INQUIRY strings per device type are CFG-050; the
  `Vendor`, `Product`, `Version` and `Serial` keys, their precedence and
  field formatting are CFG-013, CFG-031 and CFG-032.
- DSK-8: With `NameFromImage=1`, the vendor field shall be set to the first 8
  characters of the image file name (without directory and extension) and the
  product field to the following characters, up to 16. Both fields are
  space-padded when the name is shorter, and formatted per CFG-031; nothing
  from configured or default strings remains in them.
- DSK-9: The system preset `PC-9801-55` shall default the vendor to `NECBLUE`.
  The device preset `Device=ST32430N` shall set type fixed, vendor `SEAGATE`,
  product `ST32430N`, and a raw SD sector range 0–4397055.
- DSK-10: The standard INQUIRY response for all block and optical types shall
  append, after the 36 standard bytes, the 20-byte firmware identification
  of TGT-97 (`spork <board> <yymmdd>` and 00h bytes up to byte 55), and the
  additional length shall cover these bytes.
- DSK-11: For Zip 100 the INQUIRY response shall instead append 86 Iomega
  vendor bytes: `08/20/96` at offset 36, zeros through offset 95, and
  `(c) Copyright IOMEGA 1995 ` at offset 96; additional length shall be 75 and
  byte 7 shall be 00 (no sync, no linked commands).

## 2. Images

Image discovery, image names, image lists and directories, image creation,
kiosk restore and the RAW fallback are specified in `configuration-files.md`
§8 to §10 (CFG-060 to CFG-111). This section adds the rules specific to
block devices.

- DSK-21: The capacity of an image shall be the file size divided by the
  block size, rounded down; a trailing partial block is inaccessible. Empty
  image files are rejected by CFG-079.
- DSK-25: `[SCSI] UseFATAllocSize=1` shall make a contiguous image report its
  FAT cluster-allocated size instead of the file size.

### 2.1 Image formats

- DSK-34: A raw image (any accepted extension, e.g. `.hda`, `.img`, `.iso`,
  `.bin`) shall map LBA n to byte offset n × block size.
- DSK-35: A file with the `.vhd` extension shall be accepted only on a fixed
  disk with 512-byte blocks; otherwise it shall be rejected (not mounted).
- DSK-36: A VHD's footer is the last 512 bytes of the file when they start
  with the cookie `conectix`. The footer shall be validated: format version
  00010000 at offset 12 (big-endian), checksum at offset 64 equal to the
  one's complement of the byte sum of the footer with the checksum field
  zeroed, disk type (offset 60) 2 (fixed) or 3 (dynamic, DSK-36b). Disk
  type 4 (differencing), any other type, a current size (offset 48, 64-bit) of 0 or
  above 4 TiB, a file shorter than 512 bytes, or any other check failure
  shall reject the image with a logged reason.
- DSK-36a: A `.vhd` file of at least 512 bytes whose last 512 bytes do not
  start with `conectix` shall be served as a raw image of the whole file
  (DSK-34), logging `---- No VHD footer, served as a raw image`. Disk images
  in circulation carry the `.vhd` name on raw data.
- DSK-37: A valid VHD shall expose the current size from the footer as the
  disk data starting at file offset 0: the capacity is current size / 512,
  and the footer itself is never addressable by READ, WRITE or READ
  CAPACITY. A current size larger than the file size minus 512 shall reject
  the image.
- DSK-38: When neither `SectorsPerTrack` nor `HeadsPerCylinder` is configured,
  a VHD's footer geometry (heads at offset 58, sectors per track at offset 59)
  shall be used when both are non-zero.
- DSK-39: A VHD's serial number shall be the first 8 bytes of its UUID (offset
  68) as 16 lower-case hex characters, overriding any configured serial.
- DSK-41: Direct mode, selected by the direct mode jumper (HW-68). With the
  jumper at ON, the firmware shall present the whole SD card as one fixed
  disk with 512-byte blocks (`RAW:0:0xFFFFFFFF`, CFG-085), whatever the
  software settings say:
  - The configuration files on the card are not read, and image discovery,
    the ROM drive and the card mode have no part in it. Image files on the
    card are not served.
  - `[passthrough] enabled` (BCF-45) and a configured initiator mode have
    no effect. The stored settings stay as they are and apply again
    without the jumper.
  - `[passthrough] id` and `[passthrough] read-only` apply. When the RAM
    disk has the same ID, the card takes it and the RAM disk is not
    presented (logged).
  - The firmware does not write to the card (CFG-111).
- DSK-41a: The jumper shall be read once at start-up, before the card is
  mounted; moving it takes effect at the next start. With the jumper at
  ON, the firmware logs `Direct mode jumper on: the whole card is disk ID
  <n>, mode settings are ignored`. When the expander that carries the
  jumper does not answer, the firmware logs it and starts without direct
  mode, so a fault does not expose a card that holds other data. Boards
  without the jumper have no direct mode.
- DSK-42: A file with the FAT read-only attribute shall be mounted read-only
  (DSK-63).
- DSK-43: Image access shall work for fragmented and contiguous files alike;
  unaligned (non-512-multiple) offsets, e.g. from 256-byte blocks, shall be
  handled correctly.

- DSK-36b: A dynamic VHD is served for compatibility with images from
  other emulators: the firmware reads its dynamic disk header (at the
  footer's data offset, cookie `cxsparse`) and block allocation table
  and maps each sector through them; a sector of an unallocated block,
  or one its block's sector bitmap does not mark, reads as zeros. The
  firmware never allocates in a dynamic VHD: an ID with one writes into
  an overlay (DSK-100), and without an overlay the ID is write-protected
  (DSK-63) with the log line `---- Dynamic VHD: read-only unless the ID
  has an overlay`.

### 2.2 ROM drive

- DSK-44: On boards with a ROM drive, an image file with extension `.rom`
  and a valid prefix (CFG-077) shall be programmed into the ROM drive region
  of the flash (PLT-120, format PLT-121, procedure PLT-122) with its ID,
  block size and type, then renamed to `<name>_loaded`. An image larger
  than the region minus its 4 KiB header page shall be refused with a log
  line. In native card mode the console command `:rom` and the web
  action "Program into ROM drive" program a chosen file (SCF-63).
- DSK-45: After the SD scan, a programmed ROM drive shall be activated as a
  read-only image unless `[SCSI] DisableROMDrive=1`, or its ID is already in
  use. `[SCSI] ROMDriveSCSIID` shall override the stored ID. Both the stored
  ID and `ROMDriveSCSIID` are valid only within the board's ID range (0–7,
  or 0–15 on wide boards); an out-of-range `ROMDriveSCSIID` is ignored with
  a log message, and a ROM drive with no valid ID from either source is not
  activated (log message). In native card mode the ROM drive is presented
  at the ID whose device table names `image = "ROM:"`, with that table's
  type and block size (SCF-60, SCF-61); the stored ID applies only without
  a card.
- DSK-45a: The ROM drive answers as a read-only medium: commands that
  write fail with `07/2700` (DATA PROTECT, WRITE PROTECTED, SCSI-2 8.3.3
  WP bit) and MODE SENSE reports WP (DSK-88). Its INQUIRY identity is the
  default of its device type (CFG-050) with the card configuration's keys
  for its ID (CFG-010, CFG-013).
- DSK-46: The ROM drive shall be available without an SD card inserted,
  and it stays on the bus when the card is removed (PLT-055, PLT-058).

### 2.3 Mac image checks

- DSK-47: With the Apple quirk (`apple-image-check`, SCF-20), at image open,
  the firmware shall check each fixed-disk image unless
  `DisableMacSanityCheck` is set:
  - If the image is a bare HFS volume (bytes `0x42 0x44` at offset 1024),
    it shall log `---- ERROR: This is a bare HFS Volume. Use DiskJockey to
    convert it to a Device image.`
  - If the driver partition named in the driver descriptor contains the
    signature `CMS_` at offset 24 (the LIDO driver), it shall log a warning
    recommending DiskJockey.
  - If the ID is 7, it shall warn
    `---- WARNING: Quirks set to Apple so can not use SCSI ID 7!`.

  These are warnings only; the image is still used.

### 2.4 Copy-on-write overlays

An overlay keeps an image unchanged while the host writes: every written
block goes to a companion file next to it, and reads take each block from
the overlay when it was written there, else from the image. The user model
follows QUniLator's overlays (discard, consolidate into the image,
consolidate into a new file); the file format is this project's, because
FAT and exFAT have no sparse files and the overlay must work with every
block size and with raw images.

- DSK-100: An overlay is selected per ID with `overlay = true` in
  `[device.<id>]` or `[defaults]` (SCF-11); default false. It applies to
  fixed disks, removable disks and magneto-optical images, raw or VHD
  (fixed or dynamic, DSK-36b). On other device types the key is a
  problem and has no effect.
- DSK-101: The overlay of image `<name>` is the file `<name>.ovl` in the
  same folder. When the ID loads and the file is missing, it is created
  empty; an existing one is used. Overlay files are never served as
  images (CFG-076) and move with their image on rename and delete
  (WEB-171).
- DSK-102: File format, little-endian:
  - Header, the first 512 bytes: magic `SPORKOVL`, format version 1,
    image block size, image block count, chunk size in blocks, the
    identity of the image (DSK-103), a consolidation state (DSK-108),
    and a CRC-32 of the header.
  - Chunk table, from byte 512, rounded up to 512 bytes: one 32-bit
    entry per chunk of the image, 0 for "not in the overlay", else the
    chunk's position in the overlay in units of 512 bytes.
  - Chunks, appended in the order they are first written: a sector
    bitmap with one bit per block of the chunk, rounded up to 512 bytes,
    then the chunk's blocks at the image's block size.
  A chunk holds 64 KiB of image data (128 blocks of 512 bytes, 32 of
  2048), so an overlay is at most the image's size plus its table and
  bitmaps, under 1 % more.
- DSK-103: The header records the image's identity: its size, its
  first cluster, and its modification time when the time is valid
  (PLT-198). A changed image makes the overlay unusable: the ID loads
  without it, write-protected, and logs `---- The image changed since its
  overlay was made; overlay not used`, as a problem.
- DSK-104: Reads shall take each block from the overlay when its chunk
  is in the table and its bit is set in the chunk's bitmap, else from the
  image. A read that spans both is split into runs from each.
- DSK-105: Writes shall go to the overlay only; the firmware never writes
  the image of an ID with an overlay, except by DSK-107. A write into a
  chunk not yet in the overlay appends the chunk, writes the blocks, then
  its bitmap, then the table entry; a write into a chunk already there
  writes the blocks in place, then the bitmap when bits change. Each
  write of the table or a bitmap is one 512-byte sector after the data it
  describes, so a power loss leaves at worst an appended chunk no entry
  names, which the next load cuts off the end of the file, or blocks the
  host was never told were written. The WRITE returns status after these
  writes, as without an overlay.
- DSK-106: Table and bitmap sectors are cached in RAM write-through, at
  most 4 of each per ID, so an overlay costs a few KiB of RAM whatever
  the image's size and the pattern of writes.
- DSK-107: Consolidate into the image: the firmware copies every block
  the overlay holds into the image, then deletes the overlay. It is not
  offered for a dynamic VHD (DSK-36b).
- DSK-108: Before it consolidates, the firmware sets the header's
  consolidation state. An overlay found in that state at load is
  consolidated again before the ID is served: copying a block twice
  gives the same image, so a power loss during consolidation loses
  nothing.
- DSK-109: Consolidate into a new file: the image as the host sees it
  (image and overlay) is written to a new file: raw for a raw image, a
  fixed VHD for a VHD. The image and its overlay stay as they were.
- DSK-110: Discard: the overlay is deleted and the ID serves the image
  as it was.
- DSK-111: Consolidate and discard change what the host sees. They run
  only while the ID is offline: from the request until the operation
  ends, the ID reports NOT READY (`02/0400`), and when it is back it
  reports the unit attention `06/2800` (medium may have changed) once to
  each initiator. Consolidating into a new file reads the image and
  overlay as they are at each moment, as a download does (WEB-171).
- DSK-112: The status page shows for each ID with an overlay that it is
  active and how many blocks it holds, and the Images sub-tab shows the
  same for each image with an overlay file, whether or not a target has
  it open (WEB-175).
- DSK-113: Kiosk overlay: `kiosk = true` in `[device.<id>]` or
  `[defaults]` gives the ID an overlay as `overlay = true` does, for the
  same device types, and the overlay file is deleted at the first start
  after a power-up, before the ID is loaded, so that it starts empty. The
  board's own restarts (applying the configuration, a card change, a
  conversion, a restart from the console or the web page) keep it, as
  they skip the kiosk restore (CFG-105, OQ-CFG-15). The log says
  `---- Overlay <file>: emptied at power-up (kiosk)`. The status page and
  the Images sub-tab mark such an overlay as a kiosk overlay
  (OQ-DSK-6).

### 2.4 Image switch

- DSK-120: A switch at the board selects between two images of a disk
  (fixed, removable, floppy, MO, Zip). It connects GPIO16 to ground
  while closed; the pin has the pull-up of PLT-020. In `[device.<id>]`,
  `image` names the image file for the open switch and `switch-image`
  the one for the closed switch. `switch-image` without one image file
  in `image` (none, a list, an image directory, `RAW:`, `ROM:`), or on
  another device type, is reported as a problem and has no effect. One
  switch serves every ID with a `switch-image`. On boards and builds
  without the input the firmware logs a warning and uses `image`.
- DSK-120a: The image switch needs native card mode (SCF-60). In
  compatible mode `switch-image` is reported as a problem and has no
  effect: the ID serves `image`, and discovery by file name gives neither
  image to another ID (DSK-122). Rationale: compatible mode assigns images
  by names other firmware reads too, and those names express no pair of
  images for one ID.
- DSK-121: The firmware reads the switch at start-up before it loads the
  card, logs `Image switch open` or `Image switch closed`, and serves the
  image of that position. A switch moved while the board runs changes no
  image, except as DSK-123 states.
- DSK-122: Both images belong to the ID: discovery by file name gives
  neither to another ID. An eject keeps the image the switch selects.
- DSK-123: With `switch-on-reset = true` (default `false`) in
  `[device.<id>]`, a SCSI bus reset reads the switch and, when it was
  moved, changes the ID to the image of its position before the ID
  answers again. The ID keeps the block size and the other settings of
  its load. An image that does not open leaves the one before in place.
- DSK-124: While an ID has an image switch, its pin is not eject button 2
  (PLT-090): the button has no effect, and an `eject-buttons` entry for it
  with `disable-i2c = true` is reported as a problem. The switch works with and without
  `disable-i2c`. The front panel (PNL-) uses the same pin and cannot be
  connected with the switch.

## 3. Geometry

- DSK-48: `SectorsPerTrack` and `HeadsPerCylinder` shall set the geometry when
  both are non-zero. Presets: `PC-9801-55` 25/8, `NeXT` 139/4.
- DSK-49: Otherwise, for a capacity of N blocks: N ≤ 1032192 shall use the
  largest head count 16…1 that divides N, combined with the largest sectors per
  track 63…1 such that heads × sectors divides N and N / (heads × sectors) ≤
  1024; N ≤ 16514064 shall try heads 16…9 with ≤ 16383 cylinders, then 16…5
  with ≤ 32767, then 16…1 with ≤ 65535; when nothing fits or N is larger,
  255 heads and 63 sectors shall be used.
- DSK-50: Floppy geometry shall be derived from the image size by matching
  (blocks, block size) against standard formats:

  | Blocks | Block size | Cyl | Heads | Sectors | Rate (kbit/s) | Medium type |
  |---|---|---|---|---|---|---|
  | 800 | 512 | 80 | 1 | 10 | 250 | 01 |
  | 720 | 512 | 40 | 2 | 9 | 250 | 12 |
  | 1280 | 512 | 80 | 2 | 8 | 250 | 1E |
  | 1440 | 512 | 80 | 2 | 9 | 250 | 1E |
  | 1600 | 512 | 80 | 2 | 10 | 250 | 1E |
  | 2400 | 512 | 80 | 2 | 15 | 500 | 1A |
  | 2880 | 512 | 80 | 2 | 18 | 500 | 02 |
  | 5760 | 512 | 80 | 2 | 36 | 1000 | 02 |
  | 1232 | 1024 | 77 | 2 | 8 | 500 | 02 |

  Medium types follow SCSI-2 Table 153: 1E is the 3.5" double-density
  disk, 1A and 12 the 5.25" disks; formats the table has no code for
  report 02 (double-sided, unspecified medium) or 01 (single-sided).

  Unmatched sizes shall log a warning and use DSK-49, rate 500 kbit/s and
  medium type 02 (more than one head) or 01. Configured
  `SectorsPerTrack`/`HeadsPerCylinder` take precedence over the table. Mode
  page 05h (DSK-92) and the medium type in the mode parameter header
  (DSK-88) report these values.
- DSK-51: Cylinder count for mode pages shall be capacity / (heads × sectors),
  rounded down.
- DSK-52: When a host uses MODE SENSE pages 03/04/3F or RECEIVE DIAGNOSTIC
  RESULTS and the capacity (if ≤ 8 GiB) is not a multiple of heads × sectors,
  a one-time warning shall be logged.

## 4. Direct-access commands

All commands in this section apply to every block type and are also the
fallback for CD-ROM commands not handled in section 9.

### 4.1 Reads and writes

- DSK-53: READ(6) 08 (21-bit LBA, length byte 0 = 256), READ(10) 28, READ(12)
  A8 and READ(16) 88 shall transfer blocks from the image. Cache control bits
  shall be ignored.
- DSK-53a: The target does not support relative addressing (INQUIRY RelAdr
  = 0, SCSI-2 9.2.2). A CDB with RelAdr (byte 1 bit 0) set shall fail with
  `05/2400` before any data phase in READ(10), READ(12), WRITE(10),
  WRITE(12), WRITE AND VERIFY(10), WRITE AND VERIFY(12), VERIFY(10),
  VERIFY(12), READ CAPACITY(10), PRE-FETCH, SYNCHRONIZE CACHE and LOCK
  UNLOCK CACHE, on every block type and CD-ROM.
- DSK-54: WRITE(6) 0A, WRITE(10) 2A, WRITE(12) AA and WRITE(16) 8A shall
  write blocks to the image, with the same length rules.
- DSK-55: Capacities and LBAs shall be handled as 64-bit values throughout:
  16-byte commands carry a 64-bit LBA, and every range check (DSK-56) is
  done without truncation or wrap-around. The image size is limited only by
  the file system and card.
- DSK-56: A transfer with LBA + length beyond the capacity shall fail with
  `05/2100` (LOGICAL BLOCK ADDRESS OUT OF RANGE) before any data phase. The
  sense data shall have Valid set and the information field set to the
  first LBA beyond the capacity, or to the requested LBA when that is
  already beyond it (SCSI-2 9.1.4: "the logical block address of the first
  invalid address"). SEEK (DSK-72) reports its LBA the same way.
- DSK-57: A transfer length of 0 in the 10/12/16-byte forms shall complete with
  GOOD and no data.
- DSK-58: An SD read failure shall end the command with `03/1100`, a write
  failure with `03/0C02`, an image positioning failure with `03/0200`, each
  with the information field set to the failing block (TGT-81).
- DSK-59: With parity checking enabled, a parity error during a write data
  phase shall end the command with `0B/4700` without writing the affected
  data.
- DSK-60: Data phases shall pause only at block boundaries when the remaining
  transfer is at least one block (Mac drivers fail on mid-block stalls).
- DSK-61: On a floppy, each read, write, verify and seek shall be delayed by
  about 10 ms before starting.
- DSK-62: Block sizes that are not a power of two and blocks smaller than 512
  bytes shall transfer correctly.
- DSK-63: Writes (all WRITE and WRITE AND VERIFY forms) to a CD-ROM, a ROM
  drive or a read-only file shall fail with `07/2700` (DATA PROTECT, WRITE
  PROTECTED) before the data phase.

### 4.2 Verify

- DSK-64: VERIFY(10) 2F, VERIFY(12) AF and VERIFY(16) 8F with BytChk (byte 1
  bit 1) clear shall read the range from the image and return GOOD, or
  `03/1100` on a read failure. With BytChk set, the host's data shall be
  received and compared block by block; a difference shall end with `0E/1D00`
  (MISCOMPARE DURING VERIFY OPERATION). The information field holds the LBA
  of the first failing or miscomparing block (TGT-81).
- DSK-65: WRITE AND VERIFY(10) 2E, (12) AE and (16) 8E shall write the data,
  read it back and compare, ending with `0E/1D00` on a difference.
- DSK-66: A verify length of 0 shall return GOOD; range checks follow
  DSK-55/56.

### 4.3 Capacity

- DSK-67: READ CAPACITY(10) 25 shall return the last LBA (capacity − 1,
  clamped to FFFFFFFF) and the block size, both big-endian. PMI clear with a
  non-zero LBA shall fail with `05/2400`. A capacity of 0 shall fail with
  `02/3A00`.
- DSK-68: SERVICE ACTION IN 9E with service action 10 (READ CAPACITY(16)) shall
  return 32 bytes: 64-bit last LBA, 32-bit block size, zeros, truncated to
  the allocation length (bytes 10–13). Other service actions shall fail with
  `05/2400`. PMI/LBA checks as DSK-67.
- DSK-69: With the EWSD quirk and PMI set, both forms shall report last LBA
  00001053.
- DSK-70: Capacity shall be computed from the image size and the current block
  size at command time, so a block size changed by MODE SELECT changes the
  reported capacity.

### 4.4 Other direct-access commands

- DSK-71: FORMAT UNIT 04 on a ROM drive or a read-only image shall fail
  with `07/2700` (DATA PROTECT, WRITE PROTECTED) before any data phase
  (SCSI-2 8.3.3 WP bit). Otherwise it shall not modify the image. With FmtData (byte 1 bit
  4) set, the firmware shall receive the 4-byte parameter list header, then —
  if IP (header byte 1 bit 3) is set — the 4-byte initialization pattern
  header, then discard as many bytes as the defect list length (header bytes
  2–3) plus pattern length (pattern header bytes 2–3) specify, and return
  GOOD.
- DSK-72: SEEK(6) 0B and SEEK(10) 2B shall fail with `05/2100` when the LBA is
  ≥ capacity, else return GOOD after about 10 ms for floppies and SCSI-1
  hosts and about 10 µs otherwise.
- DSK-73: REZERO UNIT 01, PRE-FETCH 34, SYNCHRONIZE CACHE 35 and LOCK UNLOCK
  CACHE 36 shall return GOOD without effect (after the readiness check of
  DSK-86 for PRE-FETCH and SYNCHRONIZE CACHE).
- DSK-73a: PREVENT ALLOW MEDIUM REMOVAL 1E: byte 4 bit 0 (Prevent) shall be
  recorded per target and initiator; the medium is locked while any
  initiator prevents removal (SCSI-2 9.2.4). On a fixed disk the command
  returns GOOD without effect. The lock is cleared by bus reset, BUS DEVICE
  RESET and power-on. While locked, an eject requested by START STOP UNIT
  shall fail with `05/5302` (MEDIUM REMOVAL PREVENTED), and a short press
  of an eject button (DSK-84) shall be ignored and logged (SCSI-2 9.2.4:
  "the target shall inhibit mechanisms that normally allow removal of the
  medium by an operator"). A long press of an eject button and the image
  selection of the web interface and the front panel override the lock,
  as the emergency eject of a real drive does. With quirk QRK-501 a short
  press also overrides the lock.
- DSK-74: READ DEFECT DATA 37 shall return a 4-byte header: 00, CDB byte 2
  echoed, defect list length 0000, truncated to the allocation length (bytes
  7–8).
- DSK-75: TEST UNIT READY 00 shall report, in this order: `02/3A00` when a
  removable type has no image open or the medium is ejected (DSK-82 then
  applies to an ejected medium; SCSI-2 14.1.4); `02/0402` (LOGICAL UNIT
  NOT READY, INITIALIZING COMMAND REQUIRED) when the unit was stopped by
  START STOP UNIT or a fixed disk has no image open; GOOD otherwise.
- DSK-76: An unsupported opcode shall be answered with the TEST UNIT READY
  result when that is not GOOD, otherwise with `05/2000`. READ LONG, WRITE
  LONG and REASSIGN BLOCKS are not implemented and follow this rule. WRITE
  SAME(10) is specified in TGT-167.
- DSK-77: On a magneto-optical device, ERASE(10) 2C and ERASE(12) AC shall
  run the readiness check of DSK-86, fail with `07/2700` on a ROM drive or
  read-only image, fail with `05/2100` when the range (LBA bytes 2–5,
  length bytes 7–8 or 6–9) lies beyond the capacity, and otherwise return
  GOOD without effect.
- DSK-78: RECEIVE DIAGNOSTIC RESULTS 1C after SEND DIAGNOSTIC 1D shall support
  page 00 (supported pages: 00, 40) and page 40 (translate address) as
  specified in TGT-106, using the current geometry and block size.

## 5. Removable media, eject and media change

- DSK-79: START STOP UNIT 1B (SCSI-2 9.2.17), Immed bit ignored:
  - LoEj (byte 4 bit 1) clear: Start=1 sets the unit started, Start=0 sets it
    stopped, on every block type. A stopped unit fails the medium-access
    commands of DSK-86 with `02/0402` until a START STOP UNIT with Start=1
    (SCSI-2 9.2.17: "media cannot be accessed by the initiator"). With quirk
    QRK-502 a stopped unit serves the medium-access commands; TEST UNIT READY
    still reports `02/0402`.
  - LoEj set on a removable disk, Zip, floppy or magneto-optical device:
    Start=0 ejects the medium (GOOD without effect when already ejected;
    `05/5302` while removal is prevented, DSK-73a); Start=1 loads it (closes
    the tray; GOOD without effect when already loaded).
  - LoEj set on a fixed disk: LoEj is ignored and Start acts as with LoEj
    clear (a fixed disk has no removable medium).
  CD-ROM: CDR-60.
- DSK-80: Ejecting shall mark the medium ejected, blink the status LED
  `EjectBlinkTimes` times (default 20) with period `EjectBlinkPeriod` ms
  (default 50), and immediately mount the next image of the target's image set
  (CFG-092), if any, so that the next close presents it.
- DSK-81: Closing the tray of an ejected medium shall clear the ejected state
  and post unit attention `06/2800` (NOT READY TO READY CHANGE, MEDIUM MAY
  HAVE CHANGED) to every initiator (SCSI-2 7.9: "A removable medium may
  have been changed"), and set the unit started (DSK-79). The quirk that suppresses unit attention
  (`EnableUnitAttention`, target-core TGT-87) suppresses its report.
- DSK-82: With `ReinsertAfterEject=1` (default), after a command (TEST UNIT
  READY or a medium-access command, DSK-86) has reported `02/3A00` once, the
  tray shall close automatically so that the next command sees the new
  medium.
- DSK-83: With `ReinsertCDOnInquiry=1` (default), completing an INQUIRY shall
  close the tray of an ejected device of any type.
- DSK-84: Up to two eject buttons (bit mask 1 and 2) shall be supported.
  `EjectButton=<mask>` per target assigns buttons; a press shall toggle
  eject on every removable-type target whose mask contains that button
  (fixed disks ignore it). A short press (released within 2 s) acts on
  release and honours PREVENT MEDIUM REMOVAL: a locked medium stays in
  and the firmware logs `ID <n>: eject prevented by the host` (DSK-73a).
  A long press (held for 2 s) acts when the 2 s have passed and ejects a
  locked medium too, releasing the lock. Loading (closing the tray) is
  never prevented. Presses during a command shall be deferred until the
  bus is idle.
- DSK-85: On boards with a physical eject button and no `EjectButton` set
  anywhere, buttons 1 and 2 shall be assigned automatically to the first two
  removable-type targets in ID order.
- DSK-86: While the medium is ejected, every medium-access command (READ,
  WRITE, VERIFY, WRITE AND VERIFY, WRITE SAME, SEEK, PRE-FETCH, SYNCHRONIZE
  CACHE, READ CAPACITY, FORMAT UNIT, READ DEFECT DATA, and on CD-ROM READ
  TOC, READ CD, READ HEADER, READ SUB-CHANNEL, READ DISC INFORMATION, READ
  TRACK INFORMATION and the PLAY AUDIO commands) shall fail with `02/3A00`
  (MEDIUM NOT PRESENT) before any data phase. INQUIRY, REQUEST SENSE, REPORT
  LUNS, MODE SENSE, MODE SELECT, START STOP UNIT, PREVENT ALLOW MEDIUM
  REMOVAL, RESERVE, RELEASE, SEND/RECEIVE DIAGNOSTIC, READ/WRITE BUFFER, GET
  CONFIGURATION, GET EVENT STATUS NOTIFICATION and MECHANISM STATUS work
  without a medium. While a loaded unit is stopped (DSK-79), the
  medium-access commands fail with `02/0402` instead.

## 6. Mode parameters

- DSK-87: MODE SENSE(6) 1A and (10) 5A shall return a header, an 8-byte block
  descriptor unless DBD (byte 1 bit 3) is set, and the requested pages
  (page code byte 2 bits 0–5; 3F = all), truncated to the allocation length.
  Non-zero byte 3 (subpage) shall fail with `05/2400`; a page code that yields
  no page shall fail with `05/2400`.
- DSK-88: Header: mode data length (total − 1 for the 6-byte form, total − 2
  for the 10-byte form), medium type, device-specific parameter, block
  descriptor length (8 or 0). Medium type shall be 00 for fixed, removable and
  Zip; per DSK-50 for floppy; 03 for magneto-optical; CD-ROM per CDR-68. The
  device-specific parameter shall have bit 7 (WP) set for a ROM drive or
  read-only image, 00 otherwise.
- DSK-89: Block descriptor: density 00, number of blocks 000000 (with the
  PC-9801-55 quirk: the capacity, clamped to FFFFFF), reserved, 3-byte current
  block size.
- DSK-90: Page control 1 (changeable) shall return each page with all bytes
  after the page header zero except where stated. Page control 2 (default)
  shall return the power-on values: the mount-time block size and the
  table values, whatever MODE SELECT has changed. No page is savable (PS =
  0 on every page): page control 3 (saved) fails with `05/3900` (SAVING
  PARAMETERS NOT SUPPORTED, SCSI-2 8.2.10.4) as TGT-135 states.
- DSK-91: All-pages responses shall list pages in this order: 01, 02, 03, 04,
  05, 07, 08, 0A, 0C, 0D, 0E, 2F, 2A, 30, 00, each only when applicable.
  Page 38 shall be returned only when requested explicitly.
- DSK-92: Pages for "SCSI-2 hosts" below shall be included only when the
  initiator selected with ATN and `EnableSCSI2=1`; other hosts are "SCSI-1
  hosts".

  | Page | Applies to | Length | Content |
  |---|---|---|---|
  | 01 R/W error recovery | all except CD-ROM | 0A (SCSI-2) / 06 (SCSI-1) | byte 2 = 26 (TB, PER, DTE), rest 00; SCSI-1 form ends with FF |
  | 01 Read error recovery | CD-ROM | 06 (SCSI-2) / 06 (SCSI-1) | byte 2 = 26 (TB, PER, DTE), rest 00 (SCSI-2 Table 273); SCSI-1 form ends with FF |
  | 02 Disconnect-reconnect | all except PC-9801-55 | 0E / 0A | bus inactivity limit 000A, rest 00 |
  | 03 Format device | all except CD-ROM | 16 | page byte 0 = 03; sectors per track (bytes 10–11); data bytes per sector = block size (12–13); interleave 0001; byte 20 = 80 (SSEC: soft sectors) on a fixed disk, A0 (SSEC, RMB) on the removable types; RMB mirrors the INQUIRY RMB bit and SSEC alone reports one sector format (SCSI-2 8.3.3.3, Tables 164 and 165), for page controls 0 and 2. PC-9801-55: tracks per zone = heads, interleave 0000. Changeable: bytes 12–13 FFFF |
  | 04 Rigid disk geometry | all except CD-ROM | 16 (SCSI-2) / 12 (SCSI-1) | cylinders (3 bytes), heads, write-precomp and reduced-current start = cylinders, step rate 0001, rotation rate 1518 (5400 rpm, SCSI-2 only), rest 00 |
  | 05 Flexible disk | floppy | 1E | transfer rate (kbit/s), heads, sectors per track, bytes per sector, cylinders, write-precomp and reduced-current = cylinders, rest 00 (DSK-50) |
  | 07 Verify error recovery | SCSI-2 hosts | 0A; 06 on CD-ROM (SCSI-2 Table 276) | byte 3 = 01 (retry count), rest 00 |
  | 08 Caching | SCSI-2 hosts | 0A | byte 2 = 01 (RCD), rest 00 |
  | 0A Control | SCSI-2 hosts | 06 | byte 3 = 01 (tagged queuing disabled), rest 00 |
  | 0C Notch | SCSI-2 hosts, not CD-ROM | 16 | all 00 |
  | 2F Iomega | Zip 100 | 04 | 5C 0F FF 0F |
  | 30 Apple | Apple quirk, all types | 16 | ASCII `APPLE COMPUTER, INC` + 3 spaces |
  | 38 CCS caching | explicit request only | 0E | all 00 |
  | 00 Operating | all except PC-9801-55 | 02 | byte 2 = 80 when `EnableUnitAttention=1`, else 90; byte 3 = peripheral device type |

- DSK-93: MODE SELECT(6) 15 / (10) 55 with a parameter list length of 0 shall
  return GOOD without a data phase. Otherwise the list shall be received and
  parsed: a list shorter than the header (4 / 8 bytes), a block descriptor
  length exceeding the list, or a page header or page extending past the list
  shall fail with `05/1A00`.
- DSK-94: A block descriptor of at least 8 bytes shall set the block size from
  its bytes 5–7; values outside 64–8192 shall fail with `05/2600` (range:
  open question OQ-DSK-1).
- DSK-95: Page 03 with length other than 16 or a bytes-per-sector value
  outside 64–8192 shall fail with `05/2600`; otherwise it sets the block size.
  Page 0E is handled per CDR-71. A page code 00 shall end parsing with GOOD.
  Every other page, field and length is checked against the pages of
  DSK-92 and their changeable values as TGT-143 states, and the whole list
  is validated before anything is applied. SP = 1 fails with `05/2400`
  (TGT-144). A changed block size lasts until the next re-initialization
  and posts unit attention `06/2A01` (MODE PARAMETERS CHANGED) to the other
  initiators (SCSI-2 8.2.8).
- DSK-95a: With quirk QRK-503 the pages keep the layout of the original
  firmware: page 03 byte 0 = 83 (PS) and byte 20 = C0 (SSEC, HSEC) on every
  type, and on CD-ROM pages 01 and 07 have length 0A as on a disk.

## 7. Zip and disk-controller vendor commands

- DSK-96: On a Zip 100, opcode 06 (Iomega non-sense) with byte 2 = 01 shall
  return min(alloc, 58) bytes: byte 0 = 01, byte 1 = length − 2, bytes 2–14 =
  01 00 00 00 05 DC 06 0C 05 DC 06 0C 00, remaining bytes FF. Byte 2 = 02 shall
  return min(alloc, 3F) bytes, zero except: byte 0 = 02, byte 1 = length − 2,
  byte 3 = 02, byte 6 = 02, bytes 7–8 = FF FF, bytes 14 and 18 = 7E (full disk
  life), byte 20 = 00 (no write protection or password), bytes 25–44 = ASCII
  `A`…`T`, byte 3E = 01. Other values shall fail with `05/2500`. Allocation
  length is CDB byte 4.
- DSK-97: A Zip 100 image whose size is not exactly 100663296 bytes shall be
  accepted with a warning.
- DSK-98: With the quirk `omti-commands` (QRK-802, TGT-111), OMTI-5204
  commands C0 (define flexible disk format) shall return GOOD and C2
  (assign disk parameters) shall receive and discard 10 bytes; without it
  they are unknown commands.
  With the XEBEC quirk: 0C (initialize drive characteristics) receives and
  discards 8 bytes; 0F (write sector buffer) receives one block and discards
  it; E0 (RAM diagnostic) and E4 (drive diagnostic) return GOOD.

## 8. Read prefetch

- DSK-99: After a read completes, the firmware may read ahead up to
  `PrefetchBytes` (default 8192, maximum 8192) following the read on the same
  target and serve the start of a subsequent read from it. Prefetched data
  shall be discarded on any write, bus reset, and whenever the image content
  can have changed by other means; a read shall never return data older than
  the last write. `PrefetchBytes=0` disables prefetch.
- DSK-99a: The firmware reads ahead only after the first read of a
  target and after a read that starts at the block following the end of
  the previous read on that target. A read elsewhere does not read ahead.
  Rationale: a read-ahead keeps the SD card busy until its piece is in,
  and the next command waits for it; after a random read the host rarely
  asks for the blocks that follow. Measured on 2026-12-15 on the RP2040
  (2940, Fast-10): a random 512-byte read took 3.19 ms with the read-ahead
  after every read and 2.25 ms without it.
- DSK-99b: A read that fits in one piece of the transfer buffer goes to
  the host as its blocks arrive from the card: the DATA IN phase sends
  each block once it is in the buffer and its CRC checked, while the
  card delivers the next ones, from one read command on the card. An
  image whose reads change the buffer after the card's data (an overlay,
  a VHD image) sends after the read. A card error after some blocks
  went out ends the command with CHECK CONDITION and the read's sense.
  Rationale: the access time of a short read is the card's latency, its
  transfer and the bus transfer; one after the other, the card's and the
  bus's transfer add up (4 KiB on the RP2040: 3.15 ms against 2.19 ms
  for 512 bytes, 2026-12-15), in step only the longer of them counts.

## 9. CD-ROM

### 9.1 Images

- CDR-1: A CD-ROM image without a cue sheet (e.g. `.iso`) shall be a single
  data track 1 of 2048-byte Mode 1 sectors (or the configured block size).
- CDR-2: For an image `<base>.bin`, a cue sheet `<base>.cue` in the same
  directory shall be used when present and valid; otherwise the `.bin` shall be
  used as a plain image.
- CDR-3: A folder containing a `.cue` file (or a `.cue` selected from a CD
  image directory, CFG-091) shall be a CD whose cue sheet may reference several
  data files in the same folder by name. The first valid `.cue` in a folder
  shall be used; a folder without a valid one is rejected.
- CDR-4: Cue sheet parsing (case-insensitive keywords, one statement per line,
  CR/LF tolerated):
  - `FILE "<name>" <type>`: starts a new data file; a leading `./` or `.\` is
    removed; type `BINARY` (default for unknown), `MOTOROLA`, `MP3`, `WAVE`,
    `AIFF`.
  - `TRACK <nn> <mode>`: modes and sector sizes in the file: `AUDIO` 2352,
    `CDG` 2448, `MODE1/2048` 2048, `MODE1/2352` 2352, `MODE2/2048` 2048,
    `MODE2/2324` 2324, `MODE2/2336` 2336, `MODE2/2352` 2352, `CDI/2336` 2336,
    `CDI/2352` 2352; unknown modes are treated as `MODE1/2048`.
  - `INDEX 00 mm:ss:ff`: track start (stored pregap present in the file).
  - `INDEX 01 mm:ss:ff`: data start of the track. Other indices are ignored.
  - `PREGAP mm:ss:ff`: unstored pregap (silence on disc, not in the file).
  - Times are relative to the start of the current file (75 frames per
    second); the disc LBA of a time is the LBA at which the current file
    starts plus the time plus all unstored pregaps of earlier tracks.
  - A track's data start LBA (INDEX 01) shall be shifted by its own PREGAP
    when it has no INDEX 00; its track start is then the LBA before the shift.
  - The LBA at which the second and later files start is the previous file's
    last track data start plus (previous file size − that track's file offset)
    / that track's sector size.
  - The file offset of a track's data is the offset of the previous track in
    the same file advanced by (this track start − previous track start) ×
    previous sector size, plus any stored pregap (INDEX 00…INDEX 01 time not
    covered by PREGAP) × this sector size.
- CDR-5: A cue sheet shall be rejected when it has no track, when a referenced
  file does not exist, or when a track's file offset exceeds its file size.
  Track modes other than `AUDIO`, `MODE1/2048`, `MODE1/2352`, `MODE2/2352` and
  file types other than `BINARY` shall be logged as unsupported but accepted.
- CDR-6: For a single-file image, the first `FILE` reference's base name must
  match the `.bin` name, case-insensitively, either exactly or as a suffix
  preceded by a non-alphanumeric separator (`castles.bin` matches
  `CD3_castles.bin`); a directory part in the reference shall be ignored.
  Otherwise the cue sheet is rejected.
- CDR-7: Cue sheets describing up to 99 tracks (the Red Book maximum) shall
  be parsed completely, whatever their size in bytes. A cue sheet that cannot
  be parsed completely shall be rejected with a log message, never used
  truncated.
- CDR-8: Capacity of a cue-sheet CD shall be the lead-out LBA: last track data
  start + (size of its data file − its file offset) / its sector size.
- CDR-9: The lead-out LBA of a CD without a cue sheet shall be image size /
  block size.
- CDR-10: There are no Toshiba, NEC, Sony or other drive-specific emulation
  modes beyond those in this section; the Apple quirk selects the Apple
  behaviors (CDR-29, CDR-56, CDR-57, CDR-68).

### 9.2 Data reads

- CDR-11: READ(6), READ(10) and READ(12) shall return 2048 bytes of user data
  per block. Without a cue sheet they shall behave as DSK-53/56.
- CDR-12: With a cue sheet, the track containing each LBA shall be located;
  user data shall come from `MODE1/2048` tracks directly, from `MODE1/2352`
  tracks at offset 16 within each sector, and from `MODE2/2352` tracks at
  offset 24 (Form 1). Reads from an audio track shall fail with `08/6400`
  (BLANK CHECK, ILLEGAL MODE FOR THIS TRACK; SCSI-2 14.1.7: "if the logical
  block address requested is not within a data track"); reads from data
  tracks of other modes shall fail with `05/6400`. Both fail before any
  data phase.
- CDR-13: A read crossing a track boundary or the end of a data file shall
  continue in the next track/file, each part with its own sector format.
- CDR-14: A read beyond the end of the last data file shall fail with
  `05/2100`, with the information field as DSK-56 states. Read failures
  shall end with `03/1106` (CIRC UNRECOVERED ERROR).
- CDR-15: Reads (READ, READ CD) from the unstored pregap of a track shall
  return zero-filled sectors in the requested format without error; reads
  from LBAs after the pregap read the track's data at its file offset
  (CDR-4).
- CDR-16: READ CD BE: expected sector type (byte 1 bits 2–4: 0 any, 1 CD-DA,
  2 Mode 1; other values never match), LBA bytes 2–5, 24-bit length bytes 6–8,
  main channel selection byte 9, sub-channel byte 10. READ CD MSF B9: start
  MSF bytes 3–5, end MSF bytes 6–8 (exclusive), otherwise the same.
- CDR-17: A non-zero expected sector type that does not match the track shall
  fail with `05/6400`.
- CDR-18: Main channel selection: 00 → no main data; audio track with any
  non-zero value → 2352 bytes; `MODE1/2048` with 10 → 2048 bytes; `MODE1/2048`
  with all of bits 7, 5, 4, 3 set (e.g. F8) → synthesized raw sector: sync
  (00, ten FF, 00), header (MSF of the LBA in BCD + 150 frames, mode 01), 2048
  data bytes, 288 zero bytes; `MODE1/2352` with 10 → 2048 bytes from offset 16;
  `MODE1/2352` with bits 7,5,4,3 → the stored 2352 bytes; `MODE2/2352` with 10
  → 2048 bytes from offset 24. Other combinations shall fail with `05/6400`.
- CDR-19: Sub-channel 00 → none; 02 → 16 bytes formatted Q per block, after
  the main data: ADR/control (10 audio, 14 data), track number, index (01 at or
  after the track's data start, else 00), relative MSF (binary, magnitude of
  the distance to the data start), 00, absolute MSF (binary, +150 frames),
  then six 00 bytes. Other values shall fail with `05/2400`.
- CDR-20: READ CD without a cue sheet and with type 0 or 2, main 10 and
  sub-channel 00 shall behave as a plain read (DSK-53).
- CDR-21: READ CD and READ HEADER shall stop audio playback on this target.

### 9.3 Table of contents and disc information

- CDR-22: READ TOC 43: MSF byte 1 bit 1, format byte 2 bits 0–3, track/session
  byte 6, allocation length bytes 7–8. Formats 0, 1 and 2 shall be supported;
  others shall fail with `05/2400`. Responses shall be truncated to the
  allocation length.
- CDR-23: Addresses in MSF form shall be encoded as 00, M, S, F (binary, LBA
  + 150 frames).
- CDR-24: Format 0 without a cue sheet: for track 0 or 1, header (data length
  0012, first track 01, last track 01), track 1 descriptor (control 14, start
  LBA 0 or MSF 00:02:00) and lead-out AA descriptor (control 14, start =
  capacity); for track AA only the header (length 000A) and the lead-out
  descriptor; any other track shall fail with `05/2400`.
- CDR-25: Format 0 with a cue sheet: one 8-byte descriptor (00, control 10 for
  audio or 14 for data, track number, 00, start address = data start) for each
  track whose number is ≥ the requested track (0 = all), then the lead-out AA
  (control of the last track, address = lead-out LBA). Header: data length =
  2 + 8 × descriptors, first track number, last track number. A request
  matching no track (other than AA) shall fail with `05/2400`.
- CDR-26: Format 1 (session info): 12 bytes: data length 000A, first and last
  session 01, then 00, control, first track number, 00, start address of the
  first track. Without a cue sheet: control 14, track 01, LBA 0 or MSF
  00:02:00. With a cue sheet: control and track number of the first track
  and its data start, as LBA or MSF per the MSF bit.
- CDR-27: Format 2 (full TOC) with byte 6 > 1 shall fail with `05/2400`.
  Otherwise: header (data length, first session 01, last session 01), then
  11-byte descriptors: session 01, ADR/control, TNO 00, POINT, ATIME 00 00 00,
  00, PMIN/PSEC/PFRAME. Points in order: A0 (PMIN = first track, PSEC = 00
  disc type), A1 (PMIN = last track), A2 (P-time = lead-out), then one
  descriptor per track with P-time = its data start. Control is 14, or 10 for
  A0 when the first track is audio, for A1/A2 when the last track is audio,
  and for audio tracks. Without a cue sheet: one data track at 00:02:00,
  lead-out from capacity.
- CDR-28: READ TOC, READ DISC INFORMATION and READ TRACK INFORMATION shall
  not affect audio playback on any target.
- CDR-29: With the Apple quirk, format 0 with control byte (CDB byte 9) 80
  shall return format 2 in BCD: all P-times, the track-number POINT values
  and the track numbers in the PMIN of A0 and A1 are BCD-encoded, as in the
  Q sub-channel. Control byte 40 shall return format 1 (Matshita-style
  vendor flags).
- CDR-30: READ HEADER 44: returns 8 bytes, truncated to the allocation
  length (bytes 7–8): data mode (02 for a `MODE2/*` or `CDI/*` track, 01
  for the other data tracks; SCSI-2 Table 250), three 00, and the requested
  address (LBA bytes 2–5) in LBA or MSF (byte 1 bit 1) form. An LBA in an
  audio track shall fail with `08/6400` (CDR-12); an LBA at or beyond the
  lead-out with `05/2100`.
- CDR-31: READ DISC INFORMATION 51: 34 bytes, data length 0020, disc status
  0E (complete, last session complete, not erasable), first track 01, sessions
  01, first and last track in last session 01, disc type 00, all other bytes
  00. With a cue sheet, first track, first track in last session and last
  track shall come from the cue sheet. Allocation length bytes 7–8.
- CDR-32: READ TRACK INFORMATION 52: byte 1 bits 1–0 select the meaning of
  bytes 2–5: 00 LBA, 01 track number, 10 session number (MMC); 11 fails
  with `05/2400`. Session 1 selects the first track; any other session
  number fails with `05/2400`. 28 bytes: data length 001A, byte 2 track
  number, byte 3 session number 01, byte 4 00, byte 5 track mode 04 (00 for
  audio), byte 6 data mode 8F, byte 7 00, track start address, next writable
  address FFFFFFFF, free blocks 0, fixed packet size 0, track size. Without
  a cue sheet: track 1 of the whole disc; an LBA ≥ capacity fails with
  `05/2400`. With a cue sheet: the matching track (by number, or the track
  containing the LBA, an LBA before the first track matching the first
  track) with start = data start and size = distance to the next track's
  data start or to the lead-out; no match fails with `05/2400`.
  Allocation length bytes 7–8.
- CDR-33: GET CONFIGURATION 46: RT byte 1 bits 0–1 (values > 2 fail with
  `05/2400`), starting feature bytes 2–3, allocation length bytes 7–8.
  Header: 4-byte data length (total − 4), 2 reserved bytes, current profile
  0008 with a medium loaded, else 0000. Features (code, flags byte, additional
  length, data):
  - 0000 profile list, 03, 08: profile 0008 (current = loaded), profile 0002
    (not current).
  - 0001 core, 0B, 08: interface 00000001 (SCSI), 03 (DBE, INQ2), 3 × 00.
  - 0002 morphing, 07, 04: 02 (OCEvent), 3 × 00.
  - 0003 removable medium, 03, 04: 29 (tray loader, eject, lock), 3 × 00.
  - 0010 random readable, 00/01 (current = loaded), 08: block size 00000800,
    blocking 0001 when loaded else 0000, 00, 00.
  - 001D multi-read, 00/01, 00.
  - 001E CD read, 08/09, 04: 00, 3 × 00.
  - 0103 CD audio external play (audio-capable builds only), 04/05, 04: 03
    (SV, SCM), 00, 0100 volume levels.

  RT 0 returns every feature with code ≥ start; RT 1 the same but features
  0010, 001D, 001E and 0103 only when loaded; RT 2 only the feature equal to
  start.
- CDR-34: GET EVENT STATUS NOTIFICATION 4A (MMC): Polled (byte 1 bit 0)
  clear shall fail with `05/2400`. Notification class request byte 4,
  allocation length bytes 7–8; the response is truncated to the allocation
  length. Supported classes byte = 10 (media class only).
  - Media class (byte 4 bit 4) not requested: 4 bytes: event data length
    0002, byte 2 = 80 (NEA, no event available), byte 3 = 10.
  - Media class requested: 8 bytes: event data length 0006, byte 2 = 04
    (media class), byte 3 = 10, byte 4 = event code (02 new media, 03 media
    removal, 00 no change when no event is pending), byte 5 = media status
    (bit 1 media present when loaded, bit 0 tray open when ejected), bytes
    6–7 start and end slot 00. A reported event is cleared; when the drive
    is ejected with `ReinsertAfterEject=1` the tray shall then close
    (posting a new-media event).
- CDR-35: MECHANISM STATUS BD: 8 bytes: 00, 20 while audio is playing else 00,
  24-bit current audio LBA, 00 slots, slot table length 0000; allocation
  length bytes 8–9.
- CDR-36: SET CD SPEED BB shall return GOOD without effect.

### 9.4 Capacity, seeking and other commands on CD-ROM

- CDR-37: READ CAPACITY 25 shall report the last LBA as capacity − 1 (capacity
  per CDR-8/9) and the current block size (2048 by default, also for
  cue-sheet images with 2352-byte data). RelAdr (byte 1 bit 0) set, or PMI
  clear with a non-zero LBA, shall fail with `05/2400`. A capacity of 0 shall
  report last LBA 0 with a logged warning.
- CDR-38: SEEK(6)/(10) shall stop audio playback on this target and then
  behave as DSK-72 using the cue-aware capacity; on audio-capable builds with
  a cue sheet it shall set the audio position to the LBA for READ SUB-CHANNEL.
- CDR-39: REZERO UNIT 01 shall stop audio playback and return GOOD (AppleCD
  Audio Player uses it as stop).
- CDR-40: Writes shall fail per DSK-63. FORMAT UNIT shall fail with
  `05/2000` (INVALID COMMAND OPERATION CODE): SCSI-2 Table 238 does not list
  it for CD-ROM devices. VERIFY, PREVENT ALLOW and the other direct-access
  commands of section 4 apply unchanged.

### 9.5 CD audio

- CDR-41: Audio playback shall be available on builds with an audio output
  (the I2S DAC of the scsi-spork board, HW-42, and of Ultra/Ultra Wide;
  the Pico 2's loopback build, PLT-140) and only while
  `[SCSI] EnableCDAudio=1` (default: on for RP2350, off for RP2040).
  The v2 Desktop boards have no audio output: S/PDIF is not planned
  (PLT-140).
- CDR-42: When audio is unavailable, PLAY AUDIO(10) 45, PLAY AUDIO(12) A5,
  PLAY AUDIO MSF 47 (including zero length), PLAY AUDIO TRACK/INDEX 48 and
  PAUSE/RESUME 4B shall fail with `05/0000`.
- CDR-43: PLAY AUDIO(10): LBA bytes 2–5, length bytes 7–8. PLAY AUDIO(12):
  LBA bytes 2–5, length bytes 6–9. PLAY AUDIO MSF: start bytes 3–5, end bytes
  6–8, length = end − start; start FF:FF:FF means the current position. An LBA
  of FFFFFFFF in the LBA forms shall mean the current position. An MSF start
  before 00:02:00 plays from LBA 0; a start MSF behind the end MSF shall fail
  with `05/2400` (SCSI-2 14.2.4).
- CDR-44: A play request shall first stop playback on this target. Length 0
  shall only set the play position and return GOOD. A start at or beyond the
  lead-out shall fail with `05/2100`. A start inside a data track, including
  the single data track of an image without a cue sheet, shall fail with
  `08/6400` (SCSI-2 14.2.2: "not within an audio track … BLANK CHECK").
- CDR-45: Playback shall stream the 16-bit little-endian stereo 44.1 kHz
  samples of the audio tracks, continue across consecutive audio tracks until
  the requested length is played, produce silence for unstored pregaps, and
  return GOOD immediately (Immed behavior). Every audio output (I2S and
  S/PDIF) shall behave identically for all play commands: any length is
  played, on any target ID of the board, using the cue sheet track
  information of CDR-4.
- CDR-46: PLAY AUDIO TRACK/INDEX 48 (start track byte 4, start index byte 5,
  end track byte 7, end index byte 8) shall play from the start track's data
  start to the end of the end track; the end index is not evaluated. A start
  track that is not on the disc shall fail with `05/2400`, a start track
  that is a data track with `08/6400`. A start track behind the end track,
  or the same track with the start index behind the end index, shall fail
  with `05/2400` (SCSI-2 14.2.5). An end track beyond the last track plays
  to the lead-out.
- CDR-47: PAUSE/RESUME 4B: byte 8 bit 0 = resume. When playback is active on
  this target, pause shall output silence and resume shall continue; a
  pause while paused and a resume while playing return GOOD without effect
  (SCSI-2 14.2.1). With no play operation active, it fails with `05/2C00`
  (COMMAND SEQUENCE ERROR).
- CDR-48: STOP PLAY/SCAN 4E shall stop playback and return GOOD.
- CDR-49: Playback on a target shall stop on START STOP UNIT, eject, image
  switch, bus reset, READ CD, READ HEADER, SEEK and REZERO UNIT, and when the
  data runs out.
- CDR-50: Only one target plays at a time; starting playback on one target
  stops playback on any other.
- CDR-51: READ SUB-CHANNEL 42: MSF byte 1 bit 1, SubQ byte 2 bit 6, format
  byte 3, track number byte 6, allocation length bytes 7–8, response
  truncated to it. Formats 00 to 03 shall be supported (SCSI-2 14.2.10,
  Tables 252 to 259); 04 and above fail with `05/2400`. The header is 00,
  audio status, data length (0000 without SubQ). With SubQ:
  - 01 (current position), data length 000C: format code 01, ADR/control
    (10 audio / 14 data), track number, index (01 at or after data start,
    else 00), absolute address (LBA, or MSF +150), track relative address
    (signed LBA, or MSF of its magnitude).
  - 00 (sub-Q channel data), data length 002C: the format 01 block with
    format code 00, then byte 16 = 00 (MCVal clear) and 15 bytes 00, byte
    32 = 00 (TCVal clear) and 15 bytes 00: the images carry no media
    catalogue number and no ISRC.
  - 02 (media catalogue number), data length 0014: format code 02, three
    00, byte 8 = 00 (MCVal clear), 15 bytes 00.
  - 03 (track ISRC), data length 0014: format code 03, ADR/control and
    number of the track of byte 6, 00, byte 8 = 00 (TCVal clear), 15 bytes
    00. A track that is not on the disc fails with `05/2400`.
- CDR-52: Audio status shall be 11 playing, 12 paused, 13 completed, 14
  error, 15 no status; 13 and 14 shall be reported once and then become 15.
  The values 11 to 14 go only to the initiator that requested the last
  play operation; every other initiator sees 15 (SCSI-2 14.2.10.1).
  Builds without audio shall report 00.
- CDR-53: The current audio position shall be the LBA of the sample being
  played, accounting for file offsets, stored and unstored pregaps and
  multiple data files.
- CDR-54: Volume per target shall initialize to `CDAVolume` (0–255, default
  3F) on both ports and channel selection to port 0 = 01, port 1 = 02.
  `[SCSI] MaxVolume` (percent, default 100) shall scale the output.
- CDR-55: On every audio output, port 0 drives the left output and port 1
  the right. Each port outputs the disc channels its channel selection
  names (bit 0 the left disc channel, bit 1 the right; SCSI-2 14.3.3.1,
  Table 270): 01 the left channel, 02 the right, 03 the mean of both, 00
  silence. The result is scaled by the port's volume and by
  `MaxVolume`/100. Volume and channel selection are kept for every target
  ID of the board (0–15 on wide boards).

### 9.6 Vendor commands

- CDR-56: With the Apple quirk, D8 (12-byte CDB: LBA
  bytes 2–5, block count bytes 6–9, sub-sector type byte 10) shall return raw
  2352-byte audio sectors read at file offset (LBA − LBA at which the
  containing data file starts) × 2352. D9 shall do the same with start MSF in
  bytes 3–5 and end MSF in bytes 7–9. Sub-sector types other than 0 shall be
  accepted and logged.
- CDR-57: With the Apple quirk, CD (AppleCD Audio Player fast-forward/rewind)
  shall not be handled and shall end with `05/2000`.
- CDR-58: With `VendorExtensions` bit 0 set, D8
  (Plextor READ CD-DA, 12-byte CDB: LUN byte 1 bits 0–2, LBA bytes 2–5,
  count bytes 6–9, sub-code byte 10) shall return raw 2352-byte sectors of
  the addressed LBAs (the same LBA numbering as READ(10), LBA 0 = 00:02:00),
  read from file offset (LBA − file start LBA) × 2352. A non-zero LUN or
  sub-code shall fail with `05/2400`; an LBA range beyond the lead-out with
  `05/2100`. The vendor extension does not change READ CD (CDR-16…20).
- CDR-59: Opcodes D0–DA other than those of CDR-56 and CDR-58 shall have
  6-byte CDBs (TGT-64) and fail with `05/2000` (INVALID COMMAND OPERATION
  CODE).

### 9.7 Tray, media change and image switching

- CDR-60: START STOP UNIT 1B on a CD-ROM shall stop audio. With LoEj set,
  Start=1 shall close the tray and start the unit (GOOD without further
  effect when closed) and Start=0 shall eject the disc (GOOD without effect
  when already ejected; `05/5302` while removal is prevented, DSK-73a).
  Without LoEj, Start sets the unit started or stopped as DSK-79 states.
- CDR-61: Ejecting shall set the ejected state, queue media event 03, blink
  the LED per DSK-80 and mount the next image of the target's set.
- CDR-62: Closing the tray of an ejected drive shall clear the ejected state,
  queue media event 02 and post unit attention `06/2800` to every initiator
  as DSK-81 states.
- CDR-63: TEST UNIT READY on an ejected drive shall report `02/3A00` and, with
  `ReinsertAfterEject=1`, close the tray (DSK-82). Completing INQUIRY shall
  close it with `ReinsertCDOnInquiry=1` (DSK-83).
- CDR-64: Switching to a newly selected image shall mount it,
  present the drive as ejected with `ReinsertAfterEject` forced on and media
  event 02 queued, so that the next TEST UNIT READY reports `02/3A00` once and
  the following commands see the new disc (needed by MSCDEX and SHSUCDX to
  detect the change).
- CDR-65: `StartEjected=1` shall start a CD-ROM with the tray open and keep it
  open against automatic reinsertion, INQUIRY reinsertion and bus-reset
  reinsertion until an image is selected or an eject
  button press or START STOP UNIT load or eject request occurs; any of
  these clears the `StartEjected` state and is then carried out.
- CDR-66: A bus reset or BUS DEVICE RESET message shall stop all audio
  and, for each CD-ROM not in `StartEjected` state: when the target has
  multiple images and is not on the first, mount the first image; otherwise
  close an ejected tray. The first image is the one that sorts first in
  the order of CFG-092 among the images of the set, or the first
  non-empty entry of an image list (CFG-095). An ABORT message ends only the issuing initiator's
  command and leaves audio, tray and image as they are (SCSI-2 6.6.1:
  "Previously established conditions … shall not be changed").
- CDR-67: Eject buttons shall act on CD-ROMs per DSK-84 using CDR-61/62.

### 9.8 CD-ROM mode pages

- CDR-68: For CD-ROM, the mode header medium type shall follow SCSI-2
  Table 264: 01 (data only) for an image without a cue sheet or with data
  tracks only, 02 (audio only) for a cue sheet with audio tracks only, 03
  (data and audio combined) for a cue sheet with both, 00 with no disc
  mounted. The block descriptor density shall be 01. With the Apple quirk
  both shall be 00. The device-specific parameter shall be 00. Pages 03,
  04 and 0C shall not be returned.
- CDR-69: Page 0D (CD parameters), length 06: 00, 0D (inactivity timer), 003C
  seconds per minute, 004B frames per second.
- CDR-70: Page 0E (audio control), audio-capable builds only, length 0E: byte 2
  = 04 (Immed), bytes 3–7 00, port 0 channel selection and volume, port 1
  channel selection and volume, ports 2 and 3 = 00 00. Page control 1: port 0/1
  bytes FF, rest 00. Page controls 2 and 3: channel 01/02, volume 3F.
- CDR-71: MODE SELECT page 0E shall require page length 0E (else `05/2600`)
  and set channel selection and volume of ports 0 and 1. On builds without
  audio, or for non-CD targets, page 0E shall fail with `05/2600`.
- CDR-72: Page 2A (capabilities), length 0E: 00, 00, byte 4 = 01 (audio play)
  on audio builds else 00, byte 5 = 03 (CD-DA, accurate stream), byte 6 = 28
  (tray, eject) OR 01 (lock supported) OR 02 while removal is prevented
  (lock state, DSK-73a), byte 7 = 03 (separate volume and mute) on audio builds
  else 00, max speed 0562 (1378 kB/s), volume levels 0100 on audio builds else
  0000, buffer size 0040 (64 KiB), current speed 0562.
