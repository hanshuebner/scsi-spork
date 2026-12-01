# New capabilities

Requirements for features beyond the existing BlueSCSI behavior. Hardware
prerequisites are in `docs/hardware/mixed-initiator-target.md`; core
allocation in `docs/research/core-allocation.md`.

## Boards (BRD-)

- BRD-1: The first supported board is the BlueSCSI v2 Desktop 50-pin board
  (October 2023 design, `hardware/bluescsi-v2-desktop-50/`) with a Pico,
  Pico W, Pico 2 or Pico 2 W module. The new scsi-spork board
  (`docs/hardware/new-board-requirements.md`) follows. Other BlueSCSI v2
  variants and the BlueSCSI Ultra are later additions.
- BRD-1a: On the v2 Desktop board the firmware shall offer the bus reset
  sensing modes described in `docs/hardware/mixed-initiator-target.md`
  ("Bus reset sensing on the v2 2023 board").
- BRD-2: One firmware image per MCU family (RP2040, RP2350) shall detect the
  module (Pico or Pico W variant) and board at startup and refuse to drive the
  bus on an unknown board.
- BRD-3: Each feature shall declare the board capabilities it needs
  (arbitration, ATN output, RST output, passive receivers, PSRAM, WiFi). A
  feature the board cannot support shall be reported in the log and the web
  interface and shall stay disabled.

## Mixed initiator/target (MIX-)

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

## Bus tracing and analysis (TRC-)

- TRC-1: Passive trace mode: all drivers disabled, termination and TERMPWR
  under firmware control, all bus lines sampled.
- TRC-2: Trace records shall hold the state of all control and data lines,
  parity, and a timestamp with at least 10 ns resolution, recorded on each
  REQ/ACK edge and on each change of any control line.
- TRC-3: Trace targets: on-chip SRAM ring buffer (all boards), PSRAM (8 MB,
  Ultra MT), SD file streaming at rates the SD card sustains.
- TRC-4: Triggers: selection of a given ID, a given opcode, a sense key, bus
  reset, parity error, phase sequence error, a timeout, a pattern on the data
  bus; with pre- and post-trigger depth.
- TRC-5: Decoder: the firmware shall decode traces into phases, messages,
  commands, status, data byte counts and timing (selection time, REQ-to-ACK,
  sync period and offset) and flag protocol violations.
- TRC-6: Self-trace: in target or initiator mode, the firmware shall be able
  to trace its own bus activity at decoded level (commands, phases, timing)
  with no extra hardware.
- TRC-7: Trace export formats: a documented binary format, sigrok/PulseView
  compatible logic data, and a text transcript. Download via web interface,
  USB, and SD file.
- TRC-8: A host-side tool (Rust, in this repository) shall decode and display
  trace files.

## Diagnostics and testing (DIA-)

- DIA-1: Board self-test: loopback of every bus line driver to its receiver
  (with termination enabled and no other device driving), SD card read/write
  speed test, PSRAM test, WiFi association test; results in the log, the web
  interface and via the LED.
- DIA-2: Bus test with a second board: one board as initiator, one as target,
  exercising every phase, message, transfer mode and speed, parity
  generation/checking and error injection.
- DIA-3: Initiator diagnostics against real devices: bus scan with INQUIRY of
  all IDs and LUNs, read-only surface scan, sense data decoding, mode page
  dump, tape drive exercise (write/read/space on a scratch tape when allowed).
- DIA-4: Error injection in target mode: configurable parity errors, delayed
  REQ, unit attention, CHECK CONDITION on chosen commands, busy status,
  selection timeout, for testing host drivers.
- DIA-5: Statistics: per-ID command counts, bytes, errors, transfer rates;
  exposed in the log and web interface.

## Test suite (TST-)

- TST-1: All protocol logic (command handling, image formats, tape record
  logic, configuration parsing, trace decoding) shall be in `no_std` crates
  that build and test on the host with `cargo test`.
- TST-2: A host-side bus simulator shall model the SCSI bus at signal level
  so target and initiator implementations can be tested against each other
  and against recorded traces.
- TST-3: Every requirement ID in `docs/requirements/` shall be referenced by
  at least one test, or listed as hardware-only in a coverage report generated
  by the build.
- TST-4: Conformance tests derived from the manuals for each emulated device
  personality (e.g. Tandberg TDC 3820 command set and sense behavior).
- TST-5: Hardware-in-the-loop tests: a two-board setup (DIA-2) driven from a
  host over USB, run in CI on a self-hosted runner.
- TST-6: Host-system regression tests recorded as traces from real machines
  (TAMOS on the Nixdorf 8870, SunOS, VMS, Mac OS, AS/400) and replayed
  against the target implementation.

## Web interface (WEB-)

- WEB-1: On WiFi-capable boards, an HTTP server on core 1 shall offer status,
  configuration editing, image file management (list, upload, download,
  delete, create blank), log view, trace control and download, initiator job
  control, and firmware update.
- WEB-2: Web access to the SD card shall never delay SCSI commands
  (see core-allocation note).
- WEB-3: Authentication: a password set in the configuration file; the
  server is off unless configured.

## SASI (SAS-)

SASI hosts and controllers use the 50-pin single-ended bus of SCSI, so every
board that does SCSI target emulation does SASI with firmware support alone.

- SAS-1: SASI target mode: selection without arbitration and without ATN,
  no message phases unless the host asserts ATN, 6-byte commands, status
  byte, and non-extended (4-byte) sense with class/code error numbers.
- SAS-2: Controller personalities, each with its command set, sense codes and
  INQUIRY behavior (or its absence): Xebec S1410/S1420, OMTI 5000 series,
  DTC 510/520, Shugart SA1400, WD1002-SHD, Adaptec ACB-4000, Emulex MD21 and
  MT02 (tape). Sources: the controller manuals in `manuals/`.
- SAS-3: Host-set geometry: INITIALIZE DRIVE CHARACTERISTICS (and the
  equivalents of the other personalities) sets cylinders, heads and
  precompensation; addresses are mapped from the host's geometry to image
  blocks; the geometry is stored with the image so it survives power cycles.
- SAS-4: Several drives per controller as LUNs (two hard disks, optionally
  floppies as LUN 2/3), each LUN with its own image.
- SAS-5: Sector sizes 256 and 512 bytes, chosen per image, and FORMAT with
  interleave accepted and ignored.
- SAS-6: Sharp X68000 SASI preset: SASI personality with parity disabled.
- SAS-7: SASI as initiator: imaging SASI drives and controllers with
  6-byte commands and no messages, using the personality's READ command and
  sense format.

## Atari ACSI (ACS-)

ACSI is the Atari ST/TT DMA port: a 19-pin bus with D0–D7, A1, CS, R/W,
ACK, DRQ, IRQ and RST, carrying SASI-style commands whose first byte holds
the device number (bits 7–5) and the opcode (bits 4–0).

- ACS-1: Through an ACSI-to-SCSI bridge (ICD Link, Link97 and compatibles),
  the firmware shall work as a SCSI target with the ICD extended-command
  prefix (1Fh) and LUN-to-ID mapping (`MapLunsToIDs`). This works on every
  board.
- ACS-2: Native ACSI on the new board: an ACSI bus mode in which the firmware
  receives command bytes (A1 low for the first byte, IRQ after each byte),
  transfers data with DRQ/ACK handshakes, returns the status byte with IRQ,
  and supports the ICD extended commands. Up to eight emulated devices, each
  with LUNs as on ACSI hard disk adapters.
- ACS-3: ACSI personalities: Atari SH204/SH205/Megafile hard disk, and the
  SLM804/SLM605 laser printer (page data written to an image file).
- ACS-4: Native ACSI uses a mode selected in the configuration file; the
  firmware refuses ACSI mode unless the board revision supports it and the
  ACSI adapter is detected.
- ACS-5: Native ACSI is not offered on the v2 Desktop board: its control
  lines change direction together with BSY, and IRQ and DRQ need open-drain
  drivers it does not have for those lines.
