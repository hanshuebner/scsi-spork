# Tape, printer and network

Behavioral requirements for the sequential-access (tape) device, the
LaserWriter-style printer, the network devices (DaynaPORT SCSI/Link
emulation and the Amiga network variant, with their WiFi control
commands).

Conventions:

- "Sense key / ASC" values are written as `KEY` / `ASC ASCQ` in hexadecimal,
  e.g. `NO SENSE` / `00 01`.
- "The host" is the SCSI initiator. "Image" is a file or folder on the SD card.
- Multi-byte SCSI fields are big-endian unless stated otherwise. Tape image
  formats are little-endian where stated.
- Generic behavior shared with disks (INQUIRY padding, REQUEST SENSE
  plumbing, unit attention, reservation, parity, LUN checks, `[SCSIn]` keys
  such as `Vendor`, `Product`, `Version`, `BlockSize`, `Type`, `Quirks`) lives
  in `target-core.md`, `block-and-optical.md` and
  `configuration-files.md`. This document states only what is specific
  to the device classes below, or where they differ.
- Questions that the standards cannot settle are listed in
  `open-questions.md` and referenced as "open question OQ-TAP-n".

---

## 1. Tape (TAP-)

### 1.1 Device identity and registration

- TAP-1: A tape device shall report peripheral device type 01h
  (sequential-access) in byte 0 of standard INQUIRY data and set the RMB
  (removable) bit in byte 1 (ORed with the configured type modifier).
- TAP-2: Default INQUIRY strings shall be vendor `SPORK`, product `TAPE`,
  revision = the board's platform revision string. When the system uses Apple
  quirks, the defaults shall be vendor `SPORK`, product `APPLE_TAPE`. The
  per-device `Vendor`, `Product`, `Version` keys shall override them.
- TAP-3: Standard INQUIRY for a tape shall carry the 20-byte firmware
  identification of TGT-97 in bytes 36-55 (it is not suppressed for
  tapes).
- TAP-4: A target shall become a tape when any of the following holds
  (ID character `n` is `0`–`9`, or `A`–`F` for IDs 10–15 on wide boards):
  - an image file in the image search directory whose name starts with `TP`
    (case-insensitive) followed by the ID character, optionally a LUN digit
    (e.g. `TP4.tap`, `TP40_backup.img`);
  - a directory named `TPn` (exactly three characters) exists at the SD root:
    it is the tape image directory of ID n; the images in it are cycled on
    eject (TAP-11);
  - a directory at the SD root whose name starts with `TP`, has the ID
    character in position 3 and is longer than three characters
    (e.g. `TP0 - tape 01`) is a folder tape (TAP-30) for that ID;
  - `[SCSIn] Type = 5` overrides the type derived from the name.
- TAP-5: Inside a tape image directory, sub-folders shall be treated as folder
  tapes (TAP-30) and offered as images just like files.
- TAP-6: An empty (zero-length) tape image file shall be accepted (it is a
  blank tape); disk-type devices continue to reject empty images.
- TAP-7: The default block length of a tape shall be the generic default
  (512 bytes), overridable with `BlockSize` or the block-size part of the
  image name as for disks.
- TAP-8: Per-device configuration keys in `[SCSIn]` (integers accept decimal
  or `0x` hex):
  - `TapeDensity` — density code reported in MODE SENSE until the host selects
    one; default `0x13` (DDS), or `0x11` (QIC-525) for the Tandberg TDC 3820
    personality (TAP-100). Example: `0x10` (QIC-150).
  - `TapeCapacityMB` — tape length limit in units of 2^20 bytes; `0` (default)
    means unlimited. Device presets of real drives set it (TAP-97).
  - `TapeEarlyWarningKB` — size of the early-warning zone before the
    capacity limit, in KiB (TAP-96); only with `TapeCapacityMB` set, and
    at most the capacity. Default: 1 MiB or 1 % of the capacity, whichever
    is larger, at most half the capacity (OQ-TAP-7).
  - `TapeCreateVolumes` — bool, default Yes: an unload of a full last
    volume creates the next one (TAP-98, OQ-TAP-9).
- TAP-9: Tape devices shall participate in eject-button assignment like other
  removable devices.
- TAP-10: Every time a tape image is (re)opened — at startup, on an image
  switch by eject button, LOAD UNLOAD or another image selection — the tape
  state shall
  be reset:
  head at beginning of tape, filemark/EOM sense flags cleared, current tape
  file = first, record-format detection (TAP-40) re-run.
- TAP-11: An eject (eject button, or LOAD UNLOAD with the LOAD bit clear,
  TAP-75) shall switch to the next image in the tape image directory, as for
  other removable devices. From the unload until the next image is loaded,
  medium-access commands end CHECK CONDITION `NOT READY` / `3A 00`
  (SCSI-2 10.2.2). The firmware loads the next image when the unloading
  command has ended, while the bus is free; the loaded image raises unit
  attention `28 00` (TAP-98, SCSI-2 7.9 a). After the last image of the
  set, an unload by the host leaves the tape unloaded (TAP-99).

### 1.2 Host-selected parameters (MODE SELECT / MODE SENSE)

- TAP-12: The device shall keep per-target "live" tape parameters: selected
  density code (0 = none selected), buffered mode (3 bits), block mode
  (default / fixed / variable), and the live block length. All shall be reset
  to: density 0, buffered mode 0, block mode default, block length = configured
  block length, on power-up and on every SCSI bus reset / re-initialization.
- TAP-13: MODE SELECT(6) and MODE SELECT(10) on a tape shall:
  - store bits 6–4 of the device-specific parameter byte of the mode parameter
    header (byte 2 for the 6-byte, byte 3 for the 10-byte form) as the
    buffered mode;
  - when a block descriptor of at least 8 bytes is present, store its density
    code byte as the selected density; density code 7Fh (no change, SCSI-2
    table 198) keeps the selected density;
  - when the block descriptor's block length is 0, select variable block mode
    and keep the current fixed block length unchanged;
  - when the block length is non-zero and within 64–8192, select fixed block
    mode with that block length;
  - when the block length is non-zero and outside 64–8192, fail with
    `ILLEGAL REQUEST` / `26 00` (invalid field in parameter list).
  - A MODE SELECT that fails stores nothing: buffered mode, density and block
    mode keep their previous values (TGT-139).
  - A parameter list shorter than its header, or a block descriptor length
    exceeding the received data, shall fail with `ILLEGAL REQUEST` / `1A 00`.
  - VMS mounts a tape by sending block length 0; this must succeed (TAP-94).
- TAP-14: MODE SENSE(6)/(10) on a tape shall return a mode parameter header
  with medium type 0, device-specific parameter = WP bit (80h, set when the
  image is not writable) ORed with the stored buffered mode bits, and (unless
  DBD) one 8-byte block descriptor containing:
  - density code = selected density if non-zero, else `TapeDensity`; never
    7Fh (SCSI-2 table 198 note 7, TAP-13);
  - number of blocks = 0;
  - block length = 0 in variable block mode, else the live block length.
- TAP-15: "Variable block mode" is in effect when the host selected it, or
  when the host has selected nothing and the image is a record-structured
  image (TAP-40). Fixed mode is in effect when the host selected a non-zero
  block length, or when nothing was selected and the image is raw.
- TAP-16: MODE SENSE page 10h (device configuration) shall be returned for
  page code 10h or 3Fh, 16 bytes in the field layout of SCSI-2 table 200:
  `10 0E 00 00 00 00 00 01 40 00 18 00 00 00 00 00` (byte 2 active format 0,
  byte 3 active partition 0, bytes 4–5 buffer ratios 0, bytes 6–7 write
  delay 1 × 100 ms, byte 8 BIS (40h) set, since READ POSITION reports block
  locations (TAP-55, TAP-69, SCSI-2 10.2.6), DBR/RSmk/AVC/SOCF/RBO 0 and
  REW (bit 0) as selected, default 0, byte 9 gap size 0, byte 10 EOD defined 0 with EEG
  (10h) and SEW (08h) set, since every write reaches the image before its
  status, bytes 11–13 buffer size at early warning 0, byte 14 no
  compression, byte 15 reserved). With PC=01b (changeable) all bytes after
  the header shall be zero except byte 8 = 01h: REW is changeable. MODE
  SELECT with page 10h sets REW from its byte 8 bit 0; the other fields
  are ignored. REW returns to 0 with the parameters of TAP-12.
- TAP-17: The generic pages 01h, 02h, 0Ah and 00h are returned for tapes
  as for disks, with page 10h of TAP-16 and the vendor-specific pages of
  TGT-136. The direct-access pages 03h, 04h, 07h, 08h and the notch page
  0Ch shall not be returned for tapes: SCSI-2 table 199 reserves 03h–08h
  and 0Bh–0Fh for sequential-access devices.

### 1.3 Sense data

- TAP-18: Standard (fixed-format) sense data for a tape: byte 0 = F0h (VALID
  set) when the information field holds a residue or a block address
  (filemark, EOM, ILI, read, write and positioning errors), else 70h
  (X3.131-1986 7.1.2, SCSI-2 8.2.14); byte 2 = sense key | FILEMARK (80h) |
  EOM (40h) | ILI (20h), bytes 3–6 = 32-bit information field (two's
  complement for negative residues; 0 when VALID is clear), byte 7 = 10
  (additional length), bytes 12–13 = ASC/ASCQ. Sense data, including the FILEMARK, EOM and ILI flags and the
  information field, shall be cleared after it is reported by REQUEST SENSE
  and at the start of every other command (TGT-77), for raw and record images
  alike.
- TAP-19: The following ASC/ASCQ values are used by tape commands:
  `00 00` none, `00 01` filemark detected, `00 02` end-of-partition/medium
  detected, `00 04` beginning-of-partition/medium detected, `00 05`
  end-of-data detected, `0C 00` write error, `0C 02` write error –
  auto-reallocation failed, `11 00` unrecovered read error, `1A 00` parameter
  list length error, `20 00` invalid command operation code, `21 00` logical
  block address out of range, `24 00` invalid field in CDB, `26 00` invalid
  field in parameter list, `27 00` write protected, `3A 00` medium not
  present, `47 00` SCSI parity error, `02 00` no seek complete.
- TAP-20: A command that ends with sense key `NO SENSE` and ASC `00 00` but
  any of FILEMARK, EOM or ILI set shall end with CHECK CONDITION.
- TAP-21: EOM shall mean only the physical end or beginning of the medium
  and the early-warning zone before the end: it is set for (a) a write or
  COPY refused because it would cross `TapeCapacityMB` (`VOLUME OVERFLOW` /
  `00 02`), (b) a reverse SPACE that reaches beginning of tape (`NO SENSE` /
  `00 04`), (c) writes and filemarks that end in the early-warning zone
  and, with REW set, reads and spaces that reach it (TAP-96). It shall not
  be set for end of data, except at or past early warning with REW set
  (TAP-96). Raw and record images
  report filemarks, end of data and end of medium with the same sense keys
  and ASC/ASCQ (TAP-50…69).
- TAP-22: With the OMTI quirk on a tape, REQUEST SENSE shall return the
  OMTI layout of TGT-85 with its tape bytes: allocation length clamped to
  4–12 bytes, zero filled; the sense code in byte 0 (10h tape exception
  for UNIT ATTENTION, BLANK CHECK and ILLEGAL REQUEST `21 00`), the LUN
  bits of the CDB in byte 1, no address (TGT-84a); byte 11 = 88h for
  BLANK CHECK, byte 5 = 81h for UNIT ATTENTION, byte 4 = 81h for ILLEGAL
  REQUEST `21 00`. A filemark (FILEMARK set, any sense key) shall be
  reported as byte 0 = 10h (tape exception) with byte 4 = 81h (QIC-02 tape
  sense byte 0: exception, file mark detected; OMTI 5000 Series
  Reference, sense bytes).
- TAP-23: With the OMTI quirk, READ, WRITE and VERIFY on a raw image shall
  behave as if the FIXED bit were set.

### 1.4 Raw tape images

#### Layout

- TAP-30: A raw tape is a sequence of tape files of fixed-size blocks (the
  live block length), each terminated by a filemark, followed by end of data.
  Two layouts exist:
  - **single-file tape**: one image file holds one tape file; the end of the
    file is its filemark;
  - **folder tape**: a folder holds one image file per tape file, ordered by
    case-insensitive name. Every regular file whose name starts with a letter
    or digit and that is not hidden is a tape file, whatever its extension
    (tape files are typically archives such as `.tar` or `.gz`).
    Sub-directories are not part of the tape.
- TAP-31: An empty folder tape shall get an empty file `tape.000` created when
  the image is opened.
- TAP-32: A tape whose only tape file is empty is **blank**: it holds no
  filemark; a read at beginning of tape reports end of data (BLANK CHECK).
  The first data block, or two filemarks on a folder tape, make it
  non-blank. A blank single-file tape cannot hold a filemark, and a blank
  folder tape cannot hold a single one: WRITE FILEMARKS ends as TAP-52
  states for filemarks a raw tape cannot hold. With quirk QRK-701, a single filemark written on a
  blank tape is not stored, the tape stays blank and the command ends
  GOOD.
- TAP-33: The head position shall be a logical position from beginning of
  tape across all tape files: the number of blocks and filemarks between
  beginning of tape and the head, as for record images (TAP-46). The device
  also tracks the index of the current tape file; an index equal to the
  number of tape files means "behind the last filemark".
- TAP-34: When the host writes data behind the last filemark: on a folder tape
  a new tape file shall be created (named per TAP-36). A single-file tape
  holds one tape file and its filemark, and its partition ends behind that
  filemark: WRITE behind it writes nothing and ends CHECK CONDITION
  `VOLUME OVERFLOW` / `00 02` with EOM set, information = the transfer
  length (SCSI-2 10.2.14). With quirk QRK-701, the data extends the single
  file instead (a warning is logged; the filemark moves to the new end).
- TAP-35: Writing (WRITE, WRITE FILEMARKS with count > 0, ERASE, COPY to tape)
  shall first cut the tape at the head: truncate the current image file at
  the head position and, on a folder tape, delete all following image files.
  The image file shall grow as data is appended.
- TAP-36: The name of a new tape file following file `F` shall be derived as:
  if the extension (after the last dot) is non-empty and all digits, increment
  it as a decimal number within its width (`tape.000` → `tape.001`);
  otherwise, if the base name ends in a run of digits (fewer than 16), increment
  that run within its width (`tape_001.tap` → `tape_002.tap`); if there is no
  digit run, or the increment overflows its width (all nines), insert `_001`
  before the extension (`backup.tap` → `backup_001.tap`). If the resulting
  name is too long, the write shall fail with `VOLUME OVERFLOW` / `00 02`
  with EOM set; if the file cannot be created, `MEDIUM ERROR` / `0C 02`; if it
  cannot be opened, `MEDIUM ERROR` / `0C 00`.
- TAP-37: If a folder tape's next file cannot be found or opened when needed,
  the command shall fail with `MEDIUM ERROR` and ASC `11 00` (unrecovered
  read error) when reading, spacing or locating, `0C 00` (write error) when
  writing. `3A 00` (medium not present) is reported only with `NOT READY`
  for a target without a tape (TAP-50, OQ-TAP-6).

#### Commands on raw images

- TAP-50 READ(6) (08h): CDB byte 1 bit 0 FIXED, bit 1 SILI; bytes 2–4
  transfer length. Each block of the tape file is one logical block of the
  live block length.
  - FIXED=1 while in variable block mode, or FIXED=1 and SILI=1 together →
    `ILLEGAL REQUEST` / `24 00`. Length 0 → GOOD, no motion.
  - FIXED=1: transfer length = number of blocks.
  - FIXED=0: one block is read; min(requested length, block length) bytes are
    transferred and the head moves behind the block. If the requested length
    differs from the block length, the command ends CHECK CONDITION
    `NO SENSE` / `00 00` with ILI set and information = requested length −
    block length as signed 32-bit (SCSI-2 10.2.4), unless SILI=1 and the
    block is shorter than requested, or SILI=1 and variable block mode is
    in effect (MODE SENSE block length 0, TAP-14). With SILI=1 a block
    longer than requested is reported in fixed block mode (SCSI-2 10.2.4
    a, b).
  - If the read would pass the end of the current tape file, the blocks up to
    the end shall be transferred, then: if a filemark follows, the head moves
    behind it into the next tape file and the command ends CHECK CONDITION
    `NO SENSE` / `00 01` with FILEMARK set; at end of data (including a blank
    tape) the head stays at end of data and the command ends `BLANK CHECK` /
    `00 05`, EOM not set. In both cases the information field = blocks not
    read (FIXED=1) or the requested byte count (FIXED=0).
  - A read that ends exactly at the end of a tape file shall return GOOD; the
    following read reports the filemark.
  - No image open: CHECK CONDITION `NOT READY` / `3A 00`.
- TAP-51 WRITE(6) (0Ah): CDB as READ (bit 0 FIXED).
  - FIXED=1 in variable block mode → `ILLEGAL REQUEST` / `24 00`.
  - FIXED=0: length 0 → GOOD no-op; any other length must equal the live block
    length, else `ILLEGAL REQUEST` / `24 00`; one block is written.
  - Before writing, if `TapeCapacityMB` is non-zero and the data bytes between
    beginning of tape and the head plus the bytes to write would exceed it,
    nothing shall be written and the command fails `VOLUME OVERFLOW` /
    `00 02`, EOM set, information = blocks (FIXED=1) or byte count (FIXED=0).
  - Read-only image: `DATA PROTECT` / `27 00`.
  - Data is then written at the head after the cut of TAP-35 and the head
    advances by the blocks written.
- TAP-52 WRITE FILEMARKS (10h): bytes 2–4 count.
  - WSmk (byte 1 bit 1) set → `ILLEGAL REQUEST` / `24 00` (setmarks are not
    supported).
  - Count 0: flush buffered data to the SD card, GOOD. No write-protect check
    applies, since the medium is not modified.
  - Otherwise: cut at head (read-only → `DATA PROTECT` / `27 00`). If the head
    is inside a tape file, the end of that file is the first filemark. Each
    further filemark creates a new empty tape file on a folder tape. The head
    ends behind the last filemark written. GOOD.
  - A filemark is never dropped. A filemark the tape cannot hold ends the
    command, with the filemarks before it recorded: CHECK CONDITION
    `VOLUME OVERFLOW` / `00 02`, EOM set, information = filemarks not
    written (SCSI-2 10.2.15). A raw tape cannot hold:
    - a filemark behind the one filemark of a single-file tape;
    - filemarks written at beginning of tape (the tape is blank after the
      cut, TAP-32): none on a single-file tape, and on a folder tape a
      single one; two or more become empty tape files.
  - A raw image has no filemark record: converting a single-file tape
    that holds data into a format with filemarks means rewriting the whole
    image, so the device reports the end of the partition and keeps the
    image as it is. SIMH TAP and TPC images (TAP-40) hold any number of
    filemarks; a host that writes several tape files uses one of them or a
    folder tape.
  - With quirk QRK-701, filemarks a raw tape cannot hold are not stored
    (logged) and the command ends GOOD.
- TAP-53 SPACE (11h): byte 1 bits 2–0 code, bytes 2–4 count as 24-bit two's
  complement (negative = toward beginning of tape). Codes 0 (blocks), 1
  (filemarks) and 3 (end of data) shall behave as TAP-63, with the blocks of
  the tape files as data records and the end of each tape file as a
  filemark: the same head positions, sense keys, ASC/ASCQ (`00 01` FILEMARK,
  `00 05` BLANK CHECK at end of data, `00 04` with EOM at beginning of tape)
  and information field, negated for a reverse SPACE (SCSI-2 10.2.12). Other
  codes (including setmarks): `ILLEGAL REQUEST` / `24 00`.
- TAP-54 LOCATE (2Bh): CP bit (byte 1 bit 1) with partition byte 8 ≠ 0 →
  `ILLEGAL REQUEST` / `24 00`. Otherwise bytes 3–6 are a logical position
  (TAP-33) and the head moves in front of the object at that position, across
  all tape files of a folder tape (BT bit ignored), after a ~10 ms delay;
  GOOD. A position beyond end of data leaves the head at end of data and ends
  `BLANK CHECK` / `00 05`, information 0.
- TAP-55 READ POSITION (34h): returns 20 bytes: byte 0 = BOP (80h) when the
  head is at beginning of tape, ORed with EOP (40h) when `TapeCapacityMB` is
  non-zero and the data bytes before the head reach early warning (TAP-96,
  SCSI-2 10.2.6: between early warning and end of partition); bytes 1–3
  zero; bytes 4–7 first block location = logical position of the head
  (TAP-33); bytes 8–11 last block location = the same; bytes 12–19 zero.
- TAP-56 READ BLOCK LIMITS (05h): returns 6 bytes: byte 0 = 0, bytes 1–3
  maximum block length, bytes 4–5 minimum block length. The limits cover
  every block length MODE SELECT accepts (TAP-13) and the live block
  length: maximum = the larger of 8192 and the live block length, minimum
  = the smaller of 64 and the live block length. Maximum ≠ minimum, since
  the tape takes fixed and variable block mode (SCSI-2 10.2.5). In
  variable block mode a WRITE with FIXED=0 and a length other than the
  live block length ends `ILLEGAL REQUEST` / `24 00` (TAP-51, SCSI-2
  10.1.8: requested block length not supported).
- TAP-57 VERIFY (13h): BYTCMP (byte 1 bit 1) set → `ILLEGAL REQUEST` /
  `24 00`; FIXED=1 in variable block mode → `ILLEGAL REQUEST` / `24 00`;
  length 0 → GOOD. Otherwise VERIFY moves the head as READ with SILI=0
  does (TAP-50), without a data phase: over `length` blocks (FIXED=1) or
  one block (FIXED=0), and it ends at an incorrect length block, a
  filemark, end of data and, with REW set, early warning with the sense
  data READ reports (SCSI-2 10.2.13).
- TAP-58 ERASE (19h): read-only → `DATA PROTECT` / `27 00`. LONG (byte 1
  bit 0) = 1 erases the rest of the tape: cut at the head (TAP-35). LONG
  = 0 erases a gap (SCSI-2 10.2.1); the device-defined gap of a raw tape
  has length 0, so the tape is unchanged. GOOD in both cases; the head
  does not move. IMMED ignored: status follows the erase.
- TAP-59 REWIND (01h): head to beginning of tape, first tape file; GOOD.
  IMMED ignored.

### 1.5 Record-structured images (SIMH TAP and TPC)

#### Formats and detection

- TAP-40: A single image file (not a folder tape) shall be examined when
  opened and classified as SIMH TAP, TPC, or raw:
  - SIMH TAP is recognized by content, whatever the file is called;
  - TPC is recognized only in files whose name ends in `.tpc`
    (case-insensitive);
  - an empty file named `*.tap` is a blank SIMH TAP tape; an empty file named
    `*.tpc` is a blank TPC tape; any other empty file is a blank raw tape;
  - everything else, including non-matching files named `*.tap`, is raw.
- TAP-41: Recognition shall walk up to 32 objects from the start of the file
  with the candidate format: it succeeds when end of data is reached after at
  least one object, or when at least one data record was seen within 32
  objects; it fails on any damaged object, or when more than 3 filemarks
  precede the first data record. SIMH TAP shall be tried padded, then
  unpadded; then (for `*.tpc` only) TPC padded, then unpadded. The detected
  padding variant shall be used for writing.
- TAP-42 SIMH TAP object layout: 32-bit little-endian marker. `00000000h` =
  filemark (4 bytes). `FFFFFFFFh` = end of medium (treated as end of data;
  the head does not pass it). `FFFEFFFFh` = erase gap (4 bytes, skipped in
  both directions). Otherwise bits 31–28 are the class and bits 27–0 the
  length: class 0 = good record, class 8 = record recorded with error; any
  other class is a damaged image. A record is marker, data, one zero pad byte
  if the length is odd (padded variant only), and the same marker again; a
  trailing marker that differs, or a record extending beyond the file, is
  damage. End of file = end of data; a partial marker at the end is damage.
- TAP-43 TPC object layout: 16-bit little-endian length followed by data and
  one pad byte if odd (padded variant). Length 0 = filemark (2 bytes); FFFFh =
  end of data. A missing pad byte after the last record of the file shall be
  tolerated. A partial length at the end of the file is damage.
- TAP-44: Writing shall produce exactly the layouts above: TAP data records
  as marker/data/pad/marker with class 0, filemarks as 4 zero bytes; TPC
  records as length/data/pad, filemarks as 2 zero bytes. No end-of-medium
  marker is written: the end of the file is the end of data. Every write
  (record or filemark) and ERASE shall first truncate the file at the head,
  discarding everything behind it (including any end-of-medium marker and
  erase gaps).
- TAP-45: Maximum record length: TAP 16,777,215 bytes (FFFFFFh, the largest
  6-byte-CDB transfer); TPC 65,534 bytes.
- TAP-46: The record image's position ("block number") shall count data
  records and filemarks from beginning of tape. Reverse motion over TPC
  records (which carry no trailing length) shall work for any tape length;
  an implementation may use a cache of recently passed object starts and
  periodic checkpoints and scan forward from the nearest one.
- TAP-47: `TapeCapacityMB` on a record image shall limit the image size in
  bytes including all framing: a write or filemark whose footprint would end
  beyond the limit is refused.

#### Commands on record images

- TAP-60 READ(6):
  - FIXED=1 while in variable block mode → `ILLEGAL REQUEST` / `24 00`.
    FIXED=1 and SILI=1 together → `ILLEGAL REQUEST` / `24 00`.
    Length 0 → GOOD, no motion. FIXED=0 is accepted in fixed block mode.
  - Variable (FIXED=0): read the next object. Data record: transfer
    min(record length, requested length) bytes; the head moves behind the
    whole record. If the record has class 8: `MEDIUM ERROR` / `11 00`,
    information = the requested length (SCSI-2 10.1.8). Else if record
    length ≠ requested, with SILI as TAP-50 states: CHECK CONDITION
    `NO SENSE` / `00 00`, ILI set, information = requested − record length
    as signed 32-bit (negative for an overlength record). Else GOOD.
  - Fixed (FIXED=1, N blocks): read up to N consecutive records, each of which
    must be good and exactly the live block length; transfer them. On the
    first other object, transfer what was read, then: wrong-length record →
    `NO SENSE` / `00 00`, ILI set, head behind that record; class-8 record →
    `MEDIUM ERROR` / `11 00`, head behind it; filemark / end of data / damage
    per TAP-63. Information = N − blocks read before the stopping object.
  - Hitting a filemark: head behind the filemark, `NO SENSE` / `00 01`,
    FILEMARK set, information = requested byte count (variable) or blocks not
    read (fixed). End of data: head unchanged, `BLANK CHECK` / `00 05`, same
    information, EOM not set.
- TAP-61 WRITE(6):
  - FIXED=1 in variable mode → `ILLEGAL REQUEST` / `24 00`; read-only image →
    `DATA PROTECT` / `27 00`; length 0 → GOOD.
  - Variable: write one record of `length` bytes at the head. Length above the
    format maximum → `ILLEGAL REQUEST` / `24 00`, information = length, nothing
    written. Capacity exceeded → nothing written, `VOLUME OVERFLOW` / `00 02`,
    EOM set, information = length.
  - Fixed: write N records of the live block length. If N records' footprint
    exceeds capacity → nothing written, `VOLUME OVERFLOW` / `00 02`, EOM,
    information = N.
  - A parity error while receiving data (with parity checking enabled) shall
    discard the record being written (cut at its start) and end
    `ABORTED COMMAND` / `47 00`. An SD write failure shall cut at the record
    start and end `MEDIUM ERROR` / `0C 00`, information = length (variable) or
    blocks remaining (fixed).
  - The image shall be flushed to the SD card after every WRITE.
- TAP-62 WRITE FILEMARKS: WSmk set → `ILLEGAL REQUEST` / `24 00`; count 0 →
  GOOD (flush only, no write-protect check, as TAP-52); read-only →
  `DATA PROTECT` / `27 00`;
  capacity insufficient for all → nothing written, `VOLUME OVERFLOW` /
  `00 02`, EOM, information = count. Write failure → `MEDIUM ERROR` / `0C 00`,
  information = filemarks not written. Flush after the command.
- TAP-63 SPACE: code 0 records, code 1 filemarks, code 3 end of data; other
  codes (sequential filemarks, setmarks) → `ILLEGAL REQUEST` / `24 00`.
  - Code 0: move over |count| objects; a filemark stops the motion (forward:
    head behind it; backward: head in front of it, i.e. the filemark is
    passed). Result: `NO SENSE` / `00 01` FILEMARK set.
  - Code 1: move until |count| filemarks were passed; backward the head ends
    on the beginning-of-tape side of the last filemark passed.
  - End of data → `BLANK CHECK` / `00 05` (head at end of data).
    Beginning of tape → `NO SENSE` / `00 04` with EOM set.
    Damaged image → `MEDIUM ERROR` / `11 00`.
  - Information = objects (code 0) or filemarks (code 1) not spaced, negated
    for a reverse SPACE. Count 0 → GOOD.
  - Code 3: move to end of data, GOOD.
  - Example (verified behavior): tape = R R R FM R R R FM; from BOT, SPACE
    blocks 5 → FILEMARK, information 2, block number 4; then SPACE blocks −5 →
    FILEMARK, information −5, block number 3; then SPACE blocks −5 → EOM,
    `00 04`, information −2, block number 0.
- TAP-64 VERIFY: BYTCMP → `ILLEGAL REQUEST` / `24 00`; FIXED in variable mode
  → `ILLEGAL REQUEST` / `24 00`; length 0 → GOOD. Otherwise VERIFY moves the
  head as READ with SILI=0 does (TAP-60), without a data phase, and ends
  with the same sense data: a wrong-length record (ILI), a class-8 record
  (`MEDIUM ERROR` / `11 00`), a filemark, end of data, damage and, with REW
  set, early warning (SCSI-2 10.2.13).
- TAP-65 ERASE: read-only → `DATA PROTECT` / `27 00`. LONG = 1: truncate
  the image at the head; flush; GOOD (failure → `MEDIUM ERROR` / `0C 00`).
  LONG = 0: the erase gap has length 0 and the image is unchanged, GOOD
  (TAP-58).
- TAP-66 REWIND: head to beginning of tape; GOOD.
- TAP-67 READ BLOCK LIMITS: byte 0 = 0, bytes 1–3 = format maximum (TAP:
  FF FF FF, TPC: 00 FF FE), bytes 4–5 = 00 01; independent of block mode.
- TAP-68 LOCATE (2Bh): CP bit (byte 1 bit 1) with partition byte 8 ≠ 0 →
  `ILLEGAL REQUEST` / `24 00`. Otherwise move the head in front of the object
  with block number = bytes 3–6 (BT bit ignored). If end of data comes first,
  the head stays at end of data and the command ends `BLANK CHECK` / `00 05`,
  information 0.
- TAP-69 READ POSITION: 20 bytes; byte 0 = BOP (80h) when block number is 0,
  ORed with EOP (40h) when the head is at or past early warning (TAP-96); bytes
  4–7 and 8–11 = block number; others 0.
- TAP-70 COPY / COPY AND VERIFY on a record image → `ILLEGAL REQUEST` /
  `20 00` without a data-out phase.

### 1.6 Commands common to both image kinds

- TAP-75 LOAD UNLOAD (1Bh): byte 1 bit 0 IMMED, byte 4 bit 2 EOT, bit 1
  RETEN, bit 0 LOAD (SCSI-2 10.2.2).
  - EOT = 1 with LOAD = 1 → `ILLEGAL REQUEST` / `24 00`, nothing happens.
  - The head shall be positioned at beginning of tape (both raw and record
    state). RETEN needs no further action on an image; EOT = 1 with LOAD = 0
    unloads as EOT = 0 does, since an image has no end to wind to. IMMED is
    ignored: status follows the load or unload.
  - LOAD = 1: load and close; a loaded tape stays loaded at beginning of
    tape. A tape that stays unloaded (TAP-99) is loaded again with its
    image at beginning of tape; the command ends GOOD and raises no unit
    attention.
  - LOAD = 0: unload and switch to the next image of the tape image
    directory (TAP-11): `NOT READY` / `3A 00` until it is loaded, then unit
    attention `28 00` (TAP-98). After the last image of the set the tape
    stays unloaded (TAP-99). An unloaded tape takes a further unload as
    GOOD and stays as it is.
- TAP-76: INQUIRY, REQUEST SENSE, TEST UNIT READY, MODE SENSE/SELECT,
  RESERVE/RELEASE shall be handled by the generic layers before the tape handler.
- TAP-77: Opcodes not listed for tapes shall fall through to the generic
  command handling.

### 1.7 COPY and COPY AND VERIFY (copy manager)

The tape acts as copy manager for segments between itself and a disk emulated
by the same board (SCSI-2 COPY, function codes 00h and 01h). This is how
TAMOS on a Nixdorf 8870 Quattro/46 backs up and restores a disk.

- TAP-80: CDB: COPY (18h) — byte 1 bit 0 PAD, bytes 2–4 parameter list
  length. COPY AND VERIFY (3Ah) — byte 1 bit 0 PAD (BYTCHK bit 1 ignored),
  bytes 3–5 parameter list length. COPY AND VERIFY behaves exactly as COPY
  (the destination is an image file; there is nothing further to verify).
- TAP-81: Parameter list length 0 → GOOD, no data phase. Length > 3076
  (header + 256 segment descriptors) → `ILLEGAL REQUEST` / `1A 00` without
  data phase. Otherwise receive the parameter list in DATA OUT.
- TAP-82: Parameter list: 4-byte header (byte 0 bits 7–3 = function code;
  other header bits ignored), followed by 12-byte segment descriptors:
  byte 0 = source SCSI ID (bits 7–5) and LUN (bits 2–0); byte 1 = destination
  ID/LUN; bytes 2–3 = stream (tape) block length; bytes 4–7 = number of disk
  blocks; bytes 8–11 = disk logical block address. A list whose length is not
  4 + 12·k → `ILLEGAL REQUEST` / `1A 00`. Function code other than 00h/01h →
  `ILLEGAL REQUEST` / `26 00`.
- TAP-83: Function 00h copies from the disk (source) to the tape
  (destination); 01h from the tape (source) to the disk (destination). For
  each segment the tape address must be this target's ID with LUN 0, and the
  disk address must be another target of this board with LUN 0, of type
  fixed, removable, optical, floppy, MO or Zip, with an open image; otherwise
  `ILLEGAL REQUEST` / `26 00`. Stream block length must be 0 or equal the live
  tape block length, else `ILLEGAL REQUEST` / `26 00`. A segment with 0 blocks
  is skipped.
- TAP-84: Segments shall be executed in order; on the first failing segment
  the command ends with its error and earlier segments remain done. On
  success: GOOD. For every failure the information field shall hold the
  number of disk blocks of the failing segment not yet copied (initially the
  segment's block count), VALID is set, and sense byte 1 holds the number
  of the segment descriptor being processed, counted from 0 (SCSI-2
  8.2.3.1, 8.2.3.2). Bytes 8 and 9 (source and destination sense
  pointers) are 0: no status or sense data of the source or destination
  is returned (SCSI-2 8.2.3.2), except on the TDC 3820 (TAP-104,
  TAP-106).
- TAP-85: Function 00h (disk → tape): bytes = blocks × disk block size; tape
  blocks = bytes / tape block length rounded up.
  - If bytes are not a whole number of tape blocks and PAD = 0 →
    `ILLEGAL REQUEST` / `26 00`. With PAD = 1, the last tape block is padded
    with zero bytes.
  - Disk range beyond the image → `COPY ABORTED` / `21 00`.
  - `TapeCapacityMB` would be exceeded → `VOLUME OVERFLOW` / `00 02`, EOM set,
    nothing written.
  - Then the tape is prepared as for WRITE (write-protect, cut at head, new
    tape file behind the last filemark on folder tapes, TAP-34/35) and the
    data copied in chunks; disk read failure → `COPY ABORTED` / `11 00`; tape
    write failure → `COPY ABORTED` / `0C 02`; seek failure → `COPY ABORTED` /
    `02 00`. The tape image is flushed and the head advances by the tape
    blocks written.
- TAP-86: Function 01h (tape → disk): tape blocks = bytes rounded up.
  - Not whole tape blocks and PAD = 0 → `ILLEGAL REQUEST` / `26 00`.
  - Disk range beyond image → `COPY ABORTED` / `21 00`; disk read-only →
    `COPY ABORTED` / `27 00`.
  - If the tape blocks needed exceed the blocks left before the end of the
    current tape file, nothing is copied and the command ends `COPY ABORTED`:
    with `00 01` and FILEMARK set when a filemark ends the tape file, or with
    `00 05` (end-of-data detected) when the head is at or the tape file ends
    at end of data, including a head behind the last filemark.
  - Otherwise copy blocks × disk block size bytes from the head onto the
    disk; with PAD = 1 the unused tail of the last tape block is skipped.
    Tape read failure → `COPY ABORTED` / `11 00`, disk write failure →
    `COPY ABORTED` / `0C 02`. The disk image is flushed, any read cache of the
    disk is invalidated, and the tape head advances by the tape blocks read.
- TAP-87: The watchdog shall be serviced during long copies.

### 1.8 Host profiles that must work

- TAP-90 (TAMOS, Nixdorf 8870 Quattro/46): configured with the Tandberg
  TDC 3820 personality (TAP-100) and a raw single-file image with 512-byte
  blocks. Labeling a tape (fixed-block WRITEs and WRITE FILEMARKS) and
  backing up a disk emulated by the same board via COPY function code
  00h (and restoring via 01h), with the PAD bit honored, shall work. TAMOS
  has been verified with `TapeDensity = 0x10` (QIC-150), plausibly because
  a QIC-150 cartridge type was configured. TAMOS writes the backup behind
  the filemark of the label, which a single-file image holds only with
  quirk QRK-701 (TAP-34); a folder tape holds it as a second tape file.
- TAP-91 (SunOS 4.1.4 `st` driver, SPARCclassic): `tar` to the no-rewind
  device, REWIND, `tar` listing, `mt fsf` and `mt status` across two archives
  shall work. This depends on READ BLOCK LIMITS, MODE SENSE density/block
  descriptor, WRITE FILEMARKS, SPACE filemarks, the filemark-on-read
  behavior of TAP-50 (GOOD at exact end, FILEMARK on the next read) and
  BLANK CHECK at end of data.
- TAP-92 (VAX/VMS, ANSI labels and BACKUP save sets): MODE SELECT with block
  length 0 must select variable mode (TAP-13); variable-length records must
  be preserved via SIMH TAP images (TAP-40…69); the INQUIRY allocation length
  255 → 254 workaround of the VMS quirk applies.
- TAP-93: Hosts probe a fresh tape by reading at beginning of tape and expect
  BLANK CHECK on a blank tape (TAP-32, TAP-60).
- TAP-94 (VAX/VMS 7.3, tapes served by a DEC InfoServer 1000 as MAD devices
  over LASTport):
  - Every mount sends MODE SELECT(6) with the mode parameter header and one
    8-byte block descriptor with block length 0. It shall end GOOD and
    select variable block mode (TAP-13); MODE SENSE reports block length 0
    from then on (TAP-14).
  - The InfoServer sends MODE SENSE data back unchanged in MODE SELECT with
    PF set; it shall be accepted (TGT-171, TGT-172), page 10h included
    (TAP-16).
  - Labels are read with READ(6), FIXED=0, transfer length 65535. An 80-byte
    label record shall transfer its 80 bytes and end CHECK CONDITION
    `NO SENSE` / `00 00` with VALID and ILI set and information = 65455
    (requested − record length, TAP-60).

### 1.9 Tape end and multi-volume sets

A real cartridge ends (a TK50 after about 95 MB); hosts such as VMS BACKUP
rely on the drive's early warning to close a volume with end-of-volume
labels and continue on the next one (SCSI-2 10.1.2, 10.2.14, 10.2.15).

- TAP-96: Early warning (SCSI-2 10.1.2, 10.2.14, 10.2.15). With
  `TapeCapacityMB` set, the early-warning position (EW) lies
  `TapeEarlyWarningKB` before the capacity limit (end of partition, EOP):
  - A WRITE or WRITE FILEMARKS whose data or filemarks all fit before EOP
    but end at or past EW, or that starts between EW and EOP, shall write
    everything and end CHECK CONDITION, sense key `NO SENSE`, ASC/ASCQ
    `00 02`, EOM and VALID set, information = 0.
  - What does not fit before EOP is refused as TAP-21 (a) and TAP-51 state
    (`VOLUME OVERFLOW` / `00 02`, EOM set, information = what was not
    written, SCSI-2 10.2.14 a–d).
  - The position counts what `TapeCapacityMB` counts: data bytes on raw
    tapes (TAP-51), image bytes including framing on record images
    (TAP-47). WRITE FILEMARKS with count 0 reports nothing.
  - READ and SPACE report early warning only when the REW bit of page 10h
    is set (SCSI-2 10.3.3.1, TAP-16); the default REW = 0 reports none.
    With REW = 1:
    - a READ ends behind the block or record whose end reaches early
      warning, and every READ behind it ends after its first block, with
      CHECK CONDITION `NO SENSE` / `00 02`, EOM and VALID set; information
      = requested blocks − blocks read (FIXED=1) or requested length −
      record length (FIXED=0), with ILI also set for a length mismatch
      without SILI (SCSI-2 10.2.4);
    - a forward SPACE over blocks or filemarks stops the same way, with
      information = count − blocks or filemarks spaced (SCSI-2 10.2.12);
      reverse SPACE and SPACE to end of data report no early warning;
    - BLANK CHECK at end of data at or past early warning also sets EOM.
    A filemark, an error or a bad record that ends the command takes
    precedence.
  - The zone shall hold at least the end-of-volume labels and filemarks a
    host writes after the first warning (SCSI-2 10.2.14 note 154).
- TAP-97: Device presets of DEC SCSI tape drives used with VMS and the
  InfoServer shall set the INQUIRY identity, `TapeCapacityMB` and
  `TapeDensity` of the drive, values from the drive documents (OQ-TAP-8).
  `[SCSIn] Device = <name>` selects them (case-insensitive) as device
  type tape; explicit keys override them. The capacity is the formatted
  capacity of the drive's cartridge in MiB, rounded down. No DEC document
  gives an early-warning distance, so `TapeEarlyWarningKB` keeps its
  default (TAP-8).

  | Name | Cartridge, capacity | Vendor / Product | `TapeCapacityMB` | `TapeDensity` |
  |---|---|---|---|---|
  | `TZ30` | CompacTape (TK50), 94.5 MB | defaults (TAP-2), type modifier 30h | 90 | 0Ah |
  | `TZK10` | QIC-525, 525 MB | `DEC` / `TZK10    (C) DEC` | 500 | 11h |
  | `TLZ04` | DDS 60 m, 1.2 GB | `DEC` / `TLZ04    (C) DEC` | 1144 | 13h |
  | `TZ85` | CompacTape III, 2.6 GB | `DEC` / `TZ85     (C) DEC` | 2479 | 17h |
  | `TZ86` | CompacTape III, 6.0 GB | `DEC` / `TZ86     (C) DEC` | 5722 | 18h |
  | `TZ87` | CompacTape III, 10 GB | `DEC` / `TZ87     (C) DEC` | 9536 | 19h |

  The TZ30 identifies itself by the device type qualifier 30h in INQUIRY
  byte 1 and reports no vendor or product; the preset sets `TypeModifier`
  30h and keeps the default strings.
- TAP-98: Multi-volume sets. When the host unloads the tape at the end of a
  volume (LOAD UNLOAD with LOAD clear, TAP-75), the device shall switch to
  the next image in the tape's image directory (TAP-11), reset as TAP-10.
  If there is none, it shall create an empty tape image named after the
  current one (TAP-36) and load it, so a save set continues on the next
  volume without preparing images in advance (OQ-TAP-9):
  - The next image is the one that sorts after the current one in its
    image directory (CFG-092) or, for an image found by its `TPn` prefix,
    among the files with that prefix (CFG-096).
  - A new volume is created when the current image is the last, is a
    file (not a folder tape), comes from an image directory or a prefix
    scan, is recorded up to early warning or beyond (a full volume,
    TAP-96), the host wrote to it since it was loaded (WRITE or WRITE
    FILEMARKS with a non-zero count, ERASE or COPY on a writable image),
    and `TapeCreateVolumes` is Yes. Otherwise TAP-99 applies.
  - The new name follows TAP-36 from the current name; an image found by
    prefix keeps its `TP`, ID character and LUN digit, so `TP5.tap` is
    followed by `TP5_001.tap`, then `TP5_002.tap`, and `SAVE1.TAP` in
    an image directory by `SAVE2.TAP`.
  - The firmware logs the unload, a created volume and the image loaded.
    Loading the next volume posts unit attention `06/2800` (NOT READY TO
    READY CHANGE, DSK-81, SCSI-2 7.9 a) for every initiator. The engine
    reports it as it reports every unit attention; the unit attention
    suppression quirk of `quirks.md` section 3 (`EnableUnitAttention`)
    keeps it from the host.
- TAP-99: Unload after the last volume. When the host unloads the tape
  (LOAD UNLOAD with LOAD clear, TAP-75) and no image follows the current
  one in its set (image directory CFG-092, ID prefix CFG-096, image list
  CFG-095, or the RAW mapping) and TAP-98 creates none, the tape shall
  keep its image and stay unloaded, as a drive does after an unload until
  the operator inserts a cartridge (SCSI-2 10.2.2: NOT READY "until a new
  volume is mounted or a load operation is successfully completed"; Tx85
  Owner's Manual EK-OTF85-OM-002, Unload button; TF/TZ 800-series loader,
  EK-TF857-SM-004 chapter 2, Automatic mode: "Operations stop if ... no
  cartridge is in the next sequential slot"):
  - TEST UNIT READY and medium-access commands end CHECK CONDITION
    `NOT READY` / `3A 00`. A host that waits for the next volume of a
    multi-volume set, such as VMS BACKUP at the end-of-volume labels of
    a save set, keeps waiting for it.
  - LOAD UNLOAD with LOAD set loads the image again at beginning of tape
    (TAP-75), GOOD, without unit attention.
  - The eject button loads the image again at beginning of tape and
    raises unit attention `28 00` (DSK-81); pressed again on the loaded
    tape, it moves to the next image of the set and wraps after the last
    (TAP-11, CFG-092).
  - Selecting an image for the target (web interface) loads that image
    (TAP-10).
  - The firmware logs that the tape stays unloaded.

### 1.10 Initiator-side tape imaging

- TAP-95: Imaging real tape drives in initiator mode is specified in
  `initiator.md` (INI-090). It produces SIMH TAP images
  (TAP-40): record lengths, filemarks and end of data survive, and the
  image plays back as the tape it came from.


### 1.11 Tandberg TDC 3820 personality

Behavior of a Tandberg Data SLR2 525MB (TDC 3820 MK2) QIC streamer, per the
TDC 4000 Series SCSI-2 Interface Functional Specification (Tandberg Data
423042, May 1997), chapters 8 (COPY), 10 (INQUIRY), 15/16 (MODE SELECT/MODE
SENSE), 24 (REQUEST SENSE) and appendix A. Everything not stated here
follows the generic tape requirements of this section.

- TAP-100: `[SCSIn] Device = TDC3820` shall select the personality for that
  target: device type tape, `TapeDensity` default `0x11` (QIC-525), block
  length 512. Explicit keys override these defaults.
- TAP-101: Standard INQUIRY (51 bytes, no firmware identification suffix):

  | Byte | Value |
  |---|---|
  | 0 | 01h (`7Fh` for LUN ≠ 0, TGT-101) |
  | 1 | 80h (RMB) |
  | 2 | 02h (ANSI version 2) |
  | 3 | 02h (response data format 2) |
  | 4 | 2Eh (additional length 46) |
  | 5–6 | 00h |
  | 7 | 18h (Sync, Link) |
  | 8–15 | `TANDBERG` |
  | 16–31 | ` TDC 3820` (leading space) padded with spaces |
  | 32 | PROM ID character `=` (Tandberg standard SCSI-2) |
  | 33–34 | PROM revision, two decimal ASCII digits |
  | 35 | PROM type `:` (released) |
  | 36–37 | option level, two decimal ASCII digits |
  | 38–44 | `CREATED` |
  | 45–50 | software date as six ASCII digits, month, day, year |

  Bytes 32–35 default to `=00:` and are replaced by the `Version` key;
  bytes 36–37 default to `00`; bytes 45–50 hold the firmware build date.
  `Vendor` and `Product` keys replace bytes 8–31 as usual (CFG-031).
- TAP-102: Density: MODE SENSE shall report the density of the loaded
  cartridge, which is `TapeDensity` (default 11h, QIC-525; 10h selects a
  QIC-150 cartridge, 0Fh QIC-120). MODE SELECT accepts density codes 00h
  (keep the current density), 0Fh, 10h and 11h; a non-zero code is reported
  from then on until the image is reopened (TAP-10). Any other density code
  → `ILLEGAL REQUEST` / `26 00`.
- TAP-103: Block length (manual sections 15.3.2 and 19.3). The block length
  is 512 bytes until the host selects another one, and fixed block mode is
  in effect on raw and record images alike, so MODE SENSE reports block
  length 512 and its data is accepted back by MODE SELECT (TGT-172).
  MODE SELECT accepts the block descriptor block lengths 000000h (variable
  block mode), 000200h (512) and, with density QIC-525 (the density of the
  same MODE SELECT if non-zero, else the current one), 000400h (1024);
  any other block length → `ILLEGAL REQUEST` / `26 00`. READ BLOCK LIMITS
  reports the limits of the current tape format: maximum 008000h and
  minimum 0001h for QIC-120 and QIC-150, maximum FFFFFFh and minimum 0001h
  for QIC-525. COPY moves 512-byte tape blocks whatever block length is
  selected (manual section 8.5, TAP-105). This is the drive's own
  behaviour per its manual, a device personality and not a quirk.
- TAP-104: REQUEST SENSE (chapter 24): 30 bytes of sense data, additional
  length (byte 7) 16h. Byte 0 70h, or F0h when the information field is
  valid; byte 1 segment number after a COPY error, else 0; byte 2 FILEMARK,
  EOM, ILI and sense key; bytes 3–6 information; bytes 8–9 source and
  destination sense pointers (0 unless set by TAP-106); bytes 12–13
  ASC/ASCQ; bytes 14–29 zero. After a COPY data transfer error the
  failing device's status byte follows at byte 30 and its sense data from
  byte 31, and the additional length is 17h + number of those sense bytes.
  Returned length = min(allocation length, 8 + additional length);
  allocation length 0 returns 4 bytes to a SCSI-1 host and no data to a
  SCSI-2 host, as TGT-78 states for every device (OQ-TAP-5).
- TAP-105: COPY parameter checks (chapter 8, appendix A), in addition to
  TAP-80…83; the error codes are those of the manual's error table:
  - a parameter list shorter than the 4-byte header → `ILLEGAL REQUEST` /
    `1A 00`; a last segment descriptor shorter than 12 bytes →
    `ILLEGAL REQUEST` / `1A 00` with the segment number in byte 1;
  - a tape ID/LUN that is not this target with LUN 0 → `ILLEGAL REQUEST` /
    `26 00`;
  - stream block length other than 0200h or 0000h → `ILLEGAL REQUEST` /
    `26 00`;
  - a disk block size other than 256, 512, 1024, 2048 or 4096 →
    `ILLEGAL REQUEST` / `00 00`;
  - segment descriptor byte 0 bit 3 (CAT, catenate) set in the last
    segment → `ILLEGAL REQUEST` / `26 00`.
- TAP-106: COPY execution: a segment whose byte count is not a multiple of
  512 is an inexact segment. With CAT set, the remainder is carried over
  and combined with the data of the next segment into whole 512-byte tape
  blocks. With CAT clear and PAD clear, or when the total of all segments
  is not a multiple of 512, the command ends `ILLEGAL REQUEST` / `26 00`
  for that segment without transferring its data. With PAD set, TAP-85/86
  apply (TAMOS has been verified with PAD honored; the manual itself
  requires PAD = 0). Errors during the transfer end with sense key `COPY
  ABORTED`, the segment number in byte 1 and the information field set to
  the disk blocks of the segment not yet copied:
  - tape-side errors (filemark, end of data, end of medium, tape read or
    write failure) → ASC/ASCQ `44 00`, with status 02h at byte 30 and from
    byte 31 the tape's internally generated sense (manual section 8.8, 15
    bytes): 70h, 00h, FILEMARK/EOM/ILI and sense key as TAP-50/51 would
    report them, four 00h, 07h, four 00h, ASC, ASCQ, 00h; destination
    (backup) or source (restore) sense pointer = 30;
  - disk-side errors (range beyond the image, read or write failure, write
    protection) → ASC/ASCQ `00 00`, with status 02h at byte 30 and the
    sense data the disk target would report for the equivalent READ or
    WRITE (block/optical document) from byte 31, source (backup) or
    destination (restore) sense pointer = 30.
- TAP-107: The TDC 3820 disconnects during COPY (appendix A); this
  personality holds the bus for the whole COPY (TGT-7) and does not require
  the disconnect privilege. Disconnect support is open question OQ-TAP-1.

---

## 2. Printer (PRN-)

Emulation of the Apple LaserWriter IISC (Personal LaserWriter SC) SCSI
printer. Print jobs are captured to files on the SD card for off-line
conversion.

- PRN-1: A target becomes a printer when a directory named `PRn` (n = ID
  character) exists at the SD root, or an image file whose name starts with
  `PR` + ID character exists (a placeholder of any size, including empty), or
  `[SCSIn] Type = 9`. The spool directory `/PRn`, n being the same ID
  character as in the registration name (`/PRA` for ID 10), shall be
  created if missing.
- PRN-2: INQUIRY: peripheral device type 02h; byte 2 (ANSI version) = 0; byte 3
  (response format) = 0; additional length byte 4 = 1Fh; vendor `APPLE`,
  product `PERSONAL LASER`, revision `1.00` (also under Apple quirks); followed
  by 8 vendor-specific bytes at offsets 36–43:
  `00 00 00 FE 20 27 20 FF` (returned when the allocation length allows). No
  firmware identification suffix.
- PRN-3: Spool file format: a sequence of records, each = the 6-byte CDB of
  the command, a 4-byte big-endian payload length, and the payload.
- PRN-4: Spool files shall be named `/PRn/print_NNNN.bin`, NNNN = 4-digit
  zero-padded decimal sequence number. The first number used after startup (or
  after a change of printing target) shall be one more than the highest number
  found in existing `print_*` names in the spool directory (case-insensitive
  prefix match), or 0.
- PRN-5 FORMAT (04h): CDB byte 4 = parameter length L. L = 0 → record with
  empty payload, GOOD. Otherwise receive L bytes (timing data, contents
  irrelevant), record them, GOOD.
- PRN-6 SETUP (06h, page setup): CDB byte 4 = L (normally 8). L = 0 → empty
  record, GOOD. Otherwise receive L bytes and record them. The payload is
  y-offset, x-offset, width, height (16-bit big-endian each). When both
  offsets are 0 the firmware may log the recognized printable area:
  2400×3175 US Letter, 2000×3750 US Legal, 2400×3375 A4, 2000×2825 B5,
  1136×2725 #10 envelope, otherwise "Custom".
- PRN-7 Band data (05h, the READ BLOCK LIMITS opcode reused by the printer):
  the target shall receive a 10-byte header in DATA OUT — x1, y1, x2, y2
  (16-bit big-endian) and 2 bytes of flags/padding — then, without a phase
  change, continue receiving the mask: ceil((x2 − x1)/8) × (y2 − y1) bytes (0
  when x2 ≤ x1 or y2 ≤ y1). The host writes the mask blind, so the target must
  not disconnect between header and mask. The record payload = header + mask,
  with length 10 + mask bytes. GOOD.
- PRN-8 PRINT (0Ah): CDB byte 5 bit 7 = "print the page". If band data has
  been written to the current spool file: record the PRINT command (empty
  payload); if bit 7 is set, close the spool file (the next recorded command
  starts a new file) and clear the band-data state, so that the next file
  counts as having no band data until a band is written. If no band data has
  been written, do nothing. GOOD in all cases.
- PRN-9: Any recorded command opens a new spool file if none is open. A spool
  file that has received no band data and has had no write for 10 seconds
  shall be deleted (and its sequence number reused) at the next attempt to
  record; this removes the trailing SETUP the Mac driver sends after PRINT.
- PRN-10: READ(6) 08h, READ(10) 28h, WRITE(10) 2Ah and READ CAPACITY 25h →
  `ILLEGAL REQUEST` / `20 00`. All other opcodes (INQUIRY, REQUEST SENSE,
  TEST UNIT READY, MODE SENSE/SELECT, …) go to the generic handlers.
- PRN-11: Parity errors during printer data-out shall be ignored.
- PRN-12: One spool slot is shared by all printer targets; when a different
  target records, the previous target's file shall be flushed and closed.
- PRN-13: Spool writes shall be flushed (synced) when a file is closed.

---

## 3. Network (NET-)

### 3.1 Availability and registration

- NET-1: Network devices exist only on network-capable boards: Pico W and
  Pico 2 W modules, Ultra (narrow) boards with an RM2 WiFi module that
  answers the boot-time probe, and the scsi-spork board with an RM2 module
  or an Ethernet controller (PLT-158). Ultra Wide boards have none. On other hardware,
  network images shall be ignored with a log message.
- NET-2: A DaynaPORT device is registered by an image whose name starts with
  `NE` + ID character (e.g. an empty `NE4.hda`), or `Type = 6`. An Amiga
  network device uses prefix `AM`, or `Type = 8`. The file contents are
  unused; empty files are valid.
- NET-3: The WiFi hardware shall be started, with the effective MAC address
  (NET-9), when a network device uses WiFi (NET-45) or the web interface
  uses WiFi (WEB-30); otherwise it is powered down. With an SSID configured
  (BCF-32) it joins that network (NET-11). A network device without an
  SSID logs a hint to configure WiFi through the board configuration.
  An SSID without a network device and with the web
  interface off over WiFi logs that no SCSI ID is assigned to a network
  device, suggests creating `NEx.hda`, and powers the WiFi hardware down.
- NET-4: On Ultra boards with an RM2 present, the system clock shall be forced
  to the `WifiRM2` speed grade regardless of `SpeedGrade` (the module stops
  answering at higher clocks), with a log message.

### 3.2 Configuration keys

The keys are board configuration (`[wifi]`, BCF-21); the card's
`[SCSI]` keys below apply while the board has no WiFi network (BCF-32).

- NET-5: `WiFiSSID` — SSID to join at startup (max 32 characters).
- NET-6: `WiFiPassword` — passphrase (8–63 characters) or 64-hex-digit PSK,
  up to 64 characters. Empty means an open network. A longer value shall be
  rejected with an error log and no join. `WiFiSSID` accepts up to 32
  characters.
- NET-7: `WiFiSecurity` — `WPA2` (default; WPA/WPA2 mixed PSK), `WPA2AES`,
  `WPA3` (SAE), `WPA3WPA2` (WPA3/WPA2 transition); case-insensitive; unknown
  values log a message and use `WPA2`. Used for all joins with a non-empty
  passphrase.
- NET-7a: With `WPA2`, a join the WiFi chip ends as failed (status 1) is
  tried once more at once with WPA key management. Rationale: the chip
  takes one key management per join and skips a WPA-only (TKIP) network as
  an RSN mismatch; offering WPA and WPA2 together made it skip WPA2
  networks too. On the rig's lab access point, WPA-only, WPA/WPA2, WPA2,
  WPA2 with a 64-digit key, a hidden network and WPA3 transition networks
  join with `WPA2`; WPA3-only networks with `WPA3`.
- NET-8: `WiFiMACAddress` — six hex bytes separated by colons
  (`xx:xx:xx:xx:xx:xx`); invalid format logs an error and uses the default.
- NET-9: Default MAC: `00:80:19:C0:FF:EE` (DaynaPORT OUI), with the last
  three bytes replaced by bytes 3–5 of the board's unique ID when all three
  are non-zero. The effective MAC shall be programmed into the WiFi chip,
  logged, and reported by the MAC commands.
- NET-10: Network devices shall always use their built-in INQUIRY identity
  defaults, ignoring system-wide default `Vendor`/`Product`/`Version`
  strings.

### 3.3 WiFi link behavior

- NET-11: At startup, with an SSID configured, the device shall start an
  asynchronous join (open auth when no password).
- NET-12: Reconnection: when the link is down (not for bad-auth), an SSID is
  configured and the bus is free, retry joining after 10 s, doubling the
  interval after each attempt, at most 5 attempts; an explicit join from the
  host resets the counter and interval. A link reaching join state resets the
  counter. Reconnection uses the credentials of the most recent successful
  or attempted join: a host JOIN (NET-36) replaces the configuration-file
  SSID, passphrase and security for reconnection until reboot.
- NET-13: Log once per status change: bad authentication (naming the
  `WiFiPassword` and `WiFiSecurity` settings), SSID not found, connection
  failed, connected without IP. If association has not completed 30 s after a
  join started, log a hint to check `WiFiSecurity`. Log successful connection
  and disassociation.
- NET-13a: A failed connection names the status the WiFi chip ended the
  join with, its number and meaning (failed, timed out, aborted, not
  acknowledged), so a refused association tells apart from a weak signal.
- NET-13c: Before a restart of the board (from the web page or the
  console, a firmware update, the boot loader), a joined WiFi link shall
  leave the network, waiting at most 300 ms for the chip, so the access
  point ends the association at once. Rationale: on the rig, a series of
  restarts without leaving was followed by refused joins (status 1) and
  pings answered seconds late, until the access point dropped the stale
  associations.
- NET-13d: Right after a join the link may read down until the network
  stack has polled the driver; for up to 3 s that is no loss of the
  connection. Rationale: the board logged "connection lost, joining
  again" within 3 ms of "joined" on many starts and associated twice.
- NET-13e: A transfer of up to 256 bytes on the bus to the WiFi chip
  (a register, the status, a short received frame such as a TCP
  acknowledgement) runs to its end without letting other work of core 1
  in between; longer frames let it in while the bus moves them.
  Rationale: on the rig, the network stack and the HTTP workers took
  their turns at each of the several waits per received
  acknowledgement, so it reached the stack 1.4 ms after the chip's
  interrupt on average; with the short transfers kept together, a
  download's 8 KiB pieces left in 11.6 instead of 12.8 ms.
- NET-14 (LED, Pico W LED): one long blink (200 ms) at network init, one short
  blink (75 ms) when a join starts, three short blinks on connection;
  between them the LED is the status LED (PLT-081, PLT-082). On a
  wireless module the join holds the CYW43 chip, so the LED keeps the
  level it has when the join starts until the join returns.
- NET-15: Received Ethernet frames shall be queued only while the interface
  is enabled (NET-23). Each queued frame shall be padded with zeros to 60
  bytes when shorter, followed by a 4-byte CRC-32 (IEEE 802.3, appended least
  significant byte first); the stored length includes the CRC. Frames longer
  than 1516 bytes shall be dropped. The queue holds 20 frames in a ring; when
  it is full, a newly received frame shall be dropped (and counted in the
  log) and the queued frames kept.
- NET-16: Frames sent by the host shall be transmitted unchanged.

### 3.3b Sharing the WiFi link with the board

The WiFi chip joins as one station with one MAC address, the effective
MAC of NET-9. The board's own network stack (web interface, mDNS, NTP)
and the host behind a network device use it together.

- NET-51: While a network device uses WiFi, the WiFi link passes each
  received frame:
  - an ARP packet whose target protocol address is the board's IPv4
    address to the board's stack;
  - an IPv4 packet to the board's IPv4 address to the board's stack;
  - a DHCP packet to UDP port 68 to both, each DHCP client ignoring the
    answers to the other's transaction;
  - an IPv6 packet to one of the board's IPv6 addresses (its link-local
    address) to the board's stack;
  - broadcast frames to both;
  - multicast frames to the board's stack when it joined the group
    (mDNS, the IPv6 all-nodes and solicited-node groups), and to the
    device's queue when the host added the address (NET-22) or the
    frame is a broadcast-like IPv4 multicast to 224.0.0.1;
  - every other frame addressed to the effective MAC to the device's
    queue (NET-15).
  Rationale: the access point accepts frames from the associated MAC
  alone, so the host's frames carry the same source MAC as the board's;
  the IP address tells them apart.
- NET-52: While a network device uses WiFi, the board's DHCP client
  sends a client identifier (DHCP option 61) of its own: type 0 followed
  by `spork-` and the board's unique name (BCF unique name), so a DHCP
  server that keys its leases on the client identifier gives the board
  and the host different addresses although both send the same hardware
  address. Without a network device the board sends none, as before.
- NET-53: A network device starts the WiFi chip at boot also when the
  web interface keeps it off (no network or no web password, WEB-39):
  with an SSID it joins (NET-11); without one it waits for a JOIN from
  the host (NET-36) or the Board tab (WEB-156).
- NET-54: The network devices are served on the RP2350 (Pico 2 W). On
  the RP2040 (Pico W) the receive queue of NET-15 does not fit beside
  WiFi in its region (BCF-48); a network image there logs that network
  devices need a Pico 2 W and is not served.
- NET-55: At most one network device is served; a second one logs that
  only one network device is served and is not served.

### 3.3a Ethernet link (scsi-spork board)

- NET-45: Network devices shall use Ethernet when the board has an
  Ethernet controller (PLT-158) and `[ethernet] network-devices` is true
  (BCF-21); otherwise they use WiFi. A network device on Ethernet needs
  no WiFi network.
- NET-46: On Ethernet the controller runs in raw-frame mode with its own
  MAC filter off. The firmware passes each received frame:
  - addressed to the board's own MAC (WEB-47) to the board's network
    stack;
  - addressed to a network device's effective MAC (NET-9) to that
    device's receive queue;
  - broadcast frames to both;
  - multicast frames to the board's stack when it joined the group, and
    to a device's queue when the host added the address (NET-22).
  Every other frame is dropped.
- NET-47: Frames sent by the host go out unchanged (NET-16), with the
  source MAC the host wrote.
- NET-48: On boards with PSRAM (HW-2) the receive queue of NET-15 lies in
  the PSRAM and holds 64 frames; the drop rules of NET-15 apply.
- NET-49: The WiFi vendor commands (NET-30 to NET-37) on a network device
  that uses Ethernet follow open question OQ-NET-1.
- NET-50: The link LEDs of the jack (HW-45) show the link and activity;
  the status LED (PLT-157) does not show network traffic.

### 3.4 DaynaPORT SCSI/Link command set

- NET-17: INQUIRY: peripheral device type 03h (processor); byte 2 = 01h;
  vendor `Dayna`, product `SCSI/Link`, revision `2.0f`; no firmware
  identification suffix. INQUIRY, REQUEST SENSE and RESERVE/RELEASE are
  handled generically; every other opcode
  goes to the network handler, which completes unknown
  opcodes (including TEST UNIT READY and READ CAPACITY) with GOOD and no data.
- NET-18 READ(6) 08h — receive packets. Allocation size = CDB bytes 3–4.
  - Size = 1 → CHECK CONDITION `ILLEGAL REQUEST` / `24 00`.
  - Queue empty → send 6 zero bytes, GOOD.
  - Otherwise, for each packet sent: a 6-byte header — bytes 0–1 = packet
    length (including CRC), bytes 2–4 = 0, byte 5 = 10h if another packet
    follows in this same transfer, else 0 — then ~75 µs pause, then the packet
    bytes; between packets ~300 µs pause. All in one DATA IN phase.
  - CDB byte 5 bit 6 clear (polled mode, e.g. 80h; classic Mac SCSI Manager
    with VM): exactly one packet per READ.
  - Bit 6 set (C0h; SCSI Manager 4.3 blind mode): further packets while the
    queue is non-empty, stopping before total + 1530 would exceed the
    allocation size and once 3060 bytes have been sent.
  - GOOD.
- NET-19 WRITE(6) 0Ah — send packets. CDB byte 5 = 0: one packet of length =
  CDB bytes 3–4. Byte 5 ≠ 0: repeated 4-byte preambles (bytes 0–1 = length),
  each followed by that many bytes, terminated by a preamble with length 0.
  Lengths above 1520 are clamped. Parity errors are logged only. GOOD.
- NET-20 09h — return 18 bytes: MAC (6) followed by three 32-bit zero
  counters, truncated to the allocation length (CDB byte 4).
- NET-21 0Ch (set interface mode), 80h (set mode), 1Ah (mode sense) → GOOD,
  no data.
- NET-22 0Dh — add multicast address: receive CDB bytes 3–4 bytes; the first
  6 are a multicast MAC to add to the receive filter. GOOD.
- NET-23 0Eh — enable/disable: CDB byte 5 bit 7 set enables the interface and
  empties the receive queue; clear disables it.
- NET-24 40h — set MAC: receive 6 bytes and ignore them. GOOD.

### 3.5 WiFi vendor commands (opcode 1Ch, sub-command in CDB byte 1)

Shared by DaynaPORT and Amiga devices. Size = CDB bytes 3–4.

- NET-30: Network entry structure (74 bytes, packed): SSID 64 bytes
  (NUL-terminated), BSSID 6 bytes, RSSI signed 8-bit dBm, channel 8-bit, flags
  8-bit (bit 0 = network uses authentication), 1 pad byte.
- NET-31 01h SCAN: start a scan, clearing the result list; return 1 byte: 01h
  if started, else the negative error as a signed byte (e.g. FFh when a scan
  is already running).
- NET-32 02h COMPLETE: return 1 byte: 01h if no scan is running, else 00h.
- NET-33 03h SCAN RESULTS: if a scan is running or size < 2 →
  `ILLEGAL REQUEST` / `24 00`. Return a 2-byte big-endian byte count followed
  by that many bytes of entries (whole entries only, truncated to fit
  size − 2). Empty list → `00 00`.
- NET-34: Scan results: up to 10 entries; results with empty SSIDs are
  ignored; the same SSID occupies one entry (channel/RSSI from the strongest
  result, BSSID from the latest, auth flag if any result needs auth); when the
  list is full a stronger network is inserted in RSSI order, pushing the
  weakest out.
- NET-35 04h INFO: return 2-byte length (00 4A) followed by one entry for the
  current association: SSID (up to 32 characters), the real BSSID of the
  access point, current RSSI, channel, and flags bit 0 set only when the join
  used a passphrase and the link has reached at least join state.
- NET-36 05h JOIN: size must be exactly 130, else CHECK CONDITION
  `ILLEGAL REQUEST` / `24 00` without data phase. Receive: SSID 64 bytes, key
  64 bytes, channel 1 byte, pad 1 byte. Each field shall be NUL-terminated
  by the device even when the host fills all 64 bytes (a 64-digit hex PSK).
  An SSID longer than 32 characters → CHECK CONDITION `ILLEGAL REQUEST` /
  `26 00`. Start a join (open auth if key empty, else per
  `WiFiSecurity`), reset reconnect state, GOOD. The credentials are not saved
  to the configuration file.
- NET-37: Unknown sub-commands → GOOD, no data.

### 3.6 Amiga network device (prefix `AM`)

- NET-40: INQUIRY: type 03h, byte 2 = 01h, vendor `AmigaNET`, product
  `SCSI/Link`, revision `1.0f`, followed by the firmware identification
  suffix (TGT-97). Unknown opcodes go to the generic handlers.
- NET-41 READ(6) 08h: size = CDB bytes 3–4; size < 1520 →
  `ILLEGAL REQUEST` / `24 00`.
  - Batch mode (CDB byte 2 bit 6): queue empty → 4 zero bytes. Else a 4-byte
    header (bytes 0–1 packet count, byte 2 = 1 if packets remain queued else
    0, byte 3 = 0) followed by packets as 2-byte length + data, both without
    the 4-byte CRC, while (size − used) > length + 2.
  - Non-batch: queue empty → 6 zero bytes. Else 6-byte header as NET-18
    (length including CRC, at least 64, clipped to size − 6; byte 5 = 10h if
    more queued) + one packet; sent as header, ~80 µs pause, data.
- NET-42 1Ch/08h (alternate read): same data as READ(6), sent in one DATA IN
  transfer; when (CDB byte 2 & BFh) = A8h, the length is padded with zero
  bytes to at least 90 bytes and to 90 + a multiple of 24, but never beyond
  the allocation size.
- NET-43 WRITE(6) 0Ah: size = CDB bytes 3–4. Batch mode (byte 2 bit 6): size
  < 4 → `ILLEGAL REQUEST` / `24 00`; receive `size` bytes: 2-byte packet count,
  then per packet 2-byte length + data; stop on inconsistency. Non-batch:
  receive `size` bytes, send as one frame. GOOD.
- NET-44: 0Dh, 1Ah, 0Eh as DaynaPORT (0Eh ends GOOD). 1Ch sub-commands 01h–05h
  as NET-31…36; 09h → 6-byte MAC; 0Bh → 12 bytes: bytes 0–1 maximum receive
  buffer (min(buffer size, FFFCh)), bytes 2–3 maximum packets per batch (16),
  bytes 4–5 zero, bytes 6–11 MAC.

