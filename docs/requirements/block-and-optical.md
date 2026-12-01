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
- "Apple quirk" means the system-wide `Quirks` value 1 (see DSK-3).
- Generic target behavior (bus phases, REQUEST SENSE formats, unit attention
  delivery, reservations, INQUIRY EVPD pages) is specified in
  `target-core.md`; this document refers to it where block devices depend on it.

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
- DSK-3: The system-wide `Quirks` value shall default to 1 (Apple) when no
  system preset or `Quirks` key overrides it.
- DSK-4: When no vendor, product, version or serial string is configured, the
  defaults per device type shall be (vendor / product / revision / serial;
  "rev" is the board's platform revision string; empty serial means DSK-6):

  | Type | Apple quirk active | Otherwise |
  |---|---|---|
  | Fixed | `QUANTUM` / `BlueSCSI Pico` (`BlueSCSI Ultra` on Ultra, `BlueSCSI UltraW` on Ultra Wide) / rev / `1.0` | `BLUESCSI` / `HARDDRIVE` / rev / — |
  | Removable | `IOMEGA` / `BETA230` / rev / `2.02` | `BLUESCSI` / `REMOVABLE` / rev / — |
  | CD-ROM | `BlueSCSI` / `CD-ROM CDU-55S` / `1.9a` / — | `BLUESCSI` / `CDROM` / rev / — |
  | Floppy | `IOMEGA` / `Io20S         *F` (nine spaces) / `PP33` / — | `BLUESCSI` / `FLOPPY` / rev / — |
  | Magneto-optical | `MOST` / `RMD-5200` / rev / `1.0` | `BLUESCSI` / `MO_DRIVE` / rev / — |
  | Zip 100 | `IOMEGA` / `ZIP 100` / `D.13` / — | same |

- DSK-5: `Vendor`, `Product`, `Version` and `Serial` keys in `[SCSI]` shall
  replace the per-type default of the respective field for all targets; the
  same keys in `[SCSIn]` shall override per target. Strings longer than the
  field (8, 16, 4, 16 bytes) shall be truncated.
- DSK-6: When the resulting serial is empty, it shall be the SD card's CID
  product serial number as eight upper-case hex digits.
- DSK-7: Vendor, product and revision shall be padded with spaces and
  left-aligned; with `RightAlignStrings=1` they shall be right-aligned with
  surrounding spaces trimmed. The serial shall always be right-aligned. Bytes
  outside 20–7E shall be replaced by spaces.
- DSK-8: With `NameFromImage=1`, the vendor field shall be set to the first 8
  characters of the image file name (without directory and extension) and the
  first 8 bytes of the product field to the next 8 characters.
- DSK-9: The system preset `PC-9801-55` shall default the vendor to `NECBLUE`.
  The device preset `Device=ST32430N` shall set type fixed, vendor `SEAGATE`,
  product `ST32430N`, and a raw SD sector range 0–4397055.
- DSK-10: The standard INQUIRY response for all block and optical types shall
  append, after the 36 standard bytes, the ASCII string
  `<platform name>v<firmware version>` followed by one byte holding the
  Toolbox API version (0), and the additional length shall cover these bytes.
- DSK-11: For Zip 100 the INQUIRY response shall instead append 86 Iomega
  vendor bytes: `08/20/96` at offset 36, zeros through offset 95, and
  `(c) Copyright IOMEGA 1995 ` at offset 96; additional length shall be 75 and
  byte 7 shall be 00 (no sync, no linked commands).

## 2. Image discovery and naming

- DSK-12: At startup the firmware shall scan the directory given by `[SCSI]
  Dir` (default `/`) and then `Dir1` … `Dir9` when present, non-recursively.
- DSK-13: A file or folder shall be an image candidate when its name starts
  (case-insensitively) with one of these prefixes: `HD` fixed, `CD` CD-ROM,
  `FD` floppy, `MO` magneto-optical, `RE` removable, `ZP` Zip 100, plus the
  tape (`TP`), printer (`PR`) and network (`NE`, `AM`) prefixes specified
  elsewhere.
- DSK-14: The character at name position 3 (index 2) shall be the SCSI ID:
  `0`–`9`, or `A`–`F`/`a`–`f` for IDs 10–15 on wide boards. An ID outside the
  board's range or an invalid character shall assign IDs from a counter
  starting at 0 for each such file.
- DSK-15: The character at position 4 is a LUN digit; only LUN 0 is supported
  and any other value shall be treated as LUN 0.
- DSK-16: A block size shall be taken from the decimal number following the
  first `_` in the file name when it lies in 8–65536 (e.g. `HD10_512.hda`,
  `CD3_2048.iso`); otherwise the per-target `BlockSize` key applies, and when
  that is 0 the default shall be 2048 for CD-ROM and 512 for everything else.
- DSK-17: A file shall be ignored when its name does not start with a letter or
  digit, when it is hidden, or when its extension (case-insensitive) is one of
  `.rom_loaded .cue .txt .rtf .md .nfo .pdf .doc .ini .mid .midi .aiff .mp3
  .m4a .ori`, or an archive/media extension `.tar .tgz .gz .bz2 .tbz2 .xz .zst
  .z .zip .zipx .rar .lzh .lha .lzo .lz4 .arj .dmg .hqx .cpt .7z .s7z .wav
  .mar` (the latter logged as "compressed file ignored").
- DSK-18: A folder shall be an image candidate only when it contains a `.cue`
  file (multi-file CD-ROM, CDR-60) or matches the tape or printer folder
  conventions.
- DSK-19: When a SCSI ID is already in use by an earlier image (including
  images configured by `IMGn` or image directories, DSK-27), later files for
  that ID shall be ignored with a log message.
- DSK-20: The per-target `Type` key shall override the type derived from the
  prefix.
- DSK-21: An image file of size 0 shall be rejected for block and optical
  types. An image shall be usable when the file opens; the capacity is the
  file size divided by the block size, rounded down (trailing partial blocks
  are inaccessible).
- DSK-22: A file whose name starts with `create` (case-insensitive) shall
  create a new image: syntax `create[sep]<size>[unit][sep]<name>`, separators
  space, `-` or `_`; units `k`, `m`, `g` (optionally followed by `i` and/or
  `b`), base 1024, no unit meaning MiB. A trailing `.txt` shall be removed
  from the target name and `.bin` appended when the name has no extension.
  The image shall be created zero-filled (preallocated contiguously when
  possible), the command file deleted, and the new image used in its place.
  Creation shall be skipped when the target exists or the name is 5
  characters or shorter.
- DSK-23: A file named `CLEAR_ROM` shall erase the ROM drive header (DSK-45)
  and be deleted.
- DSK-24: When no image at all is configured (and initiator mode is off), the
  whole SD card shall be presented as a fixed disk on ID 1 with 512-byte
  blocks (raw fallback). On Ultra Wide SCA boards the SCA-selected ID shall be
  used instead.
- DSK-25: `[SCSI] UseFATAllocSize=1` shall make a contiguous image report its
  FAT cluster-allocated size instead of the file size.
- DSK-26: At every boot, each `<name>.ori` file in the root directory shall be
  copied over `<name>` (created or recreated when missing or of different
  size), restoring kiosk installations to a pristine state before images are
  opened.

### 2.1 Per-target image lists and directories

- DSK-27: Keys `IMG0` … `IMG9` in `[SCSIn]` shall list image paths for that
  target (absolute or relative to the root, including `RAW:` paths, DSK-40).
  The first non-empty entry starting at `IMG0` shall be mounted at startup;
  the device type comes from the `Type` key (fixed disk when absent).
- DSK-28: `ImgDir=<path>` in `[SCSIn]` shall make the target use the files in
  that directory as its image set. Without `ImgDir`, the existence of a root
  directory named `HD<id>`, `CD<id>`, `RE<id>`, `MO<id>`, `TP<id>`, `FD<id>`
  or `ZP<id>` (ID per DSK-14) shall do the same and set the device type; when
  several exist, the first in that order wins.
- DSK-29: In an image directory, candidates shall be non-hidden files passing
  DSK-17, plus subfolders that contain a `.cue` file. For a CD-ROM directory
  that contains any `.cue` file, `.bin` files shall be skipped and `.cue`
  files shall be candidates.
- DSK-30: Images in a directory shall be ordered by case-insensitive name; the
  initial image is the first. When `Img0` is set in `[SCSIn]` together with an
  image directory, that entry shall be used.
- DSK-31: For root-level images whose name carries a valid ID (prefix
  matching), the image set for media switching shall be all valid root files
  whose first three characters match the mounted image's first three
  characters case-insensitively (e.g. `CD3-a.iso`, `cd3_b.bin`).
- DSK-32: The next image (on eject, DSK-80) shall be, in directory and prefix
  mode, the name sorting directly after the current one, wrapping to the
  first; in `IMGn` mode, the next non-empty `IMGn` key, wrapping to `IMG0`
  after the first empty key.
- DSK-33: An empty image directory shall disable directory mode for the target
  with a log message.

### 2.2 Image formats

- DSK-34: A raw image (any accepted extension, e.g. `.hda`, `.img`, `.iso`,
  `.bin`) shall map LBA n to byte offset n × block size.
- DSK-35: A file with the `.vhd` extension shall be accepted only on a fixed
  disk with 512-byte blocks; otherwise it shall be rejected (not mounted).
- DSK-36: A VHD shall be validated from its 512-byte footer at the end of the
  file: cookie `conectix` at 0, format version 00010000 at offset 12
  (big-endian), checksum at offset 64 equal to the one's complement of the
  byte sum of the footer with the checksum field zeroed, disk type (offset 60)
  2 (fixed). Disk types 3 (dynamic) and 4 (differencing), any other type, a
  current size (offset 48, 64-bit) of 0 or above 4 TiB, a file shorter than
  512 bytes, or any other check failure shall reject the image with a logged
  reason.
- DSK-37: A valid VHD shall expose the current size from the footer as the
  disk data starting at file offset 0.
- DSK-38: When neither `SectorsPerTrack` nor `HeadsPerCylinder` is configured,
  a VHD's footer geometry (heads at offset 58, sectors per track at offset 59)
  shall be used when both are non-zero.
- DSK-39: A VHD's serial number shall be the first 8 bytes of its UUID (offset
  68) as 16 lower-case hex characters, overriding any configured serial.
- DSK-40: An image path of the form `RAW:<first>:<last>` (numbers in decimal
  or `0x` hex) shall map the image to SD card sectors first…last inclusive,
  clamped to the card's sector count. The block size must be a multiple of
  512, otherwise the image is rejected.
- DSK-41: In hardware-configured direct mode (DIP switches), the target shall
  use `RAW:` with the target's `SectorSDBegin`/`SectorSDEnd`, or the whole card
  when both are 0.
- DSK-42: A file with the FAT read-only attribute shall be mounted read-only
  (DSK-63).
- DSK-43: Image access shall work for fragmented and contiguous files alike;
  unaligned (non-512-multiple) offsets, e.g. from 256-byte blocks, shall be
  handled correctly.

### 2.3 ROM drive

- DSK-44: On boards with a ROM drive, an image file with extension `.rom`
  and a valid prefix shall be programmed into microcontroller flash with its
  ID, block size and type, then renamed to `<name>_loaded`. Images larger than
  the available flash (flash size minus 352 KiB firmware area minus one 4 KiB
  header page) shall be refused.
- DSK-45: After the SD scan, a programmed ROM drive shall be activated as a
  read-only image unless `[SCSI] DisableROMDrive=1`, or its ID is already in
  use. `[SCSI] ROMDriveSCSIID=<0-7>` shall override the stored ID.
- DSK-46: The ROM drive shall be available without an SD card inserted.

### 2.4 Mac image checks

- DSK-47: With the Apple quirk and unless `DisableMacSanityCheck=1`, a fixed
  disk image shall be checked and warnings logged when it is a bare HFS volume
  (`BD` at byte offset 1024) or contains the LIDO driver (`CMS_` at offset 24
  of the driver block named by the partition map's block 0). A warning shall
  also be logged when ID 7 is used. Mounting shall proceed regardless.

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
  | 2880 | 512 | 80 | 2 | 18 | 500 | 1E |
  | 5760 | 512 | 80 | 2 | 36 | 1000 | 1E |
  | 1232 | 1024 | 77 | 2 | 8 | 500 | 1E |

  Unmatched sizes shall log a warning and use DSK-49, rate 500 kbit/s and
  medium type 02 (more than one head) or 01. Configured
  `SectorsPerTrack`/`HeadsPerCylinder` take precedence over the table. (This
  is the behavior of the `floppy-geometry` development branch; see Q-1.)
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
- DSK-54: WRITE(6) 0A, WRITE(10) 2A, WRITE(12) AA and WRITE(16) 8A shall
  write blocks to the image, with the same length rules.
- DSK-55: A 16-byte command with an LBA above FFFFFFFF shall fail with
  `05/2100`.
- DSK-56: A transfer with LBA + length beyond the capacity shall fail with
  `05/2100` (LOGICAL BLOCK ADDRESS OUT OF RANGE) before any data phase.
- DSK-57: A transfer length of 0 in the 10/12/16-byte forms shall complete with
  GOOD and no data.
- DSK-58: An SD read failure shall end the command with `03/1100`, a write
  failure with `03/0C02`, an image positioning failure with `03/0200`.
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
  (MISCOMPARE DURING VERIFY OPERATION).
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

- DSK-71: FORMAT UNIT 04 shall not modify the image. With FmtData (byte 1 bit
  4) set, the firmware shall receive the 4-byte parameter list header, then —
  if IP (header byte 1 bit 3) is set — the 4-byte initialization pattern
  header, then discard as many bytes as the defect list length (header bytes
  2–3) plus pattern length (pattern header bytes 2–3) specify, and return
  GOOD.
- DSK-72: SEEK(6) 0B and SEEK(10) 2B shall fail with `05/2100` when the LBA is
  ≥ capacity, else return GOOD after about 10 ms for floppies and SCSI-1
  hosts and about 10 µs otherwise.
- DSK-73: REZERO UNIT 01, PRE-FETCH 34, SYNCHRONIZE CACHE 35, LOCK UNLOCK CACHE
  36 and PREVENT ALLOW MEDIUM REMOVAL 1E shall return GOOD without effect.
- DSK-74: READ DEFECT DATA 37 shall return a 4-byte header: 00, CDB byte 2
  echoed, defect list length 0000, truncated to the allocation length (bytes
  7–8).
- DSK-75: TEST UNIT READY 00 shall report, in this order: `02/0402` when the
  unit was stopped by START STOP UNIT or no image is open; `02/3A00` when the
  medium is ejected (and then perform the automatic reinsertion of DSK-82);
  GOOD otherwise.
- DSK-76: An unsupported opcode shall be answered with the TEST UNIT READY
  result when that is not GOOD, otherwise with `05/2000`. READ LONG, WRITE
  LONG, WRITE SAME and REASSIGN BLOCKS are not implemented and follow this
  rule.
- DSK-77: On a magneto-optical device, ERASE(10) 2C and ERASE(12) AC shall
  return GOOD without effect.
- DSK-78: RECEIVE DIAGNOSTIC RESULTS 1C after SEND DIAGNOSTIC 1D shall support
  page 00 (supported pages: 00, 40) and page 40 (translate address): the
  supplied address (format 0 LBA, 4 physical byte: 3-byte cylinder, head,
  4-byte bytes from index; 5 physical sector: 3-byte cylinder, head, 4-byte
  sector) shall be translated into the requested format using the current
  geometry and block size, returning 14 bytes truncated to the allocation
  length. Other pages shall fail with `05/2400`.

## 5. Removable media, eject and media change

- DSK-79: START STOP UNIT 1B on a fixed disk without LoEj (byte 4 bit 1) shall
  set the unit started (Start=1) or stopped (Start=0, DSK-75). On a fixed disk
  with LoEj, or on any removable disk, Zip, floppy or magneto-optical device
  (regardless of LoEj), Start=1 shall close the tray and Start=0 shall toggle:
  eject a loaded medium, or close an ejected one. The Immed bit shall be
  ignored. CD-ROM: CDR-60.
- DSK-80: Ejecting shall mark the medium ejected, blink the status LED
  `EjectBlinkTimes` times (default 20) with period `EjectBlinkPeriod` ms
  (default 50), and immediately mount the next image of the target's image set
  (DSK-32), if any, so that the next close presents it.
- DSK-81: Closing the tray of an ejected medium shall clear the ejected state
  and, when `EnableUnitAttention=1`, post unit attention `06/2800`
  (NOT READY TO READY CHANGE, MEDIUM MAY HAVE CHANGED).
- DSK-82: With `ReinsertAfterEject=1` (default), after TEST UNIT READY has
  reported `02/3A00` once, the tray shall close automatically so that the next
  command sees the new medium.
- DSK-83: With `ReinsertCDOnInquiry=1` (default), completing an INQUIRY shall
  close the tray of an ejected device of any type.
- DSK-84: Up to two eject buttons (bit mask 1 and 2) shall be supported.
  `EjectButton=<mask>` per target assigns buttons; a press (rising edge)
  shall toggle eject on every removable-type target whose mask contains that
  button (fixed disks ignore it). Presses during a command shall be deferred
  until the bus is idle.
- DSK-85: On boards with a physical eject button and no `EjectButton` set
  anywhere, buttons 1 and 2 shall be assigned automatically to the first two
  removable-type targets in ID order.
- DSK-86: Removable disk, Zip, floppy and magneto-optical devices report media
  state only through TEST UNIT READY; reads and writes are not refused while
  ejected (Q-8).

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
  after the page header zero except where stated. Page controls 2 (default)
  and 3 (saved) shall return current values except where stated.
- DSK-91: All-pages responses shall list pages in this order: 01, 02, 03, 04,
  05, 07, 08, 0A, 0C, 0D, 0E, 2F, 2A, 30, 31, 00, each only when applicable.
  Page 38 shall be returned only when requested explicitly.
- DSK-92: Pages for "SCSI-2 hosts" below shall be included only when the
  initiator selected with ATN and `EnableSCSI2=1`; other hosts are "SCSI-1
  hosts".

  | Page | Applies to | Length | Content |
  |---|---|---|---|
  | 01 R/W error recovery | all | 0A (SCSI-2) / 06 (SCSI-1) | byte 2 = 26 (TB, PER, DTE), rest 00; SCSI-1 form ends with FF |
  | 02 Disconnect-reconnect | all except PC-9801-55 | 0E / 0A | bus inactivity limit 000A, rest 00 |
  | 03 Format device | all except CD-ROM | 16 | page byte 0 = 83 (PS); sectors per track (bytes 10–11); data bytes per sector = block size (12–13); interleave 0001; byte 20 = C0 (SSEC, HSEC). PC-9801-55: tracks per zone = heads, interleave 0000. Changeable: bytes 12–13 FFFF |
  | 04 Rigid disk geometry | all except CD-ROM | 16 (SCSI-2) / 12 (SCSI-1) | cylinders (3 bytes), heads, write-precomp and reduced-current start = cylinders, step rate 0001, rotation rate 5400 (SCSI-2 only), rest 00 |
  | 05 Flexible disk | floppy | 1E | transfer rate (kbit/s), heads, sectors per track, bytes per sector, cylinders, write-precomp and reduced-current = cylinders, rest 00 (DSK-50) |
  | 07 Verify error recovery | SCSI-2 hosts | 0A | byte 3 = 01 (retry count), rest 00 |
  | 08 Caching | SCSI-2 hosts | 0A | byte 2 = 01 (RCD), rest 00 |
  | 0A Control | SCSI-2 hosts | 06 | byte 3 = 01 (tagged queuing disabled), rest 00 |
  | 0C Notch | SCSI-2 hosts, not CD-ROM | 16 | all 00 |
  | 2F Iomega | Zip 100 | 04 | 5C 0F FF 0F |
  | 30 Apple | Apple quirk, all types | 16 | ASCII `APPLE COMPUTER, INC` + 3 spaces |
  | 31 BlueSCSI | Toolbox enabled (not in all-pages under PC-9801-55) | 2A | ASCII `BlueSCSI is the BEST STOLEN FROM BLUESCSI` + 00 |
  | 38 CCS caching | explicit request only | 0E | all 00 |
  | 00 Operating | all except PC-9801-55 | 02 | byte 2 = 80 when `EnableUnitAttention=1`, else 90; byte 3 = peripheral device type |

- DSK-93: MODE SELECT(6) 15 / (10) 55 with a parameter list length of 0 shall
  return GOOD without a data phase. Otherwise the list shall be received and
  parsed: a list shorter than the header (4 / 8 bytes), a block descriptor
  length exceeding the list, or a page header or page extending past the list
  shall fail with `05/1A00`.
- DSK-94: A block descriptor of at least 8 bytes shall set the block size from
  its bytes 5–7; values outside 64–8192 shall fail with `05/2600`.
- DSK-95: Page 03 with length other than 16 or a bytes-per-sector value
  outside 64–8192 shall fail with `05/2600`; otherwise it sets the block size.
  Page 0E is handled per CDR-71. A page code 00 shall end parsing with GOOD.
  All other pages shall be accepted and ignored. Saving (SP) has no persistent
  effect; changed block sizes last until the next re-initialization.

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
- DSK-98: OMTI-5204 commands C0 (define flexible disk format) shall return
  GOOD and C2 (assign disk parameters) shall receive and discard 10 bytes.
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

## 9. CD-ROM

### 9.1 Images

- CDR-1: A CD-ROM image without a cue sheet (e.g. `.iso`) shall be a single
  data track 1 of 2048-byte Mode 1 sectors (or the configured block size).
- CDR-2: For an image `<base>.bin`, a cue sheet `<base>.cue` in the same
  directory shall be used when present and valid; otherwise the `.bin` shall be
  used as a plain image.
- CDR-3: A folder containing a `.cue` file (or a `.cue` selected from a CD
  image directory, DSK-29) shall be a CD whose cue sheet may reference several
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
- CDR-7: Cue sheets up to at least 4 KiB shall be supported (Q-15).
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
  offset 24 (Form 1). Reads from audio or other track types shall fail with
  `05/6400` (ILLEGAL MODE FOR THIS TRACK).
- CDR-13: A read crossing a track boundary or the end of a data file shall
  continue in the next track/file, each part with its own sector format.
- CDR-14: A read beyond the end of the last data file shall fail with
  `05/2100`. Read failures shall end with `03/1106` (CIRC UNRECOVERED ERROR).
- CDR-15: Reads from the unstored pregap of a track shall return data
  (content unspecified) without error (Q-11).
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
  and its data start as LBA (Q-12).
- CDR-27: Format 2 (full TOC) with byte 6 > 1 shall fail with `05/2400`.
  Otherwise: header (data length, first session 01, last session 01), then
  11-byte descriptors: session 01, ADR/control, TNO 00, POINT, ATIME 00 00 00,
  00, PMIN/PSEC/PFRAME. Points in order: A0 (PMIN = first track, PSEC = 00
  disc type), A1 (PMIN = last track), A2 (P-time = lead-out), then one
  descriptor per track with P-time = its data start. Control is 14, or 10 for
  A0 when the first track is audio, for A1/A2 when the last track is audio,
  and for audio tracks. Without a cue sheet: one data track at 00:02:00,
  lead-out from capacity.
- CDR-28: READ TOC with a cue sheet shall stop audio playback (Q-13).
- CDR-29: With the Apple quirk, format 0 with control byte (CDB byte 9) 80
  shall return format 2 with all P-times in BCD, and control byte 40 shall
  return format 1 (Matshita-style vendor flags).
- CDR-30: READ HEADER 44: returns 8 bytes: mode (00 for an audio track, 01
  otherwise), three 00, and the requested address (LBA bytes 2–5) in LBA or
  MSF (byte 1 bit 1) form.
- CDR-31: READ DISC INFORMATION 51: 34 bytes, data length 0020, disc status
  0E (complete, last session complete, not erasable), first track 01, sessions
  01, first and last track in last session 01, disc type 00, all other bytes
  00. With a cue sheet, first track, first track in last session and last
  track shall come from the cue sheet. Allocation length bytes 7–8.
- CDR-32: READ TRACK INFORMATION 52: byte 1 bit 0 selects track number (1) or
  LBA (0) addressing of bytes 2–5. 28 bytes: data length 001A, track number
  01, session 01, 00, track mode 04 (00 for audio), data mode 8F, 00, track
  start address, next writable address FFFFFFFF, free blocks 0, fixed packet
  size 0, track size. Without a cue sheet: track 1 of the whole disc; an LBA ≥
  capacity fails with `05/2400`. With a cue sheet: the matching track (by
  number, or the track containing the LBA, an LBA before the first track
  matching the first track) with start = data start and size = distance to the
  next track's data start or to the lead-out; no match fails with `05/2400`
  (Q-14).
- CDR-33: GET CONFIGURATION 46: RT byte 1 bits 0–1 (values > 2 fail with
  `05/2400`), starting feature bytes 2–3, allocation length bytes 7–8.
  Header: 4-byte data length (total − 4), 2 reserved bytes, current profile
  0008 with a medium loaded, else 0000. Features (code, flags byte, additional
  length, data):
  - 0000 profile list, 03, 08: profile 0008 (current = loaded), profile 0002
    (not current).
  - 0001 core, 0B, 08: interface 00000001 (SCSI), 03 (DBE, INQ2), 3 × 00.
  - 0002 morphing, 07, 04: 02 (OCEvent), 3 × 00.
  - 0003 removable medium, 03, 04: 28 (tray loader, eject), 3 × 00.
  - 0010 random readable, 00/01 (current = loaded), 08: block size 00000800,
    blocking 0001 when loaded else 0000, 00, 00.
  - 001D multi-read, 00/01, 00.
  - 001E CD read, 08/09, 04: 00, 3 × 00.
  - 0103 CD audio external play (audio-capable builds only), 04/05, 04: 03
    (SV, SCM), 00, 0100 volume levels.

  RT 0 returns every feature with code ≥ start; RT 1 the same but features
  0010, 001D, 001E and 0103 only when loaded; RT 2 only the feature equal to
  start.
- CDR-34: GET EVENT STATUS NOTIFICATION 4A with Polled (byte 1 bit 0) clear
  shall fail with `05/2400`. With a pending media event: 8 bytes: length 0006,
  class 04 (media), supported classes 04, event code (02 new media, 03 media
  removal), media status 01, start slot 00, end slot 00; the event is then
  cleared, and when the drive is ejected with `ReinsertAfterEject=1` the tray
  shall close (posting a new-media event). Without a pending event: 4 bytes:
  length 0002, 00, supported classes 04 (Q-16).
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
- CDR-40: Writes shall fail per DSK-63. FORMAT UNIT, VERIFY, PREVENT ALLOW and
  the other direct-access commands of section 4 apply unchanged.

### 9.5 CD audio

- CDR-41: Audio playback shall be available on builds with an audio output
  (I2S DAC on Ultra/Ultra Wide, S/PDIF on audio Pico builds) and only while
  `[SCSI] EnableCDAudio=1` (default: on for RP2350 and S/PDIF builds, off for
  other RP2040 builds).
- CDR-42: When audio is unavailable, PLAY AUDIO(10) 45, PLAY AUDIO(12) A5,
  PLAY AUDIO MSF 47 (including zero length), PLAY AUDIO TRACK/INDEX 48 and
  PAUSE/RESUME 4B shall fail with `05/0000`.
- CDR-43: PLAY AUDIO(10): LBA bytes 2–5, length bytes 7–8. PLAY AUDIO(12):
  LBA bytes 2–5, length bytes 6–9. PLAY AUDIO MSF: start bytes 3–5, end bytes
  6–8, length = end − start; start FF:FF:FF means the current position. An LBA
  of FFFFFFFF in the LBA forms shall mean the current position.
- CDR-44: A play request shall first stop playback on this target. Length 0
  shall only set the play position and return GOOD. A start inside a non-audio
  track, an image without a cue sheet, or a range the output cannot play shall
  fail with `05/6400`.
- CDR-45: Playback shall stream the 16-bit little-endian stereo 44.1 kHz
  samples of the audio tracks, continue across consecutive audio tracks until
  the requested length is played, produce silence for unstored pregaps, and
  return GOOD immediately (Immed behavior).
- CDR-46: PLAY AUDIO TRACK/INDEX 48 (start track byte 4, start index byte 5,
  end track byte 7, end index byte 8) shall play from the start track's data
  start to the end of the end track on I2S builds; indices are ignored. On
  other audio builds it shall fail with `05/0000`.
- CDR-47: PAUSE/RESUME 4B: byte 8 bit 0 = resume. When playback is active on
  this target, pause shall output silence and resume shall continue; otherwise
  `05/2C00` (COMMAND SEQUENCE ERROR).
- CDR-48: STOP PLAY/SCAN 4E shall stop playback and return GOOD.
- CDR-49: Playback on a target shall stop on START STOP UNIT, eject, image
  switch, bus reset, READ CD, READ HEADER, SEEK and REZERO UNIT, and when the
  data runs out.
- CDR-50: Only one target plays at a time; starting playback on one target
  stops playback on any other.
- CDR-51: READ SUB-CHANNEL 42: MSF byte 1 bit 1, SubQ byte 2 bit 6, format
  byte 3, allocation length bytes 7–8. Formats 01 (current position) and 00
  (treated as 01) shall be supported; others fail with `05/2400`. Response:
  00, audio status, data length (000C with SubQ, else 0000), and with SubQ:
  format code, ADR/control (10 audio / 14 data), track number, index (01 at or
  after data start, else 00), absolute address (LBA, or MSF +150), track
  relative address (signed LBA, or MSF of its magnitude).
- CDR-52: Audio status shall be 11 playing, 12 paused, 13 completed, 14
  error, 15 no status; 13 and 14 shall be reported once and then become 15.
  Builds without audio shall report 00.
- CDR-53: The current audio position shall be the LBA of the sample being
  played, accounting for file offsets, stored and unstored pregaps and
  multiple data files.
- CDR-54: Volume per target shall initialize to `CDAVolume` (0–255, default
  3F) on both ports and channel selection to port 0 = 01, port 1 = 02.
  `[SCSI] MaxVolume` (percent, default 100) shall scale the output.
- CDR-55: With the I2S output, the left channel shall be scaled by the port 0
  volume and the right by the port 1 volume, each × `MaxVolume`/100; a port
  whose channel selection lacks its own bit (port 0: 01, port 1: 02) shall be
  muted. With S/PDIF, both channels shall use the average of the two port
  volumes divided by 4, with the same muting (Q-18).

### 9.6 Vendor commands

- CDR-56: With the Apple quirk and the Toolbox disabled, D8 (12-byte CDB: LBA
  bytes 2–5, block count bytes 6–9, sub-sector type byte 10) shall return raw
  2352-byte audio sectors read at file offset (LBA − LBA at which the
  containing data file starts) × 2352. D9 shall do the same with start MSF in
  bytes 3–5 and end MSF in bytes 7–9. Sub-sector types other than 0 shall be
  accepted and logged.
- CDR-57: With the Apple quirk, CD (AppleCD Audio Player fast-forward/rewind)
  shall not be handled and shall end with `05/2000`.
- CDR-58: With `VendorExtensions` bit 0 set and the Toolbox disabled, D8
  (Plextor raw read, 12-byte CDB: LUN byte 1 bits 0–2, LBA bytes 2–5, count
  bytes 6–9, sub-code byte 10) shall return raw 2352-byte sectors from file
  offset (LBA − 2 − file start LBA) × 2352. A non-zero LUN or sub-code shall
  fail with `05/2400`, an LBA below 2 with `05/2100` (Q-19).
- CDR-59: With the Toolbox enabled (default), D0–DA shall be Toolbox commands
  with 10-byte CDBs and shall take precedence over CDR-56/58.

### 9.7 Tray, media change and image switching

- CDR-60: START STOP UNIT 1B on a CD-ROM shall stop audio. With LoEj set,
  Start=1 shall close the tray and Start=0 shall eject a loaded disc or close
  an ejected tray. Without LoEj it shall return GOOD without effect.
- CDR-61: Ejecting shall set the ejected state, queue media event 03, blink
  the LED per DSK-80 and mount the next image of the target's set.
- CDR-62: Closing the tray of an ejected drive shall clear the ejected state,
  queue media event 02 and post unit attention `06/2800` when
  `EnableUnitAttention=1`.
- CDR-63: TEST UNIT READY on an ejected drive shall report `02/3A00` and, with
  `ReinsertAfterEject=1`, close the tray (DSK-82). Completing INQUIRY shall
  close it with `ReinsertCDOnInquiry=1` (DSK-83).
- CDR-64: Switching to a host- or Toolbox-selected image shall mount it,
  present the drive as ejected with `ReinsertAfterEject` forced on and media
  event 02 queued, so that the next TEST UNIT READY reports `02/3A00` once and
  the following commands see the new disc (needed by MSCDEX and SHSUCDX to
  detect the change).
- CDR-65: `StartEjected=1` shall start a CD-ROM with the tray open and keep it
  open against automatic reinsertion, INQUIRY reinsertion and bus-reset
  reinsertion until an image is selected through the Toolbox or an eject
  button / START STOP UNIT eject action occurs (Q-6).
- CDR-66: A bus reset, BUS DEVICE RESET or ABORT message shall stop all audio
  and, for each CD-ROM not in `StartEjected` state: when the target has
  multiple images and is not on the first, mount the first image; otherwise
  close an ejected tray.
- CDR-67: Eject buttons shall act on CD-ROMs per DSK-84 using CDR-61/62.

### 9.8 CD-ROM mode pages

- CDR-68: For CD-ROM, the mode header medium type shall be 02 and the block
  descriptor density 01; with the Apple quirk both shall be 00. The
  device-specific parameter shall be 00. Pages 03, 04 and 0C shall not be
  returned.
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
  (tray, eject; no lock), byte 7 = 03 (separate volume and mute) on audio builds
  else 00, max speed 0562 (1378 kB/s), volume levels 0100 on audio builds else
  0000, buffer size 0040 (64 KiB), current speed 0562.

## Open questions

- Q-1: Floppy geometry: the main line reports a fixed 1.44 MB page 05 (1 head,
  18 sectors, 8192 bytes per sector, 80 cylinders, precomp/reduced current
  0080), medium type 1E, and auto-geometry of 18 sectors × 80 *heads* for
  images ≤ 2880 blocks. DSK-50 follows the `floppy-geometry` branch, which
  fixes this. Confirm the branch behavior is wanted (and the medium-type codes
  in its table, e.g. 01 for 400K).
- Q-2: VHD: READ CAPACITY, reads and writes are bounded by the file size, so
  the 512-byte footer is exposed as an extra last block (and writable), while
  geometry uses the footer's size. The new firmware should probably exclude
  the footer.
- Q-3: Images above 2 TiB (at 512-byte blocks): read/write range checks use a
  32-bit capacity and wrap; READ CAPACITY(16) uses 64 bits. Define a limit.
- Q-4: Block sizes > 32768 (allowed from file names up to 65536) cannot be
  transferred by the existing data path; MODE SELECT limits to 64–8192. Pick
  one supported range.
- Q-5: Image switching for `.cue` files selected in a CD image directory
  compares against the directory's own name, so cycling can skip or repeat
  discs whose names sort before the directory name.
- Q-6: `StartEjected`: eject button and START STOP UNIT close requests are
  silently refused on a CD-ROM while the setting is active (only a Toolbox
  image selection clears it), contradicting the documented intent "until
  Toolbox or button". CDR-65 states the intent.
- Q-7: START STOP UNIT Start=0 on an ejected removable/CD drive closes the
  tray (toggle). A fixed disk with LoEj ejects and switches images. Keep?
- Q-8: Apart from TEST UNIT READY and unknown opcodes, no command (READ, READ
  TOC, READ CAPACITY…) reports `02/3A00` while ejected; real drives do. Should
  media access commands report NOT READY while ejected?
- Q-9: PREVENT ALLOW MEDIUM REMOVAL is ignored and does not block eject
  buttons; page 2A and feature 0003 claim no lock support. Keep?
- Q-10: Prefetch is keyed only by target and LBA and is not invalidated when
  an image is switched, so the first read after a swap can return up to 8 KiB
  of the previous disc. DSK-99 requires invalidation.
- Q-11: The unstored-pregap handling in READ CD appears inverted: offsets
  within the pregap fail with `03/1106`, offsets beyond it read from file
  offset 0. CDR-15 states the intent.
- Q-12: READ TOC format 1 with a cue sheet ignores the MSF bit (always LBA).
- Q-13: READ TOC, full TOC and READ TRACK INFORMATION with a cue sheet stop
  audio on all targets (internal file handle sharing); MMC does not require
  this.
- Q-14: READ TRACK INFORMATION with a cue sheet writes the track number into
  the session-number byte (3) and leaves byte 2 at 01. Only the address/number
  type bit 0 is decoded (session addressing not supported).
- Q-15: Cue sheets larger than half the transfer buffer (32 KiB) or 4 KiB (I2S
  playback copy) are truncated. Define a maximum.
- Q-16: GET EVENT STATUS NOTIFICATION ignores the allocation length and the
  requested class mask, reports media status 01 (tray open) for every event,
  and reports "no event" with class byte 00 instead of setting NEA.
- Q-17: Full TOC in BCD (Apple variant) converts P-times but not track numbers
  in A0/A1.
- Q-18: The two audio backends differ: S/PDIF averages the port volumes,
  divides by 4 and ignores `MaxVolume`; S/PDIF needs a cue sheet trackinfo and
  rejects plays shorter than ~8 KiB; I2S keeps per-target channel/volume
  tables sized for 8 IDs, leaving IDs 8–15 on Ultra Wide muted. Unify.
- Q-19: Plextor D8 subtracts 2 from the LBA and refuses LBA < 2; with the
  Plextor extension enabled, READ CD requests for synthesized headers or Q
  sub-channel produce malformed data. Verify against a real Plextor drive.
- Q-20: MISCOMPARE and VERIFY read errors record the failing LBA, but the
  standard sense format only reports the information field for MEDIUM ERROR,
  HARDWARE ERROR and ABORTED COMMAND, and then reports the command's starting
  LBA rather than the failing one.
- Q-21: RECEIVE DIAGNOSTIC translate address, physical sector format, takes the
  head from the wrong byte of the parameter data.
- Q-22: ROM drive headers with stored ID 8 are accepted although ID 8 is not a
  narrow-bus ID; ROMDriveSCSIID only accepts 0–7 even on wide boards.
- Q-23: `NameFromImage` leaves NUL bytes in vendor/product fields for short
  names and keeps product bytes 8–15 from the configuration.
- Q-24: Root-level file names with a hex-letter third character (e.g.
  `HDfoo.img`, `CDaudio.iso`) map to IDs 10–15 on wide boards and fall back to
  counter IDs on narrow boards.
- Q-25: The Zip 250 and Jaz identities exist as constants but are unused;
  SyQuest has no dedicated identity. Add device types?
- Q-26: The MIT-licensed CUEParser library used by the existing firmware
  (separate upstream project) could be reused or ported; CDR-4 describes its
  observable semantics.
