# Architecture

## Workspace

| Crate | Target | Content |
|---|---|---|
| `crates/scsi-core` | `no_std`, host and MCU | Protocol vocabulary: status codes, sense data, CDB decoding, messages, INQUIRY data, mode page framing |
| `crates/scsi-target` | `no_std`, host and MCU | Target engine: phase sequencing above the PHY, message handling, per-initiator sense and unit attention, reservations, diagnostics, the MODE SENSE/SELECT framework, dispatch to logical units; a scripted initiator and random commands for host tests (feature `mock`) |
| `crates/spork-config` | `no_std`, host and MCU | `spork.toml` and `bluescsi.ini` parsing, settings with presets, INQUIRY identity strings, image naming and discovery; the board configuration (BCF-): its keys, effective values and sources, export and import texts, the two-copy flash record with its save algorithm, and format-preserving TOML edits |
| `crates/spork-disk` | `no_std`, host and MCU | Direct-access personality (fixed, removable, floppy, MO, Zip) over the `ImageStore` trait; geometry, VHD footer validation, Mac image check |
| `crates/spork-cdrom` | `no_std`, host and MCU | CD-ROM personality over the `CdFiles` of a disc: cue sheet parsing and track layout, user-data and raw reads, TOC, disc and track information, the CD audio play state, tray and media events, CD mode pages |
| `crates/spork-fs` | `no_std`, host and MCU | FAT12/16/32 and exFAT on a `BlockDevice`: MBR/GPT partitions, directories in on-disk order with long names, files mapped to extents, files that grow, are cut and renamed; the discovery `Fs`, the `ImageStore`s for files and raw sector ranges, tape image files and folder tapes |
| `crates/spork-launch` | `no_std`, host and MCU | Launch drive: the FAT12 volume generated from a snapshot (boot sector, FATs, directory with long names, time stamps), the padding and cutting of file data, and the change cycles and eject of USB-31 to USB-33 |
| `crates/spork-led` | `no_std`, host and MCU | Status LED: blink codes, the eject and network patterns, polarity and off, and the level to drive at a given time from these and the bus activity |
| `crates/spork-log` | `no_std`, host and MCU | Text log: the RAM ring buffer, the line prefix and number formats of PLT-071, the debug switch with its target mask, defmt format strings rendered as text, the hook through which library crates log into the firmware, and the schedule that writes the log to `log.txt` one sector per step |
| `crates/spork-sd` | `no_std`, host and MCU | SD card protocol: CRC7 and the 4-line CRC16, command frames and responses, card registers, initialization and block reads and writes over the `SdBus` trait |
| `crates/spork-tape` | `no_std`, host and MCU | Sequential-access personality: raw tapes (single file or folder of tape files), SIMH TAP and TPC record images, the Tandberg TDC 3820 personality, COPY between the tape and a disk of the same device |
| `crates/spork-pio` | `no_std`, host and MCU | PIO programs of the bus PHYs and the 4-bit SD bus with their state machine settings, and the board pin tables |
| `crates/spork-web` | `no_std`, host and MCU | Web interface without hardware: the status JSON of the targets, media, activity and board configuration, the state generation, and the rules of the waiting event request |
| `crates/spork-fuzz` | host | Seeded random-input testing: PRNG, byte mutators, iteration driver with hang watchdog (`docs/testing/random-input.md`) |
| `crates/pio-sim` | host | Cycle-level PIO simulator; the tests of `spork-pio` run the programs in it against a simulated initiator |
| `firmware` | RP2040 (`thumbv6m-none-eabi`), RP2350 (`thumbv8m.main-none-eabihf`) | Board support, PIO bus PHY, SD card, USB, WiFi, the executors on both cores |

Planned crates, added when their first code lands: further device
personalities, initiator engine, trace format and decoder, a
signal-level bus simulator, and a host CLI for traces and images.

The firmware builds for one board. `rp2040` and `pico2` (RP2350A) build
for the BlueSCSI v2 Desktop with a Pico, Pico W, Pico 2 or Pico 2 W;
`basic` (RP2350B) builds for the scsi-spork Basic board. `firmware/src/board`
holds what differs: the pin tables of `spork-pio`, the SD card's pins and
PWM slice, the LED, the radio's pins and PIO block, the update family.

The target-mode PHY (`phy.rs`) is shared: it runs the board's PIO
programs and leaves the lines around them to `board::<board>::bus`
(`v2_desktop_bus.rs`, `basic_bus.rs`): BSY and the role it switches on
the v2 Desktop, the direction GPIOs of the Basic board, the phase lines,
the data direction, and the SEL and RST sensing.

The Basic board's firmware is ported in stages. It runs the SD card, USB,
the status LED, WiFi when the RM2 module is fitted (found by its bus test
register), target mode through the shared PHY, and the firmware
installation, whose installer takes the SD card's and the LED's pins from
the board, and initiator mode on its pins (`board::basic::bus::ini`,
INI-101a). It has no reselection yet.

Everything above the PHY is `no_std` without an allocator and is tested on
the host with `cargo test`. The PIO programs are tested on the host in
`pio-sim`; the CPU side of the PHY (sequencing, DMA, GPIO) is tested on the
board. Only `firmware` touches hardware.

## Layering

```
  firmware: board pins, PIO programs, DMA, SD, USB, WiFi
     │ implements
     ▼
  TargetPhy (async trait)      ImageStore / file access (async traits)
     ▲                               ▲
     │ drives                        │ used by
  scsi-target: selection → messages → command → dispatch → status
     │ calls
     ▼
  LogicalUnit (async trait) ← device personalities
     │ uses
     ▼
  scsi-core: CDB, sense, status, messages, INQUIRY/mode data
```

The PHY delivers a selection (initiator ID, target ID, ATN) and then performs
whole phases: transfer a buffer in DATA IN, receive into a buffer in DATA OUT,
send a status byte, exchange message bytes. Byte-level handshaking, parity and
synchronous timing stay inside the PHY (PIO and DMA). This keeps the protocol
logic testable against a mock PHY and, later, the bus simulator.

Traits use `async fn`, so the firmware runs them on Embassy executors and the
tests drive them with a simple `block_on`.

## Cores

Core 0 runs the SCSI target or initiator and owns the SD card. Core 1 runs the
network stack, web server, USB and housekeeping, plus a high-priority executor
for offload jobs from core 0. See `docs/research/core-allocation.md`.

On the RP2350 the web interface (`firmware/src/web/`) follows this split.
Core 1 runs the USB device task in an interrupt executor and the network
stack, DHCP, mDNS, console, launch drive and HTTP workers in a thread
executor; their code runs from the flash through the XIP cache. Core 1
never touches the SD card and reads the log ring only in critical
sections: core 0 publishes a status snapshot under a critical section
after start-up, every slot check (each second) and every reload, with a
state generation that moves when the snapshot's state part changes, and
serves jobs from core 1 (`log.txt`, `spork.toml` read, write and remove,
reload) through a channel and a 16 KiB mailbox at the moments the main
loop checks the slot, while the bus is free. The page's event request
waits on core 1 for the generation or the log end to move. Lines for the
text log reach core 0 through a second channel.

The board configuration (`docs/requirements/board-configuration.md`) lives
in the last two sectors of the flash (BCF-1). Core 0 reads it at start-up
before the card configuration and writes it, one sector per save, while
the bus is free (BCF-4, BCF-7).

## Building

```
cargo test                 # host tests of all library crates
cargo fw-rp2040            # firmware for RP2040 (Pico, Pico W)
cargo fw-rp2350            # firmware for RP2350 (Pico 2, Pico 2 W)
cargo fw-basic             # firmware for the scsi-spork Basic board (RP2350B)
```

`cargo run` with one of the firmware targets flashes through `probe-rs`.
