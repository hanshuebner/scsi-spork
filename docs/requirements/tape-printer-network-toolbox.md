# Tape, printer, network and Toolbox

Behavioral requirements for the sequential-access (tape) device, the
LaserWriter-style printer, the network devices (DaynaPORT SCSI/Link
emulation and the Amiga network variant, with their WiFi control commands),
and the BlueSCSI Toolbox vendor commands.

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
  `platform-config-initiator.md`. This document states only what is specific
  to the device classes below, or where they differ.

---

## 1. Tape (TAP-)

### 1.1 Device identity and registration

- TAP-1: A tape device shall report peripheral device type 01h
  (sequential-access) in byte 0 of standard INQUIRY data and set the RMB
  (removable) bit in byte 1 (ORed with the configured type modifier).
- TAP-2: Default INQUIRY strings shall be vendor `BLUESCSI`, product `TAPE`,
  revision = the board's platform revision string. When the system uses Apple
  quirks, the defaults shall be vendor `BlueSCSI`, product `APPLE_TAPE`. The
  per-device `Vendor`, `Product`, `Version` keys shall override them.
- TAP-3: Standard INQUIRY for a tape shall carry the BlueSCSI identification
  suffix described in TBX-2 (it is not suppressed for tapes).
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
    one; default `0x13` (DDS). Example: `0x10` (QIC-150) for a Tandberg
    TDC 3820, `0x11` (QIC-525).
  - `TapeCapacityMB` — tape length limit in units of 2^20 bytes; `0` (default)
    means unlimited.
- TAP-9: Tape devices shall participate in eject-button assignment like other
  removable devices.
- TAP-10: Every time a tape image is (re)opened the tape state shall be reset:
  head at beginning of tape, filemark/EOM sense flags cleared, current tape
  file = first, record-format detection (TAP-40) re-run.
- TAP-11: An eject (eject button, or LOAD UNLOAD with the LOAD bit clear,
  TAP-75) shall switch to the next image in the tape image directory, as for
  other removable devices.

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
    code byte as the selected density;
  - when the block descriptor's block length is 0, select variable block mode
    and keep the current fixed block length unchanged;
  - when the block length is non-zero and within 64–8192, select fixed block
    mode with that block length;
  - when the block length is non-zero and outside 64–8192, fail with
    `ILLEGAL REQUEST` / `26 00` (invalid field in parameter list). (Buffered
    mode and density are stored before this check.)
  - A parameter list shorter than its header, or a block descriptor length
    exceeding the received data, shall fail with `ILLEGAL REQUEST` / `1A 00`.
  - VMS mounts a tape by sending block length 0; this must succeed.
- TAP-14: MODE SENSE(6)/(10) on a tape shall return a mode parameter header
  with medium type 0, device-specific parameter = WP bit (80h, set when the
  image is not writable) ORed with the stored buffered mode bits, and (unless
  DBD) one 8-byte block descriptor containing:
  - density code = selected density if non-zero, else `TapeDensity`;
  - number of blocks = 0;
  - block length = 0 in variable block mode, else the live block length.
- TAP-15: "Variable block mode" is in effect when the host selected it, or
  when the host has selected nothing and the image is a record-structured
  image (TAP-40). Fixed mode is in effect when the host selected a non-zero
  block length, or when nothing was selected and the image is raw.
- TAP-16: MODE SENSE page 10h (device configuration) shall be returned for
  page code 10h or 3Fh, 16 bytes: `10 0E 00 00 00 00 00 01 00 10 00 00 00 00
  00 00` (active format 0, active partition 0, write delay 1 × 100 ms,
  default gap 0, EOD generation byte 10h, no compression). With PC=01b
  (changeable) all bytes after the header shall be zero.
- TAP-17: The notch page (0Ch) shall not be returned for tapes. The other
  generic pages (01h, 02h, 03h, 04h, 07h, 08h, 0Ah, 00h, and the Toolbox page
  31h, TBX-3) are returned for tapes as for disks.

### 1.3 Sense data

- TAP-18: Standard (fixed-format) sense data for a tape shall always have the
  VALID bit set (byte 0 = F0h), byte 2 = sense key | FILEMARK (80h) | EOM
  (40h) | ILI (20h), bytes 3–6 = 32-bit information field (two's complement
  for negative residues), byte 7 = 10 (additional length), bytes 12–13 =
  ASC/ASCQ. Sense data shall be cleared after it is reported by REQUEST SENSE.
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
- TAP-21: EOM shall mean only the physical end or beginning of the medium:
  it is set for (a) a write or COPY refused because it would cross
  `TapeCapacityMB`, (b) a reverse SPACE that reaches beginning of tape. It
  shall not be set for end of data.
- TAP-22: With the OMTI quirk on a tape, REQUEST SENSE shall return the
  non-standard OMTI layout: allocation length clamped to 4–12 bytes, zero
  filled; byte 0 = 10h (tape exception) for UNIT ATTENTION, BLANK CHECK, and
  ILLEGAL REQUEST with `21 00`; 20h for invalid opcode; 04h for NOT READY; 11h
  for other non-zero keys; 00h for NO SENSE; bytes 1–3 = LUN bits from the
  CDB and a 21-bit LBA; and in the extra tape bytes: byte 11 = 88h for BLANK
  CHECK, byte 5 = 81h for UNIT ATTENTION, byte 4 = 81h for ILLEGAL REQUEST
  `21 00`.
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
    case-insensitive name. Sub-directories, hidden files, names not starting
    with a letter or digit, and names with an extension the generic image
    filter ignores (text, ini, cue, archive and audio extensions such as
    `.txt`, `.ini`, `.cue`, `.zip`, `.tar`, `.gz`, `.wav`, …) are not part of
    the tape.
- TAP-31: An empty folder tape shall get an empty file `tape.000` created when
  the image is opened.
- TAP-32: A tape whose only tape file is empty is **blank**: it holds no
  filemark; a read at beginning of tape reports end of data (BLANK CHECK).
  A single filemark written on a blank tape shall not be stored (the tape stays
  blank); the first data block or a second filemark makes it non-blank.
- TAP-33: The head position shall be an absolute block count from beginning
  of tape across all tape files (filemarks do not occupy a position). The
  device also tracks the index of the current tape file; an index equal to the
  number of tape files means "behind the last filemark".
- TAP-34: When the host writes data behind the last filemark: on a folder tape
  a new tape file shall be created (named per TAP-36); on a single-file tape
  the data extends the single file (a warning is logged; the filemark moves to
  the new end).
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
  name is too long, the write shall fail with `VOLUME OVERFLOW` / `00 00`
  with EOM set; if the file cannot be created, `MEDIUM ERROR` / `0C 02`; if it
  cannot be opened, `MEDIUM ERROR` / `3A 00`.
- TAP-37: If a folder tape's next file cannot be found or opened when needed,
  the command shall fail with `MEDIUM ERROR` / `3A 00`.

#### Commands on raw images

- TAP-50 READ(6) (08h): CDB byte 1 bit 0 FIXED, bit 1 SILI; bytes 2–4 transfer
  length.
  - FIXED=1: transfer length = number of blocks.
  - FIXED=0: one block of the live block length is transferred; length 0 is a
    no-op with GOOD; a length smaller than the block length without SILI shall
    fail with `ILLEGAL REQUEST` / `24 00`; a larger length is not an error.
  - If the read would pass the end of the current tape file, the blocks up to
    the end shall be transferred, then: if a filemark remains to be reported,
    the head moves into the next tape file and the command ends CHECK CONDITION
    `NO SENSE` / `00 00` with FILEMARK set; otherwise (end of data, including a
    blank tape) CHECK CONDITION `BLANK CHECK` / `00 00`. In both cases the
    information field = untransferred amount: blocks not read (FIXED=1) or the
    requested byte count (FIXED=0).
  - A read that ends exactly at the end of a tape file shall return GOOD; the
    following read reports the filemark.
  - No image open: CHECK CONDITION `MEDIUM ERROR` / `3A 00` with FILEMARK set.
- TAP-51 WRITE(6) (0Ah): CDB as READ (bit 0 FIXED).
  - FIXED=0: length 0 → GOOD no-op; any other length must equal the live block
    length, else `ILLEGAL REQUEST` / `24 00`; one block is written.
  - Before writing, if `TapeCapacityMB` is non-zero and (head + blocks) × block
    length would exceed it, nothing shall be written and the command fails
    `VOLUME OVERFLOW` / `00 00`, EOM set, information = blocks (FIXED=1) or
    byte count (FIXED=0).
  - Read-only image: `DATA PROTECT` / `27 00`.
  - Data is then written at the head after the cut of TAP-35 and the head
    advances by the blocks written.
- TAP-52 WRITE FILEMARKS (10h): bytes 2–4 count.
  - Count 0: flush buffered data to the SD card, GOOD (no write-protect
    check).
  - Otherwise: cut at head (read-only → `DATA PROTECT` / `27 00`). If the head
    is inside a tape file, the end of that file is the first filemark. Each
    further filemark creates a new empty tape file on a folder tape; on a
    single-file tape further filemarks are not stored (logged). The head ends
    behind the last filemark written. GOOD.
  - The WSmk (setmark) bit is ignored on raw images.
- TAP-53 SPACE (11h): byte 1 bits 2–0 code, bytes 2–4 count as 24-bit two's
  complement (negative = toward beginning of tape).
  - Code 0 (blocks): moves within the current tape file. Forward past the end
    of the file: head stops behind the filemark (in the next file),
    CHECK CONDITION `NO SENSE` / `00 00` FILEMARK set, information = blocks not
    spaced; at end of data instead `BLANK CHECK` / `00 00` with the same
    information. Backward past the start of the file: if a previous file exists,
    head stops at the end of the previous file (beginning-of-tape side of the
    filemark), `NO SENSE` FILEMARK set, information = magnitude of blocks not
    spaced; at beginning of tape, head at 0, `NO SENSE` / `00 00` with EOM set,
    information = magnitude not spaced. Count 0 → GOOD.
  - Code 1 (filemarks): forward over `count` filemarks; if fewer remain, head
    goes behind the last filemark, `BLANK CHECK` / `00 00`, information = count
    not spaced. Backward: the head ends at the end of the tape file preceding
    the last filemark passed; beyond beginning of tape, head at BOT, EOM set,
    `NO SENSE` / `00 00`, information = magnitude not spaced.
  - Code 3 (end of data): head goes behind the last filemark; GOOD.
  - Other codes (including setmarks): `ILLEGAL REQUEST` / `24 00`.
- TAP-54 LOCATE (2Bh): bytes 3–6 block address. On raw images the address is a
  position within the currently loaded image file: an address ≥ the file's
  block count fails `ILLEGAL REQUEST` / `21 00`; otherwise the head moves there
  after a ~10 ms delay, GOOD. (See open question Q-T3.)
- TAP-55 READ POSITION (34h): returns 20 bytes: byte 0 = BOP (80h) when the
  head is at 0, ORed with EOP (40h) when `TapeCapacityMB` is non-zero and
  head × block length ≥ the limit; bytes 1–3 zero; bytes 4–7 first block
  location = head position; bytes 8–11 last block location = head position;
  bytes 12–19 zero.
- TAP-56 READ BLOCK LIMITS (05h): returns 6 bytes: byte 0 = 0, bytes 1–3
  maximum block length = live block length, bytes 4–5 minimum block length =
  live block length.
- TAP-57 VERIFY (13h): BYTCMP (byte 1 bit 1) set → `ILLEGAL REQUEST` / `24 00`.
  Otherwise GOOD and the head advances by the transfer length (FIXED=1) or by
  1 block (FIXED=0), without checking data.
- TAP-58 ERASE (19h): cut the tape at the head (TAP-35); read-only →
  `DATA PROTECT` / `27 00`; GOOD. The head does not move. LONG/IMMED ignored.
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

Every command below except READ BLOCK LIMITS and READ POSITION shall clear
the FILEMARK, EOM and ILI flags and the information field first.

- TAP-60 READ(6):
  - FIXED=1 while in variable block mode → `ILLEGAL REQUEST` / `24 00`.
    FIXED=1 and SILI=1 together → `ILLEGAL REQUEST` / `24 00`.
    Length 0 → GOOD, no motion. FIXED=0 is accepted in fixed block mode.
  - Variable (FIXED=0): read the next object. Data record: transfer
    min(record length, requested length) bytes; the head moves behind the
    whole record. If the record has class 8: `MEDIUM ERROR` / `11 00`,
    information = requested − transferred. Else if record length ≠ requested
    and SILI=0: CHECK CONDITION `NO SENSE` / `00 00`, ILI set, information =
    requested − record length as signed 32-bit (negative for an overlength
    record). Else GOOD.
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
- TAP-62 WRITE FILEMARKS: WSmk set → `ILLEGAL REQUEST` / `24 00`; read-only →
  `DATA PROTECT` / `27 00` (also for count 0); count 0 → GOOD (flush only);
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
  → `ILLEGAL REQUEST` / `24 00`; length 0 → GOOD. Otherwise space forward over
  `length` objects (FIXED=1) or one object (FIXED=0) as SPACE code 0 does;
  information on failure = remaining count (fixed) or the requested length
  (variable).
- TAP-65 ERASE: read-only → `DATA PROTECT` / `27 00`; truncate the image at
  the head; flush; GOOD (failure → `MEDIUM ERROR` / `0C 00`).
- TAP-66 REWIND: head to beginning of tape; GOOD.
- TAP-67 READ BLOCK LIMITS: byte 0 = 0, bytes 1–3 = format maximum (TAP:
  FF FF FF, TPC: 00 FF FE), bytes 4–5 = 00 01; independent of block mode.
- TAP-68 LOCATE (2Bh): CP bit (byte 1 bit 1) with partition byte 8 ≠ 0 →
  `ILLEGAL REQUEST` / `24 00`. Otherwise move the head in front of the object
  with block number = bytes 3–6 (BT bit ignored). If end of data comes first,
  the head stays at end of data and the command ends `BLANK CHECK` / `00 05`,
  information 0.
- TAP-69 READ POSITION: 20 bytes; byte 0 = BOP (80h) when block number is 0,
  ORed with EOP (40h) when the image size limit is reached at the head; bytes
  4–7 and 8–11 = block number; others 0.
- TAP-70 COPY / COPY AND VERIFY on a record image → `ILLEGAL REQUEST` /
  `20 00` without a data-out phase.

### 1.6 Commands common to both image kinds

- TAP-75 LOAD UNLOAD (1Bh): the head shall be positioned at beginning of tape
  (both raw and record state), then the generic START STOP UNIT medium
  handling applies: byte 4 bit 0 (LOAD) set → load/close; clear → eject and
  switch to the next image of the tape image directory (TAP-11).
- TAP-76: INQUIRY, REQUEST SENSE, TEST UNIT READY, MODE SENSE/SELECT,
  RESERVE/RELEASE and the Toolbox opcodes (D0h–DAh, when enabled) shall be
  handled by the generic layers before the tape handler.
- TAP-77: Opcodes not listed for tapes shall fall through to the generic
  command handling.

### 1.7 COPY and COPY AND VERIFY (copy manager)

The tape acts as copy manager for segments between itself and a disk emulated
by the same BlueSCSI (SCSI-2 COPY, function codes 00h and 01h). This is how
TAMOS on a Nixdorf 8870 Quattro/46 backs up and restores a disk.

- TAP-80: CDB: COPY (18h) — byte 1 bit 0 PAD, bytes 2–4 parameter list
  length. COPY AND VERIFY (3Ah) — byte 1 bit 0 PAD (BYTCHK bit 1 ignored),
  bytes 3–5 parameter list length. COPY AND VERIFY behaves exactly as COPY
  (the destination is an image file; there is nothing further to verify).
- TAP-81: Parameter list length 0 → GOOD, no data phase. Length > 256 →
  `ILLEGAL REQUEST` / `1A 00` without data phase. Otherwise receive the
  parameter list in DATA OUT.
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
  disk address must be another target of this BlueSCSI with LUN 0, of type
  fixed, removable, optical, floppy, MO or Zip, with an open image; otherwise
  `ILLEGAL REQUEST` / `26 00`. Stream block length must be 0 or equal the live
  tape block length, else `ILLEGAL REQUEST` / `26 00`. A segment with 0 blocks
  is skipped.
- TAP-84: Segments shall be executed in order; on the first failing segment
  the command ends with its error and earlier segments remain done. On
  success: GOOD. For every failure the information field shall hold the
  number of disk blocks of the failing segment not yet copied (initially the
  segment's block count).
- TAP-85: Function 00h (disk → tape): bytes = blocks × disk block size; tape
  blocks = bytes / tape block length rounded up.
  - If bytes are not a whole number of tape blocks and PAD = 0 →
    `ILLEGAL REQUEST` / `26 00`. With PAD = 1, the last tape block is padded
    with zero bytes.
  - Disk range beyond the image → `COPY ABORTED` / `21 00`.
  - `TapeCapacityMB` would be exceeded → `VOLUME OVERFLOW` / `00 00`, EOM set,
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
    current tape file: nothing copied, FILEMARK set, `COPY ABORTED` / `00 00`.
  - Otherwise copy blocks × disk block size bytes from the head onto the
    disk; with PAD = 1 the unused tail of the last tape block is skipped.
    Tape read failure → `COPY ABORTED` / `11 00`, disk write failure →
    `COPY ABORTED` / `0C 02`. The disk image is flushed, any read cache of the
    disk is invalidated, and the tape head advances by the tape blocks read.
- TAP-87: The watchdog shall be serviced during long copies.

### 1.8 Host profiles that must work

- TAP-90 (TAMOS, Nixdorf 8870 Quattro/46): configured as a Tandberg
  TDC 3820 QIC streamer via `[SCSIn] Vendor`/`Product` (identity strings
  supplied by the user), `TapeDensity = 0x10`, raw single-file image with
  512-byte blocks. Labeling a tape (fixed-block WRITEs and WRITE FILEMARKS)
  and backing up a disk emulated by the same BlueSCSI via COPY function code
  00h (and restoring via 01h), with the PAD bit honored, shall work.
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

### 1.9 Initiator-side tape imaging (unmerged branch, informative)

A third-party branch (not on main) adds imaging of real tape drives in
initiator mode. It is listed so the initiator requirements can take it into
account; it is not normative.

- TAP-95 (optional): In initiator mode, a target reporting device type 01h may
  be imaged to `TP00_imaged.dat`-style files: READ BLOCK LIMITS instead of READ
  CAPACITY (fixed if min = max), MODE SELECT(6) with a 12-byte list setting
  the density code in the block descriptor, variable-length READ(6) of a fixed
  byte count per command, termination on BLANK CHECK after data was read,
  SPACE over a filemark when a read ends with FILEMARK, no file
  preallocation.

---

## 2. Printer (PRN-)

Emulation of the Apple LaserWriter IISC (Personal LaserWriter SC) SCSI
printer. Print jobs are captured to files on the SD card for off-line
conversion.

- PRN-1: A target becomes a printer when a directory named `PRn` (n = ID
  character) exists at the SD root, or an image file whose name starts with
  `PR` + ID character exists (a placeholder of any size, including empty), or
  `[SCSIn] Type = 9`. The spool directory `/PRn` shall be created if missing.
- PRN-2: INQUIRY: peripheral device type 02h; byte 2 (ANSI version) = 0; byte 3
  (response format) = 0; additional length byte 4 = 1Fh; vendor `APPLE`,
  product `PERSONAL LASER`, revision `1.00` (also under Apple quirks); followed
  by 8 vendor-specific bytes at offsets 36–43:
  `00 00 00 FE 20 27 20 FF` (returned when the allocation length allows). No
  BlueSCSI identification suffix.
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
  starts a new file). If no band data has been written, do nothing. GOOD in
  all cases.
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
  Pico 2 W modules, and Ultra (narrow) boards with an RM2 WiFi module that
  answers the boot-time probe. Ultra Wide boards have none. On other hardware,
  network images shall be ignored with a log message.
- NET-2: A DaynaPORT device is registered by an image whose name starts with
  `NE` + ID character (e.g. an empty `NE4.hda`), or `Type = 6`. An Amiga
  network device uses prefix `AM`, or `Type = 8`. The file contents are
  unused; empty files are valid.
- NET-3: The WiFi interface shall be initialized only when at least one
  network device is configured; otherwise it is powered down. When an SSID is
  configured but no network device exists, the log shall say so and tell the
  user to create `NEx.hda`.
- NET-4: On Ultra boards with an RM2 present, the system clock shall be forced
  to the `WifiRM2` speed grade regardless of `SpeedGrade` (the module stops
  answering at higher clocks), with a log message.

### 3.2 Configuration keys (section `[SCSI]`)

- NET-5: `WiFiSSID` — SSID to join at startup (max 32 characters).
- NET-6: `WiFiPassword` — passphrase (8–63 characters) or 64-hex-digit PSK.
  Empty means an open network. A value too long shall be rejected with an
  error log and no join. (Main stores at most 31/62 characters; a pending
  branch extends to 32/64 with terminator — implement 32 and 64.)
- NET-7: `WiFiSecurity` — `WPA2` (default; WPA/WPA2 mixed PSK), `WPA2AES`,
  `WPA3` (SAE), `WPA3WPA2` (WPA3/WPA2 transition); case-insensitive; unknown
  values log a message and use `WPA2`. Used for all joins with a non-empty
  passphrase.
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
  counter.
- NET-13: Log once per status change: bad authentication (naming the
  `WiFiPassword` and `WiFiSecurity` settings), SSID not found, connection
  failed, connected without IP. If association has not completed 30 s after a
  join started, log a hint to check `WiFiSecurity`. Log successful connection
  and disassociation.
- NET-14 (LED, Pico W LED): one long blink (200 ms) at network init, one short
  blink (75 ms) when a join starts, three short blinks on connection; the
  module LED is turned off after initialization.
- NET-15: Received Ethernet frames shall be queued only while the interface
  is enabled (NET-23). Each queued frame shall be padded with zeros to 60
  bytes when shorter, followed by a 4-byte CRC-32 (IEEE 802.3, appended least
  significant byte first); the stored length includes the CRC. Frames longer
  than 1516 bytes shall be dropped. The queue holds 20 frames in a ring.
- NET-16: Frames sent by the host shall be transmitted unchanged.

### 3.4 DaynaPORT SCSI/Link command set

- NET-17: INQUIRY: peripheral device type 03h (processor); byte 2 = 01h;
  vendor `Dayna`, product `SCSI/Link`, revision `2.0f`; no BlueSCSI
  identification suffix. INQUIRY, REQUEST SENSE, RESERVE/RELEASE and the
  Toolbox opcodes (when enabled) are handled generically; every other opcode
  goes to the network handler, which completes unknown
  opcodes (including TEST UNIT READY and READ CAPACITY) with GOOD and no data.
- NET-18 READ(6) 08h — receive packets. Allocation size = CDB bytes 3–4.
  - Size = 1 → CHECK CONDITION (no specific sense).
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
  counters, regardless of allocation length.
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
- NET-36 05h JOIN: size must be exactly 130, else CHECK CONDITION (no specific
  sense). Receive: SSID 64 bytes, key 64 bytes, channel 1 byte, pad 1 byte.
  Each field shall be NUL-terminated by the device even when the host fills
  all 64 bytes (a 64-digit hex PSK). An SSID longer than 32 characters →
  CHECK CONDITION. Start a join (open auth if key empty, else per
  `WiFiSecurity`), reset reconnect state, GOOD. The credentials are not saved
  to the configuration file.
- NET-37: Unknown sub-commands → GOOD, no data.

### 3.6 Amiga network device (prefix `AM`)

- NET-40: INQUIRY: type 03h, byte 2 = 01h, vendor `AmigaNET`, product
  `SCSI/Link`, revision `1.0f`, followed by the BlueSCSI identification
  suffix (TBX-2). Unknown opcodes go to the generic handlers.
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
  transfer; when (CDB byte 2 & BFh) = A8h, the length is padded to at least 90
  bytes and to 90 + a multiple of 24, capped at size (excess bytes sent as a
  second transfer).
- NET-43 WRITE(6) 0Ah: size = CDB bytes 3–4. Batch mode (byte 2 bit 6): size
  < 4 → `ILLEGAL REQUEST` / `24 00`; receive `size` bytes: 2-byte packet count,
  then per packet 2-byte length + data; stop on inconsistency. Non-batch:
  receive `size` bytes, send as one frame. GOOD.
- NET-44: 0Dh, 1Ah, 0Eh as DaynaPORT (0Eh ends GOOD). 1Ch sub-commands 01h–05h
  as NET-31…36; 09h → 6-byte MAC; 0Bh → 12 bytes: bytes 0–1 maximum receive
  buffer (min(buffer size, FFFCh)), bytes 2–3 maximum packets per batch (16),
  bytes 4–5 zero, bytes 6–11 MAC.

---

## 4. BlueSCSI Toolbox (TBX-)

Vendor commands used by the BlueSCSI Toolbox host applications (classic Mac,
DOS, etc.) for file exchange, CD image switching and device discovery.

### 4.1 Enablement and discovery

- TBX-1: `[SCSI] EnableToolbox` (boolean, default on; default off under the
  AS/400 system preset where that preset exists). When enabled, opcodes
  D0h–DAh shall be handled by the Toolbox on every target and every device
  type, after INQUIRY, REQUEST SENSE, LUN checks (opcodes ≥ D0h are accepted on
  any LUN), unit attention and reservation checks, and before any
  device-specific handling.
- TBX-2: Standard INQUIRY for every device type except network (DaynaPORT),
  Zip and printer shall append, at byte 36, the ASCII string
  `<platform name>v<firmware version>` (e.g. `BlueSCSI Pico 2v2026.08.18`;
  platform names: `BlueSCSI Pico`, `BlueSCSI Pico DaynaPORT`, `BlueSCSI Pico
  2`, `BlueSCSI Pico 2 DaynaPORT`, `BlueSCSI Ultra`), followed by one byte =
  Toolbox API version (0); the additional length (byte 4) = 1Fh + string
  length + 1. This is independent of `EnableToolbox`.
- TBX-3: When enabled, MODE SENSE page 31h shall be returned for page code 31h
  and for 3Fh (except under the PC-9801-55 quirk for 3Fh): `31 2A` followed by
  the 41 ASCII bytes `BlueSCSI is the BEST STOLEN FROM BLUESCSI` and one 00h
  byte (44 bytes total). Clients use it to detect Toolbox support.

### 4.2 Directories

- TBX-4: The shared directory is `[SCSI] ToolBoxSharedDir` (default
  `/shared`). A working-directory override set with SET_WORKING_DIR replaces
  it until reset or reboot (not persisted).
- TBX-5: COUNT_FILES, LIST_FILES and SEND_FILE_PREP shall create the effective
  directory if missing; on failure → CHECK CONDITION `ILLEGAL REQUEST`
  (ASC 0). LIST_CDS and COUNT_CDS shall not create directories.
- TBX-6: The CD directory of a target is `CDn` (relative to the SD root, n =
  the addressed target's ID character `0`–`9`/`A`–`F`).

### 4.3 Listing and counting rules

- TBX-7: Directory entries are enumerated in directory order. A shared-dir
  listing includes files and sub-directories; it excludes empty names and
  names starting with `.`. A CD listing excludes directories and names failing
  the generic image filename filter (TAP-30 list of ignored extensions, first
  character must be alphanumeric), and names starting with `.`.
- TBX-8: Names longer than 32 characters shall be truncated to 32 characters.
  Validation shall be applied to the truncated name, identically in counting,
  listing and index lookup, so that index k means the same file in COUNT,
  LIST, GET_FILE and SET_NEXT_CD.
- TBX-9: At most 100 entries are listed.

### 4.4 Commands

All CDBs are 10 bytes. "CHECK CONDITION ILLEGAL REQUEST" below means sense
key 05h with ASC 00h unless stated.

- TBX-10 D2h COUNT_FILES: count entries of the effective directory (TBX-7/8);
  return 1 byte. More than 100 entries → CHECK CONDITION `ILLEGAL REQUEST`
  with ASC/ASCQ `00 01` ("too many files").
- TBX-11 D0h LIST_FILES: return 40 bytes per entry, up to 100 entries
  (data length = 40 × count, independent of the CDB allocation length):
  byte 0 = index (0-based); byte 1 = type (00h directory, 01h file);
  bytes 2–34 = name, NUL-terminated and NUL-padded (max 32 characters +
  NUL); bytes 35–39 = file size, 40-bit big-endian.
- TBX-12 D1h GET_FILE: byte 1 = file index; bytes 2–5 = offset in 4096-byte
  units; byte 6 = number of 4096-byte blocks (0 means 1). When the offset is
  0, the file with that index is opened (closing any open transfer); if it
  cannot be opened for reading → CHECK CONDITION `ILLEGAL REQUEST`. Return the
  bytes at offset × 4096, up to blocks × 4096 bytes, capped by the file end
  and the 64 KiB transfer buffer. When the transfer reaches the file end, the
  file is closed.
- TBX-13 D3h SEND_FILE_PREP: receive 33 bytes in DATA OUT: a file name (max 32
  characters, NUL-terminated). Create or truncate that file in the effective
  directory for writing. Refuse (CHECK CONDITION `ILLEGAL REQUEST`) when the
  file is the image or cue sheet currently mounted by any target (identity by
  file, not by name, so same-named files in other folders are allowed), or
  when it cannot be opened writable.
- TBX-14 D4h SEND_FILE_10: requires an open upload file, else CHECK CONDITION
  `ILLEGAL REQUEST`. Byte count = CDB byte 6 × 512 when byte 6 ≠ 0, else CDB
  bytes 1–2 (legacy, 1–65535). Bytes 3–5 = offset in 512-byte units. A byte
  count above the 64 KiB buffer → close the file, CHECK CONDITION. Receive the
  bytes and write them at the offset (see Q-B2); a write error → close the
  file, CHECK CONDITION. GOOD otherwise.
- TBX-15 D5h SEND_FILE_END: flush and close the upload file. GOOD.
- TBX-16 D6h TOGGLE_DEBUG: byte 1 = 0 → set debug logging to byte 2 (non-zero
  = on), GOOD; byte 1 ≠ 0 → return 1 byte, 01h if debug logging is on else
  00h.
- TBX-17 D7h LIST_CDS: as LIST_FILES on the target's CD directory with CD
  rules (TBX-6/7). Missing directory → zero entries.
- TBX-18 DAh COUNT_CDS: as COUNT_FILES on the CD directory with CD rules.
- TBX-19 D8h SET_NEXT_CD: byte 1 = index into the CD listing. Switch the
  addressed target's image to `CDn/<name>`; on success the drive shall appear
  ejected until the host next queries it, then reinserted with a media-change
  event (new media) for CD-ROMs, and a "start ejected" setting is cleared. If
  the switch fails → CHECK CONDITION `ILLEGAL REQUEST`.
- TBX-20 D9h METADATA: byte 1 = sub-command; byte 8 = allocation length
  (sub-commands 00h/01h: 0 means 8; above 8 → CHECK CONDITION `ILLEGAL
  REQUEST`). Unknown sub-command → CHECK CONDITION `ILLEGAL REQUEST`.
  - 00h LIST_DEVICES: one byte per SCSI ID (8, or 16 on wide boards): the
    device type code of the enabled target (0 fixed, 1 removable, 2 optical,
    3 floppy, 4 MO, 5 tape, 6 network, 7 Zip, 8 Amiga network, 9 printer) or
    FFh when not enabled; truncated to the allocation length.
  - 01h GET_CAPABILITIES: 8 bytes: byte 0 = API version (0); byte 1 = flags:
    01h large transfers (> 512 bytes), 02h large send chunks (32 KiB), 04h
    SET_WORKING_DIR supported (firmware reports 07h); bytes 2–7 = 0.
  - 02h SET_WORKING_DIR: byte 8 = path length. 0 → no data phase, no change,
    GOOD. Otherwise receive min(length, 64) bytes; an empty string (first byte
    NUL) resets to the shared directory; else the path (max 63 characters) is
    the new working directory. GOOD.
  - 03h GET_WORKING_DIR: byte 8 = allocation length (0 → 64, capped at 64).
    Return exactly that many bytes: the effective directory path,
    NUL-terminated (truncated if needed), zero-padded.
- TBX-21: A file named `BlueSCSI_update.zip` (or a `BlueSCSI_v*.zip` package)
  uploaded to the SD root (via SET_WORKING_DIR `/`) is applied as a firmware
  update at the next boot (see the firmware-update requirements in
  `platform-config-initiator.md`).
- TBX-22: Any file upload or image switch shall invalidate read caches that
  might hold stale data of the affected file.

---

## 5. Open questions

### Tape

- Q-T1: Raw and record images report filemark and end-of-data differently:
  raw uses ASC `00 00` for FILEMARK/BLANK CHECK and `VOLUME OVERFLOW` with
  ASC `00 00`; record images use `00 01`, `00 05`, `00 02`. Raw reverse SPACE
  reports positive residue magnitudes; record images report negative residues
  (SCSI-2 says negative). Should the implementation unify on the record-image
  behavior? Hosts tested (SunOS, TAMOS) used raw images.
- Q-T2: Raw READ with FIXED=0, SILI=1 and a length smaller than the block
  length transfers a whole block — more bytes than requested. A real drive
  would transfer `length` bytes and set ILI. Raw variable READ with a length
  larger than the block length returns GOOD without ILI.
- Q-T3: Raw LOCATE treats the address as a position within the currently
  loaded image file of a folder tape but sets the absolute head position, so
  on any tape file other than the first the position and file become
  inconsistent. LOCATE to end of data (address = file length) is refused.
  Raw READ POSITION reports block positions that do not count filemarks;
  record images count them. What should LOCATE/READ POSITION mean on folder
  tapes?
- Q-T4: Raw VERIFY advances the head without bounds checks (it can move past
  the end of the file and past filemarks without reporting them).
- Q-T5: Raw WRITE FILEMARKS ignores the WSmk bit; record images reject it.
  Raw WRITE FILEMARKS with count 0 skips the write-protect check; record
  images apply it.
- Q-T6: Raw tape sense flags (FILEMARK/EOM/information) are not cleared at
  the start of each command, only after REQUEST SENSE; a stale information
  field can be reported if the host skips REQUEST SENSE.
- Q-T7: The head position of a raw tape is not reset when the image is
  switched by the eject button (LOAD UNLOAD rewinds first). TAP-10 requires a
  reset; confirm.
- Q-T8: The OMTI sense format maps NO SENSE with FILEMARK to byte 0 = 00h, so
  an OMTI host cannot see filemarks.
- Q-T9: Folder tape files with extensions such as `.tar` or `.gz` are
  silently not part of the tape (generic image filter). Is that intended?
- Q-T10: Raw READ with no image open sets FILEMARK together with
  `MEDIUM ERROR` / `3A 00`; `NOT READY` / `3A 00` would be standard.
- Q-T11: COPY tape → disk with the head at end of data (behind the last
  filemark) reports FILEMARK/`COPY ABORTED` instead of BLANK CHECK.
- Q-T12: The exact TDC 3820 INQUIRY strings (vendor `TANDBERG`, product
  e.g. ` TDC 3800`/`TDC 3820`, revision) TAMOS expects are not recorded in the
  firmware; they are user-configured. Capture them from the TAMOS setup or a
  real drive and ship a device preset.
- Q-T13: TAMOS may need disconnect/reselect during long COPY operations
  (MIX-3); the current firmware holds the bus for the whole copy.
- Q-T14: MODE SELECT stores buffered mode and density even when the command
  then fails on an invalid block length.

### Printer

- Q-P1: After a finalizing PRINT the band-data flag stays set, so a PRINT
  without new bands opens a new spool file containing only that PRINT record
  (later deleted only if the abandon rule applies, which requires the flag to
  be clear). Probably unintended.
- Q-P2: The spool directory is created as `/PR` + decimal ID (`/PR10` for
  ID 10) while registration uses the ID character (`PRA`). Wide IDs ≥ 10 are
  inconsistent.

### Network

- Q-N1: The receive ring has no overflow check: when the write index catches
  up with the read index the whole queue appears empty and up to 20 frames are
  lost. Drop the newest frame instead?
- Q-N2: Reconnection after link loss always uses the configuration-file SSID
  and password, not credentials set by a SCSI JOIN.
- Q-N3: READ(6) with allocation size 1 and a bad JOIN size end CHECK
  CONDITION with sense key NO SENSE.
- Q-N4: The Amiga 24-byte padding mode sends "extra" bytes from the start of
  the buffer when the padded length exceeds the allocation size; the
  intended content is unclear.
- Q-N5: DaynaPORT 09h always returns 18 bytes regardless of the allocation
  length.

### Toolbox

- Q-B1: On main, LIST_FILES validates the full name and truncates afterwards
  while COUNT_FILES and the index lookup truncate first; for CD listings a
  truncation that changes the extension can make indices disagree. TBX-8
  fixes the rule (truncate, then validate everywhere); confirm against
  clients. COUNT also stops on directory read errors, LIST does not.
- Q-B2: SEND_FILE_10 positions the write relative to the current file
  position (current + offset × 512), not absolutely. Existing clients
  apparently send offsets that work with this; verify against the client
  protocol before choosing absolute positioning.
- Q-B3: SEND_FILE_10 with CDB byte 6 = 128 computes 65,536 bytes into a
  16-bit count, which becomes 0; counts above 128 are refused. Valid range is
  effectively 1–127 blocks.
- Q-B4: GET_FILE uses 32-bit sizes, so files ≥ 4 GiB cannot be transferred
  completely. GET_FILE with an index naming a directory does not fail; with
  a non-zero offset and no open file it returns no data with GOOD.
- Q-B5: LIST_DEVICES is limited to 8 bytes by the allocation-length check, so
  IDs 8–15 on wide boards cannot be reported.
- Q-B6: SET_NEXT_CD with an index beyond the listing tries to open the
  directory `CDn/` itself.
- Q-B7: The CD directory is always `CDn` even when the target uses `ImgDir`
  or another image directory.
- Q-B8: COUNT_FILES' "too many files" code ASC/ASCQ `00 01` collides with the
  standard "filemark detected" code.
- Q-B9: SET_WORKING_DIR with a length above 64 reads only 64 bytes while the
  host may send more.
