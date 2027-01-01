# Target core (TGT-)

Behavior of the SCSI target core shared by all emulated device types: bus
protocol, messages, generic commands, sense handling, MODE SENSE/SELECT
framework, host quirk modes and the configuration keys that change protocol
behavior. Device-specific commands (READ/WRITE, READ CAPACITY, START STOP
UNIT, CD-ROM, tape, printer, network) are specified in the other
requirement documents and are only referenced here by name.

Conventions:

- Sense data is written as key/ASC/ASCQ, for example `5/24/00` (ILLEGAL
  REQUEST, INVALID FIELD IN CDB).
- "SCSI-1 mode" and "SCSI-2 mode" refer to the host compatibility mode
  defined in TGT-20. Several timings and response formats depend on it.
- Behavior for IBM AS/400 hosts (AS/400 quirk and preset, custom INQUIRY
  data, skip commands) is collected in Section 16 and referenced from the
  generic sections where it applies.
- Questions that the standards cannot settle are listed in
  `open-questions.md` and referenced as "open question OQ-TGT-n".
- Configuration keys are written in `bluescsi.ini` syntax (their
  `spork.toml` names: SCF-30). `[SCSI]` keys apply to all targets;
  `[SCSIn]` keys (n = target ID) override them per target.
- The requirements state standard behaviour. A behaviour that departs
  from the standards is a quirk of `quirks.md` and names its QRK- entry.
  In compatible card mode the quirks of `original-defaults` (QRK-1a) are
  in effect; in native card mode a quirk acts only where configuration
  selects it (SCF-54).

## 1. Targets, IDs and LUNs

- TGT-1: The firmware shall emulate up to 8 targets (IDs 0-7) on narrow
  boards and up to 16 targets (IDs 0-15) on the Ultra Wide board,
  simultaneously, each answering selection on its own ID.
- TGT-2: Each target ID shall implement LUN 0, and LUNs 1 to 7 that the
  configuration gives an image (SCF-70, SCF-71, CFG-074), as long as the
  board has room for them: each LUN from 1 to 7 takes a target slot of
  its own (8 in all, the IDs' LUN 0 first) and one of the 4 LUN tables
  the board keeps (SCF-71). A LUN is a target of its own for sense data,
  unit attention, reservation and the device's state (SCSI-2 7.5.3); the
  transfer agreement belongs to the ID (TGT-42).
- TGT-2a: A command for a served LUN n ≠ 0 of the selected ID, by
  IDENTIFY or CDB byte 1 (TGT-67), runs on that LUN's target as soon as
  its CDB is in, before every rule of TGT-73; that target sends its
  status and messages and ends the connection. A served LUN of the ID
  comes before `MapLunsToIDs` (TGT-68).
- TGT-3: A target ID responds to selection only when an image or device is
  configured for it. Unconfigured IDs shall not respond.
- TGT-4: When the selection data carries the IDs of two configured
  targets, the firmware shall respond for exactly one of them (the lowest
  configured table slot that matches); the other ID is the initiator ID
  (TGT-16).
- TGT-5: Each target shall keep its own state: per initiator (TGT-16) the
  sense data (TGT-77), the stored diagnostic page (TGT-106), the pending
  unit attention (TGT-86) and the synchronous period and offset and bus
  width agreed with that initiator (TGT-42, TGT-46); for the target as a
  whole the reservation, the started flag and the live block size (from
  MODE SELECT).
- TGT-6: When the Apple quirk mode is active and a target is configured on
  ID 7, the firmware shall log a warning that Macintosh hosts use ID 7.
  The target is still emulated.

## 2. Bus free, arbitration, reselection

- TGT-7: On boards without arbitration hardware (the v2 boards: asserting
  BSY switches the board's role and the data transceiver cannot drive one
  bit while receiving the others, `docs/hardware/mixed-initiator-target.md`)
  the target shall never arbitrate and never disconnect or reselect. Once
  selected it holds the bus until the command completes (or an abort, bus
  device reset or bus reset occurs). The disconnect privilege bit of
  IDENTIFY is recorded but has no effect. Disconnect and reselection on
  boards with arbitration hardware (the scsi-spork board, HW-15, HW-15a) are specified
  with that board's PHY.
- TGT-8: Entering bus free after a command, the target shall wait a bus free
  delay, then release all signals, then wait 800 ns before it considers
  selections again. The bus free delay is `BusFreeDelay` microseconds when
  that key is non-zero; when it is zero (default) the delay is 2 µs in
  SCSI-1 mode and 0 in SCSI-2 mode.
  Rationale: some samplers need the extra delay; an Adaptec AHA-154x
  under SINIX-Z is reported to need about 50 µs (OQ-TGT-7).
- TGT-9: While another device uses the bus (BSY asserted, no selection of
  ours), the target shall stay passive and keep its outputs released.

## 3. Selection

- TGT-10: The target shall recognise selection when SEL is asserted while
  BSY is deasserted and the data bus carries the bit of one of its IDs (DB0-7
  on narrow boards, DB0-15 on the Ultra Wide board).
- TGT-11: Single-initiator selection without arbitration (SCSI-1/SASI hosts
  that assert SEL directly without having asserted BSY and their own ID)
  shall be accepted the same as a normal selection.
- TGT-12: The selection data shall be latched at the moment SEL is seen.
  The target shall assert BSY only when, within the selection abort time
  (200 µs) before it, SEL was still asserted and the data bus still
  carried its ID bit (SCSI-2 5.7.16, 6.1.3.1; X3.131-1986 5.1.3); it
  checks this immediately before BSY. A selection aborted earlier is not
  answered, and the target returns to waiting for selection.
  With the quirk `late-selection` (QRK-201) the target completes a latched
  selection even when the initiator has released SEL before BSY.
  Rationale: the Philips P2000C (Xebec S1410 adapter) releases SEL after
  about 600 ns without waiting for BSY; some early Mac Plus ROMs also need it.
- TGT-13: Before asserting BSY the target shall wait the selection delay:
  - `SelectionDelay` = 255 (auto, default): none; with the quirk
    `scsi1-selection-delay` (QRK-202) 1 ms when the host compatibility mode
    last determined is SCSI-1 or unknown (including the first selection
    after power-on or bus reset), otherwise none;
  - any other value: that many milliseconds (0 = respond immediately);
  - with the Xebec quirk: always 1 ms, regardless of `SelectionDelay`.

  The check of TGT-12 follows the delay, so a host that aborts the
  selection during the delay gets no answer.
  Rationale: SCSI-1 samplers using a 5380 need at least 1 ms; the Mac Plus
  ROM aborts selection after less than 1 ms and needs 0.
- TGT-14: After asserting BSY the target shall wait for the initiator to
  release SEL, then proceed. If SEL is still asserted 250 ms after BSY, the
  target shall release BSY and perform the bus reset procedure (TGT-32).
  With the Xebec quirk the target shall proceed after 10 ms even if SEL is
  still asserted (Xebec hosts may hold SEL until the command ends).
- TGT-15: The target shall sample ATN about 100 ns after asserting BSY. ATN
  asserted at that time means the initiator wants a MESSAGE OUT phase before
  COMMAND.
- TGT-16: The target shall decode the initiator ID from the selection data:
  the data bit other than the selected target's own ID (DB0-7 on narrow
  boards, DB0-15 on the Ultra Wide board) is the initiator ID (SCSI-2
  6.1.3). When only the target's bit is set (single-initiator selection,
  TGT-11), the initiator is "unidentified"; an unidentified initiator is a
  distinct initiator identity of its own for reservations (Section 11),
  sense data and unit attention (Section 10) and transfer agreements
  (Section 7), and always transfers asynchronously and 8 bits wide.
- TGT-16a: The target shall not respond to a selection whose data bus
  carries more than two ID bits, nor, with `EnableParity` = Yes, to a
  selection whose data bus fails the parity check (SCSI-2 6.1.3). The
  check uses the bus as sampled for TGT-12.

## 4. Host compatibility mode

- TGT-17: The compatibility mode is per selection and global (not per
  target). It is "unknown" after power-on and after bus reset.
- TGT-18: A selection without ATN shall set SCSI-1 mode. With the quirk
  `no-unit-attention` (QRK-301) it also discards the pending unit
  attention of the selected target for that initiator.
  Rationale: unit attention breaks many SCSI-1 and SASI hosts.
- TGT-19: A selection with ATN shall set SCSI-2 mode when `EnableSCSI2` is
  Yes, and "SCSI-2 disabled" mode when `EnableSCSI2` is No.
- TGT-20: Where this document says "SCSI-1 mode", it means the modes unknown,
  SCSI-1 and SCSI-2-disabled. "SCSI-2 mode" means a selection with ATN while
  `EnableSCSI2` = Yes.

## 5. Phases, handshake and timing

- TGT-21: Phase sequence for a command: (MESSAGE OUT if ATN) → COMMAND →
  optional DATA IN or DATA OUT → STATUS → MESSAGE IN → BUS FREE, with the
  linked-command and quirk exceptions of Section 8.
- TGT-22: Before changing phase the target shall wait until ACK is
  deasserted. MSG, C/D and I/O shall be switched together (well inside the
  400 ns the standard allows; some hosts are less tolerant).
- TGT-23: After a phase change the target shall wait before the first REQ:
  400 ns bus settle, plus 400 ns when the I/O direction changed, plus the
  phase change delay. The phase change delay is `PhaseChangeDelay`
  microseconds when non-zero; when zero (default) it is 100 µs in SCSI-1
  mode and 0 in SCSI-2 mode.
  Rationale: the E-mu Emax sampler needs 100 µs.
- TGT-24: On entering DATA IN or DATA OUT the target shall additionally wait
  the data phase delay before changing phase: `DataPhaseDelay` microseconds
  when non-zero; when zero (default) 400 µs in SCSI-1 mode and 0 in SCSI-2
  mode. Device handlers may overlap this delay with media access.
  Rationale: Akai S1000/S3000 samplers need about 400 µs between command and
  data phase.
- TGT-25: Asynchronous byte transfer to the host: data valid at least 55 ns
  (deskew plus cable skew) before REQ is asserted; release data and REQ after
  ACK is seen; wait for ACK to be deasserted before the next byte. The
  single-byte path used for status and message bytes uses 100 ns data setup.
- TGT-26: Asynchronous byte transfer from the host: assert REQ, sample
  data and parity continuously until ACK is seen asserted and take the
  sample from just before that, deassert REQ, wait for ACK deasserted.
  An initiator sets the data up a deskew delay and cable skew (55 ns)
  before it asserts ACK and holds it until REQ is deasserted (SCSI-2
  5.1.1), so the sample is the byte.
  Rationale: an initiator that still sends with synchronous ACK pulses to
  a target that starts without its agreement (OQ-TGT-8) changes the data
  soon after ACK; a sample 100 ns after ACK, as the reference firmware
  takes it, stores each byte as the one after it. Measured on 2026-12-15
  on the RP2350 with an AHA-2940UW at Fast-20 after a power-up of the
  board: every DATA OUT arrived shifted by one byte, without an error.
- TGT-27: Synchronous transfers shall be used only in DATA IN and DATA OUT
  phases, and only after a successful SDTR (Section 7). COMMAND, STATUS and
  MESSAGE phases are always asynchronous and 8 bits wide.
- TGT-28: Synchronous signal timing minimums per speed class, which follows
  the negotiated period (data setup before REQ asserted / REQ assertion /
  REQ negation / data held after REQ asserted):
  - period ≥ 200 ns (SCSI-2 Table 7: deskew 45 ns, cable skew 10 ns, hold
    45 ns, assertion and negation 90 ns): 55 / 90 / 90 / 100 ns;
  - Fast-10, 100 to 196 ns (fast deskew 20 ns, fast cable skew 5 ns, fast
    hold 10 ns, fast assertion 30 ns): 25 / 30 / 30 / 35 ns;
  - Fast-20, below 100 ns: 11.5 / 15 / 15 ns, data held through the REQ
    assertion (Fast-20 is defined after X3.131-1994).

  Data held is measured from the assertion of REQ to the next data change
  (SCSI-2 6.1.5.2). The period between REQ edges shall equal the
  negotiated period. When a class's minimums do not fit the period at the
  system clock, the platform floor of TGT-38 is raised to the shortest
  period that fits them. ACK counting in synchronous DATA IN shall detect
  short ACK pulses by edge.
- TGT-29: All bus waits shall abort when a bus reset is detected.
- TGT-30: If a data-out (host to target) transfer makes no progress for 5 s,
  the target shall log the CDB, phase and expected byte count and perform the
  bus reset procedure (TGT-32). If the transfer engine is found busy when a
  phase change is requested, the target shall likewise force the bus reset
  procedure.
- TGT-30a: A transfer in any information phase that makes no progress for
  5 s shall end the connection like TGT-30, and the target logs a warning
  with the selected ID, the phase, the bytes of the phase handshaken
  before the stop (or, where the PHY does not count them, the length), and the levels
  of REQ, ACK and ATN as the board reads them; in COMMAND, DATA OUT and
  MESSAGE OUT also the byte on the data bus:
  `No progress for 5 s at ID <n>: <phase>, after <k> of <length> bytes;
  REQ <level>, ACK <level>, ATN <level>, data bus <xx>h`, each level
  `asserted` or `released`; without the count the part after the phase
  reads `<length>-byte transfer`. The line is written whether debug logging is
  on or not. A host that stops in the middle of a command, holds ACK or
  asserts ATN where the target does not expect it shows which of these
  it did without a logic analyzer.

## 6. Bus reset and watchdog

- TGT-31: RST shall be glitch-filtered: RST must read asserted twice, 500 ns
  apart, to count as a bus reset.
- TGT-31a: While the board waits for a selection, a reset pulse from 550 ns
  on shall count also when RST is released before the firmware runs, as
  SASI hosts pulse RST far shorter than the 25 µs of SCSI (the Philips
  P2000C: 1.2 µs). On the BlueSCSI v2 Desktop board a PWM slice measures
  the pulse. A pulse during a connection or during work between
  connections counts when it lasts until the firmware looks, and so does
  every pulse on the Basic board, whose RST input (GPIO 8) cannot gate a
  PWM slice. Short pulses within one wake-up of the firmware (about 10 µs)
  add up. Measured on a Pico and a Pico 2 on 2027-01-01, 500 pulses each:
  from 515 ns on every pulse counts, up to 470 ns none.
- TGT-32: On bus reset the target shall immediately release all bus signals
  and abandon the current command. It shall then:
  - reset host compatibility mode to unknown and clear the selected LUN;
  - set the synchronous period and offset of every target with every
    initiator to async (or to the forced values of TGT-62 when configured)
    and the bus width to 8 bit;
  - for every target and every initiator: set the pending unit attention
    to POWER ON, RESET, OR BUS DEVICE RESET OCCURRED (`6/29/00`; `29/02`
    with the quirk `reset-ascq`, QRK-302, unless `29/01` is still
    pending); clear its reservation, and clear its sense data for all
    initiators (hard reset, SCSI-2 6.2.2.1; AS/400 fixed disks: TGT-155);
  - reset all transfer state of the device handlers (including the CD-ROM
    reinsert behavior defined in the block/optical document);
  - ignore the bus for at least 1 ms (2 ms nominal), then accept selections
    again. It shall be ready within the 250 ms reset-to-selection time even
    if RST stays asserted.
- TGT-33: If the main loop stalls for 15 s, a watchdog shall log diagnostic
  state and perform the bus reset procedure. If it stalls for 30 s, the
  firmware shall record a crash dump and restart (platform document).
- TGT-34: At power-on the target core shall start with a bus reset cycle
  (TGT-32) before answering the first selection. `InitPreDelay` milliseconds
  (default 0) shall be waited after the SD card is mounted and before the
  SCSI core is initialised; `InitPostDelay` milliseconds (default 0) after.
  Rationale: the Akai MPC3000 needs the device to appear 700 ms late.

## 7. Synchronous and wide negotiation

### SDTR

- TGT-35: The target shall accept an extended message SDTR (`01 03 01 P O`)
  in any MESSAGE OUT phase and reply with SDTR in MESSAGE IN.
- TGT-36: The target shall agree to asynchronous transfer when any of these
  holds: requested period is 0; requested offset is 0; requested period is
  greater than 80 (320 ns); the configured speed limit is asynchronous
  (`MaxSyncSpeed` < 5). The reply then carries offset 0 and the requested
  period unchanged (SCSI-2 6.6.21: the responder returns unchanged any value
  it does not need to change, and never a smaller period).
  Rationale: the Amiga A590 (WD33C93) only does 3.5 MB/s and must end up
  async when it requests a period slower than the target supports.
- TGT-37: Otherwise the target shall reply with offset min(requested, 15) and
  period max(requested, floor), where floor is the fastest period the
  hardware can honor for the configured speed class:
  - `MaxSyncSpeed` ≥ 20: Fast-20 floor;
  - 10 ≤ `MaxSyncSpeed` < 20: Fast-10 floor;
  - 5 ≤ `MaxSyncSpeed` < 10: Fast-5 floor.
- TGT-38: The floor for each class shall be the smallest period at or above
  the nominal value (12 = 50 ns for Fast-20, 25 = 100 ns for Fast-10,
  50 = 200 ns for Fast-5) that the platform can actually meet for DATA OUT
  at the current system clock. Reference values:

  | Board / clock | Fast-20 floor | Fast-10 floor | Fast-5 floor |
  |---|---|---|---|
  | RP2040 narrow, 125 MHz default | 30 | 30 | 60 |
  | RP2040 Pico build, 133 MHz default | 29 | 29 | 57 |
  | RP2350 narrow, 155.25 MHz default | 21 | 26 | 50 |
  | RP2350 narrow, 250 MHz (TurboMax) | 13 | 25 | 50 |
  | Ultra Wide (wide engine) | nominal (14 at 155.25 MHz) | 25 | 50 |

- TGT-39: The target shall reply to every SDTR with an SDTR, an identical
  repeat of the previous request included (SCSI-2 6.6.21). The target
  never initiates SDTR (TGT-41), so the initiator's requests bound the
  exchange.
- TGT-40: If the initiator answers the target's SDTR reply with MESSAGE
  REJECT, the target shall revert to asynchronous transfer. If it answers
  with MESSAGE PARITY ERROR, the target shall revert to asynchronous
  transfer and retransmit the SDTR reply (TGT-51); a retransmission that the
  initiator accepts reinstates the agreement (SCSI-2 6.6.21). After two
  retransmissions answered with MESSAGE PARITY ERROR the target shall stay
  asynchronous and continue with the next phase.
- TGT-41: The target never initiates SDTR.
- TGT-42: Agreed sync parameters belong to the initiator that negotiated
  them (SCSI-2 6.6.21: an agreement between two devices). They shall
  persist across that initiator's commands until its next SDTR or WDTR
  (TGT-44), BUS DEVICE RESET or bus reset. Every other initiator transfers with its
  own agreement, asynchronously and 8 bits wide until it negotiates.
- TGT-42a: A firmware restart without a bus reset (a firmware update, a
  restart from the web page or the console, a watchdog reset) shall keep
  every agreement: the initiators still transfer with them, and a target
  that starts asynchronous then loses bytes the host sends synchronously
  (seen on the rig: after a restart a tape label was written one byte
  short at its start). A target that is built anew while the board runs
  (a changed configuration, a card inserted) takes over the agreements of
  its ID likewise. After power-up there are none. RST, BUS DEVICE RESET,
  SDTR and WDTR end them as TGT-42 says.
- TGT-42b: The kept agreements lie at the same RAM address in every
  firmware version, whatever the size of its static data, so an update
  to another version keeps them too. Rationale: on the rig, a record
  placed after the static data moved with every change of their size;
  after an update the target started asynchronous, the host's next MODE
  SELECT arrived one byte short ("parameter list length error") and a
  tape label was written as `OL1LABEL`. The first update to a version
  with the fixed address still starts without agreements.
- TGT-42c: A selection of an ID that has no target (its image removed or
  renamed, a configuration without it) ends the kept agreements of that
  ID: the initiator's selection times out, and it continues with that ID
  asynchronously without an SDTR, so a target built at the ID later
  starts asynchronous too. Rationale: on the rig, a CD image was renamed
  and uploaded again while the Linux host polled the drive every two
  seconds; one poll timed out, the host's next INQUIRY came without an
  SDTR, the new target sent its data synchronously, the transfer stalled
  and the host reported "Unexpected busfree in Data-in phase" and reset
  the bus.

### WDTR

- TGT-43: The target shall accept an extended message WDTR (`01 02 03 W`)
  and reply with WDTR carrying min(W, configured maximum width). Width
  exponents: 0 = 8 bit, 1 = 16 bit. The configured maximum is `MaxBusWidth`,
  clamped to the board maximum (1 on Ultra Wide, 0 on all other boards).
  Narrow boards therefore always answer width 0.
- TGT-44: A WDTR shall reset the synchronous agreement with that
  initiator to asynchronous (SCSI-2 6.6.23; the initiator renegotiates
  SDTR afterwards), except as the quirk `wdtr-keeps-sync` (QRK-204, on by
  default) says: a WDTR that leaves the width at 8 bits after an SDTR
  exchange in the same connection keeps the agreement of that SDTR.
  Rationale: the Linux driver dc395x sends SDTR first and WDTR in a
  second MESSAGE OUT phase of the same connection and keeps its
  synchronous agreement; on the rig a narrow target that reset its
  agreement stored every synchronous DATA OUT shifted by one byte.
- TGT-44a: If the initiator answers the target's WDTR reply with MESSAGE
  REJECT, the target shall transfer 8 bits wide with that initiator. If it
  answers with MESSAGE PARITY ERROR, the target shall go to 8-bit
  transfers and retransmit the WDTR reply; a retransmission the initiator
  accepts reinstates the agreement. After two retransmissions answered
  with MESSAGE PARITY ERROR the target stays 8 bits wide and continues
  with the next phase (SCSI-2 6.6.23).
- TGT-45: Wide (16-bit) transfers shall be used only in DATA IN and DATA OUT.
  A DATA OUT with an odd byte count in wide mode shall capture every byte,
  including the last one.
- TGT-46: The negotiated width shall be reset to 8 bit for every initiator
  on bus reset and on BUS DEVICE RESET (SCSI-2 6.6.23).
- TGT-47: The STANDARD INQUIRY byte 7 shall advertise WBus16 (`0x20`) when
  the configured maximum width is 1 (and `0x60` for width 2, which no board
  supports).
- TGT-48: Parallel protocol request (PPR, extended code 04h) and all other
  extended messages shall be answered with MESSAGE REJECT (TGT-57).

## 8. Messages

### MESSAGE OUT handling

- TGT-49: The target shall enter MESSAGE OUT whenever ATN is asserted at
  selection, or is seen asserted before DATA IN, DATA OUT, STATUS or MESSAGE
  IN processing. During COMMAND phase ATN is not re-sampled; only ATN from
  selection or still asserted after a MESSAGE OUT byte leads to MESSAGE OUT.
- TGT-50: The target shall read one message at a time and stay in MESSAGE OUT
  while ATN remains asserted after each message. When ATN is released it
  shall resume the phase it was in (for example, continue the COMMAND phase,
  or re-send the pending MESSAGE IN byte).
- TGT-51: Message handling:

  | Code | Message | Action |
  |---|---|---|
  | 05h | INITIATOR DETECTED ERROR | See TGT-51a. |
  | 06h | ABORT | Clear the current command's transfer state, go to bus free. No status. |
  | 07h | MESSAGE REJECT | If the target's last message was an SDTR reply, revert to async (TGT-40); a WDTR reply, 8 bit (TGT-44a). Otherwise ignore. |
  | 08h | NO OPERATION | Ignore. |
  | 09h | MESSAGE PARITY ERROR | Directly after a MESSAGE IN message: re-send that complete message, including multi-byte SDTR/WDTR replies (SCSI-2 6.6.13); for an SDTR reply see TGT-40, for a WDTR reply TGT-44a. In any other position: go to bus free without status (SCSI-2 6.6.13, catastrophic error). |
  | 0Ch | BUS DEVICE RESET | See TGT-52. |
  | 0Fh | INITIATE RECOVERY | Ignore. |
  | 10h | RELEASE RECOVERY | Go to bus free. |
  | 80h-FFh | IDENTIFY | See TGT-53. |
  | 01h | Extended message | SDTR and WDTR handled (Section 7); everything else rejected. |
  | 20h-2Fh | Two-byte messages | See TGT-55. |
  | all others | (incl. 00h COMMAND COMPLETE, 02h SAVE DATA POINTER, 03h RESTORE POINTERS, 04h DISCONNECT, 0Ah/0Bh, 0Dh ABORT TAG, 0Eh CLEAR QUEUE, 11h-1Fh, 30h-7Fh) | MESSAGE REJECT. 00h, 0Ah and 0Bh go only from target to initiator (SCSI-2 Table 10). |

- TGT-51a: INITIATOR DETECTED ERROR (05h) received before the STATUS
  phase of a command shall end that command with CHECK CONDITION, sense
  ABORTED COMMAND, INITIATOR DETECTED ERROR MESSAGE RECEIVED (`B/48/00`),
  in place of GOOD; a command that ends with CHECK CONDITION anyway keeps
  its own sense data. The target does not retry the transfer, since it
  does not support RESTORE POINTERS (SCSI-2 6.6.10). Received after the
  status byte, the message is ignored.

- TGT-52: BUS DEVICE RESET shall: clear the current command's transfer state
  (same device-handler reset as on bus reset), set the target's pending unit
  attention for every initiator to `29/00` (TGT-86; `29/03` with the quirk
  `reset-ascq`, QRK-302, unless `29/01` is still pending), clear its sense
  data for all initiators, clear its reservation regardless of which
  initiator holds it, set it to asynchronous transfer and 8-bit width with
  every initiator, and go to bus free (SCSI-2 6.6.3:
  a hard reset of the addressed target).
- TGT-53: IDENTIFY: the LUN is taken from bits 2-0 and overrides any LUN in
  the CDB for the rest of this selection. If reserved bits 4-3 are non-zero,
  or bit 5 (LUNTAR, target routine) is set, the target shall send MESSAGE
  REJECT but still apply the LUN. Bit 6 (disconnect privilege) is recorded
  and unused.
- TGT-54: The LUN is reset to "not specified" at each selection and on bus
  reset.
- TGT-55: Two-byte messages 20h-2Fh: the target shall always read the second
  byte. 23h IGNORE WIDE RESIDUE goes only from target to initiator (SCSI-2
  Table 10) and shall be answered with MESSAGE REJECT, as all other
  two-byte messages, including the queue tag messages 20h SIMPLE, 21h HEAD OF
  QUEUE and 22h ORDERED QUEUE TAG, shall be answered with MESSAGE REJECT and
  the command executed as untagged (SCSI-2 6.6.17). Exception: with the
  AS/400 quirk, 20h/21h/22h shall be accepted silently and the tag discarded
  (commands still execute one at a time, without disconnect).
  Rationale: AS/400 9406-class IOAs tag every command.
- TGT-56: Extended messages: the target shall read the length byte (0 means
  256) and then exactly that many bytes, before deciding how to respond.
- TGT-57: MESSAGE REJECT is sent as a single MESSAGE IN byte `07h`. Afterwards
  the target shall return to MESSAGE OUT if ATN is asserted, otherwise
  resume the interrupted phase.
- TGT-58: When `EnableParity` = Yes, the target shall check parity on
  MESSAGE OUT bytes. On a parity error it shall read and discard the
  remaining message bytes while ATN stays asserted, then, after ATN is
  released, assert REQ in MESSAGE OUT again so that the initiator resends
  all message bytes of this phase (SCSI-2 6.1.9.2). After two retries that
  still fail parity the target shall go to bus free and abandon the
  command.

### MESSAGE IN

- TGT-59: After the status byte the target shall send COMMAND COMPLETE (00h)
  and go to bus free, unless a linked command applies (TGT-70). If ATN is
  asserted when the initiator releases ACK for COMMAND COMPLETE (or for
  LINKED COMMAND COMPLETE), the target shall enter MESSAGE OUT before bus
  free (or before the next COMMAND phase); MESSAGE PARITY ERROR there
  re-sends the message (TGT-51), and the target goes to bus free only
  after the message was acknowledged with ATN false (SCSI-2 6.6.5).
- TGT-60: If ATN is asserted when the target is about to send a MESSAGE IN
  byte, it shall service MESSAGE OUT first and send the MESSAGE IN byte
  afterwards.
- TGT-61: The target sends only these messages: COMMAND COMPLETE (00h),
  MESSAGE REJECT (07h), LINKED COMMAND COMPLETE (0Ah), LINKED COMMAND
  COMPLETE WITH FLAG (0Bh), and extended SDTR/WDTR replies. It never sends
  IDENTIFY, SAVE DATA POINTER or DISCONNECT.

### Forced synchronous mode

- TGT-62: When `bluescsi_timings.ini` exists and its `[settings]` section has
  `disable` not set, `[settings] boot_with_sync_value` (0-255, default 0) and
  `boot_with_offset_value` (0-15, default 15) shall, when the sync value is
  non-zero, put every target into synchronous mode with that period and
  offset at power-on and after every bus reset, without negotiation. The
  forced period shall be raised to the platform floor if it is faster.
  The per-class floors themselves may also be overridden there with
  `[scsi_20] max_sync`, `[scsi_10] max_sync`, `[scsi_5] max_sync` (1-255).
  Other keys of that file tune clocks and pulse widths and belong to the
  platform document.

## 9. Command phase and dispatch

### CDB reception

- TGT-63: The target shall read the first 6 CDB bytes. Operation code
  `1Fh` is a reserved group-0 code: CHECK CONDITION `5/20/00` (SCSI-2 7.1).
  With the quirk `icd-prefix` (QRK-801) a first byte `1Fh` is the Atari ST
  ICD extended command prefix: the target shall discard it, read one more
  byte, and treat the remaining bytes as the CDB (opcode is the second byte
  received).
- TGT-64: The CDB length shall be determined from the opcode:

  | Opcodes | Length |
  |---|---|
  | 00h-1Fh | 6 |
  | 20h-7Fh | 10 |
  | 80h-9Fh | 16 |
  | A0h-BFh | 12 |
  | C0h-FFh | 6 |

  with these overrides:
  - optical device with Apple quirk: D8h and D9h are 12 bytes;
  - otherwise, optical device with Plextor vendor extension
    (`VendorExtensions` bit 0): D8h is 12 bytes;
  - AS/400 quirk on a fixed disk: E8h and EAh are 10 bytes (TGT-168).

  Rationale: X68000 SASI and OMTI/Xebec vendor commands in C0h-FFh use
  6-byte CDBs.
- TGT-65: Bytes of the CDB buffer beyond the received length shall read as 0.
- TGT-66: If a parity error is detected in the first 6 CDB bytes and parity
  checking is enabled, the target shall not read further CDB bytes and shall
  end the command with CHECK CONDITION, `B/47/00` (ABORTED COMMAND, SCSI
  PARITY ERROR). A parity error in the remaining bytes gives the same result.

### LUN selection

- TGT-67: If no IDENTIFY was received, the LUN shall be CDB byte 1 bits 7-5,
  except for opcodes E0h and E4h under the Xebec quirk (Xebec diagnostics,
  QRK-103), which always address LUN 0.
- TGT-68: `MapLunsToIDs` (default No): when enabled and the LUN is non-zero,
  the command shall be redirected to the configured target whose ID equals
  the LUN, with LUN 0. If no target has that ID, the command stays on the
  selected target with its LUN unchanged.
  Rationale: Atari Mega STE host adapters and the Philips P2000C (Xebec
  S1410) address multiple drives as LUNs of one ID.

### Control byte, linked commands and status

- TGT-69: The control byte is the last CDB byte. FLAG (bit 1) set with LINK
  (bit 0) clear shall end the command with CHECK CONDITION `5/24/00`, except
  with the Xebec quirk (where the bits select head step options) and the
  dispatch exceptions listed in TGT-73.
- TGT-70: Linked commands: when the command ends with GOOD status and LINK is
  set (not Xebec quirk), the target shall send status INTERMEDIATE (10h)
  followed by LINKED COMMAND COMPLETE (0Ah), or LINKED COMMAND COMPLETE WITH
  FLAG (0Bh) when FLAG is set, and then return directly to COMMAND phase for
  the next command without going bus free. A linked command ending in any
  other status completes normally with COMMAND COMPLETE and bus free.
- TGT-71: Status codes used: GOOD (00h), CHECK CONDITION (02h), INTERMEDIATE
  (10h), RESERVATION CONFLICT (18h).
- TGT-72: A command that ends without having set a status or entered a data
  phase completes with GOOD.

### Dispatch order

- TGT-73: Each received command shall be handled by the first matching rule:
  1. A bus reset occurred during the command phase: discard the command.
  2. X68000 quirk, opcode 00h with CDB byte 1 = 28h or 03h (TGT-124).
  3. CDB parity error (TGT-66).
  4. FLAG without LINK (TGT-69).
  5. INQUIRY (12h).
  6. REQUEST SENSE (03h).
  7. REPORT LUNS (A0h).
  8. LUN ≠ 0 that the ID does not serve (TGT-2a), for every operation
     code: CHECK CONDITION `5/25/00`
     (LOGICAL UNIT NOT SUPPORTED, SCSI-2 7.5.3). The pending unit
     attention of LUN 0 stays pending. `MapLunsToIDs` (TGT-68) has
     redirected the command before this rule.
  9. Pending unit attention of this initiator (Section 10): CHECK
     CONDITION, UNIT ATTENTION.
  10. RESERVE(6) 16h / RELEASE(6) 17h (Section 11).
  11. Target reserved by another initiator: RESERVATION CONFLICT, except
      for PREVENT ALLOW MEDIUM REMOVAL with Prevent = 0 (TGT-94).
  12. Device-type handlers (optical, tape, network, printer, MO).
  13. The common block-device handler (all device types fall through to it).
  14. RECEIVE DIAGNOSTIC RESULTS 1Ch, SEND DIAGNOSTIC 1Dh, WRITE BUFFER 3Bh,
      READ BUFFER 3Ch (Section 12).
  15. MODE SENSE(6) 1Ah, MODE SENSE(10) 5Ah, MODE SELECT(6) 15h, MODE
      SELECT(10) 55h (Section 14).
  16. Generic vendor commands (Section 12).
  17. TEST UNIT READY 00h: readiness check (TGT-75).
  18. Any other opcode: if the readiness check fails, its NOT READY result;
      otherwise CHECK CONDITION `5/20/00` (INVALID COMMAND OPERATION CODE).
- TGT-74: INQUIRY, REQUEST SENSE and REPORT LUNS shall therefore succeed
  even with a pending unit attention, a reservation conflict, or a LUN ≠ 0.
- TGT-75: Readiness check (used by TEST UNIT READY and for unknown opcodes):
  - not started (see START STOP UNIT) or no image open: NOT READY `2/04/02`;
  - medium ejected: NOT READY `2/3A/00`, and if the device is configured to
    reinsert after eject, the medium is reinserted so the next poll sees it
    (block/optical document);
  - medium not present: NOT READY `2/3A/00`;
  - not initialised: NOT READY `2/04/00`;
  - otherwise ready (GOOD for TEST UNIT READY).
- TGT-76: Every target shall be "started" at power-on, except AS/400 fixed
  disks (TGT-154).
  Rationale: Apple System 7 and others do not handle `2/04/02`.

## 10. Sense data and unit attention

### Sense persistence

- TGT-77: Each target shall keep sense data per initiator (TGT-16). The
  sense data of an initiator is set by a failing command from that
  initiator and cleared at the start of every subsequent command from that
  initiator other than REQUEST SENSE, by REQUEST SENSE after building the
  response, and by bus reset and BUS DEVICE RESET (SCSI-2 7.6, 8.2.14). A
  REQUEST SENSE from an initiator without sense data reports NO SENSE
  `0/00/00`.

### REQUEST SENSE (03h), standard format

- TGT-78: Allocation length is CDB byte 4. In SCSI-1 mode (TGT-20: unknown,
  SCSI-1 and SCSI-2-disabled), 0 means 4 bytes (X3.131-1986 7.1.2); in
  SCSI-2 mode, 0 means no data and the command ends with GOOD (SCSI-2
  7.2.6). Otherwise the target shall return min(allocation length, sense data
  length) bytes, where the sense data length is 8 + additional length
  (SCSI-2 8.2.14); exceptions are the quirk formats below.
- TGT-79: REQUEST SENSE addressed to a LUN other than 0 that the ID
  does not serve (TGT-2a) shall report
  `5/25/00` with information 0, and leave the sense data of LUN 0 for that
  initiator unchanged (SCSI-2 7.5.3).
- TGT-80: Fixed-format sense: byte 0 `70h`; byte 2 sense key; byte 7
  additional length 10; bytes 12/13 ASC/ASCQ; other bytes 0.
- TGT-81: For MEDIUM ERROR, HARDWARE ERROR, MISCOMPARE and ABORTED COMMAND
  reported by a command that transfers blocks, byte 0 shall be `F0h` (Valid)
  and bytes 3-6 the LBA of the first block that failed (the block being
  read, written or compared when the error occurred; SCSI-2 8.2.14,
  information field).
  For sequential (tape) devices byte 2 carries FILEMARK (bit 7), EOM
  (bit 6) and ILI (bit 5); byte 0 is `F0h` (Valid) when bytes 3-6 hold a
  residue or block address, else `70h` (X3.131-1986 7.1.2, SCSI-2 8.2.14;
  tape document TAP-18).
- TGT-82: EWSD quirk: additional length (byte 7) shall be `0Eh` and exactly
  22 bytes shall be returned regardless of allocation length.
- TGT-83: After building the response the target's sense data shall be
  cleared.

### REQUEST SENSE, Xebec quirk

- TGT-84: Exactly 4 bytes, the Xebec S1420 Request Sense Status layout
  (Xebec 104688C 4.5.3.4). Byte 0: bit 7 address valid, set when the
  failing command has an address (TGT-84a); bits 5-0 the error code:

  | Sense | Error code |
  |---|---|
  | NO SENSE | 00h |
  | MEDIUM ERROR, ASC 02h (no seek complete) | 02h |
  | MEDIUM ERROR, `0C/02` (write error) | 03h |
  | MEDIUM ERROR, other | 11h |
  | ILLEGAL REQUEST, `21/00` | 21h (illegal disk address) |
  | DATA PROTECT, `27/00` | 13h (write protect error) |
  | ILLEGAL REQUEST, `20/00` | 20h (invalid command) |
  | ILLEGAL REQUEST, other | 22h (illegal parameter) |
  | NOT READY, `04/02` | 0Ah (controller not initialized) |
  | NOT READY, other | 04h |
  | anything else | 11h |

  Byte 1: the drive number of the failing command (its CDB byte 1 bits
  6-5) in bits 6-5, address bits 20-16 in bits 4-0; bytes 2-3: address
  bits 15-0.
- TGT-84a: The address of a failing command, for the 4-byte sense
  layouts (TGT-84, TGT-85, SAS-1): the information field of its sense data
  when that is valid (the failing block, TGT-81, DSK-56), otherwise the
  logical block address in its CDB when the command carries one (READ,
  WRITE, WRITE AND VERIFY, VERIFY, SEEK, PRE-FETCH, SYNCHRONIZE CACHE,
  WRITE SAME and ERASE, each in all its CDB lengths). A command on a
  sequential-access device has no address. Commands without an address
  report address 0 with the address-valid bit clear.

### REQUEST SENSE, OMTI quirk

- TGT-85: Length: allocation length clamped to 4..12 for sequential devices,
  always 4 for other device types. All bytes zero, then byte 0 (OMTI 5000
  reference 7.5.3, sense byte 1): bit 7 AV, set when the failing command
  has an address (TGT-84a); bits 5-0 the code:
  NO SENSE → 00h; UNIT ATTENTION on a tape → 10h; ILLEGAL REQUEST `21/00` →
  10h on tape, 21h otherwise; ILLEGAL REQUEST `20/00` → 20h; other ILLEGAL
  REQUEST → 21h (illegal parameters); DATA PROTECT → 17h (write
  protected); NOT READY → 04h; BLANK CHECK → 10h; anything else → 11h.
  Byte 1: (CDB byte 1 bits 6-5) | (address bits 20-16); bytes 2-3:
  address bits 15-0.
  For tapes additionally (TAP-22; OMTI 5000 reference section 8, tape
  sense bytes 0, 1 and 7 at bytes 4, 5 and 11): BLANK CHECK → byte 11 =
  88h; UNIT ATTENTION → byte 5 = 81h; ILLEGAL REQUEST `21/00` → byte 4 =
  81h; a filemark (FILEMARK set, any sense key) → byte 0 = 10h and byte 4
  = 81h.

### Unit attention

- TGT-86: Each target keeps one pending unit attention per initiator
  (TGT-16; SCSI-2 7.9: the condition persists for each initiator until
  that initiator clears it). Values, set for every initiator: at power-on
  and after bus reset (TGT-32) and BUS DEVICE RESET (TGT-52) POWER ON,
  RESET, OR BUS DEVICE RESET OCCURRED `29/00`, the one code SCSI-2
  defines (with the quirk `reset-ascq`, QRK-302: `29/01`, `29/02`,
  `29/03`; AS/400 fixed disks: TGT-154, TGT-155); after the SD card is
  re-mounted and targets re-initialised: PARAMETERS CHANGED `2A/00`.
  Device handlers add medium-change attentions `28/00` (block/optical
  document).
- TGT-87: A pending unit attention shall be reported to its initiator
  (CHECK CONDITION, sense key 6 with the pending ASC/ASCQ, the pending
  value then cleared for that initiator) on that initiator's next command
  other than INQUIRY, REQUEST SENSE and REPORT LUNS (SCSI-2 7.9). With
  the quirk `no-unit-attention` (QRK-301, `EnableUnitAttention` = No) it
  is kept and never reported, except under the EWSD quirk (TGT-88).
  Rationale for the quirk: the Mac Plus resets the bus on unit attention at
  boot, which creates a new unit attention, endlessly.
- TGT-87a: A MODE SELECT that changes a parameter shared by all initiators
  (the block size, the tape density and buffered mode, a device page)
  shall set the pending unit attention MODE PARAMETERS CHANGED `2A/01`
  for every other initiator (SCSI-2 7.9 b).
- TGT-88: With the EWSD quirk, at most one unit attention shall be reported
  per target over the whole power cycle.
- TGT-89: The unit attention is reported once; its sense data is available
  to the next REQUEST SENSE from that initiator and is cleared by any other
  command (TGT-77).

## 11. Reservations (RESERVE/RELEASE 16h/17h)

- TGT-90: CDB byte 1 bit 0 (extent): CHECK CONDITION `5/24/00`, except on
  an AS/400 fixed disk (TGT-164).
- TGT-91: CDB byte 1 bit 4 (3rdPty) with bits 3-1 the third-party device ID.
  The requesting initiator is the one decoded at selection (TGT-16).
- TGT-92: RESERVE: if not reserved, or the requester may release the existing
  reservation (TGT-93), the target becomes reserved for the requesting
  initiator, or for the third-party ID when 3rdPty is set, remembering the
  requester. Otherwise RESERVATION CONFLICT.
- TGT-93: RELEASE always ends with GOOD. It clears the reservation when
  3rdPty is clear and the requester holds the reservation, or when 3rdPty
  is set, the requester made the reservation and the third-party ID
  matches; otherwise it changes nothing (SCSI-2 9.2.11, X3.131-1986 8.2.11:
  releasing a reservation that is not valid or held by another initiator
  is not an error).
- TGT-94: While reserved, commands from other initiators (except INQUIRY,
  REQUEST SENSE, RESERVE, RELEASE, PREVENT ALLOW MEDIUM REMOVAL with
  Prevent = 0, and those rejected earlier in dispatch) shall get
  RESERVATION CONFLICT status without sense data (SCSI-2 9.2.12.1).

## 12. Generic commands

### INQUIRY (12h)

- TGT-95: Allocation length is CDB byte 4. A value of 0 transfers no data
  and ends with GOOD in every host mode (X3.131-1986 7.1.3, SCSI-2 7.2.6).
  Otherwise the target returns min(allocation length, INQUIRY data length)
  bytes (TGT-98).
- TGT-96: EVPD = 0 with a non-zero page code: CHECK CONDITION `5/24/00`.
- TGT-97: Standard data (EVPD = 0):

  | Byte | Value |
  |---|---|
  | 0 | Peripheral device type (TGT-100) |
  | 1 | `TypeModifier` (default 0), OR `80h` (RMB) for removable types |
  | 2 | ANSI version: 2 in SCSI-2 mode, else 1 |
  | 3 | Response data format 2 in SCSI-2 mode, else 1 (CCS) |
  | 4 | Additional length (see below) |
  | 5-6 | 0 |
  | 7 | SCSI-2 mode: `08h` (Linked), OR `10h` (Sync) when the ID offers synchronous transfer (`MaxSyncSpeed` ≥ 5, TGT-36), OR WBus bits (TGT-47); SCSI-1 mode: 0 |

  In SCSI-1 mode the version, response data format and features follow
  SCSI-2 8.2.5.1 note 62 d). With the quirk `inquiry-scsi2-features`
  (QRK-203) SCSI-1 mode reports byte 2 = 2 (1 when `EnableSCSI2` = No)
  and byte 7 as in SCSI-2 mode.
  | 8-15 | Vendor (8 chars) |
  | 16-31 | Product (16 chars) |
  | 32-35 | Revision (4 chars) |
  | 36- | Vendor-specific firmware identification |

  Bytes 36-55 for all device types except DaynaPORT network, Zip and
  printer: the firmware identification, 20 bytes: the ASCII string
  `spork <board> <yymmdd>` followed by 00h bytes up to byte 55 (at least
  one), for example `spork Pico2W 261204` and one 00h byte; byte 4 = 51.
  `<board>` names the module and board the firmware runs on, at most 6
  characters: `Pico` (Pico), `PicoW` (Pico W), `Pico2` (Pico 2),
  `Pico2W` (Pico 2 W), `Ultra` (Ultra), `UltraW` (Ultra Wide); the W of
  the Pico modules follows the detected module (PLT-001). `<yymmdd>` is
  the firmware's build date.
  DaynaPORT network devices: 36 bytes, byte 4 = 31, byte 2 = 1. Amiga
  network devices: firmware identification appended as above, byte 2 = 1.
  Iomega Zip 100: bytes 36-43 `08/20/96`, bytes 44-95 zero, bytes 96-121
  `(c) Copyright IOMEGA 1995 ` (122 bytes total, byte 4 = 75h, byte 7 =
  00h: no Sync, no Linked).
  Printer: bytes 2 and 3 = 0, and 8 more bytes `00 00 00 FE 20 27 20 FF`
  appended; byte 4 = 39 (27h) so that the additional length covers them
  (SCSI-2 8.2.5.1).
- TGT-98: The data phase ends at min(allocation length, INQUIRY data
  length) bytes for every device type (SCSI-2 8.2.5, OQ-TGT-1).
- TGT-99: VMS quirk: an allocation length of 255 shall be treated as 254.
  Rationale: VAX/VMS workaround.
- TGT-100: Byte 0 (peripheral device type) shall be: fixed, removable,
  floppy, Zip → 00h; tape → 01h; printer → 02h; network (DaynaPORT, Amiga
  network) → 03h; optical → 05h; MO → 07h. Removable bit (byte 1 bit 7) for
  optical, tape, MO, floppy, removable and Zip. This byte 0/byte 1
  treatment also applies to VPD and custom responses.
- TGT-101: For a LUN ≠ 0 that the ID does not serve (TGT-2a), byte 0
  shall be `7Fh` (no device on this LUN); the
  rest of the data is returned as for LUN 0.
- TGT-102: VPD pages (EVPD = 1), page code in CDB byte 2:

  | Page | Content after the 4-byte header |
  |---|---|
  | 00h | length 4: `00 80 81 82` |
  | 80h | length 16: the 16-character serial number (CFG-032) |
  | 81h | length 3: `03 03 03` (SCSI-2 operating definition current/default/supported) |
  | 82h | length 7: `06` + `SCSI-2` |
  | other | CHECK CONDITION `5/24/00` |

  Header: byte 0 device type (TGT-100), byte 1 page code, byte 2 0, byte 3
  page length.
- TGT-103: After a successful INQUIRY, device handlers may react (for
  example CD tray reinsert on INQUIRY, block/optical document).

### TEST UNIT READY (00h)

- TGT-104: As TGT-75. With the X68000 quirk see TGT-124.

### SEND DIAGNOSTIC (1Dh) / RECEIVE DIAGNOSTIC RESULTS (1Ch)

- TGT-105: SEND DIAGNOSTIC with SelfTest (byte 1 bit 2) set: GOOD, no data.
  With SelfTest clear: receive parameter list length (bytes 3-4) bytes of
  page data; a length larger than the data buffer (64 KiB) gives CHECK
  CONDITION `5/24/00` before the data phase. The target validates the
  page before it completes (SCSI-2 8.2.15, 9.3.1.1): a page code other
  than 00h and 40h, a translate address page with a supplied or translate
  format other than 0, 4 or 5, or a supplied address beyond the capacity
  ends with CHECK CONDITION `5/26/00` (INVALID FIELD IN PARAMETER LIST)
  and stores nothing; a valid page completes with GOOD. A parameter list
  length of 0 completes with GOOD and stores nothing.
- TGT-106: Each target shall store, per initiator, the page sent by that
  initiator's most recent SEND DIAGNOSTIC with SelfTest clear (page code
  and parameter bytes); other commands do not change it. RECEIVE
  DIAGNOSTIC RESULTS (allocation length bytes 3-4) returns the result for
  the stored page (SCSI-2 8.2.13); with no stored page it returns the
  supported pages page:
  - 00h: supported pages, `00 00 00 02 00 40` (page code, reserved, 2-byte
    page length, page list; SCSI-2 8.3.1.1);
  - 40h (translate address, SCSI-2 9.3.1): SEND parameter layout: byte 0
    40h, byte 1 reserved, bytes 2-3 page length 000Ah, byte 4 bits 2-0
    supplied format, byte 5 bits 2-0 translate format, bytes 6-13 address
    to translate. Address formats: 0 = logical block (LBA in bytes 6-9,
    bytes 10-13 zero), 4 = physical bytes from index (cylinder bytes 6-8,
    head byte 9, bytes from index bytes 10-13), 5 = physical sector
    (cylinder bytes 6-8, head byte 9, sector number bytes 10-13). Sectors
    are numbered from 0 within a track (consistent with SSN = 0 in mode
    page 05h); bytes from index = sector number × current block size. The
    conversion uses the configured sectors per track, heads per cylinder
    and current block size. RECEIVE response: 14 bytes: byte 0 40h, byte 1
    0, bytes 2-3 000Ah, byte 4 the supplied format, byte 5 the translate
    format, bytes 6-13 the translated address (the page was validated by
    TGT-105).
  The response shall be truncated to the allocation length.

### READ BUFFER (3Ch) / WRITE BUFFER (3Bh)

- TGT-107: The data buffer is the transfer buffer the logical unit moves
  its data through: 8 KiB on the RP2040, 32 KiB on the RP2350. It is
  shared with all other commands of all targets, so its contents after an
  intervening command are unspecified. Allocation/parameter length is CDB
  bytes 6-8. "Buffer size" below is the size of this buffer.
- TGT-108: READ BUFFER mode 0 (combined header and data): 4-byte header
  `00` + 3-byte available length (buffer size), followed by the buffer
  contents from offset 0, min(allocation length, 4 + buffer size) bytes in
  total (SCSI-2 8.2.12.1). Mode 2 (data) with buffer ID (byte 2) 0: buffer
  contents starting at the buffer offset (bytes 3-5), min(allocation
  length, buffer size − offset) bytes. Mode 3 (descriptor): `00` + 3-byte
  buffer capacity (the buffer size) for buffer ID 0, four zero bytes for
  any other buffer ID (SCSI-2 8.2.12.4), at most 4 bytes. Other modes, a
  non-zero buffer ID in mode 2, or an offset beyond the buffer: CHECK
  CONDITION `5/24/00`.
- TGT-109: WRITE BUFFER mode 0 with length ≤ buffer size + 4: receive the
  data; the first 4 bytes are the header and the rest is stored at buffer
  offset 0 (SCSI-2 8.2.17.1: parameter list length minus four bytes are
  stored); GOOD. Mode 2 with buffer ID 0 and offset (bytes 3-5) + length
  ≤ buffer size: receive the data into the buffer at the offset, GOOD.
  Other: CHECK CONDITION `5/24/00`. A mode-0 WRITE BUFFER followed by a
  mode-0 READ BUFFER returns the written data after the 4-byte header.
- TGT-110: The mode field of READ BUFFER and WRITE BUFFER is CDB byte 1
  bits 2-0 (SCSI-2 8.2.12, 8.2.17).

### Generic vendor commands

- TGT-111: Handled for any device type unless an earlier handler claimed the
  opcode:
  - With the quirk `omti-commands` (QRK-802, member of the OMTI quirk mode):
    C0h (OMTI-5204 Define Flexible Disk Format): GOOD, no data; C2h
    (OMTI-5204 Assign Disk Parameters): receive 10 bytes, discard, GOOD.
    Without it both are unknown commands (TGT-73 rule 18).
  - Xebec quirk only: 0Ch (Initialize Drive Characteristics, Xebec S1410 /
    WD100x Set Parameters): receive 8 bytes, discard, GOOD. 0Fh (Write
    Sector Buffer): receive one block (current block size) into the data
    buffer, GOOD. E0h (RAM Diagnostic) and E4h (Drive Diagnostic): GOOD.
  - Iomega Zip only: 06h (Iomega non-sense page query) — block/optical
    document.

### REPORT LUNS (A0h)

- TGT-112: For any device type: SELECT REPORT (byte 2) must be 0 and the
  allocation length (bytes 6-9) at least 16, else CHECK CONDITION `5/24/00`
  (SPC-3 REPORT LUNS). Response: LUN list length (8 per LUN), 4 reserved
  bytes, an all-zero entry for LUN 0, then an entry for each served LUN
  n (TGT-2), with n in byte 1, in ascending order; 16 bytes with LUN 0
  alone. The allocation length shortens the transfer. Dispatched before
  the unit-attention and LUN checks.

## 13. Host quirk modes

In `bluescsi.ini` the quirk mode is a single value for all targets, set by
`[SCSI] Quirks` (numeric) or by a system preset; values are exclusive (not a
bit mask). In `spork.toml` each requirement below is a named quirk that can
be selected on its own and per device (SCF-20 to SCF-25). `quirks.md`
section 1 lists each mode with its quirks (QRK-101 to QRK-108).

| Value | Name |
|---|---|
| 0 | None |
| 1 | Apple |
| 2 | OMTI |
| 4 | Xebec |
| 8 | VMS |
| 16 | X68000 |
| 32 | EWSD |
| 64 | PC-9801-55 |
| 128 | AS/400 |

- TGT-113: With no `System` preset and no `Quirks` key the quirk mode shall be
  None in native card mode. In compatible card mode it is Apple, as part of
  `original-defaults` (QRK-1a, SCF-24, SCF-54).

### Apple (1)

- TGT-114: Default INQUIRY identities for Apple hosts (CFG-050).
- TGT-115: MODE SENSE shall add the Apple vendor page 30h (TGT-136); optical
  devices report medium type 00h and density 00h in MODE SENSE.
- TGT-116: Optical devices interpret D8h/D9h as 12-byte Apple CD audio
  commands (TGT-64). Image sanity checks and
  other Apple CD behaviors are in the block/optical document.

### OMTI (2)

- TGT-117: With the quirk `omti-status-id` (QRK-102) the status byte shall
  carry the LUN of the command (TGT-67) in bits 6-5: status | ((LUN & 3)
  << 5). Source: OMTI 5000 Series Reference 7.3 and 8.2.2 ("Bits 5 and 6
  report the LUN address of the device originating the error condition or
  the LUN to which the command was issued").
- TGT-118: With the quirk `omti-link` (QRK-102) the control byte of opcode
  C0h is treated as 0. A command with LINK set in the control byte that
  ends GOOD shall go straight back to COMMAND phase, sending neither
  status nor message; a linked command ending in any other status sends
  its status and COMMAND COMPLETE and goes bus free. Source: OMTI 5000
  Series Reference 7.2.5 ("the controller will bypass the Status and
  Message In phases, and the Selection phase of the next command").
- TGT-119: OMTI REQUEST SENSE format (TGT-85).

### Xebec (4)

- TGT-120: With the quirk `xebec-selection` (QRK-103) the selection delay
  is 1 ms regardless of `SelectionDelay` (TGT-13), a latched selection is
  completed after SEL is released as under `late-selection` (TGT-12), and
  the target proceeds 10 ms after BSY even with SEL still asserted
  (TGT-14).
- TGT-121: With the quirk `xebec-status` (QRK-103) the STATUS phase shall
  send the Xebec completion status byte: (CDB byte 1 & 60h) | (02h if the
  status is not GOOD), the LUN bits of the command and the error bit;
  then, 10 µs later, the COMMAND COMPLETE message (00h). LINK and FLAG
  carry head step options: linked commands (TGT-70) and the
  FLAG-without-LINK check (TGT-69) do not apply. Source: Xebec S1420
  manual 4.3.4 and Figure 4-6 (next-to-last status byte: bits 6-5 the
  LUN, bit 1 the error; last byte zero).
- TGT-122: Xebec REQUEST SENSE format (TGT-84) and vendor commands (TGT-111).
- TGT-122a: With the quirk `xebec-no-atn` (QRK-103) the target shall
  ignore ATN: a selection counts as one without ATN (TGT-15, TGT-18), and
  ATN during the connection never leads to MESSAGE OUT (TGT-49, TGT-51a).
  Source: Xebec S1410 manual 104524C Table 2-7, which lists pin 32 of the
  host connector, ATN in SASI Rev F and SCSI, as a spare. Hosts built for
  the S1410 may hold the line at either level; the Philips P2000C holds
  it asserted.

### VMS (8)

- TGT-123: With the quirk `inquiry-254` (QRK-104) an INQUIRY allocation
  length of 255 is served as 254 (TGT-99). The default mode
  page 01h values (`26h` = TB, PER, DTE) satisfy VMS 5.5-2 for a SCSI-2
  device without tagged queuing.

### X68000 (16)

- TGT-124: With the quirk `x68000-tur` (QRK-105), for opcode 00h: if CDB
  byte 1 is 28h, CHECK CONDITION with sense NO SENSE `0/00/00`; if CDB
  byte 1 is 03h, GOOD. These two cases take
  precedence over parity, unit attention, LUN and reservation checks. Any
  other CDB byte 1 is an ordinary TEST UNIT READY and follows the normal
  dispatch order (TGT-73).

### EWSD (32)

- TGT-125: With the quirk `ewsd-status-delay` (QRK-106) the target shall
  wait 1 ms after entering STATUS phase before the REQ of the status byte.
- TGT-126: With the quirk `ewsd-unit-attention` (QRK-106) a pending unit
  attention is reported also under `no-unit-attention`, and a selection
  without ATN keeps it (TGT-18); at most one unit attention is reported
  per target over the power cycle, to whichever initiator gets it first
  (TGT-87, TGT-88). Optical memory devices start with `29/00` (POWER ON,
  RESET, OR BUS DEVICE RESET OCCURRED, the SCSI-2 code) also under
  `reset-ascq`; EWSD expects it from its MO drives.
- TGT-127: With the quirk `sense-22` (QRK-106) REQUEST SENSE returns 22
  bytes with additional length `0Eh` regardless of the allocation length
  (TGT-82). READ CAPACITY PMI behavior is in the block/optical document.
  Rationale: Siemens EWSD switching systems.

### PC-9801-55 (64)

- TGT-128: MODE SENSE changes for the NEC PC-9801-55 and derivatives (SCSI-1
  controllers): page 3Fh returns only pages 01h, 03h, 04h (plus device pages
  that are not gated, such as 05h for floppies); pages 00h and 02h are not
  available (CHECK CONDITION `5/24/00` when requested directly).
- TGT-129: Block descriptor block count = capacity in blocks, clamped to
  FFFFFFh (the host does not detect the drive with 0).
- TGT-130: Format device page 03h: tracks per zone (bytes 2-3) = heads per
  cylinder; interleave LSB (byte 15) = 0.

### AS/400 (128) — see Section 16.

## 14. MODE SENSE / MODE SELECT framework

### MODE SENSE(6) 1Ah and MODE SENSE(10) 5Ah

- TGT-131: DBD = byte 1 bit 3; PC = byte 2 bits 7-6; page code = byte 2 bits
  5-0; allocation length byte 4 (6-byte) or bytes 7-8 (10-byte). CDB byte 3
  (subpage) non-zero: CHECK CONDITION `5/24/00`.
- TGT-132: Header (6): mode data length (total − 1), medium type,
  device-specific parameter, block descriptor length (0 or 8). Header (10):
  mode data length (2 bytes, total − 2), medium type, device-specific
  parameter, 2 reserved, block descriptor length (2 bytes, 0 or 8).
- TGT-133: Medium type / device-specific / density per device type:

  | Device | Medium | Device-specific | Density |
  |---|---|---|---|
  | fixed, removable, Zip | 00h | WP bit 80h if write-protected | 00h |
  | floppy | per image geometry (DSK-50) | WP | 00h |
  | optical (Apple quirk) | 00h | 00h | 00h |
  | optical (other) | 01h data, 02h audio, 03h both, per the disc (CDR-68) | 00h | 01h |
  | tape | 00h | WP OR buffered mode bits 6-4 | tape density (tape document) |
  | MO | 03h | WP | 00h |
  | others | 00h | 00h | 00h |

- TGT-134: Block descriptor (unless DBD): density, number of blocks (3
  bytes, 0 = all, except PC-9801-55 quirk), reserved, block length (3 bytes,
  current live block size; 0 for a tape in variable-block mode).
- TGT-135: Page control (SCSI-2 8.2.10): PC = 0 returns the current
  values. PC = 1 (changeable values) returns every page, including page
  00h, with all bytes after the 2-byte page header zeroed, except page 03h
  bytes 12-13 (data bytes per sector) = `FF FF` and the tape page 10h byte
  8 = `01` (REW, TAP-16). PC = 2 returns the default values: the values
  at power-on, before any MODE SELECT (the configured block size, the
  default tape density and buffered mode). PC = 3 (saved values): the
  target implements no saved pages, so CHECK CONDITION `5/39/00` (SAVING
  PARAMETERS NOT SUPPORTED). Every page reports PS = 0. With the quirk
  `mode-saved-current` (QRK-402) PC = 2 and PC = 3 return the current
  values; page 03h with PS = 1 is the quirk `original-mode-pages`
  (QRK-503).
- TGT-136: Pages in this order for page code 3Fh, and individually by code
  (SCSI-1 mode means TGT-20):

  | Page | Condition | Content (bytes from page code) |
  |---|---|---|
  | 01h | always | SCSI-2 mode: `01 0A 26 00 00 00 00 00 00 00 00 00`, on optical `01 06 26 00 00 00 00 00` (DSK-92); SCSI-1 mode: `01 06 26 00 00 00 00 FF` |
  | 02h | not PC-9801-55 | SCSI-2 mode: `02 0E 00 00 00 0A` + 10 zero bytes; SCSI-1 mode: `02 0A 00 00 00 0A` + 6 zero bytes (bus inactivity limit 1 ms) |
  | 03h | not optical | `03 16`, tracks/zone `00 00`, alt sectors/zone `00 00`, alt tracks/zone `00 00`, alt tracks/LU `00 00`, sectors per track (configured), bytes per sector (live block size), interleave `00 01`, track skew `00 00`, cylinder skew `00 00`, `80` (SSEC) or `A0` (SSEC, RMB) on removable types (DSK-92), `00 00 00`. Quirk QRK-503: `83 16` and `C0` |
  | 04h | not optical | SCSI-2 mode: `04 16`, cylinders (3 bytes), heads, write precomp cylinder (3 bytes = cylinders), reduced write current cylinder (3 bytes = cylinders), step rate `00 01`, landing zone `00 00 00`, RPL `00`, rotational offset `00`, `00`, RPM `15 18` (5400), `00 00`. SCSI-1 mode: `04 12`, same up to and including the reserved byte after rotational offset. Cylinders = capacity / (heads × sectors per track) |
  | 05h | floppy | `05 1E`, transfer rate (2 bytes, kbit/s), heads, sectors per track, data bytes per sector (2 bytes, live block size), cylinders (2 bytes), write precomp cylinder (2 bytes = cylinders), reduced write current cylinder (2 bytes = cylinders), then 18 zero bytes; values from the image geometry (DSK-50, DSK-92) |
  | 07h | SCSI-2 mode | `07 0A 00 01` + 8 zero bytes; on optical `07 06 00 01 00 00 00 00` (DSK-92) |
  | 08h | SCSI-2 mode | `08 0A 01` + 9 zero bytes (read cache disabled) |
  | 0Ah | SCSI-2 mode | `0A 06 00 01 00 00 00 00` (tagged queuing disabled) |
  | 0Ch | SCSI-2 mode, not optical, not tape | `0C 16` + 22 zero bytes (not notched) |
  | 0Dh, 0Eh | optical | CD device and CD audio control pages (block/optical document) |
  | 2Fh | Zip 100 | `2F 04 5C 0F FF 0F` |
  | 10h | tape | `10 0E 00 00 00 00 00 01 00 00 18 00 00 00 00 00` (device configuration, TAP-16) |
  | 2Ah | optical | CD capabilities page (block/optical document) |
  | 30h | Apple quirk | `30 16` + `APPLE COMPUTER, INC   ` (22 chars, space padded) |
  | 00h | not PC-9801-55 | `00 02`, then `80h`, or `90h` (bit 4 = unit attention off) with the quirk `no-unit-attention` (QRK-301), then the peripheral device type |

  Page 38h (CCS caching, `38 0E` + 14 zero bytes) is returned only when
  requested individually, never in 3Fh. In SCSI-1 mode pages 07h, 08h, 0Ah
  and 0Ch are not returned (SCSI-1 hosts fail when there is more data than
  their allocation length).
  Rationale for page 00h: required by the Amiga 500 DKB SpitFire controller.
- TGT-137: Unknown or unavailable page: CHECK CONDITION `5/24/00`.
- TGT-138: The response shall be truncated to the allocation length; 0 means
  no data (GOOD).

### MODE SELECT(6) 15h and MODE SELECT(10) 55h

- TGT-139: Parameter list length byte 4 (6-byte) or bytes 7-8 (10-byte). 0:
  GOOD without data phase. Otherwise receive that many bytes, then parse.
  The whole list shall be validated before any parameter is applied; a
  MODE SELECT that ends in CHECK CONDITION changes no parameter (SCSI-2
  8.2.8).
- TGT-140: Header length 4 (6-byte) or 8 (10-byte); block descriptor length
  in byte 3 (6-byte) or bytes 6-7 (10-byte). A list shorter than the header,
  or a block descriptor length beyond the received data: CHECK CONDITION
  `5/1A/00` (PARAMETER LIST LENGTH ERROR). SP (CDB byte 1 bit 0) = 1:
  the target implements no saved pages, so CHECK CONDITION `5/24/00`
  before the data phase (SCSI-2 8.2.8); with the quirk
  `lenient-mode-select` (QRK-401) SP is ignored.
- TGT-141: Tape devices: the buffered mode bits 6-4 of the device-specific
  byte and (with a block descriptor) the density code shall be stored and
  reported back by MODE SENSE (tape document).
- TGT-142: With a block descriptor of at least 8 bytes: block length (bytes
  5-7 of the descriptor):
  - tape and 0: select variable-block mode, keep the fixed length;
  - outside 64..8192: CHECK CONDITION `5/26/00` (INVALID FIELD IN PARAMETER
    LIST);
  - otherwise: set the live block size (tapes switch to fixed-block mode).
- TGT-143: Pages after the descriptors: a page code (bits 5-0) of 00h ends
  parsing successfully (vendor page 0 may not follow the page format). A page
  header or body extending beyond the received data: `5/1A/00`. Page 03h:
  page length must be 16h, else `5/26/00`; on a tape in variable-block
  mode, bytes 12-13 (bytes per sector) = 0 select nothing (TGT-134); other
  values outside 64..8192: `5/26/00`; otherwise set the live block size. Page 0Eh:
  CD audio control (block/optical document), invalid → `5/26/00`.
  Every page is checked against the page MODE SENSE reports for the
  same host mode (SCSI-2 8.2.8): a page the target does not report, a
  page length other than the reported one, or a field that differs from
  its current value outside the bits the changeable values (PC = 1)
  report ends with CHECK CONDITION `5/26/00` and changes nothing. Bit 7
  of the page code byte (PS) is reserved in MODE SELECT and not compared.
  With the quirk `lenient-mode-select` (QRK-401) these three checks are
  skipped: other pages are accepted and ignored.
  With PF = 0 (CDB byte 1 bit 4) the parameters after the block descriptors
  are vendor-specific (X3.131-1986 9.11, SCSI-2 8.2.8): complete pages are
  parsed as above, and trailing bytes that do not form a complete page
  (header or body beyond the received data) are accepted and ignored. With
  PF = 1 such bytes are `5/1A/00` as above.
- TGT-144: Block size changes are not persisted across power cycles; the
  target implements no saved pages (TGT-135, TGT-140). The live block size
  persists across bus reset.

### Page framing and MODE SENSE data in MODE SELECT

- TGT-171: Every mode page shall carry exactly the number of bytes its page
  length byte declares: page length + 2 bytes in total, laid out field by
  field as the SCSI-2 table of that page defines. This holds for every
  device type and personality, MODE SENSE(6) and (10), with and without
  DBD, every page control value and every page code including 3Fh. The
  header's mode data length equals the bytes that follow it, a page
  requested on its own is the only page of the response, and each page of a
  3Fh response equals the same page requested on its own.
- TGT-172: The current values a MODE SENSE returns, sent back unchanged in
  MODE SELECT of the same form ((6) or (10)) with PF set and the mode data
  length zeroed (reserved in MODE SELECT, SCSI-2 8.3.3), shall end GOOD and
  leave every reported parameter unchanged, for every device type and
  personality, for single pages and for 3Fh. VAX/VMS 7.3 tape mounts
  through a DEC InfoServer 1000 do exactly this (TAP-94).

## 15. Configuration keys affecting the target core

System presets (CFG-040), the keys with their defaults (CFG-020, CFG-030),
identity strings (CFG-013, CFG-031, CFG-032), device presets (CFG-045) and
the default identities (CFG-050) are specified in `configuration-files.md`.
This section states what the protocol keys do in the target core.

- TGT-146: Protocol keys of `[SCSI]` and the requirements they act on:

  | Key | Effect |
  |---|---|
  | `Quirks` | Quirk mode, Section 13 |
  | `SelectionDelay` | TGT-13 |
  | `MaxSyncSpeed` | <5 async only; 5-9 Fast-5; 10-19 Fast-10; ≥20 Fast-20 (TGT-37) |
  | `MaxBusWidth` | TGT-43; a value above the board maximum is clamped with a log message |
  | `EnableParity` | Check parity on COMMAND and DATA OUT bytes (TGT-147); parity is always generated (odd) on bytes sent |
  | `EnableUnitAttention` | No selects the quirk `no-unit-attention` (QRK-301), Yes removes it; TGT-87, mode page 00h |
  | `EnableSCSI2` | TGT-19, INQUIRY version |
  | `EnableSelLatch` | Yes selects the quirk `late-selection` (QRK-201, TGT-12) |
  | `MapLunsToIDs` | TGT-68 |
  | `PhaseChangeDelay` | µs, TGT-23 |
  | `DataPhaseDelay` | µs, TGT-24 |
  | `BusFreeDelay` | µs, TGT-8 |
  | `InitPreDelay`, `InitPostDelay` | ms, TGT-34 |
  | `PhyMode` | Read and logged, no effect |

- TGT-147: Parity checking applies to COMMAND and DATA OUT; a DATA OUT parity
  error ends the command with CHECK CONDITION `B/47/00` (device handlers
  writing media check before committing data).
- TGT-147a: Each parity error the target detects is logged with the
  SCSI ID, the initiator, the phase, the command and its block address,
  and the position of the first bad byte in the transfer:
  `Parity error at ID <n> from initiator <i>: <phase>, <command> block
  <lba>, byte <offset> of <length>`. The target counts parity errors per
  ID since power-up, and the web interface shows the count with the
  other counters of WEB-84 and on the console's status view. A host
  that does not retry loses the write, so the log and the count show
  where cabling, termination or the host's timing need a look.
- TGT-151: `TypeModifier` (CFG-030) is INQUIRY byte 1 (TGT-97).

## 16. IBM AS/400 support

"AS/400 fixed disk" means quirk AS/400 and device type fixed; other device
types under the AS/400 preset behave as standard (except where noted).

### Initial state and reset

- TGT-154: AS/400 fixed disks start "not started" with pending unit
  attention `29/01`; unit attention reporting is enabled by the preset. The
  first command other than INQUIRY, REQUEST SENSE and REPORT LUNS therefore
  reports `6/29/01` (TGT-87); after that the readiness check reports
  `2/04/02` until START STOP UNIT with Start = 1.
- TGT-155: After bus reset every AS/400 fixed disk shall get pending unit
  attention `29/01` (in place of `29/02`, TGT-32). Rationale: IBM AS/400
  hosts expect the power-on code from their disks after a bus reset.
- TGT-156: START STOP UNIT with Start = 1 on an AS/400 fixed disk shall wait
  13 s before completing, keeping the watchdog alive. Rationale: the host
  expects spin-up time.

### INQUIRY and VPD

- TGT-157: Standard INQUIRY and VPD responses for AS/400 fixed disks end at
  min(allocation length, data length), as for every device type (TGT-98).
- TGT-158: Custom INQUIRY data (all device types): `[SCSIn]
  spd = <hex bytes>` (space- or comma-separated, up to 192 bytes) replaces
  the standard INQUIRY response; `[SCSIn] vpdXX = <hex bytes>` (XX = page
  code as two hex digits, up to 255 bytes, at most 16 pages across all IDs)
  replaces VPD page XX including its header. Byte 0/1 rules of TGT-100
  still apply. All target IDs of the board (0-7, or 0-15 on the Ultra Wide
  board) are supported.
- TGT-173: Custom standard INQUIRY data (TGT-158) shall have CmdQue (byte
  7 bit 1) cleared unless the AS/400 quirk is active. Rationale: outside the
  AS/400 quirk the target answers queue tags with MESSAGE REJECT (TGT-55);
  data copied from a real drive carries that drive's CmdQue bit, hosts that
  see it tag their commands, and Linux `esp_scsi` resets the bus on the
  rejection (`docs/research/tagged-queuing-hosts.md`).
- TGT-159: Under the AS400 preset, every fixed-disk ID without `spd`
  shall get the default standard INQUIRY of Appendix A, and every VPD page of
  Appendix A not configured by `vpdXX` shall be added.
- TGT-160: AS/400 serial number (8 ASCII chars): hex digits of the SD card
  product serial number bits 31-28, 27-24, 23-20, 19-16, 15-12, then the hex
  digit of ((bits 11-8) XOR target ID), then `75`. `[SCSIn]
  AS400_DiskSerialNumber` (up to 8 chars, space-padded, truncated) replaces
  it. The serial shall be written into the default data at: standard
  INQUIRY bytes 38-45; VPD 80h bytes 12-19; VPD 82h bytes 16-23; VPD 83h
  bytes 34-41; VPD D1h bytes 70-77 (offsets from the start of the page).
- TGT-161: `[SCSIn] AS400_DiskPartNumber` (up to 7 chars, uppercased,
  space-padded) shall be written into the default data: standard INQUIRY
  bytes 114-120 (ASCII), VPD 01h bytes 5-11 (ASCII) and bytes 29-35 (IBM
  CP037 EBCDIC: digits F0h-F9h, A-I C1h-C9h, J-R D1h-D9h, S-Z E2h-E9h,
  anything else 40h).

### Commands

- TGT-162: MODE SENSE(6) page 3Fh on an AS/400 fixed disk shall return the
  220-byte captured response of Appendix B verbatim, truncated to the
  allocation length. Other MODE SENSE requests use Section 14.
- TGT-163: REQUEST SENSE on an AS/400 fixed disk: allocation 0 means 4;
  LUN rule of TGT-79; byte 0 `70h`; byte 2 sense key; bytes 3-6 the LBA of
  the last transfer (Valid bit not set); byte 7 = `18h`; bytes 12/13
  ASC/ASCQ; bytes 20-21 = `01 01` for `2/04/02` and `01 41` for `6/29/01`;
  exactly allocation-length bytes returned; sense cleared afterwards.
- TGT-164: RESERVE/RELEASE with the extent bit on an AS/400 fixed disk: GOOD
  without effect.
- TGT-165: REPORT LUNS: TGT-112.
- TGT-166: LOG SENSE (4Dh) under the AS/400 quirk: PPC (byte 1 bit 1) or SP
  (byte 1 bit 0) set: CHECK CONDITION `5/24/00` (SCSI-2 8.2.7; neither
  parameter pointer control nor saving is supported). The PC field (byte 2
  bits 7-6) and parameter pointer (bytes 5-6) are accepted; every PC value
  returns the same values. Page code byte 2 bits 5-0:
  - 00h: `00 00 00 03 00 30 31`;
  - 30h: 84 bytes, all 0 except byte 0 = 30h, bytes 2-3 = `00 50`, byte 7 =
    4Ch, bytes 52-55 read operation count, bytes 56-59 write operation count
    (both currently 0);
  - 31h: 196 bytes, all 0 except byte 0 = 31h, bytes 2-3 = `00 C0`, bytes
    124-131 the AS/400 serial (TGT-160, without the INI override);
  - other: CHECK CONDITION `5/24/00`.
  The response shall be truncated to the allocation length (bytes 7-8).
- TGT-167: WRITE SAME(10) 41h (all block-handled devices; SCSI-2 9.2.24):
  LBA bytes 2-5, block count bytes 7-8; 0 means through the end of the
  image. LBA + count beyond capacity: `5/21/00`. Read-only image, ROM drive
  or CD-ROM: `7/27/00` before the data phase. The target receives one block
  and writes it to every block of the range. Write failure: `3/0C/02`.
  Byte 1 (SCSI-2 9.2.24): LBdata (bit 1) = 1 replaces the first four
  bytes of each block written with its logical block address, big-endian;
  PBdata (bit 2) = 1, PBdata and LBdata both 1, or RelAdr (bit 0) = 1:
  CHECK CONDITION `5/24/00` before the data phase (physical block data and
  relative addressing are not supported).
- TGT-168: SKIP READ(10) E8h and SKIP WRITE(10) EAh, on AS/400 fixed disks
  only (10-byte CDB per TGT-64; on any other target these opcodes are
  unknown commands, TGT-73 rule 18): LBA bytes 2-5, mask
  length byte 6 (0 = 256), transfer length bytes 7-8 (> 256: `5/24/00`),
  control byte 9. The target enters DATA OUT and receives mask-length bytes
  of skip mask without parity check. The number of 1 bits must equal the
  transfer length, else `5/24/00`. On success: if control bit 0 (link) is set
  the target completes it as a linked command (TGT-70: INTERMEDIATE status,
  then LINKED COMMAND COMPLETE, then COMMAND phase), else GOOD.
- TGT-169: After a successful skip command the next command on that target
  shall be READ(6)/READ(10) for SKIP READ, or WRITE(6)/WRITE(10) for SKIP
  WRITE; any other opcode cancels the skip and gets `5/24/00`. For SKIP
  WRITE the WRITE's LBA and block count must equal the skip command's, else
  `5/24/00`.
- TGT-170: Skip transfer: starting at the READ/WRITE LBA, mask bits are taken
  MSB first; a 1 transfers the next sector, a 0 skips it. Data on the bus is
  the transferred sectors only, contiguous. If the mask runs out before all
  sectors are transferred: SKIP READ → `3/11/00`, SKIP WRITE → `3/0C/02`.
  Read data cached from earlier ordinary reads shall not be used for a skip
  read. Partial sectors from a chunked data-out shall be carried over so
  only whole sectors are committed.

## Appendix A. AS/400 default INQUIRY and VPD data

Captured from an IBM AS/400 drive. Serial and part number positions are
replaced per TGT-160/TGT-161.

Standard INQUIRY (164 bytes):

```
000: 00 00 03 02 9F 00 01 3A 49 42 4D 41 53 34 30 30
016: 44 47 56 53 30 39 55 20 20 20 20 20 20 20 20 20
032: 30 32 41 31 30 30 30 36 37 41 43 45 37 35 4D 53
048: 50 41 34 31 41 31 20 20 00 00 00 00 00 00 00 00
064: 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00
080: 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00
096: 00 00 30 30 36 38 30 30 30 35 36 33 30 30 30 31
112: 32 32 30 39 4C 34 30 34 34 20 20 20 20 20 46 32
128: 34 34 36 30 20 20 20 20 51 33 34 4C 35 34 33 38
144: 4D 30 33 20 46 32 34 34 35 33 20 20 20 20 32 30
160: 30 30 00 00
```

VPD pages (complete responses including the 4-byte header):

```
00h: 00 00 00 08 00 01 03 80 82 83 D1 D2
01h: 00 01 00 2F 18 30 39 4C 34 30 34 34 20 20 20 20 20 00 46 32
     34 34 36 30 20 20 20 20 00 F0 F9 D3 F4 F0 F4 F4 40 40 40 40
     40 C6 F2 F4 F4 F6 F0 40 40 40 40
03h: 00 03 00 24 00 00 00 00 A0 90 06 60 00 01 02 A1 00 00 00 00
     00 00 00 00 4D 53 50 41 34 32 41 31 20 20 20 20 37 33 32 39
80h: 00 80 00 10 20 20 20 20 20 20 30 30 30 36 37 41 43 45 37 35
82h: 00 82 00 30 19 44 4D 56 53 00 30 39 44 00 30 30 30 36 37 41
     43 45 00 49 42 4D 20 20 20 00 C4 D4 E5 E2 F0 F9 C4 00 F0 F0
     F0 F6 F7 C1 C3 C5 C9 C2 D4 40 40 40
83h: 00 83 00 32 02 01 00 22 49 42 4D 41 53 34 30 30 44 4D 56 53
     20 20 20 20 20 20 20 20 20 20 20 20 46 38 30 36 37 41 43 45
     37 39 01 02 00 08 00 60 94 C7 C5 06 7A CE
D1h: 00 D1 00 50 49 42 4D 52 57 30 30 35 35 20 20 20 20 20 20 20
     4D 35 41 4E 30 39 4C 37 38 20 20 20 20 20 20 20 58 53 41 42
     30 34 58 47 55 20 20 20 20 20 20 20 41 4C 45 44 30 35 4B 45
     4C 20 20 20 20 20 20 20 46 38 30 36 37 41 43 45 37 35 20 20
     20 20 20 20
D2h: 00 D2 00 20 45 43 4C 4D 30 32 47 30 39 37 36 20 20 20 20 20
     51 33 34 4C 35 34 33 38 4D 30 33 20 20 20 20 20
```

## Appendix B. AS/400 MODE SENSE(6) page 3Fh response

220 bytes, captured from an IBM AS/400 drive:

```
000: DB 00 10 08 00 FF FF FF 00 00 02 0A 81 0A C4 01
016: 90 00 00 00 00 00 00 00 82 0E 90 80 00 00 00 00
032: 00 00 00 00 08 00 00 00 83 16 00 05 00 02 00 00
048: 00 00 01 77 02 0A 00 01 00 32 00 71 40 00 00 00
064: 84 16 00 2D CF 05 00 00 00 00 00 00 00 00 00 2E
080: AF 00 00 00 27 10 00 00 87 0A 04 01 00 00 00 00
096: 00 00 00 00 88 12 80 11 FF FF 00 00 FF FF FF FF
112: 40 0C 01 22 00 00 00 00 89 0E 00 00 00 00 00 00
128: 00 00 00 00 00 00 01 00 8A 0A 00 00 00 00 00 00
144: 00 00 00 00 8C 16 80 00 00 0F 00 00 00 00 16 00
160: 00 2D E4 04 00 00 00 00 00 00 10 0C 99 06 00 01
176: 00 00 00 00 9A 0A 00 00 00 00 00 00 00 00 00 00
192: 9C 0A 01 0F FF FF FF FF 00 00 00 00 80 0E 80 A0
208: 00 10 00 00 40 00 00 00 00 00 00 00
```
