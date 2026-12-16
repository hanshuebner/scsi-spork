# Traceability

Requirement IDs are stable. A requirement keeps its ID when it moves
between documents; the tables below say where each prefix lives and which
IDs were merged into another requirement. `tools/check-req-ids.py` checks
that every ID cited in the repository (documents, code comments, test
names) is defined exactly once in `docs/requirements/`, and, with
`--baseline <rev>`, that every ID defined at that revision is still defined,
listed here, or carries a removed prefix.

## Prefixes

| Prefix | Document | Section |
|---|---|---|
| TGT- | [target-core.md](target-core.md) | whole document |
| DSK- | [block-and-optical.md](block-and-optical.md) | §1 to §8 |
| CDR- | [block-and-optical.md](block-and-optical.md) | §9 |
| TAP- | [tape-printer-network.md](tape-printer-network.md) | §1 |
| PRN- | [tape-printer-network.md](tape-printer-network.md) | §2 |
| NET- | [tape-printer-network.md](tape-printer-network.md) | §3 |
| SAS- | [sasi-acsi.md](sasi-acsi.md) | §1 |
| ACS- | [sasi-acsi.md](sasi-acsi.md) | §2 |
| CFG- | [configuration-files.md](configuration-files.md) | §1 to §14 |
| SCF- | [configuration-files.md](configuration-files.md) | §15 |
| BCF- | [board-configuration.md](board-configuration.md) | whole document |
| BRD- | [platform.md](platform.md) | §1 |
| PLT- | [platform.md](platform.md) | §1 to §16 |
| USB- | [platform.md](platform.md) | §9.1 |
| PNL- | [front-panel.md](front-panel.md) | whole document |
| INI- | [initiator.md](initiator.md) | §1 to §8 |
| MIX- | [initiator.md](initiator.md) | §9 |
| WEB- | [web-interface.md](web-interface.md) | whole document |
| DRV- | [drive-library.md](drive-library.md) | whole document |
| BAK- | [network-backup.md](network-backup.md) | whole document |
| MEC- | [mechanics-and-sound.md](mechanics-and-sound.md) | §1 |
| SND- | [mechanics-and-sound.md](mechanics-and-sound.md) | §2 |
| TRC- | [tracing-and-testing.md](tracing-and-testing.md) | §1 |
| DIA- | [tracing-and-testing.md](tracing-and-testing.md) | §2 |
| TST- | [tracing-and-testing.md](tracing-and-testing.md) | §3 |
| EXR- | [exerciser.md](exerciser.md) | whole document |
| QRK- | [quirks.md](quirks.md) | whole document |
| OQ- | [open-questions.md](open-questions.md) | whole document |

Section numbers of the former `platform-config-initiator.md` map as
follows: §1.n is `configuration-files.md` §n, §2.17.n is `front-panel.md`
§n, §2.n is `platform.md` §n, §3.n is `initiator.md` §n. The requirements
of the former `new-capabilities.md` keep their IDs in the documents listed
above.

## Removed prefixes

Every ID with one of these prefixes, including its open questions
(`OQ-<prefix>-n`), was removed with the requirements it named.

| Prefix | Date | Note |
|---|---|---|
| TBX- | 2026-12-02 | removed: Toolbox vendor commands are not provided |

## Merged IDs

Each of these IDs duplicated another requirement; its content is part of
the requirement it was merged into, and citations in code, tests and
documents name that requirement.

| ID | Merged into | Content |
|---|---|---|
| TGT-145 | CFG-040 | System presets |
| TGT-148 | CFG-013, CFG-031 | Identity key lengths and precedence |
| TGT-149 | CFG-031 | Identity field formatting |
| TGT-150 | CFG-032 | Serial number from the SD card |
| TGT-152 | CFG-045 | Device preset `ST32430N` |
| TGT-153 | CFG-050, PLT-001 | Default INQUIRY identities; revision strings per build |
| DSK-3 | CFG-020, CFG-130 | `Quirks` default Apple |
| DSK-4 | CFG-050 | Default INQUIRY identities |
| DSK-5 | CFG-013, CFG-031 | Identity keys, precedence, truncation |
| DSK-6 | CFG-032 | Serial number from the SD card |
| DSK-7 | CFG-031 | Identity field formatting |
| DSK-12 | CFG-060 | Scan directories |
| DSK-13 | CFG-072 | Image name prefixes |
| DSK-14 | CFG-073 | ID character |
| DSK-15 | CFG-074 | LUN digit |
| DSK-16 | CFG-012, CFG-075 | Block size from the name and the keys |
| DSK-17 | CFG-076 | Ignored names and extensions |
| DSK-18 | CFG-070 | Folders as images |
| DSK-19 | CFG-063 | ID already in use |
| DSK-20 | CFG-011 | `Type` overrides the prefix |
| DSK-22 | CFG-100, CFG-101 | Image creation |
| DSK-23 | CFG-071 | `CLEAR_ROM` |
| DSK-24 | CFG-110 | RAW fallback |
| DSK-26 | CFG-105 | Kiosk restore |
| DSK-27 | CFG-095 | Image lists `IMG0` to `IMG9` |
| DSK-28 | CFG-090 | Image directories |
| DSK-29 | CFG-091 | Candidates in an image directory |
| DSK-30 | CFG-091 | Order in an image directory |
| DSK-31 | CFG-096 | Image set of a prefix-matched name |
| DSK-32 | CFG-092, CFG-095 | Next image on eject |
| DSK-33 | CFG-092 | Empty image directory |
| DSK-40 | CFG-085 | `RAW:` image paths |
| CFG-115 | NET-3 | WiFi start-up with a network device |
| CFG-116 | NET-3 | WiFi power-down without a network device |
| CFG-131 | DSK-47 | Mac image checks |

## Requirements with changed content

These IDs keep their number; their content changed with the board
configuration. The board-configuration work item of `docs/roadmap.md`
brings the code and the tests named after them to this text.

| ID | Change |
|---|---|
| CFG-010 | Board values of BCF-22 apply after the built-in defaults |
| CFG-060 | The RAM disk is set up before discovery |
| CFG-110 | A card without images is presented whole only with SD card passthrough on (BCF-45); otherwise it is not presented and the log says why |
| CFG-111 | No file on the card is written while a RAW mapping is presented |
| NET-3 | WiFi also starts for the web interface; absorbs CFG-115 and CFG-116 |
| SCF-11 | `[web]` is board configuration; `[wifi]` on the card is a fallback (BCF-32) |
| SCF-13 | The RAM disk is board configuration; `image = "RAM:"` is ignored |
| PLT-055, PLT-057, PLT-058 | Card without a file system and card-less operation with the RAM disk |
| PLT-083 | Blink code 2 (board configuration reset); blink code 3 covers both outcomes of CFG-110 |
| PLT-102 | Console keys `c`, `i` and line commands (BCF-80) |
| PLT-120 | The board configuration region at the end of the flash |
| PLT-120, PLT-121, PLT-122 | The main firmware region has a fixed size per chip; ROM drive header validity and programming in sector steps (OQ-PLT-16) |
