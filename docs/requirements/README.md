# Requirements

| Document | Prefixes | Content |
|---|---|---|
| [target-core.md](target-core.md) | TGT- | Bus protocol as target, messages, generic commands, sense, mode parameter framework, host quirks, AS/400 |
| [block-and-optical.md](block-and-optical.md) | DSK-, CDR- | Disks, removable, MO, floppy, ROM drive, CD-ROM, CD audio |
| [tape-printer-network-toolbox.md](tape-printer-network-toolbox.md) | TAP-, PRN-, NET-, TBX- | Tape (incl. Tandberg TDC 3820 and COPY), printer, network devices, Toolbox vendor commands |
| [sasi-acsi.md](sasi-acsi.md) | SAS-, ACS- | SASI targets and controller personalities, Atari ACSI |
| [configuration-files.md](configuration-files.md) | CFG-, SCF- | Configuration on the SD card: `spork.toml`, `bluescsi.ini`, presets, image discovery, quirks selection, timing file |
| [board-configuration.md](board-configuration.md) | BCF- | Configuration stored on the board: RAM disk, SD card passthrough, network, board defaults, import and export, reset, console commands |
| [platform.md](platform.md) | BRD-, PLT- | Boards, builds, detection, pin maps, clocks, SD card, logging, LED, buttons, USB, firmware update, flash layout, watchdog, audio |
| [front-panel.md](front-panel.md) | PNL- | External front panel: links, framing, commands, file relay |
| [initiator.md](initiator.md) | INI-, MIX- | Initiator mode, imaging, USB MSC initiator, tape and DAT imaging, mixed initiator/target |
| [web-interface.md](web-interface.md) | WEB- | Web application, USB network link, WiFi link, status and configuration views |
| [tracing-and-testing.md](tracing-and-testing.md) | TRC-, DIA-, TST- | Bus tracing and decoding, diagnostics, test suite |
| [open-questions.md](open-questions.md) | OQ- | Questions raised during implementation and their resolutions |
| [traceability.md](traceability.md) | | Where each prefix lives; IDs that were merged, split or dropped |

Every requirement has a stable ID (`TGT-77`, `CFG-110`). Tests are named
after the IDs they cover (`tgt_77_…`), and code comments, the roadmap and
the research notes cite them. `tools/check-req-ids.py` checks that every
cited ID is defined exactly once.

## Conventions

- "Shall" marks a requirement. "Informative" marks background the
  implementer needs, but which is not itself a requirement.
- Questions the standards cannot settle are collected in
  `open-questions.md` and cited as "open question OQ-<prefix>-n".
- Configuration keys are written in `bluescsi.ini` syntax (`[SCSI]`,
  `[SCSIn]`, `EnableParity`) where a requirement names a key of that
  format; `configuration-files.md` (SCF-30) maps each one to its
  `spork.toml` name.

## Terms

- **v2 board**: the v2 carrier board with a Raspberry Pi Pico-family module
  plugged in. The module can be a Pico (RP2040), Pico W (RP2040 + CYW43
  Wi-Fi), Pico 2 (RP2350A) or Pico 2 W (RP2350A + CYW43). Covers desktop,
  internal 50-pin, DB25 and other v2 form factors.
- **Pre-09a board**: a v2 board revision older than 2023_09a.
- **Ultra**: the Ultra narrow board (RP2350B, 50-pin SCSI).
- **Ultra Wide**: the Ultra Wide board (RP2350B, 68-pin, 16-bit bus). The
  SCA variant is an Ultra Wide with an 80-pin SCA connector.
- **N**: number of SCSI IDs: 8 on narrow builds, 16 on Ultra Wide.
- **ID character**: a single character encoding a SCSI ID: `0`–`9` for IDs
  0–9, `A`–`F` (either case) for IDs 10–15.
- **SD root**: the root directory of the first FAT12/16/32 or exFAT volume
  on the SD card.
- **Card configuration**: the configuration on the SD card
  (`configuration-files.md`). **Board configuration**: the configuration
  in the board's flash (`board-configuration.md`).

## Sources

The requirements are written from the SCSI standards and device manuals in
`manuals/`, the vendor datasheets, and measurements on real hardware and
hosts. Further device classes are surveyed in
`docs/research/device-support-survey.md` and become requirements once
chosen.
