# Initiator mode (INI-, MIX-)

The firmware as the only initiator on the bus, imaging the devices it
finds (INI-), and as initiator beside emulated targets and other hosts
(MIX-, §9). Tape imaging and DAT audio imaging (§7) are candidate
features: they are specified so they can be implemented, and the other
requirements do not depend on them.

## 1. Enabling

- **INI-001** Initiator mode shall be enabled when any of these holds:
  - `[SCSI] InitiatorMode = Yes`;
  - on Ultra boards, the INITIATOR switch is on (CFG-121);
  The MSC variant (§6) is chosen by `InitiatorMSC` or the Ultra USB
  INITIATOR switch, but only once initiator mode is enabled by one of the
  above. The board must support initiator mode: v2 boards from 2023_09a on, and
  Ultra boards. Otherwise the firmware logs `SCSI Initiator Mode requested
  but not supported.` and stays in target mode.
- **INI-002** When initiator mode starts:
  - the firmware shall log `SCSI Initiator Mode`;
  - log the initiator ID (`InitiatorID set to ID <n>`; a value above N−1
    logs an "illegal value" message and uses 7);
  - switch the GPIOs to initiator directions (platform.md §3);
  - perform a bus reset (INI-018);
  - show blink code 1.
  In initiator mode, no target devices are configured and the RAW fallback
  is suppressed. On v2 boards, `DisableI2C` and automatic eject-button
  assignment are skipped.
- **INI-003** The SD card is needed for imaging. Without one, the firmware
  shall log `No SD card detected, imaging to SD card not possible` and keep
  retrying the mount every 5 s. Imaging starts once a card is present.
- **INI-004** Builds with front panel support report initiator progress to
  the panel (front-panel.md §8).

## 2. Bus-level behavior

- **INI-010** Selection:
  1. The initiator shall wait until BSY and SEL have both been negated for
     at least a bus settle delay plus a bus free delay (1.2 µs, SCSI-2
     5.7.4, 5.7.6, 6.1.1), then release all outputs and assert BSY.
  2. It shall watch the data bus for 10 µs. If any data bit is asserted
     (another device arbitrating), it shall back off: log `bus is busy`
     (debug), release everything, and report "no response". It always
     yields to other initiators.
  3. It shall assert SEL, wait 5 µs, drive the target and initiator ID
     bits onto the data bus, wait 5 µs, then release BSY.
  4. It shall wait up to 250 ms, polling every 100 µs, for the target to
     assert BSY. With no response it releases all signals and reports "no
     response".
  5. On response it shall release the data bus and then SEL.

  Selection is always done in 8-bit mode. The boards drive the data bus
  as a whole through one direction-controlled transceiver, so they cannot
  assert only their own ID bit during arbitration; SCSI-2 priority
  arbitration (SCSI-2 6.1.2) is therefore not performed. Instead the
  initiator yields whenever another device is on the bus (step 2), which
  makes it safe on buses with other initiators and makes it lose every
  contention.
- **INI-011** With `InitiatorIdentify` on (default), ATN shall be asserted
  before selection.
  - In the first MESSAGE OUT phase, the initiator shall negate ATN before
    the byte's ACK, then send IDENTIFY 0x80 (LUN 0, no disconnect
    privilege).
  - Further MESSAGE OUT phases in the same command shall send NO OPERATION
    (0x08).
  - If the target goes straight to COMMAND, ATN shall be negated and the
    command sent.
  Informative: SCSI-3 targets reject commands selected without IDENTIFY.
- **INI-012** Phase detection:
  - A phase shall be accepted only while REQ is asserted. It shall be
    sampled twice, 1 µs apart; both samples must agree with REQ asserted.
  - Phases with MSG asserted and C/D negated are invalid and ignored.
  - Rejected samples shall count as "bus busy". The first 20 misreads, and
    every 100th after that, are logged at debug level.
- **INI-013** Bus free shall be detected when C/D, I/O, MSG and REQ have all
  been negated for more than 100 µs and BSY is negated. On Ultra boards,
  the initiator output buffers shall be turned off and the firmware waits
  20 µs before sampling BSY (INI-102).
- **INI-014** Asynchronous handshake (target to initiator):
  1. Wait for REQ.
  2. Latch the data.
  3. Assert ACK.
  4. Wait for REQ to be negated.
  5. Negate ACK.

  Initiator to target:
  1. Wait for REQ.
  2. Drive the data.
  3. Wait at least 100 ns of setup time.
  4. Assert ACK.
  5. Wait for REQ to be negated.
  6. Release the data.
  7. Negate ACK.

  Each wait shall end early on a reset request. Writes shall stop when the
  target leaves the phase: I/O asserted, or C/D or MSG changed.
- **INI-015** Received data shall be parity-checked (odd parity). A parity
  error shall fail the transfer, which then returns zero bytes.
  `InitiatorParity = No` shall turn this check off and log `Initiator Mode
  Skipping Parity Check.`.
- **INI-016** Reads with an even length into an even address should use a
  hardware-accelerated receive path. It shall be functionally the same as
  INI-014.
  - It aborts if no byte arrives for 10 s, if a reset is requested, or if
    the phase changes.
  - It confirms a phase change with up to 100 samples 100 µs apart (about
    10 ms) before aborting.
  - Byte-by-byte reads shall give up waiting for REQ after 10 s.
- **INI-017** Command execution:
  1. Select.
  2. Loop over phases until bus free or COMMAND COMPLETE:
     - MESSAGE IN: read one byte. COMMAND COMPLETE (0x00) ends the command;
       other bytes are ignored.
     - MESSAGE OUT: see INI-011.
     - COMMAND: send the CDB.
     - DATA IN / DATA OUT: transfer the buffer at the negotiated width. A
       data phase with no buffer is an error (status −3). A short transfer
       is an error (status −2).
     - STATUS: read the status byte.
  3. Negate ATN and wait for bus free.

  The command returns the status byte, or −1 if there was no selection
  response. The watchdog shall be kept fed for the command's declared
  timeout (default 30 s).
- **INI-018** Bus reset:
  1. Release all outputs.
  2. Assert RST for 2 ms.
  3. Release RST.
  4. Wait 250 ms.

  This is done when initiator mode starts, and whenever a reset has been
  requested (by the watchdog, PLT-131) before the next command, logging
  `Executing BUS RESET after aborted command`. On Ultra boards the RST
  output GPIO (29 on Ultra, 36 on Ultra Wide) shall be configured as an
  output in initiator mode; it is active-high at the GPIO (PLT-025,
  PLT-030), and the release path shall drive it low. v2 boards have no RST
  driver: there the firmware shall skip steps 2–3, log `Bus reset not
  possible on this board`, release all signals and wait for bus free
  (INI-019).
- **INI-019** Waiting for bus free after a command:
  - Release all signals and wait for BSY to be negated.
  - If the target asserts REQ while still busy, read and discard bytes
    (dummy ACK cycles), for up to 10 s in total. Some drives ask for extra
    bytes after READ(6). Debug logs `---- Target requested <n> extra bytes
    after command complete`.
  - If BSY is held for more than 10 s, the firmware shall log `Target is
    holding BSY for unexpectedly long, running reset.` and do a bus reset.

## 3. Imaging loop

- **INI-030** The firmware shall work through IDs 0 to N−1 in round-robin
  order. It skips its own ID and IDs already marked as imaged. Before each
  probe it waits 1 s (still serving USB, panel and LED) and logs `Scanning
  SCSI ID <n>`.
- **INI-031** Probe sequence for a target:
  1. TEST UNIT READY, up to 2 attempts.
     - On CHECK CONDITION, the firmware shall send REQUEST SENSE.
       - UNIT ATTENTION: send INQUIRY to clear it.
       - NOT READY: send START STOP UNIT (start), except in MSC initiator
         mode.
     - No response to selection ends the probe.
  2. START STOP UNIT with Start = 1 and Immed = 0, timeout 60 s.
     - If it fails with NOT READY, wait 1 s and send STOP (Immed = 1),
       which helps drives that only start after being stopped.
     - The probe continues only if both step 1 and step 2 succeed.
  3. Ultra Wide only: bus width negotiation (INI-034).
  4. READ CAPACITY(10). Sector count = last LBA + 1.
  5. INQUIRY with allocation length 36.
  The LED shall be on during the probe.
- **INI-032** If READ CAPACITY fails but steps 1 and 2 succeeded, the
  firmware shall log `Possibly SCSI-1 drive? Attempting to read up to
  1 GB.` and assume 512-byte sectors, 2,097,152 sectors, and at most 128
  sectors per transfer.
- **INI-033** The firmware shall log:
  - capacity (`SCSI ID <n> capacity <sectors> sectors x <size> bytes`,
    `Drive total size is <n> MiB`);
  - SCSI version;
  - `[SCSI<n>]` with Vendor, Product and Version from INQUIRY;
  - `SCSI Device Type = <name>`.
- **INI-034** Bus width (Ultra Wide):
  - After a successful start, the initiator shall send IDENTIFY plus a
    WIDE DATA TRANSFER REQUEST for `InitiatorBusWidth` (default 1 =
    16-bit), in a select-with-ATN message exchange.
  - If the target agrees to the same width, the initiator shall confirm it
    with an INQUIRY at that width.
  - If the target refuses, answers with another width, doesn't answer, or
    the INQUIRY fails, the initiator shall send IDENTIFY + SDTR (offset
    0) + WDTR (8-bit) to reset the target to 8-bit asynchronous and use
    8 bits.
  - If `InitiatorBusWidth` is set explicitly in the ini file and the
    requested width isn't reached, the firmware shall log `-- Refusing to
    connect at lower bus width` and not image that target.
  - Synchronous transfer is never negotiated in initiator mode.
- **INI-035** Peripheral types (INQUIRY byte 0, bits 0–4):

| Type | Treatment |
|---|---|
| 0x00 direct access | Disk, or Removable when the RMB bit is set |
| 0x05 CD/DVD | Optical |
| 0x07 optical memory | MO |
| 0x01 sequential (tape) | Tape imaging (INI-090), or DAT audio capture with `AudioMode` (INI-091) |
| 0x04 write-once | Imaged as a direct-access device |
| 0x08 media changer | Imaged as a direct-access device |
| 0x0C disk array | Imaged as a direct-access device |
| any other | Skipped: `SCSI Peripheral device type id <t> unsupported. Skipping this device`; marked imaged |

  Types 0x04, 0x08 and 0x0C log `No specific handler for the device
  type, treating as Direct Access Device.`
- **INI-036** If the image would be 4 GiB or larger (more than 0xFFFFFFFF
  bytes, the FAT32 maximum file size) and the card isn't exFAT, the
  firmware shall log that the target is too large for the file system,
  advise exFAT, and mark the target imaged (skipped). Log messages shall
  not describe a partial image of such a target.
- **INI-037** READ command selection:
  - Unless `InitiatorUseRead10` is set, the firmware shall test READ(10)
    by reading LBA 0, 1 sector. Success means READ(10) is used.
  - Otherwise it uses READ(6), with at most 256 sectors per command.
  - READ(10) commands carry at most 512 sectors.
  - Both limits are further capped at 64 KiB / sector size.
  - READ(6) is used only when the LBA is below 0x1FFFFF and the count is
    256 or less; otherwise READ(10) is used.
  - Any sector size reported by READ CAPACITY shall be supported, e.g. 520
    or 2048.

### 3.1 Output files

- **INI-040** Output file name: `<PP><i>0_imaged<suffix><ext>` in the SD
  root, where `<i>` is the target's ID character.

| Device | PP | ext |
|---|---|---|
| Disk (fixed) | `HD` | `.hda`, or `.vhd` with VHD output (§5) |
| Optical | `CD` | `.iso` |
| MO | `MO` | `.img` |
| Removable direct access | `RM` | `.img` |

  Examples: `HD20_imaged.hda`, `CD30_imaged(1).iso`.
- **INI-041** For removable media (RMB bit set), `<suffix>` shall include
  `(k)`, where k counts media imaged from that ID since boot, starting at 1.
  After imaging, the medium shall be ejected (INI-052). The ID is not
  marked imaged, so the next inserted medium is imaged as `(k+1)`.
- **INI-042** If the file already exists, `InitiatorImageHandling` decides:
  - **0**: log that the file exists, mark the ID imaged, skip.
  - **1** (default): try `<base>-002<ext>` through `<base>-999<ext>`
    (`<base>(k)-NNN<ext>` for removable media), using the first free name.
    If all are taken, log `Max images created from SCSI ID <n>, skipping
    image creation` and mark the ID imaged.
  - **2**: delete the existing file and log it.
  - Any other value: log `InitiatorImageHandling is set to, <v>, which is
    invalid` once and image nothing.
- **INI-043** If the card's free space is less than the image size (plus
  512 bytes for VHD), the firmware shall log `SD Card only has <n> MiB -
  not enough free space to image SCSI ID <id>` and mark the ID imaged.
- **INI-044** The output file shall be created, or truncated if it
  exists. On exFAT it shall be preallocated to full size; on FAT32 it
  shall not be, so an interrupted copy can't leave a full-size file of
  stale data. If the file can't be created, the firmware shall log `Failed
  to open file for writing: <name>` and try again on the next pass (open
  question OQ-PLT-7).
- **INI-045** Imaging start shall be logged as `Starting to copy drive data
  to <name>`.

### 3.2 Copy loop

- **INI-050** Copy loop:
  - Read batches of up to the per-command maximum (INI-037) and write each
    batch to the file in order.
  - Each successful batch shall flush the file and log `SCSI read
    succeeded, sectors done: <done> / <total> speed <kB/s> kB/s - <pct>%`.
  - SCSI reading and SD writing shall overlap: while one part of a 64 KiB
    ring buffer is written to the card, the next part is read from the
    bus.
  - SD writes shall be whole multiples of the least common multiple of the
    sector size and 512 where possible. Example: 33,280 bytes for 520-byte
    sectors.
- **INI-051** Error handling, applied by default:
  - A read that fails or comes back incomplete shall be logged (`Failed to
    transfer <n> sectors starting at <lba>`). The firmware then retries:
    up to `InitiatorMaxRetry` times (default 5), 400 ms apart, logging
    `Retrying.. <k>/<max>`, rewinding the file to the batch start each
    time.
  - From the second retry of a multi-sector batch on, that range shall be
    read one sector at a time (`Multiple failures, retrying
    sector-by-sector`).
  - When the retries run out, the firmware shall skip one sector (`Retry
    limit exceeded, skipping one sector`), count it as bad and move the
    file position past it. The skipped sector's content in the file is
    left as zero or preallocated data.
  - After a failed command or transfer, REQUEST SENSE shall be sent. The
    firmware logs the 18-byte sense data, sense key, ASC and ASCQ, and a
    line `-- <command> on target <n> failed with status <s> and sense_key
    <k> (<name>)`.
  - A CHECK CONDITION whose sense key is RECOVERED ERROR or UNIT ATTENTION
    shall count as success.
- **INI-052** Completion:
  - The firmware shall send START STOP UNIT with Start = 0, Immed = 1.
    For removable media it also sets LoEj (eject), logging `Ejecting media
    on SCSI ID: <n>`.
  - It shall log `Finished imaging drive with id <n>`, plus `NOTE: There
    were <n> bad sectors …` when any sector was skipped.
  - For non-removable targets it logs that the ID is marked imaged and will
    not be asked again, and does so.
  - For VHD output it then appends the VHD footer (§5).
  - Finally it closes the file.
- **INI-053** Once every ID other than its own has been imaged or skipped,
  the initiator shall stop probing, log `Initiator: all SCSI IDs imaged -
  imaging complete` once, and report phase "complete" to the front panel
  (PNL-093). It keeps serving USB, the panel and the LED.
- **INI-055** If `[SCSIn] InitiatorStartSector` is set for the target, the
  copy shall start at that LBA. It is logged as `Using Alternate Start
  Sector <lba> For SCSI ID <n>`. The file offset for that LBA is open
  question OQ-PLT-6.

### 3.3 LED and logging

- **INI-060** While copying, the LED shall show progress: in each 256 ms
  period it is on for (done / total) × 256 ms, clamped to 50–206 ms. The LED
  shall keep updating during delays and between commands.
- **INI-061** The log shall be saved to the card at most once per second
  while imaging (PLT-073).

## 4. Data integrity rules

- **INI-070** Data written to the image shall be exactly the bytes received
  in the DATA IN phase, in LBA order. The image shall start at LBA 0, or at
  `InitiatorStartSector`.
- **INI-071** A transfer counts as successful only when:
  - all expected bytes were received;
  - no parity error occurred (unless parity checking is off);
  - the SD write succeeded;
  - the status was GOOD, or CHECK CONDITION with RECOVERED ERROR or UNIT
    ATTENTION.

## 5. VHD output

- **INI-075** With `InitiatorVHD = Yes`, a non-removable direct-access
  target with 512-byte sectors shall be written as `.vhd`. The raw sectors
  are followed by a 512-byte fixed-disk VHD footer, logging `VHD output
  enabled for SCSI ID <n>`. Targets with other sector sizes shall be
  written raw as `.hda`, logging `WARNING: VHD requested but drive uses <n>
  -byte sectors (VHD requires 512). Writing raw .hda instead.`
- **INI-076** VHD footer contents (big-endian):

| Offset | Size | Value |
|---|---|---|
| 0 | 8 | cookie `conectix` |
| 8 | 4 | features 0x00000002 |
| 12 | 4 | version 0x00010000 |
| 16 | 8 | data offset 0xFFFFFFFFFFFFFFFF |
| 24 | 4 | timestamp 0 |
| 28 | 4 | creator application `bsci` |
| 32 | 4 | creator version 0x00010000 |
| 36 | 4 | creator OS `Wi2k` |
| 40 | 8 | original size = image byte count |
| 48 | 8 | current size = image byte count |
| 56 | 4 | geometry C (u16), H (u8), S (u8), per the Microsoft VHD specification's geometry algorithm |
| 60 | 4 | disk type 2 (fixed) |
| 64 | 4 | checksum = one's complement of the byte sum of the footer with this field zero |
| 68 | 16 | unique ID, generated deterministically from SCSI ID and size |
| 84 | 1 | saved state 0 |
| 85 | 427 | zero |

  The firmware logs `VHD footer written successfully` or `WARNING: Failed
  to write VHD footer`.

## 6. USB MSC initiator

- **INI-080** If `InitiatorMSC = Yes`, or on Ultra the USB INITIATOR switch
  is on, initiator mode shall expose SCSI targets as USB mass-storage LUNs
  instead of imaging them.
  1. The firmware waits `InitiatorMSCInitDelay` ms (default 300; a
     non-default value is logged). This lets the USB serial console attach
     first.
  2. It logs `Entering USB MSC initiator mode` and `SCSI Initiator:
     activating USB MSC mode`.
  3. It logs the prefetch depth or that read-only mode is on.
  4. It scans for targets.
  On boards with a wireless module, the status LED shall be turned off in
  this mode. The CYW43 LED access conflicts with USB servicing.
- **INI-081** Target scan:
  - For each ID except its own, the firmware shall send INQUIRY. A target
    that answers becomes the next LUN, in ID order. Empty removable drives
    are included.
  - It then sends TEST UNIT READY and, if ready, READ CAPACITY and the
    READ(10) test (INI-037).
  - It logs `Found SCSI drive with ID <n>: <vendor> <product> (<DISK |
    REMOVABLE | CD-ROM | MO | OTHER>) capacity <n> MB`.
  - If the target is ready but READ CAPACITY fails, it assumes 1 GB of
    512-byte sectors with READ(6).
  - If the target is not ready, it logs `- no media present` and records
    capacity 0.
  - START STOP UNIT shall not be sent during the scan.
  - The total is logged: `SCSI Initiator: found <n> SCSI drives`.
  - With no target found, the scan shall repeat every 5 s.
- **INI-082** USB MSC command mapping per LUN:
  - **INQUIRY**: passed through to the target. Vendor, product and
    revision come from the target's INQUIRY data.
  - **Writability**: the firmware shall send MODE SENSE(6) with DBD and
    allocation length 4. The LUN is write-protected when header byte 2
    bit 7 is set, or when `InitiatorMSCReadOnly` is on.
  - **TEST UNIT READY**: as INI-031 step 1, without START STOP UNIT.
  - **READ CAPACITY**: sent to the target. On failure or a zero count, the
    last good capacity shall be returned, so the host doesn't see the
    device flap to 0 blocks while media loads. A successful capacity is
    stored.
  - **START STOP UNIT**: passed through with Start, power condition and
    LoEj. LoEj shall be sent only to removable devices (CD, MO,
    direct-access with RMB), logging `Loading removable media` or
    `Ejecting removable media`.
  - **Other commands**: the CDB is passed through. CDB length comes from
    the opcode group: 6, 10, 10, 6, 16, 12, 6, 6.
  - **READ(10) from the host**: becomes READ(6) or READ(10) to the target
    (INI-037 rules), using the target's sector size.
  - **WRITE(10) from the host**: becomes WRITE(6) or WRITE(10) to the
    target, following the READ(10) choice. Refused when read-only,
    logging `--- Refusing host write request, InitiatorMSCReadOnly is
    set.`.
  - A status of RECOVERED ERROR or UNIT ATTENTION shall count as success.
    Other errors shall be logged and reported to the host as failures.
- **INI-083** Read-ahead:
  - After serving a host read, the firmware shall schedule a read-ahead of
    `InitiatorMSCPrefetchSectors` (default 32) sectors following it. The
    read-ahead is limited by the 64 KiB buffer and the end of the disk.
  - The main loop performs it while USB transfers the previous data.
  - Later host reads shall be served from the read-ahead buffer when it is
    for the same target, the same sector size and covers the LBA. The
    buffer is not re-fetched while it still covers the next LBA.
  - A host write shall invalidate the read-ahead.
  - If a read-ahead fails, read-ahead shall stay off for (window size +
    64) host reads, logging `Prefetch of sector <lba> + <n> failed: status
    <s>`.
  - `InitiatorMSCDisablePrefetch` turns read-ahead off.
- **INI-084** Sector sizes larger than the 512-byte USB transfer chunk,
  e.g. 2048-byte MO or CD media:
  - Reads shall fetch the whole sector (plus read-ahead where possible)
    into the buffer and hand it to USB in chunks. If a multi-sector fetch
    fails, retry with a single sector.
  - Writes shall gather chunks for one sector in order and write the
    sector once complete. A chunk out of sequence logs `USB write chunk out
    of sequence at LBA <lba> offset <o>` and fails.
  - No callback shall return zero bytes; the USB stack retries that
    forever and starves the watchdog.
- **INI-085** Every `InitiatorMSCStatusInterval` ms (default 5000; 0 = off),
  the firmware shall log `USB MSC: <n> commands, <kB/s> kB/s` when commands
  were handled. The LED shall be on during each target access.
- **INI-086** USB MSC initiator mode shall not need an SD card, and SD
  hot-plug handling shall be off in this mode. When it is selected by a
  hardware switch, it shall start without a card (PLT-057).

## 7. Tape imaging and DAT audio

Both are candidate features (see the introduction).

- **INI-090** Tape imaging (sequential device, type 0x01):
  - The probe shall skip READ CAPACITY and send READ BLOCK LIMITS (0x05)
    instead. Maximum = bytes 1–3, minimum = bytes 4–5. Equal values mean
    fixed-block mode.
  - Output name `TP<i>0_imaged.tap`, a SIMH TAP image (TAP-40): each
    record as a 4-byte little-endian length, the data padded to an even
    length, and the length again; each filemark as a zero length word; an
    end-of-medium marker (`FFFFFFFF`) after end of data. No space check; no
    preallocation.
  - Before reading, MODE SELECT(6) shall select variable-block mode and the
    density. The parameter list is 12 bytes: header `00 00 10 08`, block
    descriptor `<density> 00 00 00 00 00 00 00` (block length 0 selects
    variable-block mode, SCSI-2 10.3.3). The density comes from `[SCSI]
    Density`; default 0x00 (the drive's default density).
  - Reads shall be variable-block READ(6) commands with the transfer
    length in bytes. On a drive reporting min = max (fixed-block only),
    reads shall be fixed-block READ(6) commands (FIXED = 1) of whole blocks
    of that length.
  - Each read shall append one record (the bytes transferred) to the
    image; a read ending with FILEMARK appends its data, then a filemark.
  - BLANK CHECK after data has been read marks the end of data and ends
    imaging. BLANK CHECK before any data logs `Reload Tape!` and fails.
  - A read ending with FILEMARK set is not an error: the filemark is
    already passed (SCSI-2 10.2.4), and reading continues with the next
    tape file.
  - Other errors shall log the sense key, ASC/ASCQ and the FILEMARK and EOM
    bits, then SPACE (0x11) over one block and continue.
- **INI-091** DAT audio mode (`[SCSI] AudioMode = Yes`):
  - For DDS/DAT drives, the firmware shall skip READ CAPACITY. It reads
    frames of `AudioFrameSize` bytes (default 5822) with variable-length
    READ(6), assuming an unknown length.
  - Before reading it shall set audio mode with MODE SELECT(6), density
    0x80 (0x13 = DDS data mode), check it with MODE SENSE(6) (12 bytes,
    density at byte 4), log the position from READ POSITION (0x34) and
    REWIND (0x01, 120 s timeout).
  - One frame shall be read per command.
  - For each frame (5820 bytes or more), the firmware shall decode
    timecodes from the DAT subcode area, all BCD:
    - program time h:m:s:f at offsets 0x1683–0x1686;
    - absolute time at 0x168B–0x168E;
    - date/time Y M D h m s at 0x16A1–0x16A6.
    - It shall also read the interpolation flags at 0x16BB: bit 6 left,
      bit 5 right, both = both channels, neither = good frame.
  - It shall log each frame's ABS and PRG time and interpolation
    counters.
  - A frame whose absolute time, program time and date-hour are all zero
    is a null frame. After `InitiatorMaxNullFrames` (default 300; 0 = off)
    consecutive null frames, capture ends (`Consecutive null frame maximum
    reached, ending capture`).
  - BLANK CHECK with ASC/ASCQ 00/05 (end of data) ends capture normally
    (`End of data detected on tape`).
  - At the end, the firmware shall log the interpolation and good/total
    frame statistics and truncate the file to the data written.
  - Sense errors shall be logged with decoded sense key and ASC/ASCQ text.

## 8. Hardware limitations in initiator mode (INI-HW)

- **INI-100** v2 boards have no ATN output. The pin assigned to it (GPIO29)
  is not connected to the bus: it is VSYS sense on Pico and the CYW43 clock
  on W modules.
  - Selection with ATN and IDENTIFY (INI-011) therefore has no effect on
    v2. Targets see a selection without ATN and go straight to COMMAND,
    which INI-011 handles.
  - The firmware shall not drive GPIO29 as an output, which would fight
    the Wi-Fi chip on W modules.
  - SCSI-3 targets that require IDENTIFY cannot be imaged from v2 boards.
- **INI-101** Shared pins on v2: in initiator mode, the GPIOs used for
  target outputs are read as initiator inputs, and the reverse:
  - GPIO18: SEL in → C/D in;
  - GPIO19: REQ out → REQ in;
  - GPIO20: BSY in → BSY in;
  - GPIO21: RST in → SEL out;
  - GPIO22: I/O out → I/O in;
  - GPIO26: ACK in → ACK out;
  - GPIO28: ATN in → MSG in.

  The firmware shall reconfigure pin directions on entering initiator
  mode. In initiator mode RST cannot be read (GPIO21 drives SEL).
- **INI-102** Ultra and Ultra Wide route the initiator outputs (SEL, ACK,
  ATN) through a buffer enabled by I/O expander bit 2 (active low, I2C at
  100 kHz).
  - The firmware shall enable the buffer before arbitration.
  - It shall disable the buffer after releasing BSY during selection, so
    the target can drive BSY, and enable it again once the target answers.
  - It shall disable the buffer when releasing the bus, and around each
    bus-free check (with a 20 µs settle time).
  - Each switch costs an I2C transaction of about 100 µs or more. If one
    fails, the firmware logs `------ ERROR: Failed To Enable Initiator
    Signals` (or `Disable`) and abandons the selection.
- **INI-103** The initiator read accelerator needs PIO 0 state machine 0.
  - The Wi-Fi driver must not claim it. On W modules, Wi-Fi shall be shut
    down when no network device is configured, before initiator mode
    starts.
  - On RP2040 S/PDIF builds, the S/PDIF output shall be released when
    initiator mode starts (PLT-144).
- **INI-104** Pre-09a v2 boards cannot run initiator mode. Their REQ input
  pin (GPIO19) is the SEL output, and they have no I2C.
- **INI-105** In initiator mode the board shall not supply termination
  power or change termination. Termination is set by hardware jumpers or
  switches.
- **INI-106** Initiator transfers shall be 8-bit, or 16-bit on Ultra Wide
  after negotiation, and always asynchronous. Commands, messages and status
  shall always use 8 bits.

## 9. Mixed initiator/target (MIX-)

- MIX-1: On boards with arbitration support, the firmware shall emulate
  targets on configured IDs and act as initiator on its own initiator ID on
  the same bus, with another initiator present.
- MIX-2: As initiator, it shall arbitrate per SCSI-2, select with ATN, send
  IDENTIFY, negotiate synchronous transfers, accept disconnects and
  reselections, and handle MESSAGE REJECT, ABORT and bus reset.
- MIX-3: As target, it shall support disconnect/reselect for long operations
  (tape positioning, COPY) when the initiator granted disconnect privilege.
- MIX-4: Built-in copy manager: a target executing COPY or EXTENDED COPY shall
  read and write other devices on the bus as initiator, including real
  devices, not only those emulated on the same board.
- MIX-5: Bridging: an emulated target ID may forward commands to a real
  device on the bus (pass-through with logging), e.g. to expose a real tape
  drive under another identity or to log a host's traffic with a device.
- MIX-6: Initiator jobs (imaging, copying, verifying) shall be startable from
  the configuration file, the web interface and Toolbox vendor commands.
- MIX-7: On boards without arbitration support, initiator mode shall work as
  the only initiator on the bus, and the firmware shall refuse mixed mode.
