# scsi-spork

Rust firmware for RP2040 and RP2350 SCSI boards. It emulates SCSI hard
disks, tape drives and CD-ROM drives from image files on an SD card, and
you manage it from a web browser over WiFi or USB. The first supported
board is the BlueSCSI v2 Desktop 50-pin board with a Pico, Pico W, Pico 2
or Pico 2 W; existing BlueSCSI SD cards work as they are.

Firmware: MIT license. Hardware designs: CERN-OHL-S v2.

**[User manual](https://scsi-spork.netzhansa.com/)**: getting started,
the web interface, the devices, initiator mode, the USB device and every
configuration key (also in the repository: [docs/manual](docs/manual/src/SUMMARY.md)).

![Status view](docs/manual/src/images/web-status.png)

## Features

### Devices

- **Hard disks** from image files (`.hda`, `.img`, `.vhd` and the other
  usual names), with the image-name conventions of BlueSCSI cards: the SCSI
  ID, LUN and block size come from the file name, so a card made for
  BlueSCSI works unchanged. Removable disks, floppies and MO drives are
  served as disks.
- **Tape drives** from SIMH TAP and TPC tape images, raw single files or
  folders of tape files, with blank tapes that grow as the host writes.
  Filemarks, spacing in both directions, LOCATE and READ POSITION, ERASE,
  block limits, buffered mode and density in MODE SELECT. A Tandberg TDC
  3820 personality includes its COPY command. Tested with Linux `st` and
  `mt` on the rig.
- **CD-ROM drives** from `.iso`, `.bin`/`.cue` pairs and multi-track cue
  sheets with audio tracks, READ CD, TOC formats with the Apple variants,
  tray and eject, and image lists that change the disc on eject.
- **SASI controller personalities** (Xebec S1410/S1420, OMTI 5000, DTC 510,
  SA1400, WD1002-SHD, ACB-4000) with their own command sets and sense
  layouts.
- **RAM disk**, **SD card passthrough** (the whole card as one disk) and a
  **ROM drive** in the board's flash.
- **Synchronous transfers** at up to 20 MB/s (Fast-20), checked on every
  push with data-integrity runs on the test rig (Fast-20 with the Pico 2,
  Fast-10 with the Pico). The transfer settings
  negotiated with each host survive a restart and a firmware update of the
  board, so a host that negotiates only once at boot keeps working.

### Board

- **Board configuration in flash**: WiFi network, web password, RAM disk
  and passthrough stay with the board, independent of the card, and can be
  exported and imported as a file.
- **USB serial console** with the log and status commands.
- One firmware image per chip family detects the board and the module
  (Pico or Pico W, Pico 2 or Pico 2 W).

### Web interface

A single page served by the board, for desktop and phone browsers:

- **Status**: the devices on the bus, what each host negotiated, the last
  command and transfer counters per device, the SD card, the network.
- **SD card**: an editor for every SCSI ID and the system settings, with
  presets and the effective value of every key; edits change
  `spork.toml` in place and keep its comments and layout. A text view
  edits the file directly.
- **Files**: browse, upload (resumable), download, rename and delete files
  on the card, create blank images, and assign an image to an ID.
- **Board**: settings stored in the board's flash (WiFi network, web
  password, passthrough, RAM disk), with import, export and reset.
- **Log**: the board's log in RAM and `log.txt` on the card.
- Changes made on the card or the bus show up in the page within a
  second.

Over WiFi (Pico W, Pico 2 W) the board joins your network, needs a
password for the web interface, and is found as `spork.local`. Measured
with a Pico W: downloads at 520–560 KB/s, uploads at 715–750 KB/s. On
RP2350 boards the USB port is also a network link to the computer (the
board is `10.83.0.1`), next to a USB serial console.

| | |
|---|---|
| ![SD card editor](docs/manual/src/images/web-card.png) | ![Files on the card](docs/manual/src/images/web-files.png) |
| ![WiFi settings](docs/manual/src/images/web-wifi.png) | ![Log](docs/manual/src/images/web-log.png) |

<img src="docs/manual/src/images/web-phone.png" alt="Status view on a phone" width="300">

### Compared with BlueSCSI

What scsi-spork adds on top of what a BlueSCSI card already does:

- **Web interface** to see the bus, edit the configuration and manage the
  images on the card without taking the card out of the machine.
- **`spork.toml`**, a structured configuration file with a table per
  device. `bluescsi.ini` is still read; the web page shows it
  converted and writes a `spork.toml` on request. The firmware never
  changes `bluescsi.ini` itself.
- **Named host quirks.** Every departure from the SCSI standards is a
  named quirk that is off unless a system preset or the configuration
  turns it on, and the log lists the quirks in effect for each ID.
- **SASI controller personalities** for hosts from before SCSI, each
  with the command set and sense layout of the controller it stands in
  for.
- **Tested on hardware on every push**: a rig with a real SCSI host
  adapter runs the disk, data-integrity and WiFi suites against each
  commit, and about a thousand host tests and a web simulator cover the
  protocol code and the page.
- **MIT-licensed firmware in Rust**, written clean-room from the SCSI
  standards and device manuals.

## Installing

Download the UF2 file for your chip from the
[releases page](https://github.com/hanshuebner/scsi-spork/releases):
`-rp2040` for a Pico or Pico W, `-rp2350` for a Pico 2 or Pico 2 W. Hold
BOOTSEL while plugging the Pico into USB and copy the file onto the drive
that appears.

Once a release runs, later ones install from the web interface: Board,
Firmware lists the new versions with their changes (after you agree to
the check) and installs one with a click, or takes a downloaded `.uf2`
or `.bin` file. The manual's
[Getting started](docs/manual/src/getting-started.md) goes through the
rest: the SD card, the bus, WiFi.

## Reporting problems

Problems and questions go to the
[issue tracker on GitHub](https://github.com/hanshuebner/scsi-spork/issues);
opening an issue takes a GitHub account. Pull requests are welcome there
too; [CONTRIBUTING.md](CONTRIBUTING.md) says how they are taken in.

A report that can be acted on holds:

- the firmware version: the web page's status view and the first line of
  `log.txt` show it;
- `log.txt` from the card, and `lastlog.txt` when the problem came before
  a restart: each start renames `log.txt` to `lastlog.txt` (older ones
  move on to `lastlog2.txt` and so on, as does a `log.txt` that reaches
  `[log] file-size`), so copy both
  before restarting the board twice. The web page's file view downloads
  them while the board runs;
- the configuration: `spork.toml` or `bluescsi.ini` from the card, and the
  board settings ("Download the board configuration" on the web page;
  it leaves out the passwords);
- the host: machine, operating system, SCSI controller, the other devices
  on the bus, and the steps that lead to the problem.

**Debug logging** adds every command and the sense data of every error to
the log, which is what most problems need. Turn it on with one of:

- `Debug = Yes` in `bluescsi.ini`;
- `debug = true` in the `[system]` table of `spork.toml`;
- the board setting `debug` on the web page's settings view, or
  `:set system.debug true` on the USB console;
- `d` on the USB console, until the next restart.

With debug on, small transfers take about a quarter longer (4 KiB
commands); large ones are hardly slower. The `MacPlus` preset keeps it
off.

## Documentation

- User manual: [scsi-spork.netzhansa.com](https://scsi-spork.netzhansa.com/),
  sources in [docs/manual](docs/manual/src/SUMMARY.md) (`mdbook build
  docs/manual` renders it; `python3 tools/check-manual-links.py` checks
  its links)
- Configuration: [docs/manual/src/configuration.md](docs/manual/src/configuration.md)
- Specification: [docs/requirements](docs/requirements/README.md)
- Roadmap: [docs/roadmap.md](docs/roadmap.md)
- Hardware notes: [docs/hardware](docs/hardware/)
- Reference manuals: [manuals](manuals/)

## Building

```
cargo test         # host tests of the protocol crates
cargo fw-rp2040    # firmware for RP2040 (Pico, Pico W)
cargo fw-rp2350    # firmware for RP2350 (Pico 2, Pico 2 W)
cargo fw-basic     # firmware for the scsi-spork Basic board (RP2350B)
```

Needs the `thumbv6m-none-eabi` and `thumbv8m.main-none-eabihf` targets
(`rustup target add …`). `cargo run` with a firmware target flashes and runs
through `probe-rs`. `python3 tools/elf2uf2.py CHIP ELF UF2` makes a UF2
file. See [docs/architecture.md](docs/architecture.md).

The screenshots come from the web simulator:
`node crates/spork-websim/browser/screenshots.cjs` (after
`cargo build -p spork-websim` and
`npm ci --prefix crates/spork-websim/browser`). CI takes them afresh on
every push to main and commits the ones that changed.

## Releases

Before tagging, rename `## Unreleased` in `CHANGELOG.md` to
`## <version> (<date>)`, edit its notes and add the summary as
`docs/release-notes.md` describes, and bump the workspace version; the
release fails without the section and its summary, and its text becomes
the release page. The message of the annotated tag names the release:
`scsi-spork <version>`, or `scsi-spork <version>: <title>` to give it a
title. Pushing a tag `v<version>` that matches the
workspace version builds both firmware images and publishes them with
their UF2 files and signed images on the releases pages of both
repositories, and adds the release to the update feed on
updates.netzhansa.com, which the web interface reads
(`ci/release.ts`, PLT-119). The signing and the feed
need the secrets `RELEASE_SIGNING_KEY_1` (the Ed25519 private
key in PEM) and `UPDATES_DEPLOY_KEY`; without them the release has no
signed images and the feed stays as it is.

## Repositories

Development happens at
[code.netzhansa.com](https://code.netzhansa.com/hanshuebner/scsi-spork),
where CI runs, including the tests on real hardware. Every push there
goes on to the [GitHub mirror](https://github.com/hanshuebner/scsi-spork),
which takes issues and pull requests.
