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
  interface and shall stay disabled. Features that need the RP2350 (WEB-1)
  are absent from RP2040 builds.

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

## Configuration file (SCF-)

The firmware has its own configuration file, `spork.toml`. `bluescsi.ini`
(CFG-) is read only when `spork.toml` is absent, and the firmware never
writes it.

### File and import

- SCF-1: The configuration file is `spork.toml` in the SD root. Its format
  is TOML (v1.0) without date and time values (OQ-CFG-1).
- SCF-2: Source selection at every (re)initialization (CFG-007):
  - `spork.toml` present: it is the only configuration. If `bluescsi.ini`
    exists too, the log says `bluescsi.ini ignored, spork.toml is used`.
  - Only `bluescsi.ini` present: the firmware reads it by the CFG- rules and
    converts it in RAM by SCF-30, and the log says so. Nothing is written to
    the card.
  - Neither present: built-in defaults (CFG-002 log line).
- SCF-3: The firmware never creates, changes or deletes `bluescsi.ini` or
  `bluescsi_timings.ini`.
- SCF-4: Conversion to a file happens only on request: the web interface
  and the console command `c` write `spork.toml` converted from
  `bluescsi.ini` (SCF-30), with each converted key's original line as a
  comment above it. An existing `spork.toml` is never overwritten by a
  conversion.
- SCF-5: Files up to 16 KiB shall be supported. Lines end in LF or CRLF; a
  UTF-8 byte-order mark is ignored.

### Structure

- SCF-10: Keys are lower case with `-` between words (`selection-delay`).
  An unknown key, table or value is reported in the log and the web
  interface with the line number and the closest known name, and is
  otherwise ignored; the rest of the file still applies.
- SCF-11: Tables:

| Table | Content | CFG- equivalent |
|---|---|---|
| `[system]` | System preset, host quirks, bus settings, delays, logging, LED, USB, image directories | `[SCSI]` global keys |
| `[defaults]` | Device keys that apply to every ID | device keys in `[SCSI]` |
| `[device.<id>]` | One SCSI ID, `<id>` decimal 0–15 | `[SCSIn]` |
| `[device.<id>.lun.<n>]` | One LUN of that ID | LUN digit in image names |
| `[wifi]` | Network, passphrase, security, MAC address | `WiFi*` keys |
| `[web]` | Host name, password, USB link address, static WiFi address (WEB-) | – |
| `[initiator]` | Initiator mode | `Initiator*` keys |
| `[timing]` | Custom speed grade | `bluescsi_timings.ini` |

- SCF-12: Value types:
  - Enumerations are names, not numbers: `type = "cdrom"`,
    `system = "mac-plus"`. Names are matched case-insensitively.
  - Durations are an integer in the key's base unit or a string with a
    unit: `"400us"`, `"1ms"`, `"2s"`. `"auto"` where the CFG- key had an
    automatic value.
  - Sizes are an integer in bytes or a string with `K`, `M`, `G` (powers of
    1024): `"650M"`.
  - Sync rates are MB/s or the names `"async"`, `"fast-5"`, `"fast-10"`,
    `"fast-20"`.
  - Bit masks of the CFG- format become arrays of names or numbers
    (`eject-buttons = [1, 2]`, `debug-ids = [0, 3]`).
- SCF-13: Images for an ID: `image = "path"` for one image, `images = [...]`
  for an ordered list (CFG-095), `image-dir = "path"` for a directory
  (CFG-090). Image discovery by file name (CFG-060 to CFG-081) stays on
  and fills IDs without a `[device.<id>]` image; `[system] scan = false`
  turns it off.
- SCF-14: Precedence follows CFG-010 with `[system]` for `[SCSI]`,
  `[defaults]` for the device defaults and `[device.<id>]` for `[SCSIn]`.

### Host quirks

- SCF-20: A quirk is one named host-compatibility behavior. Each quirk
  requirement in TGT-, DSK-, CDR- and TAP- has a stable name; the profiles
  of CFG-130 are named sets of quirks:

| Profile | Quirks |
|---|---|
| `apple` | `apple-identity` (TGT-114), `apple-mode-page` (TGT-115), `apple-cd-audio` (TGT-116), `apple-image-check` (CFG-131) |
| `omti` | `omti-status-id` (TGT-117), `omti-link` (TGT-118), `omti-sense` (TGT-119) |
| `xebec` | `xebec-selection` (TGT-120), `xebec-status` (TGT-121), `xebec-sense` (TGT-122) |
| `vms` | `inquiry-254` (TGT-123) |
| `x68000` | `x68000-tur` (TGT-124) |
| `ewsd` | `ewsd-status-delay` (TGT-125), `ewsd-unit-attention` (TGT-126), `sense-22` (TGT-127) |
| `pc-9801-55` | `pc98-mode-pages` (TGT-128), `pc98-block-count` (TGT-129), `pc98-format-page` (TGT-130) |
| `as400` | `as400` (TGT- Section 16) |

- SCF-21: `quirks` is an array of profile and quirk names. A name
  prefixed with `-` removes that quirk or profile:
  `quirks = ["apple", "-apple-cd-audio"]`.
- SCF-22: Scope: `[system] quirks` applies to every device;
  `[device.<id>] quirks` adds to or removes from it for that ID. Quirks
  that act on the bus (`xebec-selection`, `ewsd-status-delay`) are
  accepted only in `[system]`; in a device table they are reported and
  ignored.
- SCF-23: Quirks that answer the same question differently (status byte
  format: `omti-status-id`, `xebec-status`; sense format: `omti-sense`,
  `xebec-sense`, `sense-22`) cannot be combined in one scope; the later
  name in the array wins and the conflict is reported.
- SCF-24: Without a `quirks` key the system preset decides, as in CFG-040;
  without a preset the set is `["apple"]` (TGT-113).
- SCF-25: The effective quirk set per ID is logged at startup (CFG-008)
  and shown in the web interface.

### Conversion from bluescsi.ini

- SCF-30: Every CFG- key has a `spork.toml` equivalent. Conversion rules:
  - `[SCSI]` global keys go to `[system]` (or `[wifi]`, `[initiator]` for
    their prefixes), device keys in `[SCSI]` to `[defaults]`, `[SCSIn]` to
    `[device.<n>]`, `bluescsi_timings.ini` to `[timing]`.
  - Key names: CamelCase becomes kebab-case (`SelectionDelay` →
    `selection-delay`); prefixes that the table names already carry are
    dropped (`WiFiSSID` → `[wifi] ssid`, `InitiatorMaxRetry` →
    `[initiator] max-retry`).
  - Numeric enumerations become names (`Type = 2` → `type = "cdrom"`,
    `Quirks = 64` → `quirks = ["pc-9801-55"]`); bit masks become arrays;
    the 255 and 0 "automatic" values become `"auto"`; `IMG0`…`IMG9` become
    `images`.
  - The full mapping is a table in the configuration documentation and is
    checked by a test that converts every CFG- key.
- SCF-31: Conversion preserves meaning: the converted configuration
  produces the same effective settings per ID as `bluescsi.ini` (tested
  per key and on sample files).

### Parser

- SCF-40: The parser is `no_std` without an allocator, in `spork-config`,
  and reports errors with line and column.
- SCF-41: The parser supports format-preserving edits: changing, adding or
  removing a key keeps comments, blank lines, key order and the formatting
  of untouched lines. The web interface edits through it (WEB-12).

## Web interface (WEB-)

One web application configures and manages the device. The device serves it
over two links, a USB network link and WiFi, so it works in every browser
without software installed on the computer.

### Scope

- WEB-1: The web interface and the USB network link are RP2350 features
  (Pico 2, Pico 2 W, the new board, Ultra). RP2040 builds keep the USB
  console and USB mass storage and have no web interface.
- WEB-2: The web interface shall offer status, configuration editing, image
  file management (list, upload, download, delete, create blank), log view,
  trace control and download, initiator job control, and firmware update.
- WEB-3: Web access to the SD card shall never delay SCSI commands
  (see core-allocation note). The HTTP server runs on core 1.

### Application

- WEB-10: The application is a single self-contained HTML file with no
  external references. Gzipped, it shall fit in 256 KiB of flash. The
  firmware embeds it and serves it on every link.
- WEB-11: The application talks to the firmware through a JSON API over
  HTTP. The API is the same on every link and is documented with the
  firmware.
- WEB-12: Configuration editing works on `spork.toml` in place through the
  format-preserving editor of SCF-41: comments, key order, blank lines and
  unknown keys survive an edit. With only `bluescsi.ini` on the card, the
  application shows the converted configuration read-only and offers the
  conversion of SCF-4 before the first edit.
- WEB-13: The editor shows each SCSI ID with its effective settings and
  where each value comes from (configuration table, image file name,
  preset, default), and validates input with the parser and validator of
  `spork-config`, compiled to WebAssembly, so the editor and the firmware
  accept the same files.
- WEB-14: A saved configuration takes effect the same way as a change made
  over USB mass storage (CFG- reload rules); the application states which
  changes need a reboot or a bus reset and offers to do it.
- WEB-15: The application works in current Firefox, Chrome, Edge and
  Safari, on desktop and mobile.
- WEB-16: The HTTP server accepts more connections at once than a browser
  opens to one host (at least eight), and closes a connection that has not
  sent a complete request header within 3 s or makes no progress for 10 s.
  Browsers open connections ahead of time and leave some idle; the network
  stack has no listen backlog, so each idle connection holds a listening
  socket, and with every socket held the port refuses connections.

### USB network link

- WEB-20: On RP2350 boards the USB device shall add a CDC-NCM network
  interface to the composite device of PLT-100, beside the CDC ACM console.
  The interface needs no driver installation on macOS, Linux and
  Windows 10/11 (measured on macOS and Windows 11,
  `docs/research/usb-network-spike.md`).
- WEB-21: USB mass-storage mode (PLT-103) and the USB network link are
  exclusive: in card-reader mode the computer owns the card's file system
  and the network interface is absent.
- WEB-22: The device runs a DHCP server on the link. It hands the computer
  one address and announces no router and no DNS server, so the computer's
  other connections keep their routes and name resolution.
- WEB-23: The device address on the link is fixed: by default `10.83.0.1`
  with the computer at `10.83.0.2` (/24), configurable with
  `[web] usb-address`. The fixed address is the documented fallback for
  finding the device.
- WEB-24: The USB link needs no password: whoever can plug in the cable
  has the SD card in reach.

### WiFi link

- WEB-30: In station mode (`[wifi] ssid` set) the device obtains its address by
  DHCP and sends its host name with the request (DHCP option 12), so routers
  list it by name. `[web] wifi-address`, `wifi-netmask` and `wifi-gateway` set a
  static address instead.
- WEB-31: Access-point mode for first-time setup: with no `[wifi] ssid`
  configured, and on request from the console or the application, the
  device opens its own network named `spork-XXXX` (XXXX from WEB-41) with
  the device at `10.84.0.1`. Its DNS server answers every name with the
  device address, so the operating system's captive-portal check opens the
  application.
- WEB-32: Over WiFi the server is off unless `[web] password` is set; every
  request then needs it. Access-point mode for first-time setup follows
  OQ-WEB-3.
- WEB-33: Losing the configured network does not switch the device into
  access-point mode; it keeps retrying the configured network.

### Finding the device

- WEB-40: The device answers multicast DNS on both links as `<host>.local`,
  `<host>` from `[web] hostname`, default `spork`, and advertises the web server
  by DNS-SD as `_http._tcp`.
- WEB-41: It also answers to a unique name `spork-XXXX.local`, XXXX the last
  four hex digits of the board's unique ID, so several devices on one
  network can be told apart. The unique name is printed on the status page.
- WEB-42: Each time an address is assigned or changes, the device shall
  report the URLs it is reachable at (name and numeric address per link) in
  the log, on the USB console and on the front panel display. Every URL the
  device, its documentation and its files show is written with `http://`:
  browsers upgrade a bare name typed into the address bar to HTTPS, and
  the device serves HTTP only (OQ-WEB-7).
- WEB-43: The console command `i` prints the network status and URLs
  (extends PLT-102).
- WEB-44: The device has an IPv6 link-local address on each link (modified
  EUI-64 from its MAC address) and answers mDNS AAAA queries with it, so
  that hosts resolving `.local` names for both address families get both
  answers at once. Without an AAAA answer, macOS waits 5 s per lookup.
- WEB-45: Launch drive: beside the network interface, the USB device shows
  a small read-only mass-storage volume labelled `SPORK`, generated by the
  firmware and independent of the SD card. It holds `OPEN-SPORK.html`,
  which opens the web interface at the device's `http://` address (WEB-42),
  and a `README.TXT` with the URLs. Opening the file in any browser leads
  to the application without typing a name. The volume is absent in USB
  mass-storage mode (WEB-21).

### Configuration keys

Keys of the `[web]` table (SCF-11):

| Key | Type | Default | Meaning |
|---|---|---|---|
| `hostname` | string ≤ 32, letters, digits, `-` | `"spork"` | mDNS and DHCP host name (WEB-30, WEB-40) |
| `usb-address` | IPv4 address | `"10.83.0.1"` | Device address on the USB link; the computer gets the next address in the /24 (WEB-23) |
| `password` | string ≤ 64 | empty | Password for the web interface over WiFi; empty turns the WiFi server off (WEB-32) |
| `wifi-address`, `wifi-netmask`, `wifi-gateway` | IPv4 address | empty | Static WiFi address; all three or none (WEB-30) |

### Card reader fallback

- WEB-50: The firmware writes the application to the SD card root as
  `spork-config.html` when the file is missing or older than the firmware's
  copy, so a card always carries a matching application.
- WEB-51: Opened from the card in a card reader, without a device, the
  application reads the card through the browser's folder picker, offers
  the same editor, and saves by downloading the new `spork.toml` for the
  user to copy to the card. In browsers with the File System Access API it
  writes the file on the card directly. Both write `spork.toml` only
  (SCF-3).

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
