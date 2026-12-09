# Front panel (PNL-)

The front panel is a candidate feature: it is specified so it can be
implemented, and the other requirements do not depend on it.

The front panel is an external ESP32-C3 "open-retro-storage front panel".
Panel firmware v0.5.0 is the pinned counterpart; the wire format of this
section is the one that firmware implements (protocol version 1).

**Terms.** The **panel** is the ESP32 board. It is always the bus master,
has its own display, controls and Wi-Fi web UI, and runs the
open-retro-storage-frontpanel firmware. The **board** is the board running this
firmware, always the bus slave. The **device index** is the SCSI target
ID. Multi-byte wire values are little-endian unless stated.

## 1. Builds and enabling

- **PNL-001** Panel support shall be built into:
  - Ultra and Ultra Wide (SPI);
  - v2 Pico (RP2040, non-wireless build) (I2C);
  - every v2 Pico 2 build, including wireless and S/PDIF (I2C).
- **PNL-002** The RP2040 wireless and RP2040 S/PDIF builds shall not
  include panel support. The panel needs about 16 KB of static RAM, and on
  the S/PDIF build its clock pin is the S/PDIF output.
- **PNL-003** `[SCSI] EnableFrontPanel` (bool) shall turn the panel link
  on or off on every board. Default: Yes on Ultra and Ultra Wide, whose
  panel SPI pins have no other use; No on v2 boards, where GPIO16/17 are
  shared. When it is off, GPIO16/17 keep their other uses.
- **PNL-004** On Ultra and Ultra Wide, the SPI panel link shall start when
  `EnableFrontPanel` is on.
- **PNL-004a** The firmware shall refuse to enable the I2C panel link, logging
  the reason, when:
  - the board is pre-09a (GPIO17 is the REQ output there);
  - the build is an S/PDIF build (GPIO17 is the S/PDIF output);
  - `DisableI2C` is set (GPIO16/17 are buttons).
- **PNL-004b** On the scsi-spork board the board is the I²C bus master
  (PLT-156), so the slave link of §2 is not available. A panel there is a
  device on the board's I²C bus, either the ESP32 panel with a slave mode
  (a change to the panel firmware and protocol) or a panel of this
  project driven by the board (a display and buttons on the I²C bus and
  the expanders); which one is open question OQ-PNL-1.
- **PNL-005** The link shall be set up once per boot: after SD mount (or
  after the no-card wait has started, PLT-057) and reclocking, before SCSI
  starts. Without an SD card at boot the configuration file is unavailable,
  so the build default of `EnableFrontPanel` applies. Commands that need
  the card report their file errors until a card is inserted (PLT-058).
- **PNL-006** With a non-default `EnableFrontPanel`, the settings dump
  shall show `-- EnableFrontPanel = Yes`.
- **PNL-007** On a build without panel support with `EnableFrontPanel` set,
  the firmware shall log `EnableFrontPanel is set, but this firmware has no
  front panel support` and `-- the front panel needs the Pico (non-network)
  build, or any Pico 2 board`.
- **PNL-008** There shall be no explicit handshake.
  - Liveness and compatibility come from the status reads: the 0x85 and
    0x87 replies start with alive marker 0xA5 and protocol version 1. A
    dead bus reads as all 0x00 or all 0xFF.
  - The protocol version shall increase whenever a shared structure
    changes layout.
- **PNL-009** On the first panel transaction handled, the board shall log
  `Panel SPI: First transaction received - front panel connected` (SPI) or
  `Panel I2C: first write command dispatched (cmd=0x<NN>) - front panel
  connected` (I2C, first write command only).
- **PNL-010** Ultra boards report having no physical eject buttons. The
  panel is the intended control surface.

## 2. I2C link (v2)

- **PNL-011** The board shall be an I2C slave:
  - controller I2C0, 7-bit address 0x50;
  - SDA GPIO16, SCL GPIO17, internal pull-ups on;
  - set up for 1 MHz Fast-mode Plus. The panel drives the clock.
- **PNL-012** A command is one master write: the 5-byte header (§4),
  plus the payload for write commands.
- **PNL-013** The response is read in a separate master read transaction.
  Sync responses are prepared in interrupt context when the header write
  ends.
- **PNL-014** For operation-ready (0x81):
  - The next read returns the 3-byte status.
  - If the status is READY with size > 0, the read after that returns the
    async result with no header in between.
  - The async state then returns to IDLE.
- **PNL-015** A read returns at most the header length, capped at 128
  bytes for sync responses and at 4096 for async results. Reads past the
  staged data return 0x00. A sync read never takes data from the async
  result buffer (PNL-029).
- **PNL-016** Write payload bytes beyond 4096 shall be discarded. The
  payload length used is the smaller of the header length and the bytes
  received. A header write shorter than 5 bytes shall be ignored.
- **PNL-017** The board shall compute the payload CRC-16 itself.
- **PNL-018** While an initiator-mode command is in progress (selection to
  bus free), the board shall disable the panel I2C interrupt. When the
  command ends, it clears partial transaction state, drains the receive
  FIFO and re-enables the interrupt. The panel sees NACKs or timeouts
  during that window.
- **PNL-019** At startup the board shall log `Panel I2C: Initializing slave
  (7-bit addr=<n> i2c0, SDA=<n> SCL=<n>)` and `Panel I2C: Initialized
  successfully`.

## 3. SPI link (Ultra, Ultra Wide)

- **PNL-020** The board shall be an SPI slave: 8-bit frames, MSB first,
  mode 1 (CPOL 0, CPHA 1).
  - Ultra: SPI0; RX (panel → board) GPIO32, CS GPIO33, SCK GPIO34,
    TX GPIO35.
  - Ultra Wide: SPI1; RX GPIO44, CS GPIO41, SCK GPIO46, TX GPIO47.
  - CS has an internal pull-up. Data and clock pins have no pulls.
- **PNL-021** The board shall use two DMA channels (RX, TX) and one DMA
  interrupt: DMA_IRQ_3 on Ultra, DMA_IRQ_0 on Ultra Wide. If it cannot
  claim the channels, it logs `Panel SPI: Failed to claim DMA channels` and
  leaves the panel disabled.
- **PNL-022** Transaction phases, set up back to back from interrupt
  context (CS framing and the header-to-data gap: open question
  OQ-PLT-2):
  1. 5-byte header from the master. The board sends 5 zero bytes at the
     same time.
  2. Read command with non-zero length, other than 0x81: the board sends
     exactly that many bytes. Bytes the master sends are ignored.
  3. 0x81 with non-zero length: the board sends 3 status bytes. If READY
     with size N > 0, it then sends N result bytes, and the state returns
     to IDLE.
  4. Write command with non-zero length: the board receives exactly that
     many payload bytes. Its outgoing bytes are undefined.
  5. Length 0: no data phase.
- **PNL-023** A data phase longer than 4096 bytes shall be refused, and the
  board returns to waiting for a header. A read with length 0 gets no
  response.
- **PNL-024** The CRC-16 of each received write payload shall be computed
  as the payload arrives.
- **PNL-025** On SPI, the panel interrupt shall stay enabled during
  initiator SCSI activity. The measured throughput cost is about 1 %.
- **PNL-026** Startup logs: `Panel SPI: Initializing on GPIO RX=<n> TX=<n>
  SCK=<n> CS=<n>`, `Panel SPI: DMA channels RX=<n> TX=<n>`, `Panel SPI:
  Initialized successfully`.

## 4. Framing

Header, 5 bytes:

| Offset | Size | Meaning |
|---|---|---|
| 0 | 1 | Command. Bit 7 = 1: read (sync). Bit 7 = 0: write. Bit 6 = 1: async. |
| 1 | 2 | Argument (LE). 0xFFFF = use payload; 0x0000 = unused. |
| 3 | 2 | Data-phase length (LE) |

- **PNL-027** The maximum data phase shall be 4096 bytes.
- **PNL-028** Read commands (0x80–0x87) shall be answered synchronously
  from interrupt context, without touching the SD card or the SCSI bus.
- **PNL-029** Sync responses shall use their own 128-byte buffer, separate
  from the 4096-byte async result buffer. A sync read with a length above
  128 bytes shall return the sync response followed by 0x00 bytes and
  shall leave the async result buffer and state untouched.
- **PNL-030** Write commands (0x42–0x7F, bit 6 set) shall be accepted in
  interrupt context, which sets the state to PROCESSING. They run in the
  main loop.
- **PNL-031** Async state values: 0 IDLE, 1 PROCESSING, 2 READY, 3 ERROR.
  The state byte of 0x81 carries these four values. There is one async
  result buffer.
- **PNL-032** Operation-ready (0x81) returns the state byte, then the
  result size (u16 LE). The size is non-zero only when READY.
- **PNL-033** A command with an empty result reports READY with size 0. A
  protocol-level failure reports ERROR with size 0. Some commands report
  failures as a READY result carrying a status byte instead.
- **PNL-034** The panel shall not send a new write before the previous one
  has left PROCESSING. A write that arrives while the payload buffer is
  busy shall be dropped silently. On SPI, a second zero-length write
  replaces a pending zero-length write.
- **PNL-035** Payload strings shall be NUL-terminated within the payload.
  Unterminated strings shall be refused.
- **PNL-036** Fixed-width response string fields shall be NUL-terminated
  and zero-padded.
- **PNL-037** CRC: CRC-16-CCITT, polynomial 0x1021, initial 0xFFFF, no
  reflection, no final XOR, over the payload only. Checked only for upload
  chunks (0x53).

## 5. Read commands (synchronous)

| Opcode | Command | Arg | Response |
|---|---|---|---|
| 0x80 | Poll status | – | 1 byte, 0x00 (OK). 0x01–0x03 are reserved by the protocol and not sent. |
| 0x81 | Poll operation ready | – | 3 bytes (PNL-032) |
| 0x83 | Device status | index | 1 byte: 0 no image, 1 loaded |
| 0x84 | Panel firmware info | – | 49 bytes (cached result of 0x50) |
| 0x85 | Playback/target status | index | 75 bytes |
| 0x86 | Command status | – | 4 bytes |
| 0x87 | Initiator summary | – | 45 bytes |

- **PNL-038** For an unknown read opcode, the board shall reply with
  undefined content, count the occurrence, and later log `Panel: Unknown
  read cmd 0x<NN> (<count> occurrences)`. 0x82 is unassigned.
- **PNL-039** 0x83:
  - For an enabled target, report 1 if an image is open, else 0.
  - For index 0 when target 0 is disabled, report 1 if any target has an
    image.
  - Otherwise report 0.
- **PNL-040** 0x85 layout:

| Offset | Size | Field |
|---|---|---|
| 0 | 1 | Alive marker 0xA5 |
| 1 | 1 | Protocol version 1 |
| 2 | 1 | Flags: bit 0 image inserted, bit 1 CD audio playing on this target, bit 2 tray open/ejected |
| 3 | 1 | Disc type: 0 none, 1 data CD (optical target whose first track is data, or without a cue sheet), 2 audio CD (optical target whose cue sheet has only audio tracks), 3 mixed-mode CD (data and audio tracks), 4 hard disk (any other type) |
| 4 | 1 | Audio status of this target as READ SUB-CHANNEL reports it (CDR-52): 0x11 playing, 0x12 paused, 0x13 completed, 0x14 error, 0x15 no status |
| 5 | 1 | Device status: 0 no image, 1 loaded, 6 tray open. 2–5 reserved. |
| 6 | 1 | Operating mode: 0 target, 1 initiator |
| 7 | 1 | Current track number while audio plays or is paused, else 0 |
| 8 | 3 | Current audio position M/S/F (absolute, binary) while audio plays or is paused, else 0 |
| 11 | 64 | Loaded image name |

  The tray-open flag shall be set when the target is enabled, ejectable
  (PNL-065) and ejected. When it is set, the name shall be the image
  waiting behind the open tray.
- **PNL-041** The mode byte shall always be accurate. It is how the panel
  detects initiator mode.
- **PNL-042** 0x85 shall be answered from a per-target snapshot kept by
  the main loop (PNL-098), never from live image state.
- **PNL-043** 0x86 shall return: the last async opcode, the async state
  of PNL-031, progress (0 while PROCESSING; for an upload, received bytes
  × 100 / declared size; 100 once READY or ERROR) and result (0 for READY,
  1 for ERROR, 0 otherwise).
- **PNL-044** 0x87 layout:

| Offset | Size | Field |
|---|---|---|
| 0 | 1 | 0xA5 |
| 1 | 1 | Version |
| 2 | 1 | Mode |
| 3 | 1 | Phase (PNL-093) |
| 4 | 1 | Current ID, 0xFF for none |
| 5 | 1 | Progress 0–100 |
| 6 | 1 | Targets found |
| 7 | 1 | Targets imaged |
| 8 | 2 | Last read speed, kB/s |
| 10 | 1 | Peripheral type |
| 11 | 4 | Sector count |
| 15 | 4 | Sector size |
| 19 | 9 | Vendor |
| 28 | 17 | Product |

  In target mode, everything shall be zero except mode 0 and current ID
  0xFF.
- **PNL-045** 0x87 shall be built only from initiator bookkeeping in RAM,
  so it is available during imaging.

## 6. Write commands (asynchronous, run in the main loop)

| Opcode | Command | Arg | Payload | Result |
|---|---|---|---|---|
| 0x42 | Directory entry count | – | – | 4 bytes, **big-endian** u32 (the pinned panel firmware reads it big-endian) |
| 0x43 | Entry info | entry index | – | 68 bytes |
| 0x44 | Select entry | s16 index; −1 = parent | optional 1 byte: device index | 1 byte code |
| 0x45 | Current path | – | – | NUL-terminated path |
| 0x46 | Device list | – | – | variable |
| 0x47 | Eject/close | index | – | empty, or ERROR |
| 0x48 | Loaded image status | index | – | 216 bytes |
| 0x49 | Previous image | index | – | empty, or ERROR |
| 0x4A | Next image | index | – | empty, or ERROR |
| 0x4B | Load image by name | – | path, optional 1 byte after the NUL: device index | empty, or ERROR |
| 0x50 | Check panel firmware | – | – | 49 bytes |
| 0x51 | Read panel firmware chunk | chunk index (if payload < 4 bytes) | optional u32 byte offset | ≤ 4096 bytes |
| 0x52 | Start upload | – | size u32, name length u16, name | empty, or ERROR |
| 0x53 | Upload chunk | CRC-16 of payload | 1–4096 bytes | empty, or ERROR |
| 0x54 | Finish upload | – | – | 33 bytes |
| 0x55 | Main firmware status | – | – | 10 bytes |
| 0x56 | Reboot for main firmware update | – | – | empty, then reboot |
| 0x57 | Start download | – | path | 5 bytes |
| 0x58 | Download chunk | chunk index (if payload < 4 bytes) | optional u32 chunk index | ≤ 4096 bytes |
| 0x59 | Initiator status | – | – | variable |
| 0x5A | Delete file | – | path | 1 byte |
| 0x5B | Rename | – | `old\0new\0` | 1 byte |
| 0x5C | Create empty file | – | path | 1 byte |
| 0x5D | Make directory | – | path | 1 byte |
| 0x7F | Reset panel session | – | – | empty |

- **PNL-046** For an unknown write opcode, the board shall log `Panel:
  Unknown write cmd <n>` and set ERROR.
- **PNL-047** Browse cursor:
  - There is one browse cursor. It starts at `/` and holds up to 127
    characters.
  - Panel reset and protocol start-up return it to `/`.
- **PNL-048** Directory listing cache: when the cursor directory changes or
  the cache is invalidated, the board shall read and cache up to 128
  entries in on-card order, as follows.
  - Entry 0 is `..` (a directory) unless the cursor is at `/`.
  - Names starting with `.` and names of 64 characters or more are left
    out.
  - Directories have type 0. Files have type 1.
  - If any `.cue` file is present, `.bin` files are hidden.
  - `bluescsi.ini`, `log.txt`, `lastlog.txt` and `err.txt` are flagged
    0x01 (not loadable).
  - Log lines:
    - after a scan: `Panel: Scanned <path>, found <n> entries`;
    - when cut at 128 entries: `Panel: Directory '<path>' listing
      truncated to 128 entries`;
    - when the directory cannot be opened: `Panel: Failed to open dir
      <path>`.
- **PNL-049** Entry info layout: name (64), type (1: 0 directory, 1 file),
  flags (1), reserved (2). An out-of-range index returns name `(invalid
  index)` with type file.
- **PNL-050** The cache shall be invalidated by a successful finish-upload,
  delete, rename, create-file or make-directory.
- **PNL-051** Device list header: count, max devices (8/16), mode, 0.
- **PNL-052** One 68-byte device list entry per enabled target:
  - index (u16);
  - type (CFG-030 numbering);
  - status (0 no image, 1 loaded, 6 tray open);
  - label of 32 bytes, `SCSI <id> (<T>)`, where T is HD, CD, REM, TAPE,
    MO, FD, NET, ZIP, WiFi or Printer;
  - image name, 32 bytes, truncated to fit.
- **PNL-053** In initiator mode the device list shall be the header only,
  with count 0 and mode 1.
- **PNL-054** Loaded image status (0x48) layout:
  - loaded (1);
  - device type, always 2 = SCSI (0 ATAPI and 1 IDE are reserved);
  - reserved (2);
  - name (64);
  - directory (128), always `/`;
  - image index (u32);
  - total images (u32);
  - C/H/S (u16, u8, u8), always 0;
  - reserved (8).
- **PNL-055** Index and total images in 0x48:
  - Image index is the position in the target's image cycle.
  - For `IMGn` lists, total is found by walking the list once (bounded,
    position restored) and is at least 1.
  - For directory- and prefix-based cycles, total is index + 1.
- **PNL-056** For index 0 with no image on target 0, report the first
  target that has an image. If none has one but images are configured,
  report the name `[SCSI Image]`.
- **PNL-057** In initiator mode, 0x48 shall report no image loaded.
- **PNL-058** Select with −1 goes to the parent (or stays at `/`) and
  returns 0.
- **PNL-059** Select result codes:
  - 0 OK;
  - 1 index out of range;
  - 2 cannot enter directory;
  - 3 device not enabled;
  - 4 image load failed;
  - 5 entry not loadable, logged as `Panel: <name> is not a disc image`.
- **PNL-060** Selecting a directory enters it.
- **PNL-061** Selecting a file loads `<cursor>/<name>` onto the payload's
  device index, or onto the lowest enabled target when there is no
  payload.
  - The board logs `Panel: Loading image <path> to SCSI ID <n>`, then
    `Panel: Image loaded successfully` or `Panel: Failed to load image`.
  - An open optical tray is closed after a successful load, which posts a
    media-change UNIT ATTENTION.
  - A directly loaded `.cue` presents that CD. Later next/eject moves to
    the next sibling `.cue`.
- **PNL-062** Previous and next work only on an enabled target in
  image-directory mode. Otherwise they log the reason and report ERROR.
- **PNL-063** Next uses the next image in the cycle, preferring `.cue` on
  optical targets. Previous walks the cycle once, at most 128 steps, to
  find the predecessor, wrapping to the last image.
- **PNL-064** Load by name:
  - Refuses paths with a `..` component and firmware-owned files.
  - Loads onto the device index given after the path's NUL, or onto the
    lowest enabled target when the payload ends at the NUL.
  - Closes an open optical tray after success.
  - Reports ERROR on failure.
- **PNL-065** The ejectable types shall match the physical button:
  optical, removable, ZIP, floppy, MO and tape. Eject on any other type,
  a disabled target or an empty target shall report ERROR.
- **PNL-066** On optical targets, eject toggles the tray. Opening it
  advances to the next image, preferring `.cue`, and flags a media-removal
  event.
- **PNL-067** On other ejectable types, eject toggles exactly like the
  physical button. A panel eject on any type is a short press (DSK-84):
  a medium whose removal a host prevents stays in, and the command
  reports ERROR.

## 7. Files and panel firmware relay

- **PNL-068** Any path with a component equal to `..` (separator `/` or
  `\`) shall be refused.
- **PNL-069** A file counts as in use if any of these hold:
  - its first data sector matches the start of an open image;
  - the panel's firmware, upload or download handle holds it;
  - it is a directly loaded `.cue` with a matching base name.

  When the sector can't be used, matching falls back to a case-insensitive
  base-name match.
- **PNL-070** The panel firmware image is `/firmware/frontpanel.bin`.
- **PNL-071** 0x50 opens the image and returns 49 bytes: size (u32),
  packed version (u32), SHA-256 (32), available (1), reserved (8).
  - Missing file: available 0, everything else 0, log `Panel: No firmware
    at /firmware/frontpanel.bin`.
  - Present file: log `Panel: Found firmware /firmware/frontpanel.bin,
    size=<n>`.
  - 0x84 returns the cached copy until the next check.
- **PNL-072** Version:
  - Read from the 32-byte string at offset 0x30 of the ESP32 app image:
    optional `v`/`V`, then `MAJ.MIN.PAT`, then optional `-preN` (N ≤ 254).
  - Packed as `MAJ<<24 | MIN<<16 | PAT<<8 | P`, with P = 0xFF for a final
    release and N for a pre-release.
  - 0 if MAJ, MIN or PAT is over 255, or the read fails.
- **PNL-073** The SHA-256 shall be cached, keyed on size and FAT
  modification date and time.
  - Log `Panel: Calculated SHA256 for <path>` when hashed, and `Panel:
    SHA256 cache hit for <path>` (debug) on a hit.
  - The watchdog shall be fed every 64 KiB while hashing.
  - If the RP2350 hardware SHA engine is busy with an upload, the hash is
    zeros, logged as `Panel: SHA256 hardware busy, skipping firmware hash`
    and `Panel: SHA256 calculation failed`.
- **PNL-074** 0x51 returns up to 4096 bytes from the given byte offset
  (default arg × 4096). The byte offset (0x51) and the chunk index (0x58)
  are the addressing the pinned panel firmware uses for each command. An offset past the end, or an I/O error, reports
  ERROR.
- **PNL-075** The board shall never flash, check or reboot the panel. The
  panel decides for itself from the version and hash.
- **PNL-076** Start upload (the u32 size limits uploads to less than
  4 GiB):
  - The name length must be 1–63 and fully present, otherwise `Panel:
    Invalid filename length` and ERROR. A payload under 6 bytes logs
    `Panel: Invalid upload start payload size` and ERROR.
  - A leading `/` makes the name an absolute path. Otherwise the file goes
    in `/shared/<name>`, creating `/shared` if needed.
  - Traversal paths and in-use files are refused.
  - The file is created or truncated, logging `Panel: File upload started:
    <path> (<n> bytes)`.
- **PNL-077** Upload chunk: 1–4096 bytes, appended in order. If the header
  argument isn't the payload's CRC-16, the board logs `Panel: Chunk CRC
  mismatch expected=… computed=… size=…`, reports ERROR and writes
  nothing.
- **PNL-078** Finish upload: sync and close, then return a code byte plus
  the SHA-256 of all received bytes.
  - Code 0 means the declared size was reached and the data was hashed.
  - Otherwise code 3 with a zero hash.
  - Codes 1, 2 and 4 are reserved.
- **PNL-079** An upload idle for 60 s shall be abandoned, logging `Panel:
  Abandoned file upload timed out, releasing SHA-256 and file handle`.
- **PNL-080** Uploads of 512 MiB or more shall still hash correctly.
- **PNL-081** Start download: close any earlier download, open the path,
  and return a code (0 OK, 1 not found/bad path, 2 file too large: 4 GiB or
  more, which the u32 size cannot express) and the size (u32, 0 for codes
  1 and 2). Log `Panel: File download started: <path> (<n> bytes)`.
- **PNL-082** Download chunk:
  - Returns up to 4096 bytes at chunk index × 4096. Past the end, with no
    download active, or on an I/O error it reports ERROR.
  - The download closes after the chunk that reaches end-of-file.
  - An idle download closes after 60 s, logging `Panel: Idle file download
    timed out, releasing file handle`.
- **PNL-083** Delete result:
  - 0 OK;
  - 1 not found;
  - 2 in use;
  - 3 I/O error;
  - 4 bad path.
- **PNL-084** Rename result:
  - 0 OK;
  - 1 source missing;
  - 2 destination exists;
  - 3 source in use;
  - 4 I/O error;
  - 5 bad path.
- **PNL-085** Create-file result and make-directory result, same codes for
  both:
  - 0 OK;
  - 1 exists;
  - 2 bad path;
  - 3 I/O error.

  Every outcome logs a `Panel: …` line naming the path.
- **PNL-086** 0x55 returns 10 bytes:
  - current version packed as `(YYYY−2000)<<16 | MM<<8 | DD` from the
    firmware version;
  - available version 0;
  - progress 0;
  - result 0.
- **PNL-087** 0x56 logs `Panel: Firmware update requested, rebooting...`,
  posts an empty READY result, and reboots about 2 s later. A main
  firmware update from the panel is an update package uploaded to the SD
  root with 0x52–0x54 followed by 0x56; the reboot applies it (PLT-110).
- **PNL-088** 0x7F returns the cursor to `/`, closes all panel file
  handles, clears the snapshot, logs `Panel: Reset` and completes as READY
  with size 0.
- **PNL-089** Panel firmware in the update package:
  - On panel builds, when processing an update package (PLT-110), the board
    shall first look for a stored entry named exactly
    `scsi-spork-frontpanel.bin`.
  - If found, it creates `/firmware` if needed, writes the entry to
    `/firmware/frontpanel.tmp`, deletes the old `/firmware/frontpanel.bin`
    and renames the temporary file to that name.
  - On failure the temporary file is deleted and the old image is kept.
  - Log lines:
    - `Extracted front panel firmware to /firmware/frontpanel.bin`;
    - `No front panel firmware (scsi-spork-frontpanel.bin) in package`;
    - `Failed to open /firmware/frontpanel.tmp for front panel firmware`;
    - `Failed to move front panel firmware to /firmware/frontpanel.bin`.
- **PNL-090** This extraction shall run whether or not a panel is present.
  If the package has no image for the board, the package stays on the card
  and the extraction repeats at every boot.
- **PNL-091** One panel image shall serve both transports. The panel
  detects I2C or SPI at runtime.
- **PNL-092** Release packaging:
  - The release package shall include `scsi-spork-frontpanel.bin`, stored,
    from the pinned panel release.
  - The packager rejects the file unless its first byte is 0xE9 (ESP32
    image magic).
  - Text in the package that names the panel entry shall name it
    `scsi-spork-frontpanel.bin`.
  - A release build fails if the pinned asset can't be downloaded.

## 8. Initiator reporting to the panel

- **PNL-093** Phase values:
  - 0 idle: target mode, or initiator mode before the first probe;
  - 1 scanning;
  - 2 imaging;
  - 3 complete: every ID 0 to N−1 other than the initiator's own imaged or
    skipped. Logged once as `Initiator: all SCSI IDs imaged - imaging
    complete`, after which probing stops;
  - 4 error: imaging cannot proceed because no usable SD card is present
    (INI-003).
- **PNL-094** Per-target status values: 0 not found, 1 found, 2 imaging,
  3 done, 4 error/skipped. Each value shall be produced in its state.

  Skip reasons:
  - 0 none;
  - 1 capacity ≥ 4 GiB on a card that isn't exFAT;
  - 2 unsupported peripheral type;
  - 3 file exists and `InitiatorImageHandling` = 0;
  - 4 out of numbered names;
  - 5 not enough SD space.

  The last sense key, ASC and ASCQ after a failed read shall be recorded,
  and cleared when the target is found again.
- **PNL-095** 0x59 layout:
  - A 42-byte header:
    - phase (1);
    - current ID (1), 0xFF if none;
    - own ID (1);
    - targets found (1);
    - targets imaged (1);
    - imaged bitmask for IDs 0–7 (1), including its own bit;
    - last speed in kB/s (2), 0 when idle;
    - image path (32);
    - imaged bitmask for IDs 8–15 (1), 0 on narrow buses;
    - reserved (1).

  In target mode the header shall report phase 0 and current ID 0xFF.
  - Then, for each ID other than its own with status ≠ 0, a 50-byte entry:
    - ID, peripheral type, ANSI version, status (1 byte each);
    - sector count, sector size, sectors done, bad sectors (u32 each);
    - vendor (9), product (17);
    - sense key, ASC, ASCQ, skip reason (1 byte each).

  This layout is shared byte-for-byte with the panel firmware.
- **PNL-096** The panel shall use 0x87 for live progress and 0x59 for
  per-target detail, which may lag.

## 9. Timing and concurrency

- **PNL-097** Panel write commands shall not run while the target-mode bus
  is busy: any phase other than bus free, or a selection that is pending.
  They run once the bus is free.
- **PNL-098** The main loop shall refresh the per-target snapshot only
  while the bus is idle:
  - presence, loaded, ejected and type on every pass;
  - image names every 250 ms, and immediately when a target becomes
    loaded.
- **PNL-099** The 60 s upload and download reclaim shall run from that
  refresh.
- **PNL-100** In initiator mode, panel work (including deferred writes)
  shall run between SCSI commands and inside initiator delay loops.
  - The initiator flags the bus busy from selection to bus free and polls
    the panel at the end of each command.
  - On SPI the panel interrupt stays active (PNL-025). On I2C it is
    suspended during each command (PNL-018; open question OQ-PLT-4).
- **PNL-101** The SPI panel interrupt shares priority with the SCSI DMA
  buffer-swap interrupt. Its interrupt-context work shall be limited to
  DMA setup and capturing the CRC.
- **PNL-102** Panel code shall run from flash and shall not slow the SCSI
  fast path.
