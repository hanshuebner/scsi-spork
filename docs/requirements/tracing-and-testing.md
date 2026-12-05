# Tracing, diagnostics and testing (TRC-, DIA-, TST-)

Passive bus tracing and decoding, board and bus diagnostics, and the test
suite that checks the requirements.

## 1. Bus tracing and analysis (TRC-)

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

## 2. Diagnostics (DIA-)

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

## 3. Test suite (TST-)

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
- TST-7: The hardware-in-the-loop rig writes its board configuration
  (the RAM disk at ID 3, `[ramdisk] id = 3`, `hil/board.toml`) into the
  board configuration region over the debug probe before each run: the
  host tool `spork-board` turns the text into the region's flash image
  with the firmware's own format code (BCF-1, BCF-2), and the suite
  writes it before the firmware. A board with an empty, reset or changed
  configuration so recovers by itself, without the USB console, which
  the rig does not connect.
- TST-8: The web page runs in a headless Chromium against the web
  simulator (`spork-websim`) in a test suite that CI runs: it loads on
  every scenario of both chip profiles without a console error or a
  failed request, and the suite drives the page's flows through DOM
  events and checks what timing and layout decide (uploads, reloads on a
  link that is briefly gone, notices, renames, conversions). The suite
  waits for conditions and starts a simulator per test. For it the
  simulator has the control `POST /sim/link?outage=MS`: for MS from the
  request, requests to `/api/` are closed without an answer while the
  page itself still loads, as on a board whose link goes away right
  after serving the page.
