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
  (CFG-090), `image = "RAM:"` for the RAM disk (WEB-150). Image discovery by file name (CFG-060 to CFG-081) stays on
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
  Status, configuration and the image functions the configuration needs
  (list, pick, create blank) are WEB-60 to WEB-164; the rest is later work
  (WEB-170 to WEB-173).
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
  preset, default; WEB-102), and validates input with the parser and
  validator of `spork-config` running in the firmware (WEB-101), so the
  editor and the firmware accept the same files. The card-reader fallback
  (WEB-51) validates as OQ-WEB-11 decides.
- WEB-14: A saved configuration takes effect the same way as a change made
  over USB mass storage (CFG- reload rules), limited to the targets it
  changes (WEB-132); the application states which changes need a
  renegotiation or a restart and offers the restart (WEB-131, WEB-134).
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

### Design constraints

The application runs in the browser; the firmware stays small. On the
RP2350 the web server has four HTTP workers (WEB-16 asks for eight), every
response closes its connection, core 0 serves requests that need the card
or the parser between SCSI commands on its idle stack with one 16 KiB
mailbox, and the main stack has about 16 KiB of headroom. Hence:

- WEB-55: The page renders every view in JavaScript from JSON the firmware
  serves: the status snapshot, the configuration schema (WEB-100) and the
  configuration model (WEB-102). Labels, help texts and layout live in the
  page and the schema, both served gzipped from flash, so the firmware's
  RAM use per request does not grow with the form.
- WEB-56: The firmware parses, edits and validates `spork.toml` with
  `spork-config` (SCF-40, SCF-41) and is the only parser the device-served
  page uses. Each response that needs the parser or the card is built on
  core 0 within the 16 KiB mailbox; the model is served one scope at a
  time (WEB-102) when the whole does not fit.

### Layout and connection

- WEB-60: The page is, top to bottom: a header line (product name, the
  unique name of WEB-41, firmware version, connection state), the tab bar
  (Status, Log, Configuration), and the selected tab's content. The tab bar
  sits directly above the content, spans its width and stays visible while
  the content scrolls.
- WEB-61: The selected tab is kept in the URL fragment (`#status`, `#log`,
  `#config`); reloading the page or opening a bookmark shows that tab.
- WEB-62: Connection state in the header: `connected`, `reconnecting…`
  after a failed request, `restarting…` after a restart (WEB-134). While
  not connected the content stays visible, dimmed, with the time of the
  last update, and unsaved configuration edits are kept. The page retries
  every 2 s; on reconnecting it reloads the status, and when the boot
  identifier (WEB-71) changed it says that the device restarted.
- WEB-63: At a width of 360 px the page needs no horizontal scrolling;
  tables become one block per row.

### Live updates

- WEB-70: The firmware keeps a state generation number and increments it on
  every change the page shows, except activity counters (WEB-84) and log
  lines: card removed or inserted, configuration file written, apply or
  reload, a target added, removed or changed, medium ejected or inserted,
  image creation progress (WEB-163), restart pending.
- WEB-71: `GET /api/events?gen=N&log=P` waits for a change: it answers at
  once when the generation differs from N or the RAM log end is past P;
  otherwise it answers when either changes, or after 20 s. The answer
  holds the generation, the log end and a boot identifier that differs on
  every power-up or restart. The page keeps one such request open while it
  is shown and loads what changed after each answer.
- WEB-72: The page shows a change within 1 s of the firmware recording it
  on core 0. The wait is answered from core 1 and does not wait for the
  SCSI bus to be free.
- WEB-73: At most half of the HTTP workers hold a waiting event request. A
  request beyond that is answered at once with `busy`; that page then
  polls `GET /api/status` every 2 s.
- WEB-74: Card removal and insertion are recorded when the firmware notices
  them, at the slot check of PLT-058 (OQ-WEB-9), and on boards with a
  card-detect switch (HW-31) within 100 ms of the switch changing.
- WEB-75: Without a card:
  - Status replaces the card panel with "No SD card" and lists what the
    board still answers (WEB-81), or says "The board answers no SCSI ID
    until a card is inserted".
  - Configuration says "No SD card: the configuration is stored on the
    card", keeps unsaved edits, and disables Save and Apply.
  - The image picker (WEB-161) is empty; the log tab shows the RAM log and
    says that `log.txt` needs a card.
  - On insertion the page reloads status, configuration and images by
    itself; unsaved edits are checked against the inserted card's file as
    in WEB-116.
- WEB-76: The activity counters refresh every 2 s while the Status tab is
  shown and the browser shows the page; a hidden page keeps only the event
  request (WEB-71) open.

### Status view

- WEB-80: The panel "This board" states the board's role on the SCSI bus
  and what it answers, in sentences:
  - target mode: "Emulates SCSI devices. Answers SCSI IDs 1, 3 and 4.";
  - initiator mode: "Acts as SCSI host (initiator) at ID 7." with the
    initiator job's state;
  - the initiator IDs seen selecting since power-up: "Hosts seen on the
    bus: ID 7.";
  - bus resets since power-up, the configuration source (`spork.toml`,
    `bluescsi.ini` converted in RAM, built-in defaults) and the number of
    configuration messages of the last load (SCF-10) with a link to the
    Configuration tab.
- WEB-81: The table "Devices on the SCSI bus" has one row per SCSI ID the
  board answers, in ascending ID order. Columns:
  - ID;
  - Device: the emulated device in words (hard disk, removable disk,
    CD-ROM drive, tape drive, magneto-optical drive, floppy drive,
    Zip 100, network adapter, printer);
  - Reports as: vendor, product and revision as INQUIRY returns them to
    the host, inner runs of spaces kept, trailing spaces dropped;
  - Medium (WEB-82);
  - Capacity: in binary units and as "N blocks of B bytes"; for tapes the
    image size and the capacity limit (TAP-96);
  - Transfer (WEB-83);
  - Activity (WEB-84).
- WEB-82: The Medium column names the image by its path on the card, the
  directory part dimmed, and states special cases in words:
  - RAW fallback (CFG-110): "Whole SD card (no image files found)";
  - `RAW:` range: "SD card sectors A to B";
  - RAM disk (WEB-150): "RAM disk, contents lost at power-off";
  - image list or image directory: the current file and "2 of 3";
  - removable device without medium: "No medium (ejected)";
  - a read-only image file: a "read-only" tag.
  A second line says where the image came from: "configured in
  spork.toml", "found by its file name", "from bluescsi.ini".
- WEB-83: Transfer is shown per initiator that has negotiated with the
  target: "asynchronous", or "synchronous, 10.0 MB/s" with period in ns
  and offset as detail, and "wide" for 16-bit transfers; before any
  negotiation "asynchronous (not negotiated)". Agreements are per
  initiator by OQ-WEB-10.
- WEB-84: Activity per target: the last command by name (`READ(10)`) and
  its age ("3 s ago"), the number of commands, bytes read and written, and
  CHECK CONDITION replies since power-up. Core 0 keeps these as counters
  per target, updated once per command, and publishes them with the status
  snapshot.
- WEB-85: Below the table one line lists the IDs the board does not
  answer, with the host IDs of WEB-80 marked: "Not used: 0, 2, 5, 6
  (7: host)".
- WEB-86: Diagnostic details (chip and clock, free stack of both cores,
  slot check counters, request counters, link addresses) sit in a
  collapsed "Details" section of the Status tab.

### Configuration: schema and model

- WEB-100: The Configuration tab is a form generated by the page from the
  configuration schema, `GET /api/config/schema`. The schema is generated
  at build time from the key tables of `spork-config`; a test checks that
  the schema, the parser and `docs/configuration.md` list the same tables
  and keys. Per key it holds: tables it is allowed in, name, label,
  one-line help, value type, unit, enumeration names, range or length,
  character set, built-in default, the device types it applies to, its
  apply class (WEB-131) and whether it is an advanced setting. Gzipped, it
  is at most 8 KiB.
- WEB-101: Every view of the Configuration tab works on one working copy
  of `spork.toml` held by the page. The firmware applies edits to it,
  checks it and computes its model (WEB-115, WEB-126); the page renders.
- WEB-102: The model of a working copy, per scope (`[system]`,
  `[defaults]`, each SCSI ID, `[wifi]`, `[web]`, `[initiator]`,
  `[timing]`): for each key the configured value and its line, the
  effective value, and the effective value's source: built-in default,
  system preset (named), device preset (named), `[system]`, `[defaults]`,
  `[device.<id>]`, image file name, image content (VHD footer, cue sheet),
  or a `bluescsi.ini` line. Sources from image names and contents refer to
  the files on the card at the time of the request.

### Configuration: form

- WEB-103: Sections of the form, in this order: Devices, Defaults for all
  devices, System, Quirks, Network (`[wifi]`, `[web]`), Initiator, Timing.
  Timing and the advanced keys of every section are collapsed by default.
- WEB-104: Devices holds one panel per SCSI ID from 0 to the board's
  highest ID. The panel's header shows the ID and its state: not used,
  configured, found by file name, RAM disk, RAW fallback. Its fields:
  - image source: none, one image (`image`), an ordered list (`images`),
    an image directory (`image-dir`), the RAM disk with its size
    (WEB-150), an SD card range (`RAW:` with start and end sector); an
    image found by its file name is shown read-only with an action that
    writes it as `image`;
  - device type and device preset, the preset list filtered by type;
  - identity: vendor (8 characters), product (16), revision (4), serial;
  - block size, `max-sync-speed`, quirks (WEB-110);
  - the keys of the effective device type only: eject and reinsert keys
    for removable media, audio keys for CD-ROM, capacity, early warning,
    density and volume keys for tape, geometry for disks;
  - all other device keys under "Advanced".
- WEB-105: "Defaults for all devices" has the fields of a device panel
  without the image source and writes `[defaults]`.
- WEB-106: System holds the `[system]` keys grouped as: system preset; bus
  (parity, SCSI-2, unit attention, selection latch, selection and phase
  delays, sync speed, bus width, LUN mapping); image discovery (`scan`,
  `dirs`); logging (`debug`, `debug-ids`); LED; USB mass storage; speed
  grade; Toolbox; ROM drive.
- WEB-107: Each field shows the effective value. A value set in the scope
  is shown as set, with an action that removes the key; an inherited
  value is shown as a placeholder with its source ("from preset
  mac-plus", "built-in default", "from the file name"). A value converted
  from `bluescsi.ini` shows the original line.
- WEB-108: The header of each device panel shows the effective device as
  the Status tab would after an apply (type, identity, image), marked
  "after apply" while the working copy differs from the loaded
  configuration.
- WEB-110: Quirks:
  - In `[system]` the profiles of SCF-20 are groups of checkboxes, one per
    quirk. Ticking a profile writes the profile name; unticking one quirk
    of a profile writes `-quirk`. Status-format and sense-format quirks
    are one choice each (SCF-23).
  - In `[defaults]` and each device the quirks are three-state: inherited,
    added, removed. Bus quirks (SCF-22) are shown disabled with the reason.
  - Each device panel shows its effective quirk set (SCF-25).
  - The page writes the shortest `quirks` array that gives the chosen set.
- WEB-111: Passwords (`[wifi] password`, `[web] password`) are password
  fields with a show button.
- WEB-112: Unknown tables and keys in the file (SCF-10) are listed in
  their scope with line number and the closest known name, with actions
  to rename to that name or remove; otherwise they are kept.

### Configuration: editing and text view

- WEB-115: Form edits are key-level operations (set a key, remove a key,
  remove a table) that the firmware applies to the working copy through
  the format-preserving editor (SCF-41). Lines the operations do not touch
  stay byte for byte. Placement and form:
  - a new key goes after the last key of its table;
  - a new `[device.<id>]` table goes before the first device table with a
    higher ID, else after the last device table, else at the end;
  - removing a key removes the comment lines directly above it (no blank
    line between) and its end-of-line comment;
  - removing the last key of a table without comments removes the table
    header;
  - values are written as strings in quotes, names in lower case, sizes
    and durations as strings with the unit the user chose.
- WEB-116: Every read and write of `spork.toml` carries the file's
  revision (CRC-32 of its content). A write against another revision is
  refused; the page then offers to load the file from the card and apply
  its pending operations again, listing the ones that do not apply to it.
- WEB-117: The tab bar shows the number of unsaved changes on the
  Configuration tab. Switching tabs keeps them; leaving the page with
  unsaved changes asks first; Discard returns to the file on the card.
- WEB-120: The text view ("Edit as text") shows the working copy as
  `spork.toml` text. Form and text view edit the same working copy:
  switching to text shows the form's edits; switching back parses the
  text and the form shows what parsed, with the messages of WEB-127.
- WEB-121: The text view lists the messages of the working copy with line
  and column; selecting one moves the cursor to its line, and lines with
  messages are marked.

### Configuration: validation

- WEB-125: The page checks each input against the schema as it is typed:
  type, range, length, character set, enumeration names.
- WEB-126: The firmware checks the working copy after each change (at most
  every 400 ms while typing) and before every save. The check reports all
  parser messages (SCF-10, SCF-40) and these conditions across keys:
  conflicting status or sense quirks (SCF-23); bus quirks in a device
  table (SCF-22); an image path, image list entry or image directory that
  is missing on the card; one image file at two IDs; more than one RAM
  disk (WEB-150); a block size outside the supported range or one that
  does not divide the image size; in initiator mode, a device at the
  initiator ID; an incomplete static WiFi address (WEB-30). Each message
  has a severity (error: the firmware ignores the value; warning: the
  value is used, with the stated effect), its scope, key and line.
- WEB-127: A message appears next to its field. Messages without a field
  (syntax errors in hand-written text) appear at the top of the tab with
  their line and a link to that line in the text view.
- WEB-128: The form saves only without errors. The text view saves with
  errors after a confirmation that lists them and says the firmware
  ignores those lines.
- WEB-129: While the bus is idle, check results appear within 1 s. While
  SCSI commands run, the page shows "checking…" and input stays enabled
  (WEB-3).

### Configuration: saving and applying

- WEB-130: Actions: Save, Save and apply, Discard. Saving writes
  `spork.new`, removes `spork.toml` and renames `spork.new` to
  `spork.toml`, so a power loss or card removal leaves the old or the new
  content. At (re)initialization a `spork.new` without a `spork.toml` is
  renamed first; a `spork.new` beside a `spork.toml` is removed.
- WEB-131: Each key has an apply class in the schema:
  - applies on apply: images, device type, identity, quirks, block size,
    delays, parity, unit attention, logging, LED and the other keys read
    when targets are set up;
  - applies at the next negotiation: `max-sync-speed`, `max-bus-width`;
    the host renegotiates after its next bus reset;
  - needs a restart: `speed-grade`, `phy-mode`, `init-pre-delay`,
    `init-post-delay`, `[timing]`, `[initiator]`, the USB mass-storage
    keys (PLT-103), `[web]`, `[wifi]`.
  Before saving the page lists the changed keys grouped by class; after
  saving it says per class what happened: "applied", "takes effect when
  the host negotiates again, usually after its next bus reset", "restart
  needed" with a Restart button.
- WEB-132: Apply runs while the bus is free and reloads only targets whose
  effective settings or image changed; the other targets keep their open
  image, sense data and transfer agreements. A target whose identity,
  type or capacity changed comes back with a power-on unit attention; a
  removable device whose image changed reports a medium change. A changed
  `[system]` or `[defaults]` key reloads every target it affects. Targets
  are added and removed to match.
- WEB-133: For changes to device type, identity, capacity or block size the
  page notes: "The host reads this at start-up; it may need a rescan or a
  reboot to see the change."
- WEB-134: `POST /api/restart` restarts the device once the bus is free.
  The page shows `restarting…` and reconnects by itself (WEB-62); on the
  USB link the computer sees the device enumerate again.

### Configuration: source files

- WEB-140: With only `bluescsi.ini` on the card, the form shows the
  configuration converted in RAM (SCF-2), read-only, under the note "This
  configuration comes from bluescsi.ini. Convert it to spork.toml to edit
  it." The Convert action writes `spork.toml` by SCF-4; the form then
  becomes editable and the active source is `spork.toml`. The effective
  settings are unchanged (SCF-31), so nothing is reloaded. Fields show the
  `bluescsi.ini` line they came from; the text view shows `bluescsi.ini`
  read-only.
- WEB-141: With both files on the card, the tab notes "bluescsi.ini is on
  the card and is ignored" (SCF-2) with an action that shows it.
- WEB-142: With neither file, the form shows the built-in defaults; the
  first save creates `spork.toml` beginning with a comment naming the file
  and the firmware version that wrote it.
- WEB-143: The application never writes or removes `bluescsi.ini` (SCF-3).

### RAM disk

- WEB-150: The RAM disk is an image source of one SCSI ID:
  `image = "RAM:"` or `image = "RAM:<size>"` in `[device.<id>]`
  (OQ-WEB-8).
  - Without such a key there is no RAM disk; the built-in defaults have
    none.
  - Size: by default and at most the board's RAM disk buffer (128 KiB on
    the RP2350, 64 KiB on the RP2040), a multiple of the block size;
    larger values are reported and the maximum is used.
  - Device type fixed or removable; other types are reported and fixed is
    used. Device keys (identity, block size, quirks) apply as for any
    image.
  - At most one RAM disk; a second `RAM:` is reported and ignored.
  - The contents start as zeros at power-up and are kept across card
    removal, insertion and apply as long as its ID, size and block size
    stay; the RAM disk keeps answering while the card is out.
  - It is not an image for the RAW fallback (CFG-110).
  - The key works on the RP2040 and the RP2350; in the form it is the
    image source "RAM disk" with its size (WEB-104), on the Status tab the
    medium "RAM disk, contents lost at power-off" (WEB-82).

### Images

- WEB-160: `GET /api/images` lists the image candidates: files in the card
  root, the scan directories (`[system] dirs`) and configured image
  directories, with path, size, read-only attribute, the device type, ID
  and block size their names imply (CFG-060 to CFG-081), and the ID that
  uses each one now. Configuration, log and `.ori` files, hidden and
  system files are left out. Listing runs on core 0 in pieces between
  SCSI commands and is paged at 128 entries per response.
- WEB-161: The image picker of a device panel lists the files that fit the
  device type, with a "show all" switch, their size, and a mark on files
  another ID uses. Picking writes `image`; the list picker writes
  `images` in the chosen order; the directory picker writes `image-dir`.
  It shows the card's free space.
- WEB-162: A device panel notes when a file name on the card assigns an
  image to its ID by discovery ("HD3_512.hda is used for ID 3 by its
  name") and when a picked file's name implies another ID, type or block
  size.
- WEB-163: Create blank image, from the picker: file name and size with
  unit. The firmware creates the file by CFG-100 and CFG-101 rules (zero
  filled, contiguous where possible, refused when the file exists, the
  name has 5 characters or fewer, or the card lacks the space), writing
  between SCSI commands in pieces of at most 5 ms of card time (WEB-3).
  Progress reaches the page through WEB-70; Cancel stops the creation and
  removes the partial file. The new file is offered for the panel's ID.

### Later

These are planned after the configuration UI and are not part of it:

- WEB-170 (later): Upload of images and other files.
- WEB-171 (later): Download, rename and removal of files on the card.
- WEB-172 (later): Firmware update over the web interface.
- WEB-173 (later): Trace control and download (TRC-), initiator job
  control (INI-).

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
