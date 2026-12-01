# Hardware-in-the-loop integration testing

Status: plan. Covers the test rig, its automation, the test groups with
their requirement mapping, and the rollout along `docs/roadmap.md`. The
first stage runs: a smoke suite on every push to `main`
(`docs/testing/hil-runner.md`).

Host tests (`cargo test`, PIO simulator, later the bus simulator of TST-2)
check protocol logic. The integration tests in this document check what only
real hardware shows: the PHY against a real host adapter, bus timing,
interoperability with real initiator stacks, the BIOS boot path, and long-run
stability. They implement TST-5 (hardware-in-the-loop in CI on a self-hosted
runner) and feed the coverage report of TST-3.

## Principles

- **Unattended.** A run starts from CI (push or nightly) and ends with a
  verdict and artifacts. No step needs a person at the rig. One-time rig
  setup (jumpers, adapter and mainboard BIOS settings, cabling) is manual and
  recorded in `hil/rig.toml`.
- **The test PC is host, runner and observer.** It carries the SCSI host
  adapter, runs the Forgejo runner, and has the debug probe and the logic
  analyzer attached. Hangs are recovered by the PC's hardware watchdog and by
  SWD resets of the board.
- **Defined start state.** Every job resets the board over SWD, reloads the
  `aic7xxx` driver and checks rig health before the first test.
- **Rig failures are not test failures.** Health checks classify problems as
  *rig* (infrastructure) or *test* (firmware) failures, and only test
  failures turn a commit red.

## Test hardware

### Test PC

| Item | Value | Consequence |
|---|---|---|
| Host | `weinberg-labor.huebner.org`, wired (`enp2s0`, Marvell 88E8056) | Reaches Forgejo directly; runner polls over HTTPS |
| Mainboard | ASUS P5K PRO, BIOS 1303, legacy BIOS boot; 2 × PCI, 2 × PCIe x16 (one x4 electrical), 2 × PCIe x1 | Second PCI slot available for a second host adapter |
| CPU, memory | Core 2 Duo E8500, 5.8 GiB | Runs the harness; firmware is built elsewhere |
| Storage | 1 TB SATA disk (Debian, an NTFS partition), SATA DVD writer | Debian on the SATA disk is the test OS |
| OS | Debian 12, kernel 6.1 (`aic7xxx`, `scsi_transport_spi` load) | Stock driver stack |
| Serial | `ttyS0`, 16550A at 3F8h | Optional diagnostic output of the boot payload |
| Watchdog | `iTCO_wdt` (ICH9R TCO v2), `/dev/watchdog` | systemd resets the PC on a kernel hang |
| Account | `hans` with passwordless sudo, member of `dialout` | Provisioning; the runner gets its own account |

### Host adapter

AHA-2940UW: AIC-7880, PCI ID 9004:8178, adapter BIOS 1.25, driver report
`Adaptec 2940 Ultra SCSI adapter`, `Ultra Wide Channel A, SCSI Id=7`.

- **Fast-20 synchronous** (SDTR period factor 12, 50 ns): the TGT-38 floors
  of both chips and the PLT-160 throughput targets are measurable.
- **16-bit wide:** the adapter sends WDTR to every target that it is set to
  negotiate wide with. The v2 board is narrow and must agree to width 0
  (TGT-43 to TGT-47).
- **Cabling and termination.** The board connects to the adapter's internal
  50-pin connector; the 68-pin connectors stay unused. With only the narrow
  segment in use, the adapter sits at one end of the bus and terminates both
  the low byte and the unused high byte: SCSISelect "Host Adapter SCSI
  Termination" set to Automatic, or Low ON / High ON (option names to be
  checked in BIOS 1.25). The board, at the other end of the ribbon,
  terminates with its on-board terminator.

### Board under test

One BlueSCSI v2 Desktop 50-pin board, jumpered for target mode (J10 on the
SEL receiver, J11 open), at the end of a 50-pin ribbon routed out of the PC
case.

Power, from the board netlist: TERMPWR (connector pin 26) feeds the on-board
5 V node through D1, the Berg connector through D2; jumper J8 (EPWR)
connects that node to the Pico VBUS (+5VP); jumper J7 (TERM_BCKF) back-feeds
TERMPWR through F3. The termination regulator runs from +5VP. In the rig:

- **J8 and J7 open.** The Pico, the transceivers and the termination
  regulator run from the Pico's USB port on the PC, so the board's power is
  exactly its USB power and the adapter's TERMPWR never back-feeds the PC's
  USB port.
- **On-board termination on** (board at the cable end).
- **SWD** wired to a Raspberry Pi Debug Probe on a PC USB port.

### Measurement instruments

| Instrument | Role | Interface |
|---|---|---|
| Digilent Analog Discovery 2 | Automated timing captures in CI | WaveForms SDK (`libdwf`, Python bindings) on Linux; 16 digital inputs at up to 100 MS/s |
| Intronix LogicPort | Manual deep timing work on all bus lines (34 channels) | Windows software |
| PicoScope | Manual analog signal integrity (edges, ringing, termination levels) | PicoScope software; Pico's Linux drivers support Ubuntu and openSUSE on x86-64 officially |

## Rig topology

```
   Forgejo (code.netzhansa.com)
        ▲  HTTPS, runner polls
        │
  ┌─────┴─────────────────────────────────────────────┐
  │ Test PC weinberg-labor: Debian 12 on SATA disk     │
  │  forgejo-runner (label hil-scsi:host)              │
  │  harness, probe-rs, WaveForms SDK, sg3-utils       │
  │                                                    │
  │  PCI: AHA-2940UW, ID 7, internal 50-pin            │
  │  USB ─────────────┬──────────────┬─────────────┐   │
  └───────┬───────────┼──────────────┼─────────────┼───┘
          │           │              │             │
          │     Debug Probe    Analog Discovery 2  │  SD mux (milestone 2)
          │           │ SWD          │ 16 DIO      │     │ microSD
          │           │              │             │     │
          │ 50-pin    │              │             │ USB power + data
          ▼           ▼              ▼             ▼     ▼
   ═[2940UW]═════════════════════[LA tap]════[v2 board, ID 3, term. on]
```

## Automation building blocks

### Runner and harness

`forgejo-runner` runs on the PC in host mode (label `hil-scsi:host`,
capacity 1) as a dedicated user `hil` in the groups `dialout`, `plugdev` and
`disk` (for `/dev/sg*`), with sudo rights limited to `grub-reboot`,
`systemctl reboot`, `modprobe`/`rmmod aic7xxx` and writes below
`/sys/class/spi_transport` and `/sys/class/scsi_host`. It is registered on
the `scsi-spork` repository only, and only `push` to `main`, `schedule` and
`workflow_dispatch` reach it. Its `shutdown_timeout` is set so a stopping
runner finishes the current job before it exits (the reboot sequence below
depends on this).

Firmware and boot payloads are built on the existing amd64 runner and handed
over as workflow artifacts; the PC builds nothing but the harness's Python
environment.

The harness is a Python package with pytest (`hil/`). Python gives JUnit
output, per-test timeouts, markers for quarantine and retries, and direct use
of the WaveForms SDK. Every external command runs with a timeout.

### Test OS state

The installed Debian is the test OS. `hil/pc/provision.sh` brings it to a
defined state idempotently: package list (`sg3-utils`, `lsscsi`, `fio`,
`sdparm`, `mt-st`, `python3-venv`, `grub-pc`), WaveForms and Adept runtime,
`probe-rs` (release binary), `forgejo-runner`, udev rules for the probe, the
analyzer and the SD mux, the systemd units below, the GRUB entries, and
`/etc/systemd/system.conf` with `RuntimeWatchdogSec=30s` and
`RebootWatchdogSec=10min`. Kernel and driver packages are held, so updates
happen deliberately. G0 records kernel version, package versions and the
provisioning commit in every report and fails as a rig failure when they
differ from `hil/rig.toml`.

### Board firmware, logs and recovery

- **Flash:** `probe-rs download --chip RP2040|RP235x` with the CI artifact,
  then reset.
- **Log:** `probe-rs attach` streams defmt over RTT into a per-test log file.
  Test builds use a 32 KiB RTT buffer, so log output produced while no host
  reads it (across a PC reboot) is still there when the harness re-attaches.
  From milestone 2 on, the harness also collects `log.txt` and `lastlog.txt`
  from the SD card (PLT-072).
- **Hang:** silence on RTT combined with SCSI timeouts. The harness halts the
  core over SWD, saves registers and the defmt backtrace, then resets the
  board. A reset returns all bus GPIOs to inputs, which releases the bus.
- **Unexpected reboot:** a boot banner in the RTT stream during a test fails
  that test (watchdog resets, PLT-130 onward).
- **Safe state at shutdown:** `spork-hil-safe.service` runs at every PC
  shutdown. Unless a boot test is armed, it resets the board and holds the
  core halted over SWD, so the board stays off the bus during POST and the
  adapter BIOS scan.

### PC recovery

| Symptom | Detection | Action |
|---|---|---|
| Board hang or panic | RTT silent, probe-rs reports a fault, SCSI timeouts | Save core state; SWD reset; re-attach RTT |
| Bus hang (BSY or phase stuck) | `sg_*` timeouts, Linux error-handler messages | SWD reset of the board; `sg_reset -b`; `rmmod aic7xxx; modprobe aic7xxx` |
| Kernel hang | none needed | TCO watchdog resets the PC after 30 s; Debian boots, the runner reconnects |
| Hang during a reboot (POST, boot payload) | none needed | TCO watchdog armed by `RebootWatchdogSec`, if it survives POST (setup check S3) |
| Previous boot ended by the watchdog | `spork-hil-resume.service` finds no clean-shutdown marker | Recorded; the next job reports it as a rig event |

### BIOS-level tests without an observer

INT13 tests run on the PC itself. A boot payload on the emulated disk does
the checks, stores the results on the emulated disk, and boots Debian from
the SATA disk; the next CI job reads the results with sg3-utils.

**Boot payload** (`hil/payloads/bootprobe`, NASM). LBA 0 holds an MBR stage
that loads stage 2 from LBA 1–15 via INT13 (itself the first test). Stage 2:

1. Queries INT13 AH=08h (geometry) and AH=41h (extensions).
2. Reads pattern sectors (each encodes its LBA and a checksum) with AH=02h
   (CHS) and AH=42h (extended), including multi-sector and track-crossing
   reads.
3. Writes and reads back a scratch area with AH=03h and AH=43h.
4. Writes a result block at LBA 16: magic, run ID, per-check status, BIOS
   return codes, geometry, tick counts. It also prints the same lines to COM1
   for manual diagnosis.
5. Loads LBA 0 of drive 81h (the SATA disk) to 0000:7C00h and jumps to it
   with DL=81h. If that sector has no boot signature, it resets the PC through
   the keyboard controller.

Every step has a time limit taken from the BIOS tick counter. Debian's GRUB
finds its files and the root file system by UUID, so it starts correctly
from drive 81h (setup check S4).

**BIOS configuration.** The adapter BIOS lists the emulated disk as an INT13
drive only when a boot test puts it there:

| Setting | Value | Reason |
|---|---|---|
| SCSISelect: Host Adapter BIOS | Enabled | INT13 services for SCSI disks |
| SCSISelect: Boot Target ID | 0 | Boot tests put the disk on ID 0 |
| SCSISelect: Include in BIOS Scan | Yes for ID 0, No for IDs 1–6 | Data tests on ID 3 never become INT13 drives |
| SCSISelect: Send Start Unit Command | Yes for ID 0 | Exercises START STOP UNIT at POST |
| SCSISelect: BIOS Support for Int 13 Extensions | Enabled | AH=41h/42h/43h tests |
| SCSISelect: Initiate Sync / Wide Negotiation | Yes / Yes | SDTR and WDTR at every selection by the BIOS |
| P5K BIOS: Hard Disk Drives order | SCSI disk first, SATA disk second | The emulated disk becomes drive 80h when present |
| P5K BIOS: Boot Device Priority | Hard disk first | Boots drive 80h |
| P5K BIOS: Restore on AC Power Loss | Power On | Unattended restart after a power cut |

Without a disk on ID 0 the adapter BIOS installs no drive, so the SATA disk
is drive 80h and Debian boots normally. A boot test always writes the
payload before it places the disk on ID 0, and both the arming step and
`spork-hil-safe.service` read back LBA 0 and verify the payload signature
before the reboot; on a mismatch the board is reset and the boot test fails
without rebooting into an unbootable disk.

Setup checks, run once when the rig is built and after any BIOS change:

| Check | Expected | Otherwise |
|---|---|---|
| S1 | With a disk on ID 0, the P5K BIOS 1303 keeps the SCSI disk ahead of the SATA disk in its hard disk order after a POST without that disk | Standing configuration switches to the GRUB path below |
| S2 | The board keeps USB power across a warm reboot of the PC | Add the powered hub (upgrades) |
| S3 | The TCO watchdog keeps running through POST (a deliberately hanging payload resets the PC) | Add the smart plug (upgrades) |
| S4 | Debian boots when chained from the payload with DL=81h | Payload resets the PC instead, and the GRUB path is used |

**GRUB path.** If S1 or S4 fails, the hard disk order stays SATA first, the
adapter BIOS scans ID 3 as well, and boot tests use a GRUB one-shot entry
(`grub-reboot hil-int13`, `GRUB_DEFAULT=saved`) that runs `drivemap -s (hd0)
(hd1)` and `chainloader (hd1)+1`. The payload then sees the emulated disk as
drive 80h through the adapter's INT13 services exactly as in a BIOS boot, and
its jump to drive 81h reaches the SATA disk through the same mapping.

### Jobs across a reboot

A boot test needs a PC reboot, and no job survives a reboot of its own
runner. A boot test is therefore two jobs of the same workflow:

1. **`hil-boot-arm`:** flashes the firmware, writes payload and pattern image
   to the emulated disk, verifies LBA 0, writes
   `/var/lib/spork-hil/pending.json` (run ID, test, boot ID, deadline) and
   finishes with `systemctl start --no-block spork-hil-reboot.service`.
   That unit stops `forgejo-runner` (which first finishes the current job and
   stops polling, so no further job starts) and reboots.
2. **Boot:** the payload runs, writes its result block and boots Debian.
3. **`spork-hil-resume.service`** (ordered before `forgejo-runner.service`):
   when a pending file exists and the boot ID changed, it attaches to the
   board, saves the RTT log, reads the result block with `sg_dd`, places the
   disk back on ID 3 or halts the board, and writes
   `/var/lib/spork-hil/results/<run>.json`.
4. **`hil-boot-check`** (`needs: hil-boot-arm`): picked up when the runner is
   back; reads the results file, asserts, cross-checks the scratch sectors
   from Linux, and uploads the artifacts. It fails as a rig failure when the
   results file is missing after the deadline.

### Logic analyzer

The Analog Discovery 2 sits on a passive 50-pin IDC breakout in the ribbon
between adapter and board. Its digital inputs are 3.3 V CMOS; the
single-ended bus idles at the terminator voltage (about 2.85 V) and is
asserted near 0 V, which these inputs read directly. The harness drives it
through the WaveForms SDK with hardware triggers on bus patterns.

The AD2 has 16 inputs for 18 bus lines, so captures use profiles:

| Profile | Lines | Rate | Measures |
|---|---|---|---|
| Control | REQ, ACK, BSY, SEL, ATN, MSG, C/D, I/O, RST, DB0–DB6 | 100 MS/s | Selection response, ATN sampling, phase sequencing, bus free, RST glitch filter |
| Data | DB0–DB7, DBP, REQ, ACK, BSY, SEL, MSG, C/D, I/O | 100 MS/s | Data setup before REQ, sampling after ACK, synchronous REQ period and offset |
| Overview | Control profile | 1–10 MS/s | Whole commands and resets in one capture |

At 100 MS/s the resolution is 10 ns: enough for the asynchronous timings of
TGT-8, TGT-13 to TGT-15 and TGT-22 to TGT-26 and for synchronous periods,
and coarse for the Fast-20 setup and pulse-width targets of TGT-28, which go
to manual LogicPort and PicoScope measurements. The capture buffer is 4 Ki
samples per channel in the default device configuration (41 µs at
100 MS/s); larger buffers come from alternate device configurations
(sizes to be checked with the SDK on this unit). Captures are stored as
artifacts and converted by the planned trace decoder crate
(`docs/architecture.md`) into timing figures checked against each
requirement with the analyzer's resolution as margin.

## What the rig exercises

### Linux and aic7xxx

| Area | Tools and interfaces |
|---|---|
| Discovery | Driver load (bus reset unless `no_reset`), LUN scan, `/sys/class/scsi_host/host<N>/scan`, device delete and rescan, `lsscsi -t -L` |
| Commands | `sg_inq` (standard and VPD), `sg_turs -n`, `sg_readcap`, `sg_requests`, `sg_luns`, `sg_modes`, `sg_senddiag`, `sg_read_buffer`, `sg_write_buffer`, `sg_raw` for arbitrary CDBs (`-r` data in, `-s` data out, `-t` timeout, `-n` no sense) |
| Logging | `scsi_logging_level` logs every command to the kernel log |
| Negotiation | `/sys/class/spi_transport/target<H>:0:<ID>/` attributes `period` (written in ns), `offset`, `width`, `min_period`, `max_offset`, `max_width`, `revalidate`; current agreement in `/proc/scsi/aic7xxx/<host>` (User/Goal/Curr per target) |
| Domain validation | Runs on first configure and on `revalidate`: wide test, then repeated INQUIRY at the maximum negotiated rate with data compare, stepping the period down on mismatch and ending in asynchronous mode. The WRITE/READ BUFFER echo-buffer test runs only after DT negotiation, which the 2940UW does not perform |
| Resets | `sg_reset -d` (BUS DEVICE RESET), `-t` (target reset), `-b` (bus reset), `-H` (adapter reset); `aic7xxx` delivers ABORT and BUS DEVICE RESET by asserting ATN while the target is connected |
| Parity | Enabled in SCSISelect; the adapter answers parity errors in DATA IN with INITIATOR DETECTED ERROR |
| Data | `fio` with `--direct=1 --verify=crc32c --verify_fatal=1`, `sg_dd` for throughput without the page cache, `dd` for the PLT-160 measurement method |
| Driver options | `aic7xxx=` string: `verbose`, `no_reset`, `seltime:N`, `extended`, `periodic_otag`, `pci_parity`, `tag_info`, `global_tag_depth`, `dv` |

ABORT and BUS DEVICE RESET need a command that is still connected when the
host's timeout expires. The board's error injection (DIA-4, delayed REQ)
stalls a chosen command; `sg_raw -t 2` then drives the Linux error handler
through abort, device reset and bus reset, and the test checks the board's
log and state afterwards.

### Other initiator stacks

| Stack | Unattended path | Adds |
|---|---|---|
| FreeDOS + INT13 | GRUB one-shot entry booting a FreeDOS floppy image through syslinux `memdisk` (drive 00h, so the SCSI disk keeps its number); the DOS test program writes its results to the result block, then reboots | INT13 tests from a running DOS |
| DOS + ASPI | Same, with Adaptec `ASPI8DOS.SYS` supplied locally and never committed | ASPI command path |

### Gaps and how to close them

| Not covered | Requirements affected | Closing it |
|---|---|---|
| SCSI-1/SASI hosts, selection without arbitration and without ATN | TGT-11, TGT-18, TGT-20, SAS- | Trace replay (TST-6); vintage hosts later |
| Host quirk modes (Apple, OMTI, Xebec, VMS, X68000, EWSD, PC-98, AS/400) | TGT-113 to TGT-130 and section 16 | Trace replay; real hosts where available, recorded with the logic analyzer |
| Multiple initiators | TGT-5, TGT-77, TGT-86 to TGT-89 per initiator, TGT-90 to TGT-94 | Second AHA-2940 (ID 6, BIOS disabled) in the second PCI slot |
| PPR | TGT-48 | Needs an Ultra160 adapter (AIC-7892, e.g. AHA-29160) |
| Parity errors and stalls caused by the host | TGT-58, TGT-66, TGT-30 | Second v2 board as initiator with error injection (DIA-2) |
| Linked commands | TGT-69, TGT-70 | Linux never issues them; `sg_raw` with LINK set runs as an exploratory test recording the adapter's behavior; conformance from DIA-2 |
| Both chips in one run | All | Second v2 board with the other Pico module on ID 4 |
| Initiator mode needs a target and an idle host adapter | INI- | Second v2 board or a real disk as target, `aic7xxx` unloaded |
| Mixed initiator/target, arbitration, reselection | MIX-, TRC-, ACS- | New board (milestone 10) |
| Tape on real hosts | TAP- host profiles | Linux `st` covers the command set; TAMOS on the Nixdorf 8870 stays a manual check |

## Test groups

Test files live under `hil/tests/`; each test name starts with the
requirement IDs it covers (`test_tgt_35_sdtr_reply_offset`), which is how the
TST-3 coverage report picks them up.

| Group | Content | Requirements | Milestone | Suite |
|---|---|---|---|---|
| G0 Rig health | Probe and AD2 present, adapter identity (PCI ID, driver banner), OS state matches `rig.toml`, previous boot clean, board banner on RTT, scan with the board halted finds no devices | — | 0 | every job |
| G1 Bus basics | Scan finds exactly the configured IDs, INQUIRY data, LUN 1–7 report 7Fh, power-on unit attention on first TUR, repeated TUR, driver reload | TGT-1 to TGT-3, TGT-10, TGT-15, TGT-16, TGT-19, TGT-53, TGT-74, TGT-86, TGT-87, TGT-95 to TGT-101 | 1 | smoke |
| G2 Command set | `sg_raw` sweeps over all CDB groups and lengths, unknown opcodes, REQUEST SENSE, SEND DIAGNOSTIC, READ/WRITE BUFFER modes, REPORT LUNS, RESERVE/RELEASE, MODE SENSE/SELECT framework | TGT-63 to TGT-68, TGT-71 to TGT-112, TGT section 14 | 1 (generic), 3 (disk) | nightly |
| G3 Data integrity | Pattern read verify, `fio` random write/verify, maximum transfer lengths, READ/WRITE 6 and 10 boundaries | TGT-21 to TGT-26, DSK section 4 | 1 (RAM disk), 3 | smoke (short), nightly |
| G4 Negotiation | WDTR answered with width 0; SDTR sweep from asynchronous to Fast-20 through `period`/`offset`, agreement read from `/proc/scsi/aic7xxx`; domain validation result; renegotiation after resets | TGT-27, TGT-35 to TGT-47, TGT-38 floors per chip and clock | 1 (asynchronous agreement), 1b (sync) | nightly |
| G5 Reset and recovery | Bus reset in each BRD-1a sensing mode, unit attention after reset, BUS DEVICE RESET, ABORT via DIA-4 stall, adapter reset, board reset mid-command, PC reboot with the board running | TGT-29, TGT-31 to TGT-34, TGT-51, TGT-52, TGT-54, BRD-1a, DIA-4 | 1 | nightly |
| G6 Parity | Parity on and off in the board configuration; board-injected DATA IN parity error answered by INITIATOR DETECTED ERROR, retry succeeds | TGT-51, TGT-58, DIA-4 | 1 (needs DIA-4) | nightly |
| G7 Timing | AD2 captures per profile: selection response, BSY-to-ATN sample, data setup before REQ, sampling after ACK, bus free, phase-change delays, sync REQ period, RST glitch filter | TGT-8, TGT-13 to TGT-15, TGT-22 to TGT-26, TGT-28 (period), TGT-31 | 1, 1b | nightly |
| G8 Throughput | Sequential `dd`/`sg_dd` read and write per negotiated rate; trend across nights | PLT-160 | 1b, 3, 4 | nightly |
| G9 Configuration and SD | Configuration variants written through the SD mux: image discovery and naming, per-device keys, presets, RAW fallback, `log.txt` rotation | CFG-001 to CFG-140, DSK-12 to DSK-47, PLT-050 to PLT-072 | 2 | nightly |
| G10 BIOS and INT13 | Boot payload over the RAM disk (milestone 1 test build with the disk on ID 0) and over SD images of several sizes and geometries; START UNIT at POST; FreeDOS INT13 tests | DSK section 3, DSK section 4, milestone 3 | 1 (RAM disk), 3 | nightly |
| G11 Soak | Mixed random I/O with verify for 2 h, periodic bus resets and renegotiation; zero errors, no board watchdog resets | DSK-, TGT-30, PLT-130 | 3 | nightly |
| G12 Device classes | Tape through Linux `st`/`mt` (write, read, space, filemarks, EOD), CD-ROM through `sr` (TOC, reads, El Torito boot via the adapter BIOS), removable media change | TAP-, CDR-, DSK section 5 | 5, 6 | nightly |
| G13 USB and update | MSC exposes the card, CDC console commands, firmware update from SD | PLT-100 to PLT-120 | 7 | nightly |
| G14 Network | DaynaPORT vendor commands over `sg_raw`, Wi-Fi association, web interface | NET-, WEB- | 8 | nightly |

The RP2040 throughput target in PLT-160 (at least 10.2 MB/s with Fast-20
negotiated) exceeds the bus rate at the TGT-38 RP2040 floor of period 30
(120 ns, 8.3 MB/s). G8 reports the measured value against both until the
requirements are reconciled.

The RAM disk's contents survive a PC warm reboot as long as the board keeps
power (setup check S2), which lets G10 run from milestone 1 on.

## Rollout

| Phase | Roadmap | Content | Exit criterion |
|---|---|---|---|
| 0 Rig | before milestone 1 | Provisioning, runner, probe, AD2, BIOS settings, setup checks S1–S4 (S1, S3 and S4 with a payload on a spare USB stick or a real SCSI disk if one is at hand, otherwise in phase 1), G0 | G0 green ten jobs in a row |
| 1 Bring-up | milestone 1 | First light with the RAM disk on ID 3, run by hand through the harness's interactive mode; then G1, G3, G5 and G7 asynchronous in CI; G10 with the RAM disk | Board answers INQUIRY reliably; smoke suite on every push |
| 1b Sync | milestone 1 (sync) | G4 sweep up to Fast-20, G7 synchronous, G8 | TGT-38 floors measured |
| 2 Storage | milestone 2 | SD mux; G9 | Configuration matrix green nightly |
| 3 Disk | milestone 3 | G2 disk commands, G10 with SD images, FreeDOS, G11 soak | Boot payload passes nightly |
| 4 Load | milestone 4 | G8 trends and G7 under load feed `docs/research/core-allocation.md` | Baseline recorded |
| 5+ | milestones 5–10 | G12 to G14 as the features land | Per milestone |

## Repository layout

```
hil/
  rig.toml             rig description: device serials, IDs, adapter identity, OS state
  rig/                 Python package: probe, analyzer, sdmux, scsi, boot, reports
  tests/               pytest suites per group, conftest with fixtures
  images/              generators for emulated-disk and SD contents: configs, pattern images
  payloads/            bootprobe (NASM), DOS test programs
  pc/                  provisioning script, systemd units, GRUB entries, runner config
.forgejo/workflows/
  hil.yml              hardware tests
```

## CI integration

`hil.yml`:

- **Triggers:** `push` to `main` (smoke suite), `schedule` nightly (full
  suite and soak), `workflow_dispatch` with inputs for suite and groups.
- **Jobs:**
  1. `build` on `[self-hosted, netzhansa, amd64]`: firmware for the board's
     chip (normal and test builds), boot payload, DOS programs; uploaded as
     artifacts.
  2. `hil` on `[hil-scsi]`, `needs: build`: G0, then the selected groups.
     Timeout 30 min for smoke, 4 h for nightly; the runner's job timeout is
     raised to match.
  3. `hil-boot-arm` and `hil-boot-check` (nightly, `needs: hil`): the boot
     test across a reboot, as described above.
- **Concurrency:** one group for the rig; nightly runs are never cancelled.
  A newer push waits for a running smoke job instead of cancelling it.
- **Artifacts** (always uploaded, also on failure): JUnit XML, a Markdown
  summary (also printed to the job log), RTT logs per test, SD-card logs,
  kernel log, `/proc/scsi/aic7xxx` snapshots, analyzer captures with decoded
  timing CSV, boot result blocks, recovery log, OS state and firmware commit.
- **Coverage:** each run writes the requirement IDs of passed tests to
  `coverage-hil.json`, which the TST-3 report merges with host-test coverage.

### Flaky hardware

- **Classification.** The harness exits with distinct codes for test
  failure and rig failure. The workflow retries a job once on a rig failure,
  after an SWD reset of the board and a driver reload.
- **Retries.** Tests do not retry by default. A test marked `flaky` reruns
  once after a recovery step, and the rerun is reported.
- **Quarantine.** A test marked `quarantine` runs and reports, but does not
  fail the job. Quarantining needs a reason and a tracking issue; the nightly
  summary lists all quarantined tests.
- **Health checks** run before every group, so a broken component stops the
  run early with a precise rig error.
- **Statistics.** The nightly summary lists retries, recoveries, watchdog
  resets and per-test failure rates over the last 30 runs.

## Purchases

| Item | When | Price (approx.) |
|---|---|---|
| Raspberry Pi Debug Probe (or a spare Pico flashed with the `debugprobe` firmware) | Now | 12 € (Pico: 5 €) |
| Passive 50-pin IDC breakout for the AD2, and a 50-pin ribbon long enough to leave the case, if not at hand | Now | 15 € |
| SDWire-class microSD multiplexer (e.g. Badgerd SDWireC) | Milestone 2 | 40 € (check current price) |

## Upgrades

| Upgrade | Add when | Price (approx.) |
|---|---|---|
| Powered USB hub with per-port power switching (uhubctl-compatible, checked against the uhubctl list) | The board loses power during a PC reboot (S2), or a board hang survives an SWD reset | 30–60 € |
| Smart plug with local API for the PC | The TCO watchdog does not cover POST (S3), or a hang during POST or the payload occurs | 25 € |
| Second AHA-2940 (U or UW) in the second PCI slot | Multi-initiator tests (TGT-77, TGT-90 to TGT-94) are due | 25 € used |
| Second v2 board with the other Pico module | Both chips per run, or DIA-2 initiator tests | board cost |
| External active terminator | A second device joins the bus behind the board | 25 € |
| Separate controller (e.g. Raspberry Pi) | Tests need the PC powered off, e.g. initiator mode against a real disk without an active host adapter | 120 € |
| Network boot of the PC from the controller | Drift of the installed Debian becomes a problem, or several OS stacks run nightly | none beyond the controller |
| One SD mux per board | More than one board is in the rig | 40 € each |
| Pico as USB HID keyboard | Tests need different SCSISelect settings | 5 € |

## Open questions

1. Which Pico module is on the rig board (Pico, Pico W, Pico 2, Pico 2 W),
   and are its SWD pins accessible (Pico H connector or soldered pads)?
2. Does the NTFS partition hold a Windows installation that must stay
   bootable? The GRUB settings (`GRUB_DEFAULT=saved`, one-shot entries) and
   the hard disk order change how the PC boots.
3. May a hardware runner be registered on the `scsi-spork` repository, and
   which time window suits the nightly run (the PC stays on for it)?
4. Where does the board sit relative to the PC: is routing the 50-pin ribbon
   out of the case (open slot cover) acceptable?
5. Is a licensed copy of the Adaptec DOS ASPI driver available for the DOS
   ASPI tests?
6. Which vintage hosts are available later for trace capture (TST-6)?
