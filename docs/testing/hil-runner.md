# HIL runner on the lab PC

The first stage of `integration-plan.md` in operation: every push to `main`
builds the RP2350 firmware, flashes it into the v2 board on the lab PC
`labrick` and runs a smoke suite against the emulated disk on SCSI
ID 3. The scripts are shell scripts under `hil/`; the pytest harness of the
plan replaces them as the test groups grow.

## Flow

The pipeline `ci/rig.ts`, on push to `main` or started by hand:

1. `build` on a throwaway amd64 machine: `cargo fw-rp2040` and
   `cargo fw-rp2350`, and `spork-board image hil/board.toml
   target/board-config.bin`; the step keeps both ELFs and the board
   configuration image as files.
2. `rp2040` and `rp2350` on `hil-scsi` (the lab PC): each takes these files
   and runs the suites on its board; it keeps `hil-out` as files, also when
   a suite fails.
3. `wifi` on `hil-scsi`, after both.

The steps on the lab PC are `inTurn`: they wait until older runs are over.

## Boards

The rig has two BlueSCSI v2 Desktop boards, each on its own SCSI adapter
and with its own Raspberry Pi Debug Probe. The scripts take `HIL_BOARD`
(default `rp2040`); `hil/lib.sh` sets from it the adapter (`SCSI_PCI`,
its PCI address: the SCSI host numbers follow the order in which the
adapters come up and change when one is reset), the probe every
`probe-rs` call names (`--probe`), the USB console
(`TTY`, by the firmware's USB serial number), the address on the lab access
point (`BOARD_IP`) and the board lock.

| `HIL_BOARD` | Pico | Adapter (`SCSI_PCI`) | Probe | USB serial | WiFi MAC | Lab AP | Lock |
|---|---|---|---|---|---|---|---|
| `rp2040` | Pico W | AHA-2940, `0000:04:06.0` | `2e8a:000c:E6613852831C9E32` | `E6614103E77F932F` | `28:cd:c1:07:3e:46` | 10.99.0.2 | `/run/lock/spork-board.lock` |
| `rp2350` | Pico 2 W | AHA-2940UW, `0000:04:07.0` | `2e8a:000c:357C72CD2FE72DAA` | `30CED2E63C03B048` | `2c:cf:67:e9:26:7e` | 10.99.0.4 | `/run/lock/spork-board-rp2350.lock` |

The privileged helper takes the adapter as `--pci` (`PRIV` in
`hil/lib.sh`); without it, it acts on the `rp2040` board's. Its
`reset-host` unbinds and binds that adapter alone.

CI tests the two boards in parallel: `ci/rig.ts` has one step per board
(smoke, CD-ROM, debug, card mode and web installation suites), and the
lab PC's runner takes two steps at a time. The boards share the lab
access point, whose lock `/run/lock/spork-lab-ap.lock` (`ap_lock` in
`hil/lib.sh`) these suites share. The WiFi suite takes the access point
alone, since its test networks change it for both boards; it runs after
the board steps in a step of its own (`wifi`), with both boards in every
case at once, so neither board waits for the other's WiFi cases. Every
script takes its board locks first (`rp2040` before `rp2350`) and the
access point's last. The checks of the host's kernel log count the
lines of their own adapter only (`hil/kernlog.py`). A device name
belongs to the host that attached it last before the line: the boards'
USB drives and the emulated disks take turns with the same `sdX` names
as the boards restart.

Each board's USB port sits on a USB host controller of its own on the lab
PC (the Pico 2 on bus 4, the Pico on bus 9, both AMD OHCI): on a shared
controller, a board the probe held halted, or one that did not answer
after a restart, stalled the other board's console while the host tried
to reach it (CI runs 623 to 645). The Etron EJ168 card (bus 5) drops
status stages and breaks the consoles.

## Rig power

The v2 board runs from its Molex drive power connector with the `PWR_ON`
jumper fitted, as in a host computer. The controller's USB port is
connected to the PC: the suite loads the firmware over it (Flash, below). With the controller's USB as the only supply, the
board loses power when the cable is unplugged: the probe can still write
the flash, fed through the bus and probe lines, but the firmware does not
run, and the suite reports that ID 3 does not answer. The USB port is used
for the serial console and, on the RP2350, the web interface.

## Board configuration (TST-7)

The RAM disk at ID 3 is board configuration (BCF-40), off on a board
with factory defaults. The rig does not connect the controller's USB
port, so the suite writes the configuration over the debug probe before
each run:

- `hil/board.toml` holds the rig's settings: `[ramdisk] id = 3`, a fixed
  disk of the board's full buffer.
- `spork-board image hil/board.toml board-config.bin` (crate
  `spork-cli`) checks the text with the firmware's parser and writes the
  8 KiB region image with the firmware's format code: the copy with save
  number 1 in the first sector, the second sector erased.
- `flash.sh ELF BOARD_BIN` writes the image to the last 8 KiB of the
  flash (0x101FE000 on the RP2040, 0x103FE000 on the RP2350;
  `spork-board address rp2040|rp2350` prints them), then the firmware,
  then restarts the board. See "Loading firmware" below.
  The firmware logs `Board configuration: 2 keys, save 1` at start-up.

Every suite starts with a complete board configuration and keeps
nothing of what the board held before; what a suite leaves on the board
does not matter to the next one.

- The smoke suite writes `hil/board.toml`'s image with the firmware
  (`flash.sh ELF BOARD_BIN`): the RAM disk at ID 3, no WiFi (the RAM disk
  and WiFi share the RAM region, BCF-49).
- The suites on the lab network (the card preparation before the smoke
  checks, CD-ROM, network device, debug, card modes, installation, CD
  audio, WiFi) write `hil/board-lab.toml` with the rig's part appended,
  `/var/lib/spork-hil/lab-board.toml`: the lab access point's `[wifi]`
  section and a web password, without which WiFi stays off (WEB-32).
  That file is not secret on the rig and stays out of the repository,
  which is mirrored publicly. `lab_board` in `hil/lib.sh` makes the image
  with `spork-board` (a static build among the build step's files; with
  cargo outside CI), writes it over SWD with a restart (0.6 s), waits
  for USB (1.3 s) and for the board on the lab network (7 s, 17 s when
  its first attempt fails; at most `LAB_JOIN_SECS`, 30 s). A stopped lab
  access point is a rig failure; a board that does not join fails the
  suite. The suites set their own web password and test settings over
  the console on top.
- `refbench.sh` runs this firmware with `hil/board.toml`.

### Loading firmware

The rig loads firmware one way, over SWD (`hil/flash.sh`):

1. `hil/flash-image.py` puts the firmware (an ELF's loadable segments,
   or a UF2 file's blocks of the board's chip family) and the board
   configuration image into one Intel HEX image.
2. One `probe-rs download --reset` writes it at `SWD_KHZ` (10 MHz) and
   restarts the chip in the same session: 41 s for the RP2350's
   firmware. probe-rs's default of 1 MHz took 256 s.
3. The firmware enumerates on USB with a new device number, 1 to 2 s
   after the restart.

`lab_board` writes the lab configuration the same way.

One board's write at a time, and no probe-rs starts while it runs
(`write_lock` in `hil/lib.sh`, `/run/lock/spork-swd.lock`). probe-rs
halts the RP2350 for a write only after its firmware has run for about
0.5 s and switched on USB. For the rest of the write the host tries to
enumerate a device that does not answer (descriptor timeouts, then a
port power cycle) and keeps that bus's hub locked: every read of the
hub's attributes waits, 36 s measured. That includes the device list
with which every probe-rs call starts. The other board's configuration
write then hung or its restart was not seen for 41 to 60 s (2026-12-20).
The writer holds the lock exclusively from the write to the firmware's
enumeration. Every other probe-rs call (`hil/probe-rs.sh`) shares it
while it starts: the whole call, or the first 3 s of `attach` and
`gdb`. `usb_port` reads serial numbers only of devices with the
firmware's or the ROM's vendor ID, as the serial number of a hub
waits for the same lock.

Each step runs once with a timeout of its normal time and about half
again (`IMAGE_WRITE_SECS`, `BOARD_WRITE_SECS` for the lab configuration,
`ENUM_SECS` in `hil/lib.sh`). A step that fails or overruns is a rig failure: a
hardware fault to look at, not something to retry.

Earlier ways, and why they are gone:

- The ROM's USB bootloader with picotool, entered by overwriting the
  first flash sector and resetting through the probe: on the RP2350
  the ROM turned USB on after such a warm start and then stopped in
  lockup (PC `0xeffffffe`, HardFault), so the host saw a device that
  never answered, until a power cycle (CI runs 645 to 656).
- probe-rs's reset after a write: it left the RP2350's core 0 in lockup
  in the flash loader (CI runs 589, 593, 597) and the RP2040's core 0 in
  a fault handler that DHCSR shows as running (CI run 627).
- Separate probe-rs sessions for the board configuration, the firmware
  and the restart: after a write core 0 stays in lockup in the flash
  loader, and every later session waits for its halt. An 8 KiB write
  then took 34 s, the firmware 115 s, and reads failed.
- The RP2040's watchdog selection (`0x0001fffc`) on the RP2350, where
  the cores are bits 23 and 24: it left both cores out of the reset.

`hil/console.sh ELF LINE` runs a console line command (`:set …`,
`:board`, BCF-80) over the probe: it writes the text into the firmware's
`SPORK_CONSOLE_IN` and waits until the firmware took it. The firmware
counts saves and their erase and program times in `SPORK_BCF_STATS`.

`smoke.sh` takes the image from FWDIR (`board-config.bin`), from
`$BOARD_CONFIG_BIN`, or builds it with cargo when the PC has it.

## Smoke suite

`hil/smoke.sh FWDIR OUTDIR` holds the board lock for the whole run and:
it reads the controller's chip ID over SWD and flashes the matching build
from FWDIR (the RP2040 or the RP2350 firmware; the workflow builds both),
so the suite runs whether a Pico or a Pico 2 sits on the board. The RAM
disk at ID 3 has 256 sectors on the RP2350 and 128 on the RP2040; the
data checks and the ext2 round trip scale with it, and throughput is
reported at the largest request size that fits. `smoke.sh ELF OUTDIR`
flashes the given ELF. The suite then:

| Step | Script | Checks |
|---|---|---|
| Rig health | `smoke.sh` | tools present, probe on USB, probe not in use, sudo for the helper, the board's adapter (`SCSI_PCI`) present |
| Flash | `flash.sh` | board configuration image and firmware over SWD, watchdog restart, USB enumeration |
| Log | `rtt.sh` | defmt over RTT (`probe-rs attach`) into `rtt.log`, stopped at the end |
| Attach | `rescan.sh` | ID 3 removed and rescanned; vendor QUANTUM, the RAM disk size of the chip |
| INQUIRY, READ CAPACITY | `sg_inq`, `sg_readcap` | vendor, last LBA 511, 512-byte blocks |
| Data integrity | `dd` with O_DIRECT | 5 × 256 KiB random write and read back at `min_period` 50, 100 and 200 ns |
| ext2 round trip | `mkfs.ext2`, mount, `e2fsck -f -n` | files written, fsck clean, contents identical after remount |
| Throughput | `bench.py` | O_DIRECT read and write per request size (reported, no threshold) |
| SD card image | `dd` with O_DIRECT on ID 4 | the card's 64 MB image at ID 4 (`hil/cardprep.py` creates it) answers; 16 MB and 64 MB random write and read back equal; read and write rate reported |
| Board configuration save | `console.sh`, `SPORK_BCF_STATS` | a `:set` over the probe while the host reads ID 3 continuously is answered within 1 s; with an `:unset` it saves twice (BCF-4); erase and program times reported; ID 3 answers and keeps data afterwards |
| Selection gap | `SPORK_SELECTION_GAP`, `SPORK_STEP_MAX` | core 0's longest stretch away from waiting for a selection since the first connection under 100 ms, none over 100 ms (PLT-161); the longest run of each main-loop step reported |
| Host errors | kernel log since the board lock was taken | no parity, bus free, offline or timeout messages, including those of the save check |

Outputs in OUTDIR: `summary.md` (also printed to the job log), `rtt.log`,
`kernel.log`, `bench.txt`, `state.txt` (commit, firmware hash, kernel,
probe-rs version, negotiated period and offset).

The SD card in the board is a scratch card with a FAT or exFAT file
system. The smoke suite prepares it itself: before its flash, while the
board still runs with its own configuration and WiFi, `hil/cardprep.py`
sets a random web password for the run, wipes the card and, when ID 4
is missing, creates `HD40_512.hda` (64 MB, zero filled; under a minute) through
the web interface and waits for ID 4 with 131072 blocks. The SD check
overwrites the image on every run. The CD-ROM and modes suites upload
their own files. Any blank card therefore works in the rig.

The wipe empties the card's root but for `HD40_512.hda` and the board's
`log.txt`: every other entry is renamed to `hilwipe-<name>` (a rename
works on an image the board has open; the board reloads) and then
deleted, folders with their contents; the smoke log names what stays.
Files a stopped run left behind (a CD image at ID 5, a tape, a test
configuration) failed later suites before (CI runs 599 and 601).

When ID 3 does not answer the scan, `rescan.sh` resets the adapter
(`spork-hil-priv reset-host` reloads the aic7xxx driver) and scans once
more: an adapter whose error recovery failed starts no commands at all
until it is reset.

`hil/sim-pull.sh` (manual, under the board lock, after flashing) simulates
pulling and reinserting the SD card: it sets the firmware's `SPORK_SD_FAIL`
over the debug probe, which makes every SD command time out as with an
empty slot, while the host reads ID 4, and prints the slot-check counters
`SPORK_SLOT_STATS` (checks, answered, failed, removals, reinits, last
status). Expected: reads fail with MEDIUM ERROR within tens of
milliseconds, the removal is declared after two failed checks (about
10 s), and reads work again a few seconds after the flag is cleared.

Exit codes of all `hil/` scripts: 0 pass, 1 test failure, 2 rig failure.

## WiFi suite (TST-9)

`hil/wifi.sh OUTDIR [auth|dhcp|scan|all [CASE...]]` runs in CI after the board
jobs, with the firmware they left on the boards, on the boards of
`WIFI_BOARDS` (`rp2040 rp2350`; HIL_BOARD alone without it). It needs the
boards on the lab access point: an RT5370 USB adapter on the lab PC, run
by `spork-lab-ap.service` (hostapd and busybox udhcpd, configuration in
`/etc/spork-lab-ap/`, 10.99.0.0/24, the PC at 10.99.0.1, fixed leases
10.99.0.2 for the `rp2040` board and 10.99.0.4 for the `rp2350` one). A
board not answering at its address is skipped; without the service, or
with no board answering, the suite is.

`hil/wifi.py` runs the cases: each starts one test network with a random
name and password through the privileged helper (`ap-case`, `dhcp-case`
with a fixed address for each board's MAC, `ap-off`, `dhcp-off`,
`dhcp-trace`, `ap-restore`), sets every board over its USB console
(`:set wifi.ssid …`), restarts them and checks them at the same time;
each case gives one row per board. The address change moves each board
to its address + 1 (10.99.0.3, 10.99.0.5), the static address case uses
10.99.0.50 and 10.99.0.51. The scan cases ask `/api/wifi/scan` and
look for the test network: over WiFi while joined, with a web password
the case sets, and with no network set over the board's USB network link,
which `spork-hil-priv usb-link SERIAL` brings up at 10.83.0.2/24 and
`curl --interface` binds to, since every board answers at 10.83.0.1.
`wifi.sh` writes each board's lab configuration
before (`lab_board`), and `ap-restore` starts the lab access point again
after; the boards stay on the last test network until the next suite
writes its configuration. The
suite takes about fourteen minutes, for one board or two.

## CD-ROM suite (TST-10)

`hil/cdrom.sh OUTDIR` runs after the smoke suite in CI, with the firmware
the smoke suite flashed. Like the WiFi suite it needs the board on the
lab network (10.99.0.2) and its USB console; without either it is
skipped. It takes about a minute.

`hil/cdrom.py` sets a web password made for the run over the USB console
and restarts the board, renames the card's tape and CD entries (`TPn`,
`CDn`) to `hilheld-<name>`, and makes its images with `xorriso`: two ISO
9660 images of random files and a cue sheet with a MODE1/2352 data track
and two audio tracks. It uploads them through the web interface and
serves them at SCSI ID 5 in four phases, `CD5.iso`, `CD5.cue` with
`CD5.bin`, the image directory `CD5/`, and `CD5-d.iso` with a one-record
tape `TP6.tap` that finds no media slot (on the RP2040 a copy `TP2.tap`
takes the second slot), each followed by a rename to
`hilcd-<name>` (renaming works on an open image and reloads). The host
attaches ID 5 through the privileged helper (`--id 5 delete`, `scan`,
`cd-mount`, `umount`); udev gives group `spork` the drive's `sr` and `sg`
devices. Raw commands go to the `sg` device: the Linux CD-ROM driver
locks the tray while its `sr` device is open, so an eject through it
fails with `05/5302`, which the suite checks on purpose with PREVENT
MEDIUM REMOVAL. At the end the `hilcd-` entries are deleted, and so is
any other tape or CD entry in the card root (the card's own are held at
that point, so it is a test file a failed check left), and the
`hilheld-` entries are renamed back; a run that died leaves them for the
next run to clean up first. The last check reads the host's
kernel log since the start of the suite: a bus free, parity error,
time-out or bus reset fails it. Lines of the Linux driver reading ahead
into the audio tracks (`critical target error`, `Buffer I/O error` on
the `sr` device) belong to CDR-12 and are allowed.

## Network device suite (NET-, TST-9)

`hil/dayna.sh OUTDIR` drives the DaynaPORT on the RP2350 (NET-54; the
RP2040 skips). It sets a run password and `[wifi] mac-address` to the
chip's own MAC, so the board keeps the lab address the access point's
lease gives that MAC, puts an empty `NE6.hda` on the card, restarts the
board and attaches ID 6 as a processor device. The Linux host plays the
host behind the device with `sg_raw`, as `10.99.0.250` (the suite stops
when that address answers): INQUIRY and the MAC address, an ARP request
for the gateway and its answer, three ICMP echoes to the gateway, the
board's own ping and `/api/status` during that traffic (NET-51), an empty
READ after disable, and scan, scan results and INFO, whose network must
be among the scanned ones (the names stay out of the results). A DHCP
trace on the access point across the restart checks the board's own
client identifier (NET-52). Then `AM6.hda` takes ID 6 for the Amiga
network device: INQUIRY with the firmware identification, MAC and
limits (1Ch/09h, 0Bh), ARP through a batch WRITE and READ, and an ICMP
echo through a plain WRITE and the padded alternate read (1Ch/08h with
A8h). Each image is deleted and `dayna.sh` writes the board
configuration back.

## Debug pass (TST-11)

`hil/debug.sh OUTDIR` runs after the CD-ROM suite in CI, with the same
conditions. `hil/debug.py` sets `system.debug` over the USB console, runs
the CD-ROM suite with its checks prefixed `debug:`, then writes and reads
2048 blocks of 4 KiB at ID 4 with `dd` (direct I/O, one command each) and
compares them. It downloads `log.txt` and counts the WRITE(10) and
READ(10) lines of ID 4, which have to cover every command, and reads the
host's kernel log again. `debug.sh` writes the board configuration back,
which turns debug off.

## Card mode suite (TST-12)

`hil/modes.sh OUTDIR` runs after the debug pass in CI, with the same
conditions and the board configuration saved and written back.
`hil/modes.py` starts from compatible mode, uploads a 1 MiB test disk
`HD5_512.hda` and writes 64 KiB of random data to IDs 4 and 5. It then
converts the card to native mode through the web interface
(`/api/convert/plan`, `/api/convert/run`) and back through the console
(`:convert compatible`), and once more the other way round. After every
conversion it checks the outcome in the status, `:mode`, that no file got
a hidden name, the native names of the first round (`scsi4-fixed.hda`,
`scsi5-fixed.hda`), names that assign IDs 4 and 5 again in compatible
mode, and the sizes and data of IDs 4 and 5 from the host. In native mode
it sets `enabled = false` for ID 5, removes its table and names the file
`HD5_512.hda` (no device at ID 5), then adds a table that names it (ID 5
with its data). At the end it deletes the test disk, renames the card's
images back, writes the card configuration back (or removes the one the
conversions wrote) and checks that the card has the same files and
devices as before. Last, a `[device.5]` table with `sector-sd-begin = 2048`
and `sector-sd-end = 4095` puts ID 5 on card sectors in the alignment gap
before the file system (SCF-95): the status must say sector format mode,
the host must see 2048 sectors and read back 1 MiB it wrote, and a
conversion request must be refused (SCF-98); the configuration then goes
back. udev gives group `spork` the disk at ID 5 too.

## Web installation suite (TST-13)

`hil/install.sh FW OUTDIR` runs after the card mode suite in CI. It makes
the ELF of the board's chip in FW into an unsigned image with
`tools/release-image.py`, and `hil/install.py` sets
`[web] allow-unsigned-firmware` over the console (the WiFi link cannot
set it), uploads the image to `/api/firmware/upload` in the page's pieces
(7,680 bytes first on the RP2350, 3,584 on the RP2040, then 1 MiB
requests), waits for `/api/firmware/check` to name the image's version,
starts `/api/firmware/install` and waits up to 180 s for `/api/status` to
answer from a new start with that version. `log.txt` must hold
`Firmware <version> installed`. The board configuration is written back
afterwards. A failed installation leaves the board in BOOTSEL;
`hil/flash.sh` restores it over SWD.

## CD audio suite (TST-10, PLT-140 to PLT-144)

`hil/audio.sh FW OUTDIR` runs last on the RP2350 in CI (the RP2040
skips). It flashes the loopback build from
`FW/audio-loop/thumbv8m.main-none-eabihf/release/spork` (built with
`SPORK_AUDIO_LOOPBACK=1 cargo fw-rp2350 --target-dir target/audio-loop`),
which plays CD audio over I2S on GPIO 16 and 17 and reads its own output
back with a second state machine; nothing is wired to the pins. Once the
output has been silent for a second after audio, the build logs the frame
count and a CRC-32 of what it read back. `hil/audio.py` puts a disc of
two audio tracks of random samples on the card (`CD5.cue`, `CD5.bin`),
plays it at ID 5 and compares each logged count and CRC with those of the
samples, routed as the drive's mode page 0Eh says. It plays track 1
whole, with the status and position of READ SUB-CHANNEL, then track 1
with a pause and resume, track 2 with the channels swapped and one port
at half volume, and a play stopped after a second. At the end
`audio.sh` writes the board configuration back and flashes FW's build
again.

## Performance (TST-14)

The smoke suite writes `perf.json` (MB/s): `ramdisk-<read|write>-<bytes>`
from `hil/bench.py` on the RAM disk at ID 3 (512, 4096, 32768, 131072 and
262144-byte requests), `sd-<read|write>-262144` from the 64 MB round
trip on the SD card image at ID 4 and, in ms,
`sd-access-<read|write>-<512|4096>-ms`: the median time of 300 single
requests at random positions of the image (`hil/cardbench.py
--access-only`, also in `access.txt` with the 95th percentile). Its check
"PLT-160 TST-14 performance" runs `hil/perf.py`, which fails when a
throughput is below its floor or an access time above its ceiling in
`hil/perf-baseline.json` (per board, `floors` and `ceilings`). The limits
sit beyond the worst of several runs on the rig by the run-to-run
spread; `hil/perf.py --record perf.json…` prints the worst values of
several runs. A change that makes the firmware faster tightens the
limits in the same commit.

The access time is the same anywhere on the image: a block read again
right away costs as much as one at a random position, since the firmware
keeps no blocks. About 1.3 ms of a 512-byte read on the RP2040 is the
command (host, adapter, bus phases, firmware), the rest the card's read;
sequential reads take less because the firmware reads ahead (DSK-99), after the first read and after reads that continue the one before (DSK-99a).
Writes vary more than reads: the card's own housekeeping now and then
holds up a write by tens of ms.

### Comparison with BlueSCSI (TST-15)

`hil/refbench.sh REF_UF2 ELF OUTDIR` measures this firmware (ELF) and
the reference firmware (BlueSCSI's universal release UF2, flashed with
`hil/flash.sh`, which takes the blocks of the board's chip from it) on
the board `HIL_BOARD`, one after the other on the same card image at ID 4,
with `hil/cardbench.py -w` at the fastest agreement the adapter offers,
and writes `summary.md` with both and their ratio. At the end the board
has ELF and its board configuration again; the reference firmware leaves
its log file on the card. Run it on both boards for every release and
put the result into the manual's performance table
(`docs/manual/src/introduction.md`):

```
HIL_BOARD=rp2040 hil/refbench.sh ~/BlueSCSI_V2_Universal_<date>_<sha>.uf2 \
    target/thumbv6m-none-eabi/release/spork /tmp/refbench-rp2040
HIL_BOARD=rp2350 hil/refbench.sh ~/BlueSCSI_V2_Universal_<date>_<sha>.uf2 \
    target/thumbv8m.main-none-eabihf/release/spork /tmp/refbench-rp2350
```

`hil/perfround.sh [REF_UF2] [OUTDIR]` is the full round: it builds both
release firmwares from the working tree, records each board's SD card,
creates `HD4.hda` where a card lacks it (`hil/boardweb.py`, with the web
password file), runs `hil/refbench.sh` on the Pico and then on the
Pico 2, and writes `summary.md` with both tables (default
`~/spork-perf/<date>-<commit>`, the reference the newest
`~/BlueSCSI_V2_Universal_*.uf2`).

Both boards' suites run at the same time in CI, and their throughput
measurements take turns (`bench_lock` in `hil/lib.sh`,
`/run/lock/spork-bench.lock`): two measurements at once compete for the
lab PC's CPU and PCI bus, which cost the RP2350's 512-byte writes up to
18 % (1.40 instead of 1.70 MB/s with the same firmware, 2026-12-12).

`SPORK_CODE_IN_FLASH=1 cargo fw-rp2350 --target-dir target/flashcode`
builds an RP2350 firmware with all code in the flash (only the PHY's
`.fast_text` stays in the pinned XIP cache), for measuring what running
the code from RAM buys; never released. Measured on 2026-12-10 (RAM
disk, MB/s, code in RAM against code in flash): 512-byte reads 1.70
against 0.33, 4 KiB reads 4.68 against 1.98, 32 KiB reads 7.83 against
5.91, SD card 256 KiB reads 8.19 against 6.78 and writes 6.05 against
4.65; the flash build fails the gate. The RP2040, code in flash at
200 MHz, reads 512 bytes at 0.42 MB/s.

A debug probe capturing the log (`hil/rtt.sh`) changes none of these
values (PLT-161c). Before the firmware dropped frames on a full buffer,
`probe-rs attach` made every log line wait for the probe: 3.9 ms per
512-byte command on the RP2350 instead of 0.3 ms, and stretches away
from selection over 100 ms.

## Results on the lab PC

Each HIL step copies its `hil-out` to
`/var/lib/spork-hil/results/<run number>-<commit>/<board>` on the lab PC,
the WiFi step to `…/<run number>-<commit>/wifi` (group `spork`, which the
operators belong to), besides the files the step
keeps for 30 days; the newest 100 runs stay.

`hil/trend.py [N]` lists the failures of the last N runs (default 10) by
check and board, with the runs each came in: a failure that comes back
is a bug, also when each run on its own looked explainable. Read it
before calling CI green.

A suite ends in one of three ways besides PASS: FAIL (a check failed),
**BOARD FAILURE** (the board stopped answering on a link the rig does
not break, its USB console or its web interface; exit 1, a failed run)
and RIG FAILURE (the rig itself: the probe busy, a lock not free, no
adapter, a privileged helper refused; exit 2). A board that does not
answer on the lab network is a FAIL.
A board failure appends the board's RAM log, as soon as its web
interface answers within 30 s, to `hil-out/board-failure.log` (network
names and passwords left out), whose `Start:` line (PLT-003) tells
whether a restart in the run was the firmware's own, a watchdog timeout
or a reset.
When a suite ends because the board does not answer (BOARD FAILURE,
or no answer on the lab network), `board_dump` in `hil/lib.sh` first
reads both cores' backtraces and registers over the probe with gdb into
`hil-out/<suite>/board-dump.txt`, before the next configuration or flash
resets the board: where a hang sits (CI run 637 lost a hung Pico 2 to the
next run's flash).

## USB device check (PLT-100)

`hil/usbcheck.sh OUTDIR` is the last step of each board's job. The
smoke suite writes the start time and the board's USB port
(`OUTDIR/started`, `OUTDIR/usbport`); the check reads the host's kernel
log since then and fails on any failed descriptor read or other
enumeration error on that port, and when the board is not on the bus at
the end: the firmware did not answer the host. A USB reset that the
board answers is no error: the host resets the device when a restart
breaks off one of its requests, such as reading the board's USB drive
after a change, which the suites' configuration reloads did 6 to 9
times a run on the RP2040 (CI runs 664 to 670). Every probe-rs call of the scripts goes through `hil/probe-rs.sh`, which
records when it ran in `$HIL_STATE/probe-<board>-<user>`: each call
stops the cores for a moment, and a host request that falls in it goes
unanswered too. The check leaves out what falls in those windows and
15 s after, and names how many. The firmware's `Start:` line (PLT-003)
tells whether a restart in between was its own, a watchdog timeout or a
reset.

## Board lock

Each board with its debug probe and RTT, and for the `rp2040` board the
SCSI rescan and the emulated disk, is used by one party at a time under
its lock (Boards, above): `/run/lock/spork-board.lock` or
`/run/lock/spork-board-rp2350.lock`. The file is root-owned
and mode 0666, created at boot by `/etc/tmpfiles.d/spork-board-lock.conf` (both locks);
the PC runs with `fs.protected_regular=2`, which lets any user open a file in
the sticky `/run/lock` only when it belongs to the directory's owner.

By hand, take the lock with `-o`, so background children of the command do
not keep it, and stop any RTT capture at the end of the run:

```
flock -o /run/lock/spork-board.lock <command>
```

The `hil/` scripts take the lock themselves (fd 9, waiting up to
`HIL_LOCK_WAIT` seconds, 45 min in CI) and pass it to the scripts they call;
the RTT capture runs with the lock fd closed and is stopped when the suite
ends.

## Lab PC setup

The lab PC `labrick.huebner.org` is set up with Ansible from the
`netzhansa-infra` repository: `playbooks/labrick.yml` with the roles
`scsi-spork-hil` (packages, user `hil` and group `spork`, udev rules for
the emulated disks, the debug probe and the Pico in BOOTSEL mode, the
privileged helper and its sudo rule, the board lock, the watchdog,
probe-rs and picotool) and `schaufenster-runner` (runner `labrick`, label
`hil-scsi`, services `schaufenster-runner@1` and `@2`, user `hil`, files
under `/var/lib/hil`). `docs/labrick.md` there describes the PC,
access and installation.

## Running and reading results

- Trigger: push to `main`, or start the pipeline `rig` on the project's
  builds page (`POST /hanshuebner/scsi-spork/builds` with
  `{"pipeline": "rig", "ref": "main"}`).
- Results: the step's log ends with the summary table, and its files are
  all outputs. `GET /hanshuebner/scsi-spork/results?kind=test&bad=true`
  lists the failed checks.
- By hand on the PC, with an ELF at hand:
  `BOARD_CONFIG_BIN=board-config.bin hil/smoke.sh spork.elf out` (as
  `hans` or `hil`), or the single steps `hil/flash.sh ELF BOARD_BIN`,
  `hil/rescan.sh`.
- Runner state: `systemctl status 'schaufenster-runner@*'`,
  `journalctl -u 'schaufenster-runner@*'`.
