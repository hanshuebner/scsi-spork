# bluescsi-rs

SCSI device emulator, initiator and bus analyzer firmware in Rust for RP2040
(Pico-based BlueSCSI v2 boards) and RP2350 (Pico 2 and BlueSCSI Ultra boards).
The firmware is MIT licensed.

## Clean-room rule

This repository is a clean-room implementation. The specification is
`docs/requirements/`, the SCSI standards and device manuals in `manuals/`,
and vendor datasheets (RP2040/RP2350, SD, PSRAM).

When implementing, never read, search, or copy from GPL-licensed SCSI
emulator firmware: BlueSCSI (`~/Development/privat/BlueSCSI`,
`~/Development/privat/BlueSCSI-v2`), ZuluSCSI, SCSI2SD, or their forks,
including their git history, issues, and pull requests. When the
requirements leave a question open, record it in
`docs/requirements/open-questions.md` and resolve it from the standards,
manuals, or measurements on real hardware.

The requirement documents themselves were written from observed behavior
of the existing firmware. They contain behavior, interface formats
(configuration keys, image file names, vendor command layouts) and
hardware facts, and no source code.

## Hardware

Board designs come from the BlueSCSI hardware (CERN-OHL-S v2); changes to
them stay under that license, in `hardware/`.
