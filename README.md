# scsi-spork

Rust firmware for RP2040 and RP2350 SCSI boards: SCSI target emulation (disk,
CD-ROM, tape, changer, network, printer and more), SCSI initiator, mixed
initiator/target operation, diagnostics, and SCSI bus tracing.

- Specification: [docs/requirements](docs/requirements/README.md)
- Hardware notes: [docs/hardware](docs/hardware/)
- Reference manuals: [manuals](manuals/)

Firmware: MIT license. Hardware designs: CERN-OHL-S v2.

## Building

```
cargo test         # host tests of the protocol crates
cargo fw-rp2040    # firmware for RP2040 (Pico, Pico W)
cargo fw-rp2350    # firmware for RP2350 (Pico 2, Pico 2 W)
```

Needs the `thumbv6m-none-eabi` and `thumbv8m.main-none-eabihf` targets
(`rustup target add …`). `cargo run` with a firmware target flashes and runs
through `probe-rs`. See [docs/architecture.md](docs/architecture.md).
