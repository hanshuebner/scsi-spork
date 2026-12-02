# HIL runner on the lab PC

The first stage of `integration-plan.md` in operation: every push to `main`
builds the RP2350 firmware, flashes it into the v2 board on the lab PC
`weinberg-labor` and runs a smoke suite against the emulated disk on SCSI
ID 3. The scripts are shell scripts under `hil/`; the pytest harness of the
plan replaces them as the test groups grow.

## Flow

`.forgejo/workflows/hil.yml`, on push to `main` and `workflow_dispatch`:

1. `build` on `[self-hosted, netzhansa, amd64]`: `cargo fw-rp2040` and
   `cargo fw-rp2350`, and `spork-board image hil/board.toml
   target/board-config.bin`; both ELFs and the board configuration image
   uploaded as artifact `hil-firmware`.
2. `smoke` on `hil-scsi` (the lab PC, host mode): downloads them and runs
   `hil/smoke.sh fw hil-out`; uploads `hil-out` as artifact
   `hil-results`, also when the suite fails.

The concurrency group `hil-rig` queues runs; a running job always finishes.

## Rig power

The v2 board runs from its Molex drive power connector with the `PWR_ON`
jumper fitted, as in a host computer; the controller's USB port is not
needed for the suite. With the controller's USB as the only supply, the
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
- `flash.sh ELF BOARD_BIN` writes the image with `probe-rs download
  --binary-format bin --base-address` to the last 8 KiB of the flash
  (0x101FE000 on the RP2040, 0x103FE000 on the RP2350; `spork-board
  address rp2040|rp2350` prints them), then the firmware, then resets.
  The firmware logs `Board configuration: 2 keys, save 1` at start-up.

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
| Rig health | `smoke.sh` | tools present, probe on USB, probe not in use, sudo for the helper, host0 is `aic7xxx` |
| Flash | `flash.sh` | board configuration image, firmware (`probe-rs download`), `reset` |
| Log | `rtt.sh` | defmt over RTT (`probe-rs attach`) into `rtt.log`, stopped at the end |
| Attach | `rescan.sh` | ID 3 removed and rescanned; vendor QUANTUM, the RAM disk size of the chip |
| INQUIRY, READ CAPACITY | `sg_inq`, `sg_readcap` | vendor, last LBA 511, 512-byte blocks |
| Data integrity | `dd` with O_DIRECT | 5 × 256 KiB random write and read back at `min_period` 50, 100 and 200 ns |
| ext2 round trip | `mkfs.ext2`, mount, `e2fsck -f -n` | files written, fsck clean, contents identical after remount |
| Throughput | `bench.py` | O_DIRECT read and write per request size (reported, no threshold) |
| SD card image | `dd` with O_DIRECT on ID 4 | the card's `HD40_512.hda` (64 MB) answers as ID 4; 16 MB and 64 MB random write and read back equal; read and write rate reported |
| Board configuration save | `console.sh`, `SPORK_BCF_STATS` | a `:set` over the probe while the host reads ID 3 continuously is answered within 1 s; with an `:unset` it saves twice (BCF-4); erase and program times reported; ID 3 answers and keeps data afterwards |
| Selection gap | `SPORK_SELECTION_GAP`, `SPORK_STEP_MAX` | core 0's longest stretch away from waiting for a selection since the first connection under 100 ms, none over 100 ms (PLT-161); the longest run of each main-loop step reported |
| Host errors | kernel log since the board lock was taken | no parity, bus free, offline or timeout messages, including those of the save check |

Outputs in OUTDIR: `summary.md` (also printed to the job log), `rtt.log`,
`kernel.log`, `bench.txt`, `state.txt` (commit, firmware hash, kernel,
probe-rs version, negotiated period and offset).

The SD card in the board is a scratch card with one exFAT partition holding
`HD40_512.hda`, a 64 MB file (131072 sectors). The SD check overwrites its
contents on every run. To set the card up again, turn SD card passthrough on in
`hil/board.toml` (`[passthrough] enabled = true`), let the firmware
expose the blank card through the RAW fallback (no images on it) as ID 1
and, on the PC, partition it (`sfdisk`, one type-7 partition from sector 2048),
`mkfs.exfat` it, and copy a 64 MB file of that name onto it.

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

## Board lock

Board, debug probe, RTT, SCSI rescan and the emulated disk are used by one
party at a time under `/run/lock/spork-board.lock`. The file is root-owned
and mode 0666, created at boot by `/etc/tmpfiles.d/spork-board-lock.conf`;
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

`hil/pc/provision.sh` brings the PC to this state; it is idempotent and runs
as root from a copy of `hil/pc`:

| Item | Where |
|---|---|
| Packages | `sg3-utils`, `lsscsi`, `e2fsprogs`, `usbutils`, `python3`, `git`, `nodejs` (18, runs the v3 actions in host mode) |
| User `hil` | groups `dialout`, `plugdev`, `spork`, `adm` (kernel log via the journal) |
| Group `spork` | owns the emulated disk (`/etc/udev/rules.d/70-spork-disk.rules`: `sd*` at IDs 3 and 4 on the aic7xxx adapter (any host number) with vendor QUANTUM); members `hil` and `hans` |
| Debug probe access | `/etc/udev/rules.d/69-spork-debugprobe.rules`, group `plugdev` |
| Privileged helper | `/usr/local/libexec/spork-hil-priv`: delete and scan ID 3, `min_period`, `revalidate`, buffer flush, mount and unmount of the emulated disk at `/run/spork-hil/mnt` |
| sudo | `/etc/sudoers.d/spork-hil`: `hil` may run only the helper |
| Board lock | `/etc/tmpfiles.d/spork-board-lock.conf` |
| Watchdog | `/etc/systemd/system.conf.d/spork-watchdog.conf`: systemd feeds the iTCO watchdog, `RuntimeWatchdogSec=30s`, `RebootWatchdogSec=10min` |
| probe-rs | `/usr/local/bin/probe-rs` (0.32.0) |
| forgejo-runner | `/usr/local/bin/forgejo-runner` (v13.2.1), config and registration in `/home/hil/runner/`, job directories in `/home/hil/runner/work` |
| Service | `forgejo-runner-hil.service`, user `hil`, capacity 1, label `hil-scsi:host`, runner name `weinberg-labor-hil` on `hanshuebner/scsi-spork` |

The PC has no curl. Binaries are downloaded on another machine, checked
against the release's `.sha256` file and copied over:

```
curl -LO https://code.forgejo.org/forgejo/runner/releases/download/v13.2.1/forgejo-runner-13.2.1-linux-amd64
curl -LO https://code.forgejo.org/forgejo/runner/releases/download/v13.2.1/forgejo-runner-13.2.1-linux-amd64.sha256
shasum -a 256 -c forgejo-runner-13.2.1-linux-amd64.sha256
scp -4 -r hil/pc forgejo-runner-13.2.1-linux-amd64 weinberg-labor.huebner.org:/tmp/
ssh -4 weinberg-labor.huebner.org sudo /tmp/pc/provision.sh --runner /tmp/forgejo-runner-13.2.1-linux-amd64
```

A new registration needs a token from
`GET /api/v1/repos/hanshuebner/scsi-spork/actions/runners/registration-token`
(or the repository's Actions settings), passed with `--token-file`;
provisioning registers only when `/home/hil/runner/.runner` is missing.

## Running and reading results

- Trigger: push to `main`, or run the `hil` workflow from the repository's
  Actions page (`workflow_dispatch`).
- Results: the job log ends with the summary table; the artifact
  `hil-results` holds all outputs. `cilog hanshuebner/scsi-spork` shows
  failed jobs.
- By hand on the PC, with an ELF at hand:
  `BOARD_CONFIG_BIN=board-config.bin hil/smoke.sh spork.elf out` (as
  `hans` or `hil`), or the single steps `hil/flash.sh ELF BOARD_BIN`,
  `hil/rescan.sh`.
- Runner state: `systemctl status forgejo-runner-hil`,
  `journalctl -u forgejo-runner-hil`.
