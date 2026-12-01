# Target core (TGT-)

Behavior of the SCSI target core shared by all emulated device types: bus
protocol, messages, generic commands, sense handling, MODE SENSE/SELECT
framework, host quirk modes and the configuration keys that change protocol
behavior. Device-specific commands (READ/WRITE, READ CAPACITY, START STOP
UNIT, CD-ROM, tape, printer, network, Toolbox) are specified in the other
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
- Configuration keys live in `bluescsi.ini`. `[SCSI]` keys apply to all
  targets; `[SCSIn]` keys (n = target ID) override them per target.

## 1. Targets, IDs and LUNs

- TGT-1: The firmware shall emulate up to 8 targets (IDs 0-7) on narrow
  boards and up to 16 targets (IDs 0-15) on the Ultra Wide board,
  simultaneously, each answering selection on its own ID.
- TGT-2: Each target shall implement exactly one logical unit, LUN 0.
- TGT-3: A target ID responds to selection only when an image or device is
  configured for it. Unconfigured IDs shall not respond.
- TGT-4: When the selection data carries the IDs of more than one configured
  target, the firmware shall respond for exactly one of them (the lowest
  configured table slot that matches); the initiator ID is then determined
  per TGT-16 relative to that target.
- TGT-5: Each target shall keep its own state: sense data (per initiator,
  TGT-77), stored diagnostic page (per initiator, TGT-106), pending
  unit attention, reservation, synchronous period/offset, negotiated bus
  width, started flag and live block size (from MODE SELECT).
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
  boards with arbitration hardware (new board, HW-15, HW-15a) are specified
  with that board's PHY.
- TGT-8: Entering bus free after a command, the target shall wait a bus free
  delay, then release all signals, then wait 800 ns before it considers
  selections again. The bus free delay is `BusFreeDelay` microseconds when
  that key is non-zero; when it is zero (default) the delay is 2 µs in
  SCSI-1 mode and 0 in SCSI-2 mode.
  Rationale: some samplers need the extra delay.
- TGT-9: While another device uses the bus (BSY asserted, no selection of
  ours), the target shall stay passive and keep its outputs released.

## 3. Selection

- TGT-10: The target shall recognise selection when SEL is asserted while
  BSY is deasserted and the data bus carries the bit of one of its IDs (DB0-7
  on narrow boards, DB0-15 on the Ultra Wide board).
- TGT-11: Single-initiator selection without arbitration (SCSI-1/SASI hosts
  that assert SEL directly without having asserted BSY and their own ID)
  shall be accepted the same as a normal selection.
- TGT-12: Selection shall be latched at the moment it is seen. If the
  initiator releases SEL before the target has asserted BSY, the target
  shall still complete the selection.
  Rationale: the Philips P2000C (Xebec S1410 adapter) releases SEL after
  about 600 ns without waiting for BSY; some early Mac Plus ROMs also need it.
- TGT-13: Before asserting BSY the target shall wait the selection delay:
  - `SelectionDelay` = 255 (auto, default): 1 ms when the host compatibility
    mode last determined is SCSI-1 or unknown (including the first selection
    after power-on or bus reset), otherwise none;
  - any other value: that many milliseconds (0 = respond immediately);
  - with the Xebec quirk: always 1 ms, regardless of `SelectionDelay`.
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
  6.1.3); when more than one other bit is set, the highest-numbered one. When only the target's bit is set (single-initiator selection,
  TGT-11), the initiator is "unidentified"; an unidentified initiator is a
  distinct initiator identity of its own for reservations (Section 11) and
  sense data (Section 10).

## 4. Host compatibility mode

- TGT-17: The compatibility mode is per selection and global (not per
  target). It is "unknown" after power-on and after bus reset.
- TGT-18: A selection without ATN shall set SCSI-1 mode and shall discard
  the pending unit attention of the selected target.
  Rationale: unit attention breaks many SCSI-1 and SASI hosts.
- TGT-19: A selection with ATN shall set SCSI-2 mode when `EnableSCSI2` is
  Yes, and "SCSI-2 disabled" mode when `EnableSCSI2` is No.
- TGT-20: Where this document says "SCSI-1 mode", it means the modes unknown,
  SCSI-1 and SCSI-2-disabled. "SCSI-2 mode" means a selection with ATN while
  `EnableSCSI2` = Yes. Exception: the INQUIRY allocation length rule
  (TGT-95) treats SCSI-2-disabled as SCSI-2.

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
- TGT-26: Asynchronous byte transfer from the host: assert REQ, wait for ACK,
  wait 100 ns, sample data and parity, deassert REQ, wait for ACK deasserted.
- TGT-27: Synchronous transfers shall be used only in DATA IN and DATA OUT
  phases, and only after a successful SDTR (Section 7). COMMAND, STATUS and
  MESSAGE phases are always asynchronous and 8 bits wide.
- TGT-28: Synchronous signal timing targets per speed class (setup before
  REQ / REQ assertion / REQ negation): Fast-20: 11.5 / 15 / 15 ns; Fast-10:
  25 / 30 / 30 ns; SCSI-1 synchronous (5 MB/s): 25 / 80 / 80 ns. The period
  between REQ edges shall equal the negotiated period. ACK counting in
  synchronous DATA IN shall detect short ACK pulses by edge.
- TGT-29: All bus waits shall abort when a bus reset is detected.
- TGT-30: If a data-out (host to target) transfer makes no progress for 5 s,
  the target shall log the CDB, phase and expected byte count and perform the
  bus reset procedure (TGT-32). If the transfer engine is found busy when a
  phase change is requested, the target shall likewise force the bus reset
  procedure.

## 6. Bus reset and watchdog

- TGT-31: RST shall be glitch-filtered: RST must read asserted twice, 500 ns
  apart, to count as a bus reset.
- TGT-32: On bus reset the target shall immediately release all bus signals
  and abandon the current command. It shall then:
  - reset host compatibility mode to unknown and clear the selected LUN;
  - set synchronous period/offset of every target to async (or to the forced
    values of TGT-62 when configured) and bus width of every target to 8 bit;
  - for every target: set its pending unit attention to SCSI BUS RESET
    (`6/29/02`) unless POWER ON RESET (`29/01`) is still pending, clear its
    reservation, and clear its sense data for all initiators (hard reset,
    SCSI-2 6.2.2.1; AS/400 fixed disks: TGT-155);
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

- TGT-39: The target shall reply to every SDTR, except when the request is an
  identical repeat (same period and offset as currently agreed and as last
  replied) received while the target is still waiting for the initiator to
  accept its previous SDTR reply. This prevents negotiation loops.
- TGT-40: If the initiator answers the target's SDTR reply with MESSAGE
  REJECT, the target shall revert to asynchronous transfer. If it answers
  with MESSAGE PARITY ERROR, the target shall revert to asynchronous
  transfer and retransmit the SDTR reply (TGT-51); a retransmission that the
  initiator accepts reinstates the agreement (SCSI-2 6.6.21). After two
  retransmissions answered with MESSAGE PARITY ERROR the target shall stay
  asynchronous and continue with the next phase.
- TGT-41: The target never initiates SDTR.
- TGT-42: Agreed sync parameters shall persist across commands until the next
  SDTR, WDTR, BUS DEVICE RESET or bus reset.

### WDTR

- TGT-43: The target shall accept an extended message WDTR (`01 02 03 W`)
  and reply with WDTR carrying min(W, configured maximum width). Width
  exponents: 0 = 8 bit, 1 = 16 bit. The configured maximum is `MaxBusWidth`,
  clamped to the board maximum (1 on Ultra Wide, 0 on all other boards).
  Narrow boards therefore always answer width 0.
- TGT-44: A WDTR shall reset that target's synchronous agreement to
  asynchronous (the initiator renegotiates SDTR afterwards).
- TGT-45: Wide (16-bit) transfers shall be used only in DATA IN and DATA OUT.
  A DATA OUT with an odd byte count in wide mode shall capture every byte,
  including the last one.
- TGT-46: The negotiated width shall be reset to 8 bit on bus reset and on
  BUS DEVICE RESET (SCSI-2 6.6.23).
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
  | 00h | COMMAND COMPLETE (from initiator) | Go to bus free. |
  | 05h | INITIATOR DETECTED ERROR | Ignore, continue. |
  | 06h | ABORT | Clear the current command's transfer state, go to bus free. No status. |
  | 07h | MESSAGE REJECT | If the target's last message was an SDTR reply, revert to async. Otherwise ignore. |
  | 08h | NO OPERATION | Ignore. |
  | 09h | MESSAGE PARITY ERROR | Re-send the complete last MESSAGE IN message, including multi-byte SDTR/WDTR replies (SCSI-2 6.6.13); for an SDTR reply see TGT-40. |
  | 0Ch | BUS DEVICE RESET | See TGT-52. |
  | 0Fh | INITIATE RECOVERY | Ignore. |
  | 10h | RELEASE RECOVERY | Go to bus free. |
  | 80h-FFh | IDENTIFY | See TGT-53. |
  | 01h | Extended message | SDTR and WDTR handled (Section 7); everything else rejected. |
  | 20h-2Fh | Two-byte messages | See TGT-55. |
  | all others | (incl. 02h SAVE DATA POINTER, 03h RESTORE POINTERS, 04h DISCONNECT, 0Ah/0Bh, 0Dh ABORT TAG, 0Eh CLEAR QUEUE, 11h-1Fh, 30h-7Fh) | MESSAGE REJECT. |

- TGT-52: BUS DEVICE RESET shall: clear the current command's transfer state
  (same device-handler reset as on bus reset), set the target's pending unit
  attention to BUS DEVICE RESET FUNCTION OCCURRED (`29/03`) unless `29/01` is
  still pending, clear its sense data for all initiators, clear its
  reservation regardless of which initiator holds it, set it to
  asynchronous transfer and 8-bit width, and go to bus free (SCSI-2 6.6.3:
  a hard reset of the addressed target).
- TGT-53: IDENTIFY: the LUN is taken from bits 2-0 and overrides any LUN in
  the CDB for the rest of this selection. If reserved bits 4-3 are non-zero,
  or bit 5 (LUNTAR, target routine) is set, the target shall send MESSAGE
  REJECT but still apply the LUN. Bit 6 (disconnect privilege) is recorded
  and unused.
- TGT-54: The LUN is reset to "not specified" at each selection and on bus
  reset.
- TGT-55: Two-byte messages 20h-2Fh: the target shall always read the second
  byte. 23h IGNORE WIDE RESIDUE shall be accepted silently. All other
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
  and go to bus free, unless a linked command applies (TGT-70).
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

- TGT-63: The target shall read the first 6 CDB bytes. If the first byte is
  `1Fh` (Atari ST ICD extended command prefix), the target shall discard it,
  read one more byte, and treat the remaining bytes as the CDB (opcode is the
  second byte received). This is unconditional.
- TGT-64: The CDB length shall be determined from the opcode:

  | Opcodes | Length |
  |---|---|
  | 00h-1Fh | 6 |
  | 20h-7Fh | 10 |
  | 80h-9Fh | 16 |
  | A0h-BFh | 12 |
  | C0h-FFh | 6 |

  with these overrides:
  - Toolbox enabled (`EnableToolbox`, default Yes): D0h-DAh are 10 bytes;
  - otherwise, optical device with Apple quirk: D8h and D9h are 12 bytes;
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
  except for opcodes E0h and E4h (Xebec diagnostics), which always address
  LUN 0.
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
  8. Pending unit attention (Section 10): CHECK CONDITION, UNIT ATTENTION.
  9. LUN ≠ 0 and opcode < D0h: CHECK CONDITION `5/25/00` (LOGICAL UNIT NOT
     SUPPORTED). Opcodes D0h-FFh reach their handlers with any LUN.
  10. RESERVE(6) 16h / RELEASE(6) 17h (Section 11).
  11. Target reserved by another initiator: RESERVATION CONFLICT.
  12. Toolbox vendor commands, when enabled.
  13. Device-type handlers (optical, tape, network, printer, MO).
  14. The common block-device handler (all device types fall through to it).
  15. RECEIVE DIAGNOSTIC RESULTS 1Ch, SEND DIAGNOSTIC 1Dh, WRITE BUFFER 3Bh,
      READ BUFFER 3Ch (Section 12).
  16. MODE SENSE(6) 1Ah, MODE SENSE(10) 5Ah, MODE SELECT(6) 15h, MODE
      SELECT(10) 55h (Section 14).
  17. Generic vendor commands (Section 12).
  18. TEST UNIT READY 00h: readiness check (TGT-75).
  19. Any other opcode: if the readiness check fails, its NOT READY result;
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

- TGT-78: Allocation length is CDB byte 4. In unknown and SCSI-1 mode, 0
  means 4 bytes (SASI/SCSI-1); in SCSI-2 and SCSI-2-disabled mode, 0 means
  no data. The target shall return min(allocation length, sense data
  length) bytes, where the sense data length is 8 + additional length
  (SCSI-2 8.2.14); exceptions are the quirk formats below.
- TGT-79: If the LUN is non-zero and the previous status from this device was
  not CHECK CONDITION, the reported sense shall be `5/25/00` with
  information 0.
- TGT-80: Fixed-format sense: byte 0 `70h`; byte 2 sense key; byte 7
  additional length 10; bytes 12/13 ASC/ASCQ; other bytes 0.
- TGT-81: For MEDIUM ERROR, HARDWARE ERROR, MISCOMPARE and ABORTED COMMAND
  reported by a command that transfers blocks, byte 0 shall be `F0h` (Valid)
  and bytes 3-6 the LBA of the first block that failed (the block being
  read, written or compared when the error occurred; SCSI-2 8.2.14,
  information field).
  For sequential (tape) devices byte 0 is always `F0h`, byte 2 carries
  FILEMARK (bit 7), EOM (bit 6) and ILI (bit 5), and bytes 3-6 the
  information field (tape document).
- TGT-82: EWSD quirk: additional length (byte 7) shall be `0Eh` and exactly
  22 bytes shall be returned regardless of allocation length.
- TGT-83: After building the response the target's sense data shall be
  cleared.

### REQUEST SENSE, Xebec quirk

- TGT-84: Exactly 4 bytes. Byte 0 error code:

  | Sense | Byte 0 |
  |---|---|
  | NO SENSE | 00h |
  | MEDIUM ERROR, ASC 02h (no seek complete) | 15h |
  | MEDIUM ERROR, `0C/02` (write error) | 03h |
  | MEDIUM ERROR, other | 11h |
  | ILLEGAL REQUEST, `21/00` | 14h |
  | ILLEGAL REQUEST, `27/00` | 03h |
  | ILLEGAL REQUEST, other | 20h |
  | NOT READY, `04/02` | 1Ah |
  | NOT READY, other | 04h |
  | anything else | 11h |

  Byte 1: (CDB byte 1 bit 5) | (LBA bits 20-16); bytes 2-3: LBA bits 15-0.

### REQUEST SENSE, OMTI quirk

- TGT-85: Length: allocation length clamped to 4..12 for sequential devices,
  always 4 for other device types. All bytes zero, then byte 0:
  NO SENSE → 00h; UNIT ATTENTION on a tape → 10h; ILLEGAL REQUEST `21/00` →
  10h on tape, 21h otherwise; ILLEGAL REQUEST `20/00` → 20h; other ILLEGAL
  REQUEST → 00h; NOT READY → 04h; BLANK CHECK → 10h; anything else → 11h.
  Byte 1: (CDB byte 1 bits 6-5) | (LBA bits 20-16); bytes 2-3: LBA bits 15-0.
  For tapes additionally: BLANK CHECK → byte 11 = 88h; UNIT ATTENTION →
  byte 5 = 81h; ILLEGAL REQUEST `21/00` → byte 4 = 81h.

### Unit attention

- TGT-86: Pending unit attention values: at power-on POWER ON RESET `29/01`
  for every target, except an MO device under the EWSD quirk, which starts
  with `29/00` (TGT-126); after the SD card is re-mounted and targets
  re-initialised: PARAMETERS CHANGED `2A/00`; after bus reset: `29/02`
  (TGT-32); after BUS DEVICE RESET: `29/03` (TGT-52). Device handlers add
  medium-change attentions (block/optical document).
- TGT-87: A pending unit attention shall be reported (CHECK CONDITION, sense
  key 6 with the pending ASC/ASCQ, the pending value then cleared) on the
  next command other than INQUIRY and REQUEST SENSE, but only when
  `EnableUnitAttention` = Yes (default No) or the EWSD quirk is active.
  Otherwise it is silently kept and never reported.
  Rationale: the Mac Plus resets the bus on unit attention at boot, which
  creates a new unit attention, endlessly.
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
- TGT-93: RELEASE: allowed when not reserved; when 3rdPty is clear and the
  requester holds the reservation; or when 3rdPty is set, the requester made
  the reservation and the third-party ID matches. Otherwise RESERVATION
  CONFLICT. A successful RELEASE clears the reservation.
- TGT-94: While reserved, commands from other initiators (except INQUIRY,
  REQUEST SENSE, RESERVE, RELEASE and those rejected earlier in dispatch)
  shall get RESERVATION CONFLICT status without sense data.

## 12. Generic commands

### INQUIRY (12h)

- TGT-95: Allocation length is CDB byte 4. In unknown and SCSI-1 mode a value
  of 0 means 256 (SASI X3T9.3/185). In SCSI-2 and SCSI-2-disabled mode, 0
  means 0.
- TGT-96: EVPD = 0 with a non-zero page code: CHECK CONDITION `5/24/00`.
- TGT-97: Standard data (EVPD = 0):

  | Byte | Value |
  |---|---|
  | 0 | Peripheral device type (TGT-100) |
  | 1 | `TypeModifier` (default 0), OR `80h` (RMB) for removable types |
  | 2 | ANSI version 2; 1 when `EnableSCSI2` = No |
  | 3 | Response data format 2 in SCSI-2 mode, else 1 (CCS) |
  | 4 | Additional length (see below) |
  | 5-6 | 0 |
  | 7 | `18h` (Sync, Linked) OR WBus bits (TGT-47) |
  | 8-15 | Vendor (8 chars) |
  | 16-31 | Product (16 chars) |
  | 32-35 | Revision (4 chars) |
  | 36- | Vendor-specific firmware identification |

  Bytes 36 onward for all device types except DaynaPORT network, Zip and
  printer: the
  ASCII string `<platform name>v<firmware version>` (no space before `v`)
  followed by one byte Toolbox API version (0); byte 4 = 31 + string length
  + 1. Platform names: `BlueSCSI Pico`, `BlueSCSI Pico DaynaPORT`,
  `BlueSCSI Pico 2`, `BlueSCSI Pico 2 DaynaPORT`, `BlueSCSI Ultra`,
  `BlueSCSI`, `BlueSCSI RP2040` (per board build). The firmware version is a
  date `YYYY.MM.DD`.
  DaynaPORT network devices: 36 bytes, byte 4 = 31, byte 2 = 1. Amiga
  network devices: firmware identification appended as above, byte 2 = 1.
  Iomega Zip 100: bytes 36-43 `08/20/96`, bytes 44-95 zero, bytes 96-121
  `(c) Copyright IOMEGA 1995 ` (122 bytes total, byte 4 = 75h, byte 7 =
  00h: no Sync, no Linked).
  Printer: bytes 2 and 3 = 0, and 8 more bytes `00 00 00 FE 20 27 20 FF`
  appended; byte 4 = 39 (27h) so that the additional length covers them
  (SCSI-2 8.2.5.1).
- TGT-98: The response shall be zero-padded to the allocation length and
  exactly allocation-length bytes returned (truncated if shorter); whether
  this padding is kept is open question OQ-TGT-1. Exception (AS/400 fixed
  disk): no padding; return min(data length, allocation length).
- TGT-99: VMS quirk: an allocation length of 255 shall be treated as 254.
  Rationale: VAX/VMS workaround.
- TGT-100: Byte 0 (peripheral device type) shall be: fixed, removable,
  floppy, Zip → 00h; tape → 01h; printer → 02h; network (DaynaPORT, Amiga
  network) → 03h; optical → 05h; MO → 07h. Removable bit (byte 1 bit 7) for
  optical, tape, MO, floppy, removable and Zip. This byte 0/byte 1
  treatment also applies to VPD and custom responses.
- TGT-101: For LUN ≠ 0, byte 0 shall be `7Fh` (no device on this LUN); the
  rest of the data is returned as for LUN 0.
- TGT-102: VPD pages (EVPD = 1), page code in CDB byte 2:

  | Page | Content after the 4-byte header |
  |---|---|
  | 00h | length 4: `00 80 81 82` |
  | 80h | length 16: the 16-character serial number (TGT-150) |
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
  page data and complete with GOOD; a length larger than the data buffer
  (64 KiB) gives CHECK CONDITION `5/24/00`.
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
    format, bytes 6-13 the translated address. A supplied or translate
    format other than 0, 4 or 5, or a supplied address beyond the capacity:
    CHECK CONDITION `5/26/00`;
  - any other stored page code: CHECK CONDITION `5/24/00`.
  The response shall be truncated to the allocation length. For LUN ≠ 0
  byte 0 shall be `7Fh`.

### READ BUFFER (3Ch) / WRITE BUFFER (3Bh)

- TGT-107: The data buffer (64 KiB) is shared with all other commands, so
  its contents after an intervening command are unspecified.
  Allocation/parameter length is CDB bytes 6-8.
- TGT-108: READ BUFFER mode 0 (combined header and data): 4-byte header
  `00` + 3-byte capacity (buffer size - 4), followed by buffer contents,
  min(allocation length, buffer size) bytes in total. Mode 2 (data) with
  buffer ID (byte 2) 0: buffer contents starting at the buffer offset
  (bytes 3-5), min(allocation length, buffer size − offset) bytes. Mode 3
  (descriptor): `00` + 3-byte capacity, at most 4 bytes. Other modes, a
  non-zero buffer ID, or an offset beyond the buffer: CHECK CONDITION
  `5/24/00`.
- TGT-109: WRITE BUFFER mode 0 with length ≤ buffer size, or mode 2 with
  buffer ID 0 and offset (bytes 3-5) + length ≤ buffer size: receive the
  data into the buffer at the offset (0 for mode 0), GOOD. Other: CHECK
  CONDITION `5/24/00`.
- TGT-110: The mode field of READ BUFFER and WRITE BUFFER is CDB byte 1
  bits 2-0 (SCSI-2 8.2.12, 8.2.17).

### Generic vendor commands

- TGT-111: Handled for any device type unless an earlier handler claimed the
  opcode:
  - C0h (OMTI-5204 Define Flexible Disk Format): GOOD, no data.
  - C2h (OMTI-5204 Assign Disk Parameters): receive 10 bytes, discard, GOOD.
  - Xebec quirk only: 0Ch (Initialize Drive Characteristics, Xebec S1410 /
    WD100x Set Parameters): receive 8 bytes, discard, GOOD. 0Fh (Write
    Sector Buffer): receive one block (current block size) into the data
    buffer, GOOD. E0h (RAM Diagnostic) and E4h (Drive Diagnostic): GOOD.
  - Iomega Zip only: 06h (Iomega non-sense page query) — block/optical
    document.

### REPORT LUNS (A0h)

- TGT-112: For any device type: SELECT REPORT (byte 2) must be 0 and the
  allocation length (bytes 6-9) at least 16, else CHECK CONDITION `5/24/00`
  (SPC-3 REPORT LUNS). Response 16 bytes: LUN list length `00 00 00 08`, 4
  reserved bytes, one all-zero LUN 0 entry. Dispatched before the
  unit-attention and LUN checks.

## 13. Host quirk modes

In `bluescsi.ini` the quirk mode is a single value for all targets, set by
`[SCSI] Quirks` (numeric) or by a system preset; values are exclusive (not a
bit mask). In `spork.toml` each requirement below is a named quirk that can
be selected on its own and per device (new-capabilities SCF-20 to SCF-25).

| Value | Name |
|---|---|
| 0 | None |
| 1 | Apple (default) |
| 2 | OMTI |
| 4 | Xebec |
| 8 | VMS |
| 16 | X68000 |
| 32 | EWSD |
| 64 | PC-9801-55 |
| 128 | AS/400 |

- TGT-113: With no `System` preset and no `Quirks` key the quirk mode shall be
  Apple.

### Apple (1)

- TGT-114: Default INQUIRY identities for Apple hosts (TGT-153).
- TGT-115: MODE SENSE shall add the Apple vendor page 30h (TGT-136); optical
  devices report medium type 00h and density 00h in MODE SENSE.
- TGT-116: Optical devices interpret D8h/D9h as 12-byte Apple CD audio
  commands when the Toolbox is disabled (TGT-64). Image sanity checks and
  other Apple CD behaviors are in the block/optical document.

### OMTI (2)

- TGT-117: Status byte shall carry the target ID: status | ((ID & 3) << 5).
- TGT-118: The control byte is treated as 0 for opcode C0h. If LINK is set in
  the control byte, the target shall go straight back to COMMAND phase after
  the command, sending neither status nor message.
- TGT-119: OMTI REQUEST SENSE format (TGT-85).

### Xebec (4)

- TGT-120: Selection delay 1 ms always; selection completes after 10 ms even
  with SEL asserted (TGT-13, TGT-14).
- TGT-121: Status phase shall send two bytes: (CDB byte 1 & 20h) | (02h if
  status is not GOOD), then 10 µs delay, then the COMMAND COMPLETE message.
  Linked-command handling and the FLAG-without-LINK check are disabled.
- TGT-122: Xebec REQUEST SENSE format (TGT-84) and vendor commands (TGT-111).

### VMS (8)

- TGT-123: INQUIRY allocation length 255 → 254 (TGT-99). The default mode
  page 01h values (`26h` = TB, PER, DTE) satisfy VMS 5.5-2 for a SCSI-2
  device without tagged queuing.

### X68000 (16)

- TGT-124: For opcode 00h: if CDB byte 1 is 28h, CHECK CONDITION with sense
  NO SENSE `0/00/00`; if CDB byte 1 is 03h, GOOD. These two cases take
  precedence over parity, unit attention, LUN and reservation checks. Any
  other CDB byte 1 is an ordinary TEST UNIT READY and follows the normal
  dispatch order (TGT-73).

### EWSD (32)

- TGT-125: 1 ms delay after entering STATUS phase before the status byte.
- TGT-126: Unit attention reported even when `EnableUnitAttention` = No, at
  most once per target per power cycle (TGT-87, TGT-88). MO devices start
  with `29/00` (POWER ON, RESET, OR BUS DEVICE RESET OCCURRED, the SCSI-2
  code), which EWSD expects from its MO drives.
- TGT-127: REQUEST SENSE returns 22 bytes with additional length `0Eh`
  (TGT-82). READ CAPACITY PMI behavior is in the block/optical document.
  Rationale: Siemens EWSD switching systems.

### PC-9801-55 (64)

- TGT-128: MODE SENSE changes for the NEC PC-9801-55 and derivatives (SCSI-1
  controllers): page 3Fh returns only pages 01h, 03h, 04h (plus device pages
  that are not gated, such as 05h for floppies); pages 00h and 02h are not
  available (CHECK CONDITION `5/24/00` when requested directly); the Toolbox
  page 31h is left out of 3Fh but returned when requested directly.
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
  | optical (other) | 02h | 00h | 01h |
  | tape | 00h | WP OR buffered mode bits 6-4 | tape density (tape document) |
  | MO | 03h | WP | 00h |
  | others | 00h | 00h | 00h |

- TGT-134: Block descriptor (unless DBD): density, number of blocks (3
  bytes, 0 = all, except PC-9801-55 quirk), reserved, block length (3 bytes,
  current live block size; 0 for a tape in variable-block mode).
- TGT-135: Page control: PC = 1 (changeable values) returns every page,
  including page 00h, with all bytes after the 2-byte page header zeroed,
  except page 03h bytes 12-13 (data bytes per sector) = `FF FF` and the
  tape page 10h byte 8 = `01` (REW, TAP-16). PC = 0, 2 and 3 all return
  current values.
- TGT-136: Pages in this order for page code 3Fh, and individually by code
  (SCSI-1 mode means TGT-20):

  | Page | Condition | Content (bytes from page code) |
  |---|---|---|
  | 01h | always | SCSI-2 mode: `01 0A 26 00 00 00 00 00 00 00 00 00`; SCSI-1 mode: `01 06 26 00 00 00 00 FF` |
  | 02h | not PC-9801-55 | SCSI-2 mode: `02 0E 00 00 00 0A` + 10 zero bytes; SCSI-1 mode: `02 0A 00 00 00 0A` + 6 zero bytes (bus inactivity limit 1 ms) |
  | 03h | not optical | `83 16`, tracks/zone `00 00`, alt sectors/zone `00 00`, alt tracks/zone `00 00`, alt tracks/LU `00 00`, sectors per track (configured), bytes per sector (live block size), interleave `00 01`, track skew `00 00`, cylinder skew `00 00`, `C0` (SSEC, HSEC), `00 00 00` |
  | 04h | not optical | SCSI-2 mode: `04 16`, cylinders (3 bytes), heads, write precomp cylinder (3 bytes = cylinders), reduced write current cylinder (3 bytes = cylinders), step rate `00 01`, landing zone `00 00 00`, RPL `00`, rotational offset `00`, `00`, RPM `15 18` (5400), `00 00`. SCSI-1 mode: `04 12`, same up to and including the reserved byte after rotational offset. Cylinders = capacity / (heads × sectors per track) |
  | 05h | floppy | `05 1E`, transfer rate (2 bytes, kbit/s), heads, sectors per track, data bytes per sector (2 bytes, live block size), cylinders (2 bytes), write precomp cylinder (2 bytes = cylinders), reduced write current cylinder (2 bytes = cylinders), then 18 zero bytes; values from the image geometry (DSK-50, DSK-92) |
  | 07h | SCSI-2 mode | `07 0A 00 01` + 8 zero bytes |
  | 08h | SCSI-2 mode | `08 0A 01` + 9 zero bytes (read cache disabled) |
  | 0Ah | SCSI-2 mode | `0A 06 00 01 00 00 00 00` (tagged queuing disabled) |
  | 0Ch | SCSI-2 mode, not optical, not tape | `0C 16` + 22 zero bytes (not notched) |
  | 0Dh, 0Eh | optical | CD device and CD audio control pages (block/optical document) |
  | 2Fh | Zip 100 | `2F 04 5C 0F FF 0F` |
  | 10h | tape | `10 0E 00 00 00 00 00 01 00 00 18 00 00 00 00 00` (device configuration, TAP-16) |
  | 2Ah | optical | CD capabilities page (block/optical document) |
  | 30h | Apple quirk | `30 16` + `APPLE COMPUTER, INC   ` (22 chars, space padded) |
  | 31h | Toolbox enabled | `31 2A` + ASCII `BlueSCSI is the BEST STOLEN FROM BLUESCSI` + `00` |
  | 00h | not PC-9801-55 | `00 02`, then `80h` if `EnableUnitAttention` = Yes else `90h` (bit 4 = unit attention off), then the peripheral device type |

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
  `5/1A/00` (PARAMETER LIST LENGTH ERROR).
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
  CD audio control (block/optical document), invalid → `5/26/00`. All other
  pages are accepted and ignored.
- TGT-144: Block size changes are not persisted across power cycles (the SP
  bit has no effect). The live block size persists across bus reset.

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

### System presets (`[SCSI] System`)

- TGT-145: Preset names are case-insensitive. An unknown name logs a message
  and behaves as no preset. Preset values are defaults; explicit keys in
  the file override them.

  | Preset | Settings |
  |---|---|
  | (none) | defaults below (quirk Apple) |
  | `Mac` | Quirks = Apple |
  | `MacPlus` | Quirks = Apple, EnableSelLatch = Yes, EnableSCSI2 = No, SelectionDelay = 0, debug logging forced off (timing) |
  | `MPC3000` | InitPreDelay = 700 (quirk stays Apple) |
  | `MegaSTE` | Quirks = None, MapLunsToIDs = Yes, EnableParity = No |
  | `X68000`, `X68000-SCSI` | Quirks = X68000, SelectionDelay = 0, EnableSCSI2 = No, MaxSyncSpeed = 5 |
  | `X68000-SASI` | as X68000 plus EnableParity = No |
  | `NeXT` | Quirks = None, default SectorsPerTrack = 139, HeadsPerCylinder = 4 |
  | `PC-9801-55` | Quirks = PC-9801-55, EnableSCSI2 = No, default SectorsPerTrack = 25, HeadsPerCylinder = 8, default Vendor `NECBLUE` (the host requires a vendor beginning with `NEC`) |
  | `Generic` | Quirks = None |
  | `AS400` | Quirks = AS/400, EnableUnitAttention = Yes, EnableSCSI2 = Yes, Toolbox default off |

### Protocol keys (`[SCSI]`)

- TGT-146:

  | Key | Default | Effect |
  |---|---|---|
  | `Quirks` | 1 (Apple) | Quirk mode, Section 13 |
  | `SelectionDelay` | 255 (auto) | TGT-13 |
  | `MaxSyncSpeed` | 20 (10 on Pico 2 DaynaPORT builds) | <5 async only; 5-9 Fast-5; 10-19 Fast-10; ≥20 Fast-20 (TGT-37) |
  | `MaxBusWidth` | board maximum (1 on Ultra Wide, else 0) | TGT-43, clamped with a log message |
  | `EnableParity` | Yes | Check parity on COMMAND and DATA OUT bytes; parity is always generated (odd) on bytes sent |
  | `EnableUnitAttention` | No | TGT-87, mode page 00h |
  | `EnableSCSI2` | Yes | TGT-19, INQUIRY version |
  | `EnableSelLatch` | No | Accepted; selection is always latched on these boards (TGT-12) |
  | `MapLunsToIDs` | No | TGT-68 |
  | `PhaseChangeDelay` | 0 (auto) | µs, TGT-23 |
  | `DataPhaseDelay` | 0 (auto) | µs, TGT-24 |
  | `BusFreeDelay` | 0 (auto) | µs, TGT-8 |
  | `InitPreDelay`, `InitPostDelay` | 0 | ms, TGT-34 |
  | `PhyMode` | 0 | Read and logged, no effect |
  | `EnableToolbox` | Yes (No under AS400 preset) | TGT-64, TGT-73, page 31h |

- TGT-147: Parity checking applies to COMMAND and DATA OUT; a DATA OUT parity
  error ends the command with CHECK CONDITION `B/47/00` (device handlers
  writing media check before committing data).

### Identity keys (`[SCSI]` and `[SCSIn]`)

- TGT-148: `Vendor` (8), `Product` (16), `Version` (4), `Serial` (16):
  longer values are truncated. `[SCSIn]` overrides `[SCSI]`, which overrides
  the device-type default (TGT-153). Exception: for network device types the
  device-type default overrides `[SCSI]` Vendor/Product/Version (but not
  `[SCSI]` Serial, and `[SCSIn]` still overrides).
- TGT-149: Field formatting: characters outside 20h-7Eh become spaces; fields
  are space-padded. Vendor, Product and Version are left-aligned (spaces
  preserved), or right-aligned (trailing spaces trimmed, leading space
  padding) when `RightAlignStrings` = Yes. Serial is always right-aligned.
- TGT-150: When no serial is configured, the serial shall be the SD card's
  32-bit product serial number as 8 uppercase hex digits, right-aligned in
  16 characters.
- TGT-151: `TypeModifier` (0-255, default 0) is INQUIRY byte 1 (TGT-97).
- TGT-152: `[SCSIn] Device = ST32430N` (device preset): vendor `SEAGATE`,
  product `ST32430N`, version = board revision, fixed disk, SD sectors
  0..4397055. Other per-device keys (`Type`, `NameFromImage`, geometry,
  `BlockSize`, `VendorExtensions`) are in the block/optical and platform
  documents.

### Default INQUIRY identities

- TGT-153: Board revision strings: Pico `2.0`, Pico 2 `2.3A`, Ultra `2.3B`,
  Ultra Wide `2.3W`, BlueSCSI v2 `1.0`, generic RP2040 `2.0`.

  | Device type | Generic (vendor / product / version / serial) | Apple quirk |
  |---|---|---|
  | fixed | `BLUESCSI` / `HARDDRIVE` / revision / SD | `QUANTUM` / `BlueSCSI Pico` (`BlueSCSI Ultra`, `BlueSCSI UltraW` on Ultra / Ultra Wide) / revision / `1.0` |
  | removable | `BLUESCSI` / `REMOVABLE` / revision / SD | `IOMEGA` / `BETA230` / revision / `2.02` |
  | optical | `BLUESCSI` / `CDROM` / revision / SD | `BlueSCSI` / `CD-ROM CDU-55S` / `1.9a` / SD |
  | floppy | `BLUESCSI` / `FLOPPY` / revision / SD | `IOMEGA` / `Io20S         *F` / `PP33` / SD |
  | MO | `BLUESCSI` / `MO_DRIVE` / revision / SD | `MOST` / `RMD-5200` / revision / `1.0` |
  | tape | `BLUESCSI` / `TAPE` / revision / SD | `BlueSCSI` / `APPLE_TAPE` / revision / SD |
  | network | `Dayna` / `SCSI/Link` / `2.0f` / SD | same |
  | Amiga network | `AmigaNET` / `SCSI/Link` / `1.0f` / SD | same |
  | Zip 100 | `IOMEGA` / `ZIP 100` / `D.13` / SD | same |
  | printer | `APPLE` / `PERSONAL LASER` / `1.00` / SD | same |
  | optical, AS/400 quirk | `IBM` / `CDRM00203` / revision / SD | — |

  "SD" means the SD-derived serial (TGT-150).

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

- TGT-157: Standard INQUIRY and VPD responses for AS/400 fixed disks are not
  zero-padded (TGT-98).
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
  and writes it to every block of the range. Write failure: `3/0C/02`. Flag
  bits in byte 1 are ignored.
- TGT-168: SKIP READ(10) E8h and SKIP WRITE(10) EAh, on AS/400 fixed disks
  only (10-byte CDB per TGT-64; on any other target these opcodes are
  unknown commands, TGT-73 rule 19): LBA bytes 2-5, mask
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
