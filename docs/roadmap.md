# Roadmap

Current state and the order of work. Update this file when a milestone
lands.

## Done

- Requirements (`docs/requirements/`), with open product questions decided.
- Hardware analysis and requirements for the new board (`docs/hardware/`).
- Workspace: `scsi-core` (protocol vocabulary), `scsi-target` (target engine
  with messages, generic commands, sense, unit attention, linked commands),
  firmware skeleton for RP2040 and RP2350, CI.

## Milestones

1. **Bus PHY for the v2 Desktop board, target mode.** PIO programs and DMA
   implementing `TargetPhy`: selection detection (SEL on GPIO 18 with the
   board's target-mode jumpering), asynchronous REQ/ACK transfers with
   parity, synchronous transfers up to the board's floor (TGT-38), ATN
   sampling, bus reset sensing modes (BRD-1a). Measure handshake timing
   with a logic analyzer.
2. **SD card and configuration.** SDIO driver, FAT access, `bluescsi.ini`
   parsing (CFG-), image discovery and naming (DSK-12 to DSK-47), logging.
3. **Disk personality.** DSK- requirements for fixed disks: READ/WRITE/VERIFY,
   READ CAPACITY, MODE SENSE/SELECT pages, FORMAT UNIT. First boot of a real
   host from an emulated disk.
4. **Core-load measurement** (`docs/research/core-allocation.md`), before
   adding work to core 1.
5. **Tape**, including the Tandberg TDC 3820 personality and COPY (TAP-),
   verified with TAMOS on the Nixdorf 8870.
6. **CD-ROM** (CDR-), removable and MO, floppy, SASI personalities (SAS-).
7. **USB** mass storage and console; firmware update from SD.
8. **WiFi**: DaynaPORT emulation (NET-), web interface (WEB-) on core 1.
9. **Initiator mode** on the v2 board (INI-), then tracing (TRC-) and
   diagnostics (DIA-).
10. **New board**: schematic and layout from `docs/hardware/new-board-requirements.md`,
    then mixed initiator/target (MIX-) and native ACSI (ACS-).

The host-side bus simulator (TST-2) grows alongside milestones 1–3, so
protocol work can be tested without hardware.
