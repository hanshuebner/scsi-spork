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
- TST-9: A WiFi suite (`hil/wifi.sh`, `hil/wifi.py`) runs the board's WiFi
  client against test networks on the rig's own access point (an RT5370
  adapter on the lab PC, `spork-lab-ap.service`, 10.99.0.0/24, the board
  at 10.99.0.2). Each case starts a network with a random name and
  password through the privileged helper, sets the board over its USB
  console and restarts it. Security: WPA, WPA/WPA2, WPA2, WPA2-AES, PMF
  required, a 64-digit key, a hidden network, an open network, WPA3 SAE
  (both password element methods, PMF required and optional), WPA3
  transition with `wpa3-wpa2` and `wpa2` join; a wrong password, a wrong
  security setting and a missing network log their reason (NET-7, NET-7a,
  NET-13). DHCP: the host name option and the gateway, lease renewal, an
  address change at renewal, a server that starts late, a static address
  (WEB-30). Scan: "Find networks" lists the test network while the
  board is joined, and with no network set, asked over the USB network
  link, when the scan starts the chip or an RP2040 answers with its
  start-up scan (WEB-155, WEB-155a). The board's configuration is saved
  before and written back after the suite. CI runs it after the smoke
  suite. Rationale: the house
  access point limited the board's throughput to a tenth of what the lab
  access point gives on the same table, and hid a WPA-only join failure.
- TST-10: A CD-ROM suite (`hil/cdrom.sh`, `hil/cdrom.py`) puts CD images
  made for the run on the board's SD card through the web interface and
  reads them as the Linux host at SCSI ID 5, through the CD-ROM driver and
  raw commands: an ISO 9660 image (INQUIRY, READ CAPACITY, every sector
  and every file against the image, READ TOC, writes refused), a cue
  sheet with a data track and two audio tracks (READ TOC against the cue
  sheet, READ CD of audio sectors, the data track), and an image
  directory of two discs (eject refused while removal is prevented,
  eject, the empty drive, the next disc), and an ISO image at ID 5 with
  a tape at ID 6, on the RP2040 also a tape at ID 2 (the tape at ID 2
  and the CD-ROM fill the slots of PLT-155, the tape at ID 6 shows "no
  room" on the SD card tab and stays closed, WEB-104e; while the host sends TEST UNIT READY every 0.5 s,
  `log.txt`'s directory entry records the text written 6.5 s before,
  PLT-073). The card's tape and CD entries
  are renamed aside for the run, since a board serves one or two tapes or
  CD-ROMs at a time, and back afterwards; the test images are deleted. The web
  interface gets a password made for the run; the board's configuration
  is saved before and written back after the suite. CI runs it after the
  WiFi suite. Rationale: the CD-ROM unit had only been tested on the host
  against its own reading of the standard.
- TST-11: A debug pass (`hil/debug.sh`, `hil/debug.py`) runs with debug
  logging on (PLT-074): the CD-ROM suite of TST-10, then 2048 writes and
  2048 reads of 4 KiB at SCSI ID 4, compared. It checks that `log.txt`
  holds a command line for every one of those writes and reads
  (PLT-073, PLT-073b) and that the host's kernel log has no SCSI errors
  (bus free, parity, time-out, bus reset). CI runs it after the CD-ROM
  suite. Rationale: testers are asked to turn debug on; the first run
  of this pass found command lines lost from the log, and, through the
  host's kernel log, the stall of TGT-42c that the CD-ROM suite had
  passed over.
- TST-12: A card mode suite (`hil/modes.sh`, `hil/modes.py`) converts
  the board's SD card between the card modes and back twice, once with
  the web interface to native mode and the console to compatible mode
  (WEB-145, SCF-90), once the other way round, and checks each mode as
  the Linux host sees it:
  - compatible mode: a test disk named `HD5_512.hda` answers at SCSI
    ID 5 by its name (CFG-073), the card's disk at ID 4 with its size;
  - every conversion: the plan has no conflict and lists the renames
    (SCF-81), the outcome reports the conversion, the status and the
    console's `:mode` name the new mode, the renamed files have the names
    of SCF-83 and SCF-88, and IDs 4 and 5 answer with their sizes and
    the data the host wrote before (SCF-82, SCF-88); the second round
    gives the card's images the names of the first (SCF-99);
  - native mode: `enabled = false` takes ID 5 off the bus (SCF-15); with
    its table removed, a file named `HD5_512.hda` puts no device at ID 5
    (SCF-62); a table that names it does.

  The suite starts from compatible mode. At its end the card holds its
  files under the names they had before, its card configuration as
  before, and the same devices; the test disk is deleted. CI runs it
  after the debug pass. Rationale: the conversion renames the user's
  images, and the first plan on the rig would have hidden `HD0.hda.vhd`
  as `.hda.vhd` (SCF-83).
- TST-13: A web installation suite (`hil/install.sh`, `hil/install.py`)
  makes the build's firmware of the board's chip into an image
  (`tools/release-image.py`, unsigned), sets `[web]
  allow-unsigned-firmware` over the console, and installs the image
  through the web interface's API as the page does (WEB-172e, WEB-172f):
  the upload in the page's pieces, the board's check naming the image's
  version, the installation (PLT-115), the board answering with that
  version and the log line `Firmware <version> installed` (PLT-116). CI
  runs it on both chips after the card mode suite.
- TST-14: Performance gate. The smoke suite measures, with the host's
  O_DIRECT reads and writes, the RAM disk at ID 3 with 512-byte, 4 KiB
  and 256 KiB requests (the 512-byte requests measure the firmware's
  time per command, the 256 KiB ones the bus) and the SD card image at
  ID 4 with 256 KiB requests, and its access time: the median time of
  single 512-byte and 4 KiB reads and writes at random positions
  (`hil/cardbench.py`). It writes them to `perf.json` in its output.
  `hil/perf.py` compares them with the limits of the board in
  `hil/perf-baseline.json`: a throughput below its floor or an access
  time above its ceiling fails the smoke suite and so the CI run. The floors lie below the values measured on
  the rig by the run-to-run spread; a change that makes the firmware
  faster raises them in the same commit, so the gain is kept. The
  throughput targets of PLT-160 are floors as well.
  Rationale: the RP2350 runs its bus code from RAM and its cold code
  from flash (`memory/rp2350.x`), at the cost of main stack; the gate
  shows what that buys and keeps it. A build with
  `SPORK_CODE_IN_FLASH=1` runs all code from the flash for the
  comparison (`docs/testing/hil-runner.md`, "Performance").
- TST-15: Comparison with the reference firmware. `hil/refbench.sh`
  measures this firmware and BlueSCSI (its release UF2) one after the
  other on the same rig board, with the same SD card image at ID 4, the
  same host and the same method (`hil/cardbench.py`: throughput with
  512-byte to 256 KiB requests, access time with single requests at
  random positions), and writes the table of both. It runs on the Pico
  and the Pico 2 for every release; the manual's performance table
  (`docs/manual/src/introduction.md`) shows the result with both
  firmwares on both boards, with the versions and the date.
  Rationale: the users compare with the firmware they would otherwise
  run; measured on one rig with one method, the numbers compare.
- TST-16: SD card survey. `tools/sdcard-survey.py` measures a card in a
  computer's card reader (macOS or Linux) with the system cache
  bypassed: sequential write and read with the data compared, and the
  median and 95th percentile of 512-byte and 4 KiB reads and writes at
  random positions. It touches only its own test file. The cards that
  rank best go into the rig for the measurements of TST-14 and TST-15
  (`docs/testing/sd-card-survey.md`).
  Rationale: the card sets the pace of single requests; firmware
  changes are judged on cards whose own access time does not hide them.
