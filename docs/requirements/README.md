# Requirements

| Document | Prefixes | Content |
|---|---|---|
| [target-core.md](target-core.md) | TGT- | Bus protocol as target, messages, generic commands, host quirks |
| [block-and-optical.md](block-and-optical.md) | DSK-, CDR- | Disks, removable, MO, floppy, ROM drive, CD-ROM, audio |
| [tape-printer-network-toolbox.md](tape-printer-network-toolbox.md) | TAP-, PRN-, NET-, TBX- | Tape (incl. Tandberg TDC 3820 and COPY), printer, network, Toolbox |
| [platform-config-initiator.md](platform-config-initiator.md) | CFG-, PLT-, INI- | Configuration, boards and pin maps, SD, USB, logging, initiator mode |
| [new-capabilities.md](new-capabilities.md) | BRD-, MIX-, TRC-, DIA-, TST-, WEB-, SAS-, ACS- | Boards, mixed initiator/target, tracing, diagnostics, test suite, web server, SASI, Atari ACSI |
| [open-questions.md](open-questions.md) | | Questions raised during implementation |

The first four documents describe the behavior of the existing BlueSCSI
firmware. They were written from that firmware and contain no source code.
Further device classes are surveyed in
`docs/research/device-support-survey.md` and become requirements once chosen.
