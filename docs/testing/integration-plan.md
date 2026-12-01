# Hardware-in-the-loop integration testing

Status: plan. Covers the test rig, its automation, the test groups with
their requirement mapping, and the rollout along `docs/roadmap.md`.

Host tests (`cargo test`, PIO simulator, later the bus simulator of TST-2)
check protocol logic. The integration tests in this document check what only
real hardware shows: the PHY against a real host adapter, bus timing,
interoperability with real initiator stacks, the BIOS boot path, and long-run
stability. They implement TST-5 (hardware-in-the-loop in CI on a self-hosted
runner) and feed the coverage report of TST-3.

## Principles

- **Unattended.** A run starts from CI (push or nightly), sets up every
  component from a known state, and ends with a verdict and artifacts. No
  step needs a person at the rig. One-time rig setup (jumpers, adapter BIOS
  settings, cabling) is manual and documented in the rig description.
- **Outside-in verdicts.** All assertions run on the controller. The test PC
  and the device under test (DUT) are observed through channels that keep
  working when either of them hangs: power state, serial console,
  netconsole, SWD/RTT.
- **Every run starts cold.** Both the PC and the DUT are power-cycled at the
  start of a run, so a run never inherits state from the previous one. This
  also makes cancelling a run safe.
- **Rig failures are not test failures.** Health checks before and during a
  run classify problems as *rig* (infrastructure) or *test* (firmware)
  failures, and only test failures turn a commit red.

## Test hardware

### Host PC

| Part | Fact | Consequence |
|---|---|---|
| Mainboard ASUS P5K Pro (Intel P35, ICH9R) | 2 × PCI 2.2, 2 × PCIe x16 (one x4 electrical), 2 × PCIe x1 | Room for two AHA-2940 cards (multi-initiator tests); graphics card in PCIe |
| Onboard LAN Marvell 88E8056 | PXE listed in the board specification | Network boot of the test OS (Linux driver `sky2`) |
| Internal COM header | 1 × COM connector | Serial console and the BIOS-level result channel |
| BIOS (AMI, P5K series) | "Restore on AC Power Loss" with Power Off / Power On / Last State | Set to Power On: an AC cycle from the smart plug boots the PC |
| ICH9 TCO watchdog | Linux `iTCO_wdt` | Reboot on kernel hang without the controller |
| No integrated graphics (P35) | A graphics card is present | Video capture of BIOS screens needs that card's output |

ASUS documents that the power-loss restore only triggers from a fully
powered-off state; the controller keeps AC off for 30 s per cycle.

### Adaptec AHA-2940 family

The variant decides the fastest synchronous rate and whether wide
negotiation is exercised. Data from the Linux `aic7xxx` documentation and
PCI table:

| Card | Chip | PCI ID (vendor:device) | Max sync (SE) | Width | Notes for this project |
|---|---|---|---|---|---|
| AHA-2940 | AIC-7870 | 9004:7178 | Fast-10 (10 MB/s) | 8 | Sync tests up to Fast-10 only; TGT-38 Fast-20 floors and PLT-160 targets out of reach |
| AHA-2940W | AIC-7870 | 9004:7178 | Fast-10 | 16 | Sends WDTR: covers TGT-43 to TGT-47 |
| AHA-2940U | AIC-7880 | 9004:8178 | Fast-20 (20 MB/s) | 8 | Full narrow coverage, Fast-20 floor tests |
| AHA-2940UW (also UW Pro) | AIC-7880 | 9004:8178 / 9004:8778 | Fast-20 | 16 | Full narrow coverage plus WDTR; has an internal 50-pin connector |
| AHA-2940AU | AIC-7860 | 9004:6178 | Fast-20 | 8 | Like 2940U; reduced SCSISelect (unverified) |
| AHA-2940U2W | AIC-7890 | 9005:0010 | Fast-20 on a single-ended bus (Ultra2 needs LVD) | 16 | Internal 50-pin SE connector; behaves as an Ultra wide card with narrow SE devices |

Identifying the card takes one boot of the test image:

1. Label on the bracket or PCB and the chip marking (AIC-78xx).
2. POST banner of the adapter BIOS (needs the video capture or a one-time
   look at the screen).
3. `lspci -nn` (PCI ID above), `dmesg | grep -i aic` (the driver prints e.g.
   `aic7880: Ultra Wide Channel A, SCSI Id=7, 16/253 SCBs`),
   `/proc/scsi/aic7xxx/<host>` (per-target User/Goal/Curr negotiation),
   `/sys/class/spi_host/host<N>/signalling` and
   `/sys/class/spi_transport/target<H>:0:<ID>/min_period`.

The rig health check records these values and fails the run as a rig failure
if they change. A plain 2940 or 2940W limits synchronous coverage to Fast-10;
a used 2940U or 2940UW closes that gap cheaply (shopping list).

### Device under test

Two BlueSCSI v2 Desktop 50-pin boards, jumpered for target mode (J10 on the
SEL receiver, J11 open):

| DUT | Module | SCSI ID | Purpose |
|---|---|---|---|
| A | Pico (RP2040) | 3 | Milestone-1 bring-up configuration, RP2040 builds |
| B | Pico 2 (RP2350) | 4 | RP2350 builds |

Both stay on the bus permanently; a test addresses one of them, the other is
powered off or idle. A third board jumpered for initiator mode joins at
milestone 9.

Power arrangement, from the board netlist: TERMPWR (connector pin 26) feeds
the on-board 5 V node through D1, the Berg connector through D2; jumper J8
(EPWR) connects that node to the Pico VBUS (+5VP), jumper J7 (TERM_BCKF)
back-feeds TERMPWR through F3. The termination regulator runs from +5VP.
In the rig:

- **J8 and J7 open.** The Pico, the transceivers and the termination
  regulator are powered only from the Pico USB port, so switching that USB
  port power-cycles the whole DUT. The host adapter's TERMPWR cannot keep a
  DUT alive, and the DUT cannot back-power a USB hub port.
- **On-board termination off.** The bus is terminated by the host adapter
  at one end and an external active terminator at the other (powered from
  the adapter's TERMPWR), so the bus stays correctly terminated while a DUT
  is powered off. The 74LVT245/74LVT125 bus parts support partial power-down
  (I_off), so an unpowered DUT does not load the bus.
- Each Pico's SWD is wired to its own Raspberry Pi Debug Probe.
- Each microSD slot carries the DUT end of an SD multiplexer.

## Rig topology

```
                     Forgejo (code.netzhansa.com)
                                 ▲ HTTPS (runner polls)
                                 │
   home LAN ── eth0 ──┬──────────┴───────────────────────────────┐
                      │  Controller: Raspberry Pi 5              │
   Shelly plug ◄──────┤  forgejo-runner (hil-scsi:host)          │
   (PC mains)         │  dnsmasq DHCP/TFTP, HTTP, netconsole sink│
                      │  probe-rs, usbsdmux, ykushcmd, sigrok-cli│
                      └──┬──────────┬──────────┬──────────┬──────┘
             USB-Ethernet│  USB-RS232│      USB │       USB│
             (test LAN)  │   (COM1)  │          │          │
                         ▼           ▼          │          │
   ┌──────────────────────────────────────┐     │          │
   │ Test PC: ASUS P5K Pro, diskless      │     │          │
   │ PXE → Linux / FreeBSD / FreeDOS /    │     │          │
   │       INT13 boot of the DUT disk     │     │          │
   │ AHA-2940, ID 7   (2nd 2940, ID 6)    │     │          │
   └───────────┬──────────────────────────┘     │          │
               │ 50-pin SE SCSI                 │          │
               ▼                                ▼          ▼
   ═══[2940]═══[DUT A ID 3]═══[DUT B ID 4]═══[LA tap]═══[active terminator]
                  ▲   ▲   ▲      ▲   ▲   ▲       ▲
                  │   │   │      │   │   │       └─ DSLogic (USB)
                  │   │   │      │   │   └─ SD mux B (USB)
                  │   │   │      │   └─ Debug Probe B (USB)
                  │   │   │      └─ YKUSH3 port 2 (power + USB data)
                  │   │   └─ SD mux A (USB)
                  │   └─ Debug Probe A (USB)
                  └─ YKUSH3 port 1 (power + USB data)

   Optional on the controller: HDMI capture of the PC's graphics output,
   USB HID keyboard Pico on the PC, optocoupler on the front-panel header.
```

The controller has two network interfaces: `eth0` to the home LAN (Forgejo,
smart plug) and a USB-Ethernet adapter on a point-to-point test LAN to the PC.
dnsmasq serves DHCP only on the test LAN, so PXE never touches the home
network.

The SCSI cable leaves the PC through the adapter's external connector (an
HD50-to-IDC50 cable; the external connector type depends on the variant) to
a 50-pin ribbon with connectors for both DUTs, the logic-analyzer tap, a
spare position, and the active terminator at the far end.

## Automation building blocks

### Orchestration

The controller is a Raspberry Pi 5 running `forgejo-runner` in host mode
(label `hil-scsi:host`, capacity 1), registered on the `scsi-spork`
repository only. It owns every control channel, so test logic and verdicts
survive a hang of the PC or the DUT. Firmware is built on the existing amd64
runner and handed to the controller as a workflow artifact; the controller
builds nothing heavier than the test harness.

The harness is a Python package with pytest (`hil/`, see "Repository
layout"). Python gives JUnit output, per-test timeouts, markers for
quarantine and retries, and direct use of the vendor tools (`usbsdmux`,
`ykushcmd`, `sigrok-cli`, `probe-rs`). Commands on the PC run over SSH with
a timeout on every call.

### Power control

| Target | Device | Control |
|---|---|---|
| PC | Shelly smart plug (Gen2+ with local RPC API and power metering) | `http://<plug>/rpc/Switch.Set?id=0&on=false`; `Switch.GetStatus` reports watts, which tells off / idle / running |
| DUT A, DUT B (later C) | Yepkit YKUSH3, one port per DUT | `ykushcmd ykush3 -d <port>` / `-u <port>`; ports default off (`-c`) so a controller reboot leaves DUTs unpowered |
| PC soft power and reset (optional) | Optocoupler board on the front-panel PWR and RESET pins, PWR LED to a Pi GPIO | Faster reset than an AC cycle; LED sense confirms state |

The YKUSH3 passes USB data through, so the same cable later carries the DUT's
USB mass storage and serial console (milestone 7).

### Test PC operating system

The PC is diskless. Its BIOS boot order is network first, then the SCSI
adapter. PXE loads iPXE, which fetches a per-run script from the controller.
The script selects what the PC boots:

| Boot target | Mechanism | Use |
|---|---|---|
| Linux test image | iPXE loads kernel and initramfs; root is a squashfs fetched over HTTP with a tmpfs overlay | Main test stack; identical state on every boot |
| FreeBSD | mfsBSD image booted by iPXE (unverified with this board) | Second initiator stack (`ahc`, `camcontrol`) |
| FreeDOS | Floppy image through syslinux `memdisk` (drive 00h, so the SCSI disk stays 80h) | INT13 tests from DOS, ASPI tests |
| Emulated disk | `sanboot --no-describe --drive 0x80` | INT13 boot of the DUT image through the Adaptec BIOS |

The Linux image is built reproducibly from `hil/pc-image/` (Debian with
`mmdebstrap`, then `mksquashfs`), versioned by content hash and recorded in
every test report. It contains `sg3_utils`, `lsscsi`, `sdparm`, `fio`, `mt-st`,
`pciutils`, `openssh-server` with the controller's key, and builds
`aic7xxx` as a module so tests can reload it. Kernel command line:
`console=ttyS0,115200 console=tty0 netconsole=…@<controller>/… panic=10
softlockup_panic=1 aic7xxx.aic7xxx=verbose`. The `iTCO_wdt` watchdog runs
under systemd with a 60 s timeout.

The `aic7xxx` driver is in current mainline Linux (`drivers/scsi/aic7xxx`,
checked on the kernel.org tree on 2026-12-01); the FreeBSD `ahc(4)` driver
received commits in 2025 and is present in FreeBSD 14.3.

### DUT firmware, logs and recovery

- **Flash:** `probe-rs download --chip RP2040|RP235x --probe <serial>`
  with the CI artifact, then reset.
- **Log:** `probe-rs attach` streams defmt over RTT into a per-test log file
  for the whole run; the harness re-attaches after every DUT power cycle.
  From milestone 2 on, the controller also collects `log.txt` and
  `lastlog.txt` from the SD card after the run (PLT-072).
- **Hang:** silence on RTT combined with SCSI timeouts. The harness halts
  the core through SWD, saves registers and the defmt backtrace, then
  power-cycles the DUT.
- **Unexpected reboot:** a boot banner in the RTT stream during a test fails
  that test (watchdog resets, PLT-130 onward).

### SD card contents

Each DUT's microSD slot holds the DUT end of a USB-SD-Mux FAST. Before a
test group, the controller switches the card to the host side, writes the
group's configuration file and images (generated by `hil/images/` from a
declarative description, including pattern images whose every sector
encodes its LBA and a checksum), syncs, switches the card back to the DUT
and power-cycles the DUT. After the group, the controller reads the logs
back the same way. The mux is rated for UHS-I between DUT and card; the SD
clock the firmware reaches through the mux is measured during milestone 2,
and the test configuration lowers the SD clock if needed.

From milestone 7 on, firmware USB mass storage gives a second path to the
card; the mux stays as the path that works when the firmware does not.

### BIOS-level observation

The Adaptec BIOS and the INT13 boot path run before any OS, so results come
from channels that need no screen:

- **Boot probe on the emulated disk.** `hil/payloads/bootprobe` is an MBR
  program (NASM) placed on the DUT's disk image. It programs the COM1 UART
  directly (I/O 3F8h, 115200 8N1), prints a start marker, queries INT13
  AH=08h and AH=41h, reads pattern sectors with AH=02h and AH=42h, writes and
  reads back a scratch area with AH=03h/43h, prints one result line per
  check with a checksum and an end marker, and halts. The controller reads
  the serial line; a missing start marker within the timeout means the BIOS
  did not boot the disk.
- **Linux cross-check.** The next Linux boot verifies the sectors the boot
  probe wrote.
- **Video capture (optional).** A USB HDMI capture stick on the graphics
  card output records the POST and the Adaptec scan list. The harness saves
  frames as artifacts and OCRs the scan list (`tesseract`) to check that the
  DUT's ID and INQUIRY strings appear. This diagnoses boot failures; the
  verdict still comes from serial.
- **Keyboard (later).** A Pico running a USB HID keyboard firmware, driven
  over UART by the controller, can enter SCSISelect (Ctrl-A) for tests that
  change adapter settings. Until then the adapter settings are fixed at rig
  setup.

Adapter settings set once in SCSISelect (names as in SCSISelect 2.x; check
against the card's BIOS version): host adapter ID 7, parity checking
enabled, host adapter termination automatic/enabled, boot target ID 3,
"Initiate Sync Negotiation" yes, maximum sync rate highest, "Send Start Unit
Command" yes for IDs 3 and 4, BIOS INT13 extensions enabled, "Host Adapter
BIOS" enabled. A second adapter, if fitted, has its BIOS disabled and ID 6.

### Logic analyzer

A DreamSourceLab DSLogic Plus on a passive 50-pin tap, controlled with
`sigrok-cli` (driver `dreamsourcelab-dslogic`). In buffer mode it samples
16 channels at 100 MHz (10 ns resolution) or 4 channels at 400 MHz (2.5 ns);
streaming at 16 channels drops to about 20 MHz, so all captures are
triggered buffer captures.

| Capture profile | Channels | Rate | Measures |
|---|---|---|---|
| Phase | DB0–7, REQ, ACK, BSY, SEL, ATN, C/D, I/O, MSG | 100 MHz | Selection response, phase sequencing, async setup/hold, bus free |
| Edge | REQ, ACK, DB0, BSY (or SEL, RST) | 400 MHz | Synchronous REQ period and pulse widths, RST glitch filter |

The threshold is set to about 1.4 V for the single-ended bus (the exact
`sigrok-cli` option name for the DSLogic threshold is unverified). Captures
are saved as `.sr` artifacts and converted to an edge list that the planned
trace decoder crate turns into the timing figures of TGT-8, TGT-13 to
TGT-15, TGT-22 to TGT-26, TGT-28 and TGT-31. Each measurement is checked
against its requirement with the analyzer's resolution as margin.

### Recovery ladder

| Symptom | Detection | Action, in order |
|---|---|---|
| DUT firmware hang or panic | RTT silent, probe-rs reports a fault, SCSI command timeouts | Save core state over SWD; power-cycle the DUT port; re-attach RTT |
| Bus hang (BSY stuck, phase stuck) | Linux error handling messages on netconsole, `sg_*` timeouts | Power-cycle the DUT; `sg_reset -b`; `rmmod aic7xxx; modprobe aic7xxx`; AC-cycle the PC |
| PC kernel hang | SSH timeout and no netconsole output | `iTCO_wdt` reboots within 60 s; otherwise AC cycle |
| PC does not boot | No DHCP request within 120 s of power-on | Up to two AC cycles, then rig failure |
| Probe, mux or hub missing | USB enumeration on the controller | Rig failure |
| Controller | systemd watchdog on the Pi, runner as a systemd service | Automatic restart; the interrupted job fails as a rig failure |

Every recovery action is logged into the run's artifacts. A test that needed
recovery fails unless it is a recovery test.

## What the rig exercises

### Linux and aic7xxx

| Area | Tools and interfaces |
|---|---|
| Discovery | Driver load (bus reset unless `no_reset`), sequential LUN scan, `/sys/class/scsi_host/host<N>/scan`, device delete and rescan, `lsscsi -t -L` |
| Commands | `sg_inq` (standard and VPD), `sg_turs -n`, `sg_readcap`, `sg_requests`, `sg_luns`, `sg_modes`, `sg_senddiag`, `sg_read_buffer`, `sg_write_buffer`, `sg_raw` for arbitrary CDBs (`-r` data in, `-s` data out, `-t` timeout, `-n` no sense) |
| Logging | `scsi_logging_level` to log every command in `dmesg`, collected via netconsole |
| Negotiation | `/sys/class/spi_transport/target<H>:0:<ID>/` attributes `period` (written in ns), `offset`, `width`, `min_period`, `max_offset`, `max_width`, `revalidate`; current agreement in `/proc/scsi/aic7xxx/<host>` |
| Domain validation | Runs on first configure and on `revalidate`. On these adapters it repeats INQUIRY at the maximum negotiated rate and compares the data; the echo-buffer WRITE/READ BUFFER test (modes 0Ah/0Bh) only runs after DT negotiation, which no 2940 performs. On mismatch it steps the period down and ends in asynchronous mode |
| Resets | `sg_reset -d` (BUS DEVICE RESET message), `-t` (target reset), `-b` (bus reset), `-H` (adapter reset); `aic7xxx` delivers ABORT and BUS DEVICE RESET by asserting ATN while the target is connected |
| Parity | Enabled in SCSISelect; the adapter answers parity errors in DATA IN with INITIATOR DETECTED ERROR |
| Data | `fio` with `--direct=1 --verify=crc32c --verify_fatal=1`, `sg_dd` for throughput without the page cache, `dd` for the PLT-160 measurement method |
| Driver options | `aic7xxx=` string: `verbose`, `no_reset`, `seltime:N`, `extended`, `periodic_otag`, `pci_parity`, `tag_info`, `global_tag_depth`, `dv` |

ABORT and BUS DEVICE RESET need a command that is still connected when the
host's timeout expires. The DUT's error injection (DIA-4, delayed REQ)
stalls a chosen command; `sg_raw -t 2` then drives the Linux error handler
through abort, device reset and bus reset, and the test checks the DUT's
log and its state afterwards.

### Other initiator stacks

| Stack | Unattended path | Adds |
|---|---|---|
| FreeBSD `ahc` + CAM | mfsBSD via iPXE, SSH and serial console | Different scan and error recovery; `camcontrol negotiate`, `camcontrol cmd`, `camcontrol reset`, `camcontrol tur/inquiry/readcap` |
| FreeDOS + INT13 | `memdisk` floppy with a test program that reports over COM1 | INT13 CHS and extended reads/writes through the Adaptec BIOS from a running OS |
| DOS + ASPI | Same, with Adaptec `ASPI8DOS.SYS` | ASPI command path; needs the proprietary driver supplied locally, never committed |

### Gaps and how to close them

| Not covered by the PC with one 2940 | Requirements affected | Closing it |
|---|---|---|
| SCSI-1/SASI hosts, selection without arbitration and without ATN | TGT-11, TGT-18, TGT-20, SAS- | Trace replay (TST-6); vintage hosts later |
| Host quirk modes (Apple, OMTI, Xebec, VMS, X68000, EWSD, PC-98, AS/400) | TGT-113 to TGT-130 and section 16 | Trace replay; real hosts where available, recorded with the logic analyzer |
| Multiple initiators | TGT-5, TGT-77, TGT-86 to TGT-89 per initiator, TGT-90 to TGT-94 | Second AHA-2940 (ID 6) in the second PCI slot, BIOS disabled; both adapters see the DUT |
| Wide negotiation | TGT-43 to TGT-47 | A wide 2940 (W, UW, U2W) |
| PPR | TGT-48 | Needs an Ultra160 adapter (AIC-7892, e.g. AHA-29160); out of scope for this rig |
| Fast-20 synchronous floors | TGT-38, PLT-160 | 2940U, UW, AU or U2W |
| Parity errors sent by the host, target-side stalls by the host | TGT-58, TGT-66, TGT-30 | Second v2 board as initiator with error injection (DIA-2) |
| Linked commands | TGT-69, TGT-70 | Linux never issues them; `sg_raw` with LINK set runs as an exploratory test with the observed adapter behavior recorded; conformance comes from DIA-2 |
| Initiator mode needs a target and no competing initiator | INI- | Real 50-pin disk inside the PC, or DUT B as target; PC booted into a parking image with `aic7xxx` blacklisted, so the adapter stays idle (or FreeBSD `ahc` target mode, unverified) |
| Mixed initiator/target, arbitration, reselection | MIX-, TRC-, ACS- | New board (milestone 10) |
| Tape and COPY on real hosts | TAP- host profiles | Linux `st` covers the command set; TAMOS on the Nixdorf 8870 stays a manual check |

## Test groups

Test files live under `hil/tests/`; each test name starts with the
requirement IDs it covers (`test_tgt_35_sdtr_reply_offset`), which is how the
TST-3 coverage report picks them up.

| Group | Content | Requirements | Milestone | Suite |
|---|---|---|---|---|
| G0 Rig health | Plug, hub, probes, muxes, LA present; PC boots image; adapter identity unchanged; DUT banner on RTT; empty-bus scan with all DUTs off | — | 0 | every run |
| G1 Bus basics | Scan finds exactly the configured IDs, INQUIRY data, LUN 1–7 report 7Fh, power-on unit attention on first TUR, repeated TUR, driver reload | TGT-1 to TGT-3, TGT-10, TGT-15, TGT-16, TGT-19, TGT-53, TGT-74, TGT-86, TGT-87, TGT-95 to TGT-101 | 1 | smoke |
| G2 Command set | `sg_raw` sweeps over all CDB groups and lengths, unknown opcodes, REQUEST SENSE per initiator, SEND DIAGNOSTIC, READ/WRITE BUFFER modes, REPORT LUNS, RESERVE/RELEASE, MODE SENSE/SELECT framework | TGT-63 to TGT-68, TGT-71 to TGT-112, TGT section 14 | 1 (generic), 3 (disk) | nightly |
| G3 Data integrity | Pattern read verify, `fio` random write/verify, unaligned and maximum transfer lengths, READ/WRITE 6 and 10 boundaries | TGT-21 to TGT-26, DSK section 4 | 1 (RAM disk), 3 | smoke (short), nightly |
| G4 Negotiation | SDTR via `period`/`offset` sweep from async to the adapter maximum, reply checked in `/proc/scsi/aic7xxx`, domain validation result, renegotiation after reset, WDTR on wide cards | TGT-27, TGT-35 to TGT-47, TGT-38 floors per chip and clock | 1 (async agreement), 1b (sync) | nightly |
| G5 Reset and recovery | Bus reset in each BRD-1a sensing mode, unit attention after reset, BUS DEVICE RESET, ABORT via DIA-4 stall, adapter reset, DUT power loss mid-command, PC reboot with DUT running | TGT-29, TGT-31 to TGT-34, TGT-51, TGT-52, TGT-54, BRD-1a, DIA-4 | 1 | nightly |
| G6 Parity | Parity on and off in DUT configuration; DUT-injected DATA IN parity error answered by INITIATOR DETECTED ERROR, retry succeeds | TGT-51, TGT-58, DIA-4 | 1 (needs DIA-4) | nightly |
| G7 Timing | Logic-analyzer captures: selection response, BSY-to-ATN sample, data setup before REQ, sampling after ACK, bus free delay, phase-change delays, sync REQ period, RST glitch filter | TGT-8, TGT-13 to TGT-15, TGT-22 to TGT-26, TGT-28, TGT-31 | 1, 1b | nightly |
| G8 Throughput | Sequential `dd`/`sg_dd` read and write per chip and negotiated rate; trend tracked across nights | PLT-160 | 1b, 3, 4 | nightly |
| G9 Configuration and SD | Config variants written through the mux: image discovery and naming, per-device keys, presets, RAW fallback, `log.txt` rotation | CFG-001 to CFG-140, DSK-12 to DSK-47, PLT-050 to PLT-072 | 2 | nightly |
| G10 BIOS and INT13 | Adapter scan lists the DUT (OCR), START UNIT at scan, boot probe over INT13 CHS and extensions, FreeDOS INT13 tests, boot from images of several sizes and geometries | DSK section 3, DSK section 4, milestone 3 | 3 | nightly |
| G11 Other stacks | FreeBSD scan, `camcontrol negotiate` sweep, reset; DOS/ASPI command set | TGT-, DSK- subsets | 3 | weekly |
| G12 Soak | Mixed random I/O with verify for 2 h per chip, periodic bus resets and renegotiation; zero errors, no watchdog resets | DSK-, TGT-30, PLT-130 | 3 | nightly |
| G13 Multi-initiator | Sense and unit attention per initiator, reservations across two adapters | TGT-5, TGT-77, TGT-86 to TGT-94 | 3 (needs second adapter) | nightly |
| G14 Device classes | Tape through Linux `st`/`mt` (write, read, space, filemarks, EOD), CD-ROM through `sr` (TOC, reads, El Torito boot via the adapter BIOS), removable/MO media change | TAP-, CDR-, DSK section 5 | 5, 6 | nightly |
| G15 USB and update | MSC exposes the card, CDC console commands, firmware update from SD | PLT-100 to PLT-120 | 7 | nightly |
| G16 Network | DaynaPORT vendor commands over `sg_raw`, Wi-Fi association with a controller-side access point, web interface | NET-, WEB- | 8 | nightly |
| G17 Initiator mode | Third board images DUT B or a real disk; output compared with the source image | INI-, DIA-2, DIA-3 | 9 | nightly |

The RP2040 throughput target in PLT-160 (at least 10.2 MB/s with Fast-20
negotiated) exceeds the bus rate at the TGT-38 RP2040 floor of period 30
(120 ns, 8.3 MB/s). G8 reports the measured value against both until the
requirements are reconciled.

## Rollout

| Phase | Roadmap | Content | Exit criterion |
|---|---|---|---|
| 0 Rig | before milestone 1 | Build the rig; PXE image; power, probes, mux, serial; G0; optional real disk validates adapter and cabling | G0 green ten runs in a row |
| 1 Bring-up | milestone 1 | First light with the RAM disk on ID 3 run by hand through the harness's interactive mode; then G1, G3 (RAM disk), G5, G7 async in CI | DUT A answers INQUIRY reliably; smoke suite on every push |
| 1b Sync | milestone 1 (sync) | G4 sweep, G7 edge captures, G8 | Floors of TGT-38 measured on both chips |
| 2 Storage | milestone 2 | SD mux in use; G9 | Config matrix green nightly |
| 3 Disk | milestone 3 | G2 disk commands, G10 INT13 boot, G11, G12 soak, G13 with the second adapter | Boot probe passes nightly on both chips |
| 4 Load | milestone 4 | G8 trends and timing under load feed `docs/research/core-allocation.md` | Baseline recorded |
| 5+ | milestones 5–10 | G14 to G17 as the features land; new board joins as DUT C | Per milestone |

## Repository layout

```
hil/
  rig.toml             rig description: serials, ports, IPs, DUT IDs, adapter identity
  rig/                 Python package: power, probe, sdmux, serial, pxe, la, video, ssh
  tests/               pytest suites per group (G0–G17), conftest with fixtures
  images/              generators for DUT SD contents: configs and pattern images
  payloads/            bootprobe (NASM MBR), DOS test programs
  pc-image/            recipe for the netboot Linux image, iPXE scripts
  controller/          provisioning of the Raspberry Pi: dnsmasq, systemd units, runner config
.forgejo/workflows/
  hil.yml              hardware tests
  hil-image.yml        builds the PC image when hil/pc-image/ changes
```

The trace analysis for G7 lives in the planned trace decoder crate and its
host CLI (`docs/architecture.md`), so the same code decodes rig captures
and, later, TRC- traces from the new board.

## CI integration

`hil.yml`:

- **Triggers:** `push` to `main` (smoke suite), `schedule` nightly (full
  suite and soak), `workflow_dispatch` with inputs for suite, groups and
  chip. Pull requests from forks never reach the hardware runner.
- **Jobs:**
  1. `build` on `[self-hosted, netzhansa, amd64]`: both firmware builds,
     the boot probe and DOS payloads, the harness wheel; uploaded as
     artifacts.
  2. `hil` on `[hil-scsi]`, `needs: build`: downloads the artifacts, runs
     `hil/rig` health checks (G0), then the selected suite for DUT A and DUT
     B in sequence. Timeout 30 min for smoke, 6 h for nightly (the runner's
     job timeout is raised to match).
- **Concurrency:** one group for the rig; a newer push cancels a running
  smoke run (safe because every run starts cold), nightly runs are never
  cancelled.
- **Artifacts** (always uploaded, also on failure): JUnit XML, a Markdown
  summary per run (also printed to the job log), DUT RTT logs per test,
  SD-card logs, PC serial console, netconsole, `dmesg`, `/proc/scsi/aic7xxx`
  snapshots, logic-analyzer `.sr` files with decoded timing CSV, BIOS frames,
  recovery log, PC image hash and firmware commit.
- **Coverage:** the run writes the requirement IDs of passed tests to
  `coverage-hil.json`, which the TST-3 report merges with host-test coverage.
- **PC image:** `hil-image.yml` builds the image on the amd64 runner and
  publishes it to the Forgejo generic package registry under its content
  hash; the controller fetches and caches the version named in
  `hil/pc-image/VERSION`.

### Flaky hardware

- **Classification.** The harness exits with distinct codes for test
  failure and rig failure. The workflow retries the whole `hil` job once on
  a rig failure, after a full AC and DUT power cycle; a second rig failure
  fails the run with a rig label in the summary.
- **Retries.** Tests do not retry by default. A test marked `flaky` reruns
  once after a recovery step, and the rerun is reported.
- **Quarantine.** A test marked `quarantine` runs and reports, but does not
  fail the job. Quarantining needs an entry with a reason and a tracking
  issue; the nightly summary lists all quarantined tests.
- **Health checks** run before every group, so a broken component stops the
  run early with a precise rig error rather than producing a cascade of test
  failures.
- **Statistics.** The nightly summary lists retries, recoveries and
  per-test failure rates over the last 30 runs, from the stored JUnit
  history.

## Shopping list

Prices are rough estimates (EUR, new unless noted).

| Item | Qty | Purpose | Est. |
|---|---|---|---|
| Raspberry Pi 5 (4 GB) with PSU, case, SSD or high-endurance microSD | 1 | Controller and runner | 120 |
| USB 3 Gigabit Ethernet adapter (RTL8153 or AX88179) | 1 | Test LAN to the PC | 15 |
| Shelly smart plug, Gen2+ (local RPC, power metering) | 1 | PC AC power | 25 |
| Yepkit YKUSH3 with 5 V supply | 1 | Switched USB power and data for DUTs | 50 |
| Raspberry Pi Debug Probe | 2 | SWD and RTT for DUT A and B | 25 |
| Linux Automation USB-SD-Mux FAST | 2 | SD card contents without card swapping | 300 |
| High-endurance microSD cards | 3 | DUT cards and a spare | 30 |
| USB-RS232 adapter (FTDI), null-modem cable, ASUS-pinout COM header bracket | 1 | PC serial console and boot-probe results | 25 |
| HD50 (or the adapter's external type) to IDC50 cable | 1 | Bus out of the PC case | 20 |
| 50-pin IDC ribbon with 5+ connectors | 1 | DUTs, tap, spare | 15 |
| Active 50-pin terminator | 1 | Bus end, independent of DUT power | 25 |
| Passive 50-pin IDC breakout | 1 | Logic-analyzer tap | 15 |
| DreamSourceLab DSLogic Plus (if no sigrok-supported 16-channel analyzer is available) | 1 | G7 timing | 130 |
| **Optional** | | | |
| AHA-2940U or 2940UW (used) | 1 | Fast-20 and WDTR coverage if the present card is a plain 2940; second initiator for G13 | 25 |
| Narrow 50-pin SCSI disk (used) | 1 | Rig validation in phase 0, initiator-mode target | 30 |
| USB HDMI capture stick (MS2109) plus a matching video adapter | 1 | BIOS screen frames | 25 |
| Optocoupler board for front-panel PWR/RESET and LED sense | 1 | Faster PC reset | 10 |
| Pico for USB HID keyboard emulation | 1 | SCSISelect automation | 5 |

## Open questions

1. Which AHA-2940 variant and BIOS version is in the PC, and in which slot?
   Is a second 2940 (preferably U or UW) acceptable?
2. Which graphics card does the PC have, and which outputs (for video capture)?
3. Which logic analyzer is available (model, channels, sample rate, sigrok
   support)?
4. Where does the PC stand, is there wired Ethernet for the controller, and is
   a dedicated point-to-point test LAN acceptable?
5. Is a Raspberry Pi 5 the controller of choice, or is other always-on
   hardware available?
6. Power switching: is frequent AC cycling of the PC through a smart plug
   acceptable (PSU age, noise at night), or should the front-panel
   optocoupler be the primary path?
7. Budget ceiling, and which optional items are wanted.
8. How many v2 boards and which modules (Pico, Pico W, Pico 2, Pico 2 W) are
   available for the rig, and can one board be dedicated to initiator
   jumpering from milestone 9?
9. Are the Pico SWD pins accessible on the mounted boards (Pico H connector
   or soldered pads)?
10. Does the PC have SATA or IDE disks that must stay? The plan assumes a
    diskless PC booting from the network.
11. May a hardware runner be registered on the repository, and which time
    window suits the nightly run?
12. Is a licensed copy of the Adaptec DOS ASPI driver available for the DOS
    tests?
13. Which vintage hosts are available later for trace capture (TST-6)?
