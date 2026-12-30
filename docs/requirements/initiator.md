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
- **INI-005** Automatic and manual imaging: the board key `[initiator]
  auto-image` (BCF-21) turns automatic imaging on or off. While it is
  unset, the card mode (SCF-53) decides: automatic with a card in
  compatible mode, manual in native mode. With automatic imaging, the
  imaging loop of §3 runs as specified. With manual
  imaging:
  - The firmware watches the bus for as long as no copy runs: it looks at
    IDs 0 to N−1 in turn, without a pause but for serving requests
    (INI-007), with INQUIRY, TEST UNIT READY and, on a ready device other
    than a tape, READ CAPACITY. It sends no START STOP UNIT, so a stopped
    drive stays stopped. A drive with a fixed medium that is not ready is
    asked for its capacity too; when it does not tell, the list keeps the
    one the same model had on that ID before, for as long as it answers. The sense of TEST UNIT READY tells the states of
    a device that is not ready apart: no medium (ASC 3Ah), starting (ASC
    04h/01), stopped (ASC 04h/02, and NOT READY without one of these from
    a drive with a fixed medium), else not ready. For 30 s after a start
    asked for (WEB-177a), stopped counts as starting. While requests follow
    each other within 300 ms, as in a transfer of files, it waits.
  - It keeps the list of devices, and logs a line when a device appears,
    gets ready or no longer answers.
  - It images only what the web interface starts (WEB-177): one device at
    a time, probed again and started when needed (INI-031), into the file
    name given there, with the copy loop, error handling and completion of
    INI-050 to INI-055. A finished or stopped job leaves the device in
    the list; it can be imaged again.
- **INI-006** A running imaging job, automatic or manual, can be stopped
  from the web interface: the copy loop ends after the batch in progress,
  the file is flushed and closed with the sectors copied so far, and the
  log says `Imaging of SCSI ID <n> stopped after <done> of <total>
  sectors`. The drive is then stopped with START STOP UNIT as in INI-052;
  a removable medium stays loaded. The request to stop says whether the
  image is kept or deleted; the firmware deletes it once the file is
  closed and logs `Deleted <name>`. In automatic mode the stopped ID is marked imaged.
- **INI-007** The web interface answers at all times in initiator mode:
  the page, the status, the RAM log, the imaging's state and progress
  (WEB-176) and "Stop" (INI-006) are served while a device is probed and
  copied. Requests that need the SD card or the configuration, and the
  console's line commands, are served between probes and while no job
  runs. Such a web request during a job is refused at once, and during a
  probe after at most 1 s, with an error that says why. A copy starts
  only after the requests accepted before it, uploads included, are done.
- **INI-008** A rename or deletion in the web interface (WEB-171) leaves
  initiator mode running, with its list of devices: no devices are
  presented, so the names and references on the card take effect at the
  next start.
- **INI-009** The card can be converted between the card modes (SCF-80 to
  SCF-91) in initiator mode. The start-up that computes a plan or runs it
  is followed by manual imaging, whatever `auto-image` and the card mode
  say, so the web interface or the console can go on with the conversion;
  the next start images as INI-005 says.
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
  4. It shall wait up to 250 ms (the selection time-out delay), polling
     every 100 µs, for the target to assert BSY. With no response it shall
     follow the selection time-out procedure of SCSI-2 6.1.3.1 b): release
     the data bus while keeping SEL (and ATN, where asserted) asserted,
     wait at least a selection abort time plus two deskew delays (200 µs
     plus 90 ns), and then, if BSY is still negated, release SEL and ATN
     and report "no response". A target that asserts BSY within that wait
     answered the selection, and the initiator continues with step 5.
     Informative: a target may still assert BSY up to a selection abort
     time after it last saw its selection valid, so releasing SEL together
     with the data bus could leave a target connected to no initiator.
  5. On response it shall wait at least two deskew delays, then release
     the data bus and SEL.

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
  - Later MESSAGE OUT phases send the message the initiator has pending
    (INI-021). A MESSAGE OUT phase with no message pending shall send NO
    OPERATION (0x08).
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
- **INI-016** DATA IN of 64 bytes or more into a word-aligned buffer
  should use a hardware-accelerated receive path. It shall be
  functionally the same as INI-014.
  - It aborts if no byte arrives for 10 s, if the target releases BSY, or
    if the phase changes. A phase change is seen on the REQ that comes
    with C/D asserted; that REQ is not acknowledged, and the CPU path
    continues from it (OQ-PLT-28).
  - The last bytes of a transfer that make no whole 32-byte step go
    through the CPU path.
  - Byte-by-byte reads shall give up waiting for REQ after 10 s.
- **INI-017** Command execution:
  1. Select.
  2. Loop over phases until bus free or COMMAND COMPLETE:
     - MESSAGE IN: read and handle the message (INI-021). COMMAND COMPLETE
       (0x00) ends the command.
     - MESSAGE OUT: see INI-011 and INI-021.
     - COMMAND: send the CDB.
     - DATA IN / DATA OUT: transfer from the current data pointer at the
       negotiated width. A data phase with no buffer, or one that runs past
       the end of the buffer, is an error (status −3).
     - STATUS: read the status byte.
  3. Negate ATN and wait for bus free.

  The command returns the status byte and the number of data bytes
  transferred, or −1 if there was no selection response. A data phase that
  ends before the buffer is full is a normal end: the target ends DATA IN
  when the allocation length or all available data have been transferred,
  whichever is less (SCSI-2 7.2.6), and a variable-block tape READ
  transfers only the record (SCSI-2 10.2.4). The caller decides
  from the command whether fewer bytes are an error: a command that
  defines the exact length of its data (READ or WRITE of a number of
  blocks, READ CAPACITY) with GOOD status and fewer bytes is an error
  (status −2); for commands with an allocation length (INQUIRY, REQUEST
  SENSE, MODE SENSE) and variable-block tape reads the count transferred
  is the length of the data. The watchdog shall be kept fed for the
  command's declared timeout (default 30 s).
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
- **INI-020** CHECK CONDITION and sense:
  - After CHECK CONDITION, the initiator shall send REQUEST SENSE
    (allocation length 18) to that target before any other command. The
    REQUEST SENSE clears the contingent allegiance condition and a pending
    unit attention (SCSI-2 7.9).
  - Sense data in the extended format (byte 0 response code 70h or 71h,
    at least 8 bytes) gives sense key, FILEMARK, EOM, ILI, the information
    field (a signed residue for tape, SCSI-2 8.2.14) and, when
    transferred, ASC and ASCQ. Sense data in the non-extended format
    (SCSI-1 7.1.2, often 4 bytes) carries no sense key; the command
    counts as failed with that error class and code logged.
  - UNIT ATTENTION means the target did not perform the command (SCSI-2
    7.9). Unless the caller's requirement says otherwise (INI-051, INI-087,
    INI-090), the initiator repeats the command after the REQUEST SENSE;
    up to 4 unit attentions in a row are repeated, since a target may
    queue several (SCSI-2 7.9, note 56).
  - RECOVERED ERROR means the command completed: its data is valid.
  - Every other sense key means the command failed.
- **INI-021** Messages:
  - MESSAGE IN:
    - COMMAND COMPLETE (0x00) ends the command.
    - SAVE DATA POINTER (0x02) copies the current data pointer to the
      saved data pointer.
    - RESTORE POINTERS (0x03) sets the current data pointer to the saved
      data pointer, which is the start of the buffer until a SAVE DATA
      POINTER arrives (SCSI-2 6.6.19). Bytes the target then sends again
      overwrite the buffer from that point.
    - MESSAGE REJECT (0x07) from the target rejects the last message the
      initiator sent. A rejected WDTR leaves the transfer width at 8 bits
      (INI-034); a rejected IDENTIFY or other message is logged and the
      command continues.
    - IGNORE WIDE RESIDUE (0x23, two bytes) after a 16-bit DATA IN on
      Ultra Wide: the given number of bytes of the last transfer are not
      data and are subtracted from the transferred count.
    - Every other message, including SDTR, WDTR (outside the initiator's
      own negotiation, INI-034), DISCONNECT, LINKED COMMAND COMPLETE and
      reserved codes, shall be rejected: the initiator asserts ATN before
      it releases ACK on the last byte of the message (for an extended
      message, after reading all its bytes) and sends MESSAGE REJECT
      (0x07) in the MESSAGE OUT phase that follows (SCSI-2 6.6.14,
      6.6.21, 6.6.23). A rejected SDTR or WDTR leaves transfers
      asynchronous and 8 bits wide.
    - A parity error on a message byte: the initiator asserts ATN before
      it releases ACK and sends MESSAGE PARITY ERROR (0x09).
  - A parity error in DATA IN or STATUS (INI-015): the initiator asserts
    ATN and sends INITIATOR DETECTED ERROR (0x05) at the next MESSAGE OUT
    phase. The target may retry the transfer after RESTORE POINTERS; a
    command that still ends with GOOD status after the error counts as
    failed.
  - When the target asks for a message again (REQ in MESSAGE OUT after
    ATN was negated, with no phase change in between), the initiator
    shall resend all bytes of the previous message, with ATN asserted
    again for a message of more than one byte (SCSI-2 6.1.9.2).
  - These responses need ATN. On v2 boards, which have no ATN output
    (INI-100), the initiator acknowledges SDTR, WDTR and unknown messages
    without answering them; a target that gets no SDTR or WDTR response
    falls back to asynchronous 8-bit transfers (SCSI-2 6.6.21, "abnormal
    condition"). SAVE DATA POINTER and RESTORE POINTERS are honoured on
    every board, and a parity error fails the command.

## 3. Imaging loop

- **INI-030** The firmware shall work through IDs 0 to N−1 in round-robin
  order. It skips its own ID and IDs already marked as imaged. Before each
  probe it waits 1 s (still serving USB, panel and LED) and logs `Scanning
  SCSI ID <n>`.
- **INI-031** Probe sequence for a target:
  1. INQUIRY with allocation length 36. INQUIRY is performed even with a
     unit attention pending (SCSI-2 7.9), so it comes first.
     - No response to selection ends the probe.
     - Fewer than 36 bytes is a normal answer (INI-017): SCSI-1 targets
       may return as few as 5. Fields not transferred are logged as empty.
     - Peripheral qualifier 3 or device type 1Fh (byte 0 = 7Fh): no device
       on LUN 0 (SCSI-2 7.5.3); the ID is skipped as in INI-035.
     - CHECK CONDITION (a target that does not implement INQUIRY): after
       REQUEST SENSE the target is treated as a SCSI-1 direct-access
       device.
  2. TEST UNIT READY, repeated after each unit attention (INI-020).
     - NOT READY on a device type whose command set defines 1Bh as START
       STOP UNIT (0x00, 0x04, 0x05, 0x07, and a target treated as
       direct access in step 1): go to step 3.
     - NOT READY on any other type (a tape without a cartridge) ends the
       probe; the ID is probed again on the next pass.
  3. START STOP UNIT with Start = 1 and Immed = 0, timeout 60 s, only for
     the device types of step 2 and only when TEST UNIT READY reported
     NOT READY.
     - ILLEGAL REQUEST means the target does not implement START STOP UNIT
       (it is optional, SCSI-1 table 8-1 and SCSI-2 table 108); the probe
       continues.
     - NOT READY: wait 1 s, send START STOP UNIT with Start = 0 and
       Immed = 1, then Start = 1 again; this helps drives that only start
       after being stopped.
     - Then TEST UNIT READY every 500 ms while it reports NOT READY other
       than ASC 3Ah: for up to 30 s with ASC 04h/01 (becoming ready), else
       for up to 8 s with START STOP UNIT, Start = 1, again every 2 s. A
       drive may answer the start before its motor is up to speed, and one
       whose motor still runs down may take no start (measured on a
       Quantum LPS540S, 0.6 s after a stop).
     - A target still not ready ends the probe and is probed again on the
       next pass.
     Opcode 1Bh is LOAD UNLOAD on sequential-access devices, STOP PRINT on
     printers and SCAN on scanners, so the probe sends it to none of
     those types.
  4. Ultra Wide only: bus width negotiation (INI-034).
  5. READ CAPACITY(10) for direct-access types (INI-035); READ BLOCK
     LIMITS for tapes (INI-090). Sector count = last LBA + 1.
  The LED shall be on during the probe.
- **INI-032** If READ CAPACITY fails on a ready direct-access target, the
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
  - Once the target is ready (INI-031 steps 2–3), the initiator shall send
    IDENTIFY plus a WIDE DATA TRANSFER REQUEST for `InitiatorBusWidth`
    (default 1 = 16-bit), in a select-with-ATN message exchange.
  - If the target agrees to the same width, the initiator shall confirm it
    with an INQUIRY at that width.
  - If the target refuses, answers with another width, doesn't answer, or
    the INQUIRY fails, the initiator shall send IDENTIFY + WDTR (8-bit)
    and use 8 bits. A target that accepts a WDTR also resets its
    synchronous agreement to asynchronous (SCSI-2 6.6.23), so this one
    exchange returns the target to 8-bit asynchronous transfers. Wide
    negotiation always comes before any synchronous negotiation (SCSI-2
    6.6.23).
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
  stale data: its clusters are allocated at the start, its directory
  entry shows size 0 until it is closed, and deleting an unfinished file
  frees all its clusters (OQ-PLT-27). If the file can't be created, the firmware shall log `Failed
  to open file for writing: <name>` and try again on the next pass (open
  question OQ-PLT-7).
- **INI-045** Imaging start shall be logged as `Starting to copy drive data
  to <name>`.
- **INI-046** Before the copy, the initiator shall capture the target's
  personality (DRV-30 to DRV-37) for direct-access, optical, write-once
  and CD-ROM targets, and write it next to the image and into the library
  (DRV-41). `[initiator] capture-drive = false` (`InitiatorCaptureDrive =
  No`) turns this off. A failed capture is logged and the copy goes on.
- **INI-047** Capture-only run: with `[initiator] capture-only = true`
  (`InitiatorCaptureOnly = Yes`) the initiator captures the personality of
  each target and images nothing: no image file, no copy, no free-space
  check, and START STOP UNIT only when the probe needed it. A drive owner
  collects personalities for the library in seconds per drive.
- **INI-048** `[initiator] capture-timing` (`InitiatorCaptureTiming`,
  default true) turns the timing measurement of DRV-36 on or off.

### 3.2 Copy loop

- **INI-050** Copy loop:
  - Read batches of up to the per-command maximum (INI-037) and write each
    batch to the file in order.
  - Each successful batch shall flush the file. When the batch changes
    the whole percentage done, it shall log `SCSI read succeeded, sectors
    done: <done> / <total> speed <kB/s> kB/s - <pct>%`; so a copy logs at
    most one such line per percent (OQ-PLT-29).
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
  - After a failed command or transfer, REQUEST SENSE shall be sent
    (INI-020). The firmware logs the 18-byte sense data, sense key, ASC
    and ASCQ, and a line `-- <command> on target <n> failed with status
    <s> and sense_key <k> (<name>)`.
  - A CHECK CONDITION whose sense key is RECOVERED ERROR shall count as
    success.
  - UNIT ATTENTION means the read was not performed: the batch is read
    again after the REQUEST SENSE (INI-020), and that repeat does not
    count as a retry. On a removable medium, UNIT ATTENTION with ASC 28h
    (medium may have changed) or 29h (power on or reset) ends the image:
    the firmware logs `Medium changed during imaging of SCSI ID <n>`,
    closes the file and does not count the medium as imaged, since the
    sectors already written may come from another medium.
- **INI-052** Completion:
  - For the device types that take START STOP UNIT (INI-031 step 2), the
    firmware shall send START STOP UNIT with Start = 0, Immed = 1, so the
    drive spins down, logging `Stopping the drive on SCSI ID <n>`. For
    removable media it also sets LoEj (eject), logging instead `Ejecting media on
    SCSI ID: <n>`. ILLEGAL REQUEST (command not implemented) is logged at
    debug level and ignored. A tape is rewound (INI-090) and stays
    loaded.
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
  - the status was GOOD, or CHECK CONDITION with RECOVERED ERROR.
  A CHECK CONDITION with UNIT ATTENTION transferred no data (SCSI-2 7.9);
  the command is repeated (INI-020, INI-051).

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
  - It then sends TEST UNIT READY, repeated after each unit attention
    (INI-020), and, if ready, READ CAPACITY and the READ(10) test
    (INI-037).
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
  - **TEST UNIT READY**: passed through to the target; a unit attention is
    handled as INI-087.
  - **READ CAPACITY**: passed through to the target. A failure (e.g. NOT
    READY while a medium loads) is reported to the host with the
    target's sense data, and the host retries. A successful capacity and
    sector size are stored for the read and write mapping below and are
    dropped on a medium change (INI-087).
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
  - A CHECK CONDITION with RECOVERED ERROR shall count as success. UNIT
    ATTENTION is handled as INI-087. Other errors shall be logged and
    reported to the host as failures with the target's sense data.
- **INI-083** Read-ahead:
  - After serving a host read, the firmware shall schedule a read-ahead of
    `InitiatorMSCPrefetchSectors` (default 32) sectors following it. The
    read-ahead is limited by the 64 KiB buffer and the end of the disk.
  - The main loop performs it while USB transfers the previous data.
  - Later host reads shall be served from the read-ahead buffer when it is
    for the same target, the same sector size and covers the LBA. The
    buffer is not re-fetched while it still covers the next LBA.
  - A host write shall invalidate the read-ahead, and so does a medium
    change or any unit attention from that target (INI-087).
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
- **INI-087** Unit attention and sense in USB MSC mode:
  - When a command to the target ends with CHECK CONDITION, the firmware
    reads the sense data (INI-020) and keeps it for that LUN. The host's
    next REQUEST SENSE to the LUN is answered with the kept sense data,
    which is then cleared; with none kept, REQUEST SENSE is passed
    through.
  - Any UNIT ATTENTION from a target invalidates the read-ahead buffer
    for it (INI-083).
  - UNIT ATTENTION with ASC 28h (medium may have changed), and on a
    removable LUN also 29h (power on or reset), is a medium change
    (SCSI-2 7.9 a)): the firmware drops the stored capacity and sector
    size, reads them again with READ CAPACITY on the next access, and
    fails the host command with CHECK CONDITION and the target's UNIT
    ATTENTION sense data. The host command is not repeated to the target,
    so a write the host meant for the previous medium never reaches the
    new one, and the host learns of the change and reads the capacity
    again.
  - NOT READY with ASC 3Ah (medium not present) drops the stored capacity
    and the read-ahead as well and is reported to the host.
  - Every other UNIT ATTENTION (29h on a fixed LUN, 2Ah parameters
    changed, 3Fh operating conditions changed) is handled as INI-020: the
    command is repeated to the target and the host sees its result.

## 7. Tape imaging and DAT audio

Both are candidate features (see the introduction).

- **INI-090** Tape imaging (sequential device, type 0x01):
  - The probe shall skip READ CAPACITY and send READ BLOCK LIMITS (0x05)
    instead. Maximum = bytes 1–3 (0 = not specified), minimum = bytes
    4–5. Equal non-zero values mean the drive supports fixed-block mode
    only, with that block length (SCSI-2 10.2.5).
  - Output name `TP<i>0_imaged.tap`, a SIMH TAP image (TAP-42): each
    record as a 4-byte little-endian marker (class and length), the data
    padded to an even length, and the marker again; each filemark as a
    zero marker; an end-of-medium marker (`FFFFFFFF`) after end of data.
    No space check; no preallocation.
  - Before reading, MODE SELECT(6) shall select the block mode and the
    density. The parameter list is 12 bytes: header `00 00 10 08`, block
    descriptor `<density> 00 00 00 00 <block length, 3 bytes>`. The
    block length is 0 (variable-block mode, SCSI-2 10.3.3), or the READ
    BLOCK LIMITS value on a fixed-block-only drive: such a drive needs
    FIXED = 1 in READ, and FIXED = 1 with a block length of zero is
    rejected with ILLEGAL REQUEST (SCSI-2 10.1.8). The density comes from
    `[SCSI] Density`; default 0x00 (the drive's default density).
  - Variable-block mode: reads shall be READ(6) with FIXED = 0, SILI = 0
    and a transfer length of the READ BLOCK LIMITS maximum, capped at the
    imaging buffer (64 KiB, INI-050); the buffer size when the maximum is
    not specified.
  - Fixed-block mode: reads shall be READ(6) with FIXED = 1 and a
    transfer length of as many blocks as fit in the imaging buffer. Each
    block is one record in the image.
  - A read ending with GOOD status appends the bytes transferred as one
    record (variable) or as one record per block (fixed).
  - A read ending with CHECK CONDITION is handled by its sense data
    (INI-020); the logical position after each case is the one SCSI-2
    10.2.4 and 10.1.8 define, so no case needs a SPACE:
    - FILEMARK set: append the data transferred before the filemark (in
      fixed mode, requested blocks minus the information field), then a
      filemark, and continue with the next tape file. The filemark has
      already been passed (SCSI-2 10.2.4).
    - NO SENSE with ILI, variable mode, information field ≥ 0: the record
      was shorter than the transfer length. Append one record of
      (transfer length − information) bytes and continue; the position is
      after that record.
    - NO SENSE with ILI, variable mode, information field < 0, or 0 with
      the full transfer length received: the record was longer than the
      transfer length. Append the bytes received as a record of class 8
      (recorded with error, TAP-42), log `Record longer than <n> bytes
      truncated`, and continue; the position is after that record.
    - NO SENSE with ILI, fixed mode: append the (requested − information)
      whole blocks read, log the incorrect-length block, append it as an
      empty record of class 8, and continue; the position is after it.
    - MEDIUM ERROR (unrecovered read error) without EOM: append the data
      read before the bad block (fixed mode: requested minus information
      blocks), then an empty record of class 8 for the bad block, log the
      sense, and continue; the position is after the unrecovered block
      (SCSI-2 10.1.8). After `InitiatorMaxRetry` such errors in a row,
      imaging ends as for EOM.
    - EOM set, with any sense key (NO SENSE, MEDIUM ERROR, VOLUME
      OVERFLOW): append the data transferred, log `End of medium on SCSI
      ID <n>`, and end imaging.
    - BLANK CHECK after data has been read marks the end of data and ends
      imaging. BLANK CHECK before any data logs `Reload Tape!` and fails.
    - UNIT ATTENTION: the tape position is lost (the medium may have been
      changed, or the drive was reset). The firmware logs it and ends
      imaging with the image marked incomplete in the log.
    - Any other sense key: log the sense key, ASC/ASCQ and the FILEMARK,
      EOM and ILI bits, and end imaging.
  - Imaging ends with the end-of-medium marker, then REWIND (0x01) with
    Immed = 1. The tape is not unloaded.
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
- **INI-101a** Basic board (HWB-3): initiator mode drives the initiator
  half of the control transceiver (`INI_DIR` high: ACK and ATN from their
  GPIOs, ATN held released) and receives the target half (`TGT_DIR` low:
  IO, C/D, MSG and REQ). BSY and SEL go through their own open-drain
  drivers (GPIO 13, 12) and receivers (GPIO 10, 9); the data bus is
  driven through `DB_DIR` (GPIO 15). RST stays readable (GPIO 8). The
  firmware sets ACK and ATN released before `INI_DIR` goes high.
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
- **INI-103** The initiator read accelerator needs PIO 0 state machines 0
  and 1, DMA channels 0 and 1 and the instruction slots of the target
  programs, all of which initiator mode leaves idle.
  - The Wi-Fi driver must not claim them; it keeps state machine 3 and
    stays on in initiator mode (OQ-PLT-28).
  - On RP2040 S/PDIF builds, the S/PDIF output shall be released when
    initiator mode starts (PLT-144).
  - The copy loop's two halves (INI-050) are the targets' idle transfer
    RAM. On the RP2350, initiator mode also takes 64 KiB and the parity
    area from the end of the RAM region (BCF-48) before Wi-Fi gets the
    rest, so each half holds the 64 KiB of INI-037; on the RP2040 the
    idle transfer RAM is split in two (OQ-PLT-30).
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
  the configuration file and the web interface.
- MIX-7: On boards without arbitration support, initiator mode shall work as
  the only initiator on the bus, and the firmware shall refuse mixed mode.
