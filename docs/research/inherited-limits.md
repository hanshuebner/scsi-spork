# Inherited limits in the requirements

The requirement documents in `docs/requirements/` (target-core,
block-and-optical, tape-printer-network-toolbox, platform-config-initiator)
were written from the observed behavior of the existing firmware. Where that
firmware stops, the requirements stop too, often without saying why. This
document lists every requirement that restricts functionality, gives the
source of each restriction, and recommends which ones to lift. It is research
input: the requirements themselves are unchanged.

## Classes

| Class | Meaning |
|---|---|
| a | Inherited: the existing firmware does no more. No standard, host or hardware fact in the docs demands the limit. |
| b | Hardware-bound: the board, MCU or module cannot do more (board named). |
| c | Required by a standard or by a known host (clause or host named). |
| d | Product decision recorded in the docs (open-questions decision, new-capabilities requirement). |

A requirement can carry two classes, for example "b on v2, a on the new
board". Class a is a judgment: it means no reason is recorded and the
standard permits more. Several items marked a are still worth keeping; the
notes say so.

## 1. Bus protocol and messages (target-core)

| Req | Limit | Class | Evidence |
|---|---|---|---|
| TGT-1 | 8 IDs narrow, 16 on Ultra Wide | c | SCSI-2 5.2: 8-bit bus carries 8 IDs, 16-bit bus 16 |
| TGT-2, TGT-101, TGT-112, DSK-15, CFG-075 | Exactly one LUN (LUN 0); other LUNs report `7Fh` / `5/25/00` | a | No reason given. SCSI-2 8.1.1 allows LUNs 0–7 per target. SCF-11 (`[device.<id>.lun.<n>]`), SAS-4 and ACS-2 already plan LUNs |
| TGT-4 | One response when the selection carries several configured IDs | c | SCSI-2 6.1.3: a selection addresses one target |
| TGT-7, TGT-53, TGT-61 | Never arbitrate, disconnect or reselect; disconnect privilege recorded, unused; never sends SAVE DATA POINTER, DISCONNECT, IDENTIFY | b on v2 and Ultra; d on the new board | `docs/hardware/mixed-initiator-target.md`: asserting BSY flips the v2 role, the data transceiver cannot drive one bit alone, capability matrix "Reselection: no". MIX-3 requires it on the new board |
| TGT-17 | Host compatibility mode (SCSI-1/SCSI-2) is global, not per initiator | a | No reason given. Matters on buses with two initiators of different generations |
| TGT-18, TGT-87 | Unit attention discarded on SCSI-1 selection; not reported unless `EnableUnitAttention` (default No) | c | Rationale: SCSI-1 and SASI hosts; Mac Plus reset loop |
| TGT-30 | DATA OUT without progress for 5 s resets the bus | a | No host named; standard has no such timeout. Harmless as a fault guard |
| TGT-36 | Requested period > 80 (320 ns) gives asynchronous | a | SCSI-2 6.6.21 lets the target accept any slower period. Rationale names the A590 only as a host that must not end up synchronous faster than it asked |
| TGT-37 | REQ/ACK offset at most 15 | a/b | SCSI-2 allows up to 255. The PIO transfer engine counts ACKs in FIFOs; the roadmap runs offset 8 |
| TGT-37, TGT-38 | Fast-20 at most; floors per clock | b, c | Single-ended 50-pin is Fast-20 at most (SPI); floors from PIO cycle counts (OQ-TGT-4, OQ-PLT-12) |
| TGT-41 | Target never initiates SDTR | a | SCSI-2 6.6.21 allows target-initiated SDTR. Keep: many initiators of the era handle it poorly |
| TGT-43, TGT-45, TGT-47 | Wide only on Ultra Wide | b | Narrow boards have no DB8–15 |
| TGT-48 | PPR and other extended messages rejected | b, c | PPR (SPI-2) serves DT clocking on LVD; all boards are single-ended |
| TGT-51 | ABORT TAG, CLEAR QUEUE, SAVE DATA POINTER, RESTORE POINTERS, DISCONNECT rejected | b, a | Follow from TGT-7 and TGT-55 |
| TGT-55 | Queue tag messages rejected (accepted and discarded under AS/400) | a; c for the AS/400 exception | See `tagged-queuing-hosts.md` |
| TGT-62 | Forced sync offset 0–15 | a | Mirrors TGT-37 |

## 2. Generic commands and mode pages (target-core, block-and-optical)

| Req | Limit | Class | Evidence |
|---|---|---|---|
| TGT-97 | INQUIRY byte 7 `18h`: no CmdQue, RelAdr, SftRe | a, follows TGT-7/55 | Advertising CmdQue without tag support would be wrong |
| TGT-97 | ANSI version 2 at most | c | Commands and messages are SCSI-2 |
| TGT-98 | INQUIRY zero-padded to allocation length | d | OQ-TGT-1 decided: min(allocation, data), padding only under a quirk when a host needs it |
| TGT-99 | VMS: allocation 255 served as 254 | c | VAX/VMS workaround; OQ-TGT-5 asks for a check of odd lengths |
| TGT-102 | VPD pages 00h, 80h, 81h, 82h only (no 83h device identification) | a | SPC-2 hosts (Linux, Solaris 10, Windows 2000 and later) read 83h when present and fall back to 80h |
| TGT-105, TGT-107 | Diagnostic and data buffer 64 KiB | b | RP2040 has 264 KB SRAM shared with transfer buffers |
| TGT-108, TGT-109 | READ/WRITE BUFFER modes 0, 2, 3 and buffer ID 0 only | a | SCSI-2 8.2.12 also defines vendor mode 1 and download modes 4/5; download is meaningless for an emulator |
| TGT-131, DSK-87 | MODE SENSE subpages rejected | c | Subpages are SPC-3; SCSI-2 hosts never send them |
| TGT-135, DSK-90 | PC = 2 (default) and 3 (saved) return current values | a | SCSI-2 8.3.3 distinguishes them; no host is known to care |
| TGT-136, DSK-92 | Fixed page contents: 02h all zero, 08h RCD=1, 0Ah tagged queuing disabled, 01h fixed `26h` | a; c for 01h (VMS 5.5-2, TGT-123) | Values describe the emulator truthfully; changeable mask all zero |
| TGT-142, TGT-143, DSK-94, DSK-95, TAP-13 | Block size 64–8192 from MODE SELECT; file names 8–65536 | d | OQ-DSK-1 decided: 64–8192 everywhere, widened for a host that needs it |
| TGT-143, DSK-95 | MODE SELECT pages other than 03h, 0Eh, 10h accepted and ignored | a | Standard allows "accept and ignore" when the changeable mask is zero (SCSI-2 8.3.3). Keep |
| TGT-144, DSK-95 | SP bit has no effect; block size not persisted across power cycles | a | SCSI-2 8.2.8 lets a target without saved pages reject SP; ignoring it is lenient |
| TGT-113 (`Quirks`) | One quirk mode for all targets, values exclusive | a; lifted by d | SCF-20 to SCF-25 make quirks named and per device in `spork.toml` |
| TGT-146 (`PhyMode`) | Read and ignored | a | Compatibility with existing config files |

## 3. Disks, images and naming (block-and-optical, platform-config)

| Req | Limit | Class | Evidence |
|---|---|---|---|
| DSK-12, CFG-060 | Scan dirs `Dir`, `Dir1`–`Dir9` | a | Lifted in `spork.toml` (SCF-13 `image-dir`, lists) |
| DSK-14, CFG-073 | ID from name position 3; ID 0–7 narrow, 0–F wide | a, c | Naming is the existing format; ID range per TGT-1 |
| DSK-17, CFG-076 | Fixed list of ignored extensions | a | Harmless |
| DSK-21 | Trailing partial block inaccessible | c | Capacity is whole blocks |
| DSK-22 | `create` names of 5 characters or fewer skipped | a | No reason recorded |
| DSK-27, CFG-095 | `IMG0`–`IMG9`: at most 10 images per ID | a | `spork.toml` `images = [...]` has no cap (SCF-13) |
| DSK-35, DSK-36, CFG-078 | VHD only fixed type, 512-byte blocks, ≤ 4 TiB | a | Dynamic and differencing VHDs need block allocation on write |
| DSK-44, DSK-45 | One ROM drive, size = flash − 352 KiB − 4 KiB | b | Flash size per module |
| DSK-61, DSK-72 | Floppy 10 ms per access; SEEK 10 ms for floppies and SCSI-1 hosts | a | Imitates mechanical timing; no host named |
| DSK-71 | FORMAT UNIT does not modify the image | a | A real format leaves undefined data; keeping data is safe |
| DSK-73 | PRE-FETCH, SYNCHRONIZE CACHE, LOCK UNLOCK CACHE without effect | a | Correct only while every write reaches the card before status |
| DSK-76 | READ LONG, WRITE LONG, REASSIGN BLOCKS not implemented (`5/20/00`) | a | SCSI-2 9.2.9, 9.2.23, 9.2.10 (all optional) |
| DSK-84, DSK-85 | Up to two eject buttons | b | Button count per board |
| DSK-99, CFG (`PrefetchBytes`) | Read-ahead at most 8192 bytes | a/b | RP2040 RAM; the RP2350 has 520 KB |
| PLT-105 | USB card reader exports fixed, removable, MO and Zip images only | a | CD-ROM images could be exported read-only |
| PLT-103 | Card reader only at boot, exclusive with SCSI | c | A USB host and the firmware cannot both mount one FAT volume; WEB-3 covers shared access through the web interface |
| CFG-003, CFG-006 | Lines ≤ 512 characters; file cache 4096 bytes | a/b | `spork.toml` has its own parser rules (SCF-) |

## 4. CD-ROM (block-and-optical)

| Req | Limit | Class | Evidence |
|---|---|---|---|
| CDR-1, CDR-11 | Image without cue sheet is one Mode 1 data track | c | ISO 9660 images carry no track structure |
| CDR-4, CDR-5 | `INDEX` other than 00/01 ignored; `CDG`, `MODE2/2336`, `CDI/*`, `MODE2/2048` and non-`BINARY` files (`WAVE`, `MP3`, `AIFF`) logged unsupported | a | Cue sheet format allows them |
| CDR-10 | No Toshiba, NEC, Sony or other vendor modes beyond Apple | a | SGI, Sun and HP hosts use MODE SELECT block size 512, which the generic path handles (OQ-CDR-6) |
| CDR-12, CDR-18 | Reads from MODE2 Form 2 and 2336-byte tracks fail `05/6400`; READ CD main-channel combinations limited | a | MMC READ CD defines more header/sub-header selections |
| CDR-19 | Sub-channel only formatted Q (02h); raw P–W rejected | a | MMC sub-channel selection 01h/04h |
| CDR-22, CDR-26, CDR-27, CDR-31, CDR-32 | One session; READ TOC formats 0, 1, 2 only | a | Multi-session discs (Photo CD, CD-Extra) and CD-TEXT (format 5) need more |
| CDR-41 | Audio only on builds with an audio output | b | I2S DAC on Ultra, S/PDIF on audio Pico builds |
| CDR-46 | PLAY AUDIO TRACK/INDEX ignores indices | a | SCSI-2 14.2.5 plays from index |
| CDR-50 | One target plays at a time | b/a | One output; mixing two streams is possible in software |
| CDR-51 | READ SUB-CHANNEL formats 00/01 only; 02 (MCN), 03 (ISRC) rejected | a | SCSI-2 14.2.10 defines them; a "not valid" reply suffices |
| CDR-57 | Apple CDh (AppleCD scan) rejected `05/2000` | a | Fast-forward/rewind in AppleCD Audio Player fails |
| CDR-36 | SET CD SPEED without effect | c | Nothing to set |

## 5. Tape (tape-printer-network-toolbox)

| Req | Limit | Class | Evidence |
|---|---|---|---|
| TAP-13, TAP-103 | Fixed block length 64–8192 | d (OQ-DSK-1); c for TDC 3820 (512 only, manual) | Real DDS and Exabyte drives accept fixed blocks far above 8 KiB |
| TAP-16, TAP-17 | No data compression page 0Fh; disk pages 03h/04h returned for tapes | c for 0Fh; a for 03h/04h | SCSI-2 selects compression in page 10h byte 14 (10.3.3.1), which TAP-16 reports as none; page 0Fh is SSC (SCSI-3). Pages 03h/04h are direct-access pages (SCSI-2 9.3.3) |
| TAP-30 | Raw images hold fixed-size blocks only | c | Raw files carry no record boundaries; TAP/TPC carry them |
| TAP-45 | TPC records ≤ 65,534 bytes | c | 16-bit TPC length field |
| TAP-51, TAP-53 | Setmarks rejected | a | SCSI-2 10.2.15 (WRITE FILEMARKS), 10.2.12 (SPACE): optional; DDS supports them |
| TAP-54, TAP-68 | One partition; CP with partition ≠ 0 rejected | a | SCSI-2 10.2.3 (LOCATE), 10.3.3.2/3 (medium partition pages): optional |
| TAP-56 | Raw READ BLOCK LIMITS min = max = live length | a | Consistent with fixed-only raw images |
| TAP-57, TAP-64 | VERIFY with BYTCMP rejected | a | SCSI-2 10.2.13: optional |
| TAP-70 | COPY on record images rejected | a | No host needs it (TAMOS uses raw, TAP-90) |
| TAP-83 | COPY only between targets of the same board | b on v2; d on the new board | v2 cannot act as initiator with a host present; MIX-4 lifts it |
| OQ-TAP-1 | Bus held during COPY | b, d | Needs reselection (TGT-7); decided a) until a timeout is seen |

## 6. Printer, network, Toolbox

| Req | Limit | Class | Evidence |
|---|---|---|---|
| PRN-1 to PRN-13 | Only the Apple Personal LaserWriter SC protocol | d | Device survey treats further printers as new classes |
| PRN-11 | Parity errors in printer data ignored | a | No host named |
| PRN-12 | One spool slot for all printer targets | a | Harmless; two printers rarely print at once |
| NET-1, NET-4 | Network only on W modules and Ultra with RM2; Ultra clock forced | b | CYW43439 presence and clock limits |
| NET-5, NET-6 | SSID ≤ 32, passphrase 8–63 or 64 hex | c | IEEE 802.11, WPA2 |
| NET-15 | 20-frame receive ring; frames > 1516 bytes dropped | b/a | RAM; Ethernet frame size |
| NET-24 | Set MAC (40h) ignored | a | DaynaPORT drivers that set a MAC keep the default |
| NET-34 | Scan results at most 10 | a | Host tools read whatever count the reply carries |
| TBX-8, TBX-9, TBX-10, TBX-11 | Names ≤ 32 characters; at most 100 entries | c | Toolbox wire format (40-byte entries, 1-byte count and index) and host applications |
| TBX-12, TBX-14 | Transfers ≤ 64 KiB | b, c | Shared buffer; capability flags in TBX-20 |
| TBX-20 | Working directory ≤ 63 characters | c | 64-byte GET_WORKING_DIR reply |

## 7. Initiator mode (platform-config-initiator)

| Req | Limit | Class | Evidence |
|---|---|---|---|
| INI-010 | No arbitration; yields to any other device | b on v2 and Ultra | One direction line for all data bits (`mixed-initiator-target.md`); MIX-2 lifts it on the new board |
| INI-011, INI-100 | No ATN, no IDENTIFY on v2 | b | GPIO29 not connected to the bus |
| INI-017 | MESSAGE IN other than COMMAND COMPLETE ignored: no disconnect, no MESSAGE REJECT handling | a (b on v2 for MESSAGE OUT) | IDENTIFY without disconnect privilege keeps targets connected; MIX-2 lifts it |
| INI-018 | No bus reset on v2 | b | OQ-PLT-5 |
| INI-030, INI-011 | Images LUN 0 of each ID only | a | Multi-LUN SASI controllers and CD changers stay partly unread |
| INI-032 | READ CAPACITY failure assumes 1 GB of 512-byte sectors | a | Probing the end by reading would find the real size |
| INI-034, INI-106 | Never synchronous; 8 bit except Ultra Wide | a (width b) | The target PHY already runs synchronous transfers |
| INI-035 | Types other than 00h, 01h, 04h, 05h, 07h, 08h, 0Ch skipped | c | Nothing to image on printers, processors, scanners |
| INI-036 | Images ≥ 4 GiB need exFAT | c | FAT32 file size limit |
| INI-037 | READ(6) ≤ 256, READ(10) ≤ 512 sectors, ≤ 64 KiB per command | b, c | Buffer size; READ(6) length byte |
| INI-104, INI-105 | Pre-09a v2 boards cannot run initiator; no termination control | b | Pin reuse; jumpers |
| MIX-7 | Single initiator only on boards without arbitration | b | As INI-010 |
| ACS-5 | No native ACSI on v2 | b | Direction-coupled control lines, no open-drain IRQ/DRQ |

## 8. Platform and performance

| Req | Limit | Class | Evidence |
|---|---|---|---|
| PLT-070 | Log ring 16/32/64 KiB by board | b | RAM |
| PLT-073 | Log written only between commands | c | Keeps SD latency out of data phases (OQ-PLT-9) |
| PLT-160 | Throughput targets 10.2 MB/s (RP2040), 10.8 MB/s (RP2350) | a/b | The targets are the existing firmware's figures. The ceiling is the PHY (TGT-38 floors, OQ-PLT-8) and Fast-20 narrow at 20 MB/s (c) |
| WEB-1 | Web interface on RP2350 only | d, b | RP2040 RAM and flash |

## Notes on class a items

Each note gives what lifting takes, what it brings, the compatibility risk,
and a recommendation. Priority 1 is highest.

### Priority 1: lift now

1. **Several LUNs per ID** (TGT-2, TGT-101, TGT-112, DSK-15, INI-030).
   Take: per-ID LUN table, sense/unit attention/reservation state per LUN
   (SCSI-2 7.6), REPORT LUNS listing the configured LUNs, INQUIRY `7Fh` only
   for unconfigured LUNs, image naming with the LUN digit (CFG-075 already
   parses it). Brings: SASI controllers with two drives (SAS-4), Atari ACSI
   adapters without `MapLunsToIDs`, CD changers, Sun and Unix hosts that
   probe LUNs, fewer IDs used on crowded buses. Risk: low, because LUNs
   appear only when configured; hosts that put garbage in CDB byte 1 bits
   7–5 already get `5/25/00` today. `spork.toml` (SCF-11), SAS-4 and ACS-2
   already assume it, so TGT-2 is the requirement that blocks them.
2. **Compatibility mode per initiator** (TGT-17). Take: keep the
   SCSI-1/SCSI-2 decision per initiator ID (TGT-16 already decodes it).
   Brings: a SCSI-1 host and a SCSI-2 host on one bus (mixed mode, MIX-1,
   or two hosts sharing a disk) each see their own INQUIRY version, delays
   and mode page set. Risk: none on single-initiator buses, which behave as
   now. Cheap; do it with the mixed-mode work.
3. **REASSIGN BLOCKS** (DSK-76). Take: accept the defect list and return
   GOOD (no defects exist). Brings: format and repair tools that reassign
   blocks after a read error or as part of formatting (guess: SunOS
   `format`, HP-UX `mediainit`, AIX diagnostics; unverified) complete
   instead of failing. Risk: none known. READ LONG and WRITE LONG stay
   unimplemented until a host needs them; they expose ECC bytes the
   emulator does not have.

### Priority 2: lift later, with a host that needs it

4. **Unit attention default** (TGT-87). TGT-18 already discards unit
   attention on SCSI-1 selections, which covers the Mac Plus case of the
   rationale. Turning it on by default for non-Apple presets would give
   SCSI-2 hosts (Linux, BSD, VMS, Solaris) standard media-change and reset
   reporting (DSK-81, CDR-62). Risk: classic Mac OS with SCSI Manager 4.3
   selects with ATN and may not tolerate it; test on a Mac before changing
   the Apple default. Recommendation: test, then flip for `Generic` and
   non-Apple presets.
5. **Tape fixed block length above 8 KiB** (TAP-13, OQ-DSK-1). Take: allow
   fixed blocks up to 64 KiB or more for tapes only, chunking each block
   through the transfer buffer. Brings: hosts that write fixed 10 KiB, 32 KiB
   or 64 KiB blocks to DDS/Exabyte drives (Unix `tar -b`, `dump`); verify
   which ones before doing it. Risk: low; OQ-DSK-1 already foresees widening
   for a host that needs it.
6. **Synchronous initiator** (INI-034, INI-106, INI-017). Take: SDTR from
   the initiator and the target-side synchronous PIO programs mirrored for
   the initiator role; MESSAGE IN handling per MIX-2. Brings: imaging fast
   drives at several times the asynchronous rate. Risk: drives with broken
   sync; keep a config switch. Do it with MIX-2 on the new board.
7. **CD details** (CDR-4, CDR-5, CDR-22/26/27, CDR-51, CDR-57).
   - `WAVE` file support in cue sheets (skip the RIFF header): common in
     rips; cheap.
   - READ SUB-CHANNEL formats 02h/03h returning "not valid": cheap, keeps
     players that query MCN/ISRC from failing.
   - Multi-session TOC: needed for Photo CD and CD-Extra on Macs and PCs;
     needs a cue sheet extension (`REM SESSION`) and READ TOC format 1 with
     the last session.
   - Apple CDh scan: needs the AppleCD SC command description first.
   Risk: low; all are additions to error paths.
8. **Read-ahead beyond 8 KiB on the RP2350** (DSK-99). Take: size the
   prefetch from free RAM. Brings: sequential read throughput on SD, in line
   with the PHY work (PLT-160). Risk: stale data, which DSK-99 already
   rules out.
9. **SCSI-1 capacity probe in initiator mode** (INI-032). Take: read
    forward or bisect until the drive reports an LBA error. Brings: whole
    images of SCSI-1 drives instead of a fixed 1 GB guess.
10. **Initiator LUNs** (INI-030). Image LUNs 1–7 when INQUIRY on them
    reports a device. Pairs with item 1.

### Keep

- TGT-41 (target never starts SDTR): target-initiated negotiation upsets
  initiators that never negotiate.
- TGT-36 (slow periods give asynchronous) and TGT-37 (offset ≤ 15): a slow
  synchronous period gains little over asynchronous; a larger offset gains
  little at Fast-20 cable lengths and costs PIO FIFO depth.
- TGT-30 (5 s DATA OUT guard), TGT-135 (PC 2/3), TGT-143 (pages accepted and
  ignored), TGT-144 (SP), DSK-71 (FORMAT keeps data), DSK-61/72 (mechanical
  delays): lenient, and no host is known to need more.
- DSK-35/36 (fixed VHD only): dynamic VHDs need allocation on write and
  fragment the card; users convert them on a computer.
- DSK-22, DSK-17, DSK-27, DSK-12, CFG-003/006: naming and file limits of the
  `bluescsi.ini` format; `spork.toml` (SCF-) replaces them.
- TAP-16/TAP-17 (no page 0Fh, disk pages on tapes): add page 0Fh with
  compression off when a trace shows a SCSI-3 host querying it; drop pages
  03h/04h for tapes if a host trips over them.
- TGT-102 (no VPD 83h): add it only when a host needs device identification;
  SPC-2 hosts fall back to page 80h.
- TGT-108/109, TAP-51/53 (setmarks), TAP-54 (partitions), TAP-57/64
  (BYTCMP), TAP-70, PRN-11, PRN-12, NET-24, NET-34, CDR-46, CDR-19: no host
  in the docs uses them.
- DSK-73 (SYNCHRONIZE CACHE without effect) stays correct as long as every
  write reaches the card before GOOD status. Any write-back caching added
  for throughput must make SYNCHRONIZE CACHE and FUA flush.

### Not class a, for reference

The limits with the largest effect are hardware-bound: no disconnect
(TGT-7), no arbitration (INI-010), no ATN or RST as initiator on v2
(INI-100, INI-018), Fast-20 floors (TGT-38), narrow only outside Ultra Wide.
The new board (`docs/hardware/new-board-requirements.md`, HW-11 to HW-15)
and MIX-1 to MIX-4 address them. Tagged queuing (TGT-55) depends on
disconnect and is assessed in `docs/research/tagged-queuing-hosts.md`.
