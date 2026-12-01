# Requirements

| Document | Prefixes | Content |
|---|---|---|
| [target-core.md](target-core.md) | TGT- | Bus protocol as target, messages, generic commands, host quirks |
| [block-and-optical.md](block-and-optical.md) | DSK-, CDR- | Disks, removable, MO, floppy, ROM drive, CD-ROM, audio |
| [tape-printer-network-toolbox.md](tape-printer-network-toolbox.md) | TAP-, PRN-, NET-, TBX- | Tape (incl. Tandberg TDC 3820 and COPY), printer, network, Toolbox |
| [platform-config-initiator.md](platform-config-initiator.md) | CFG-, PLT-, PNL-, INI- | Configuration, boards and pin maps, SD, USB, logging, front panel, initiator mode |
| [new-capabilities.md](new-capabilities.md) | BRD-, MIX-, TRC-, DIA-, TST-, SCF-, WEB-, SAS-, ACS- | Boards, mixed initiator/target, tracing, diagnostics, test suite, `spork.toml` configuration, web interface and USB network link, SASI, Atari ACSI |
| [open-questions.md](open-questions.md) | | Questions raised during implementation |

The first four documents were derived from the behavior of the existing
BlueSCSI firmware and specify what the new firmware shall do; they contain
no source code. Questions the standards cannot settle are collected in
`open-questions.md`.
Further device classes are surveyed in
`docs/research/device-support-survey.md` and become requirements once chosen.
