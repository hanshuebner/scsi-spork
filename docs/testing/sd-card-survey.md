# SD card survey (TST-16) — handover

Status 2026-12-16. The work on access time and throughput against
BlueSCSI (`docs/roadmap.md`, "Throughput against BlueSCSI") now waits
for this survey: the card sets the pace of single requests, so firmware
changes are judged on cards that are fast themselves.

## Why

- A 512-byte random read on the Pico takes about 1.3 ms of command work
  (host, adapter, bus phases, firmware) plus the card's own access time.
  The card's share differs by card: the SanDisk Max Endurance 64 GB
  (CID name SH64G) answers 512-byte reads in 2.00 ms through the whole
  chain, the rig's NCard in 2.2 ms.
- The card also limits sequential rates: the SH64G reads 4.5–4.8 MB/s
  at the board's start-up and gives 4.9 MB/s at 40 MHz SD clock, where
  the NCard gives 5.7 MB/s at 25 MHz. A faster SD clock gains little on
  a slow card.
- Random writes differ most between cards (SH64G 3.7 ms, NCard
  4.8–6.2 ms for 512 bytes), and the card's housekeeping holds up single
  writes by tens of ms now and then.

## Stage 1: all cards on the Mac

`tools/sdcard-survey.py` (standard library only, Python 3.9 or newer;
`/usr/bin/python3` of the Xcode command line tools does) writes a test
file to the mounted card, bypasses the macOS cache (`F_NOCACHE`, read
ahead off), and measures:

- sequential write and read of the file (128 MB, 256 KiB requests),
  with the data compared;
- 300 reads of 512 bytes and 300 of 4 KiB at random positions in the
  file: median, 95th percentile, maximum;
- the same for writes into the file. The file is allocated by then, so
  only its data blocks change, as with a disk image on the board.

It removes the file and appends one JSON line to `--out`. Nothing else
on the card is touched; the card needs 128 MB free and a file system
macOS mounts (FAT32 or exFAT).

A series of cards, numbered by the tool:

```
python3 tools/sdcard-survey.py --batch --out ~/sdcard-survey.jsonl
```

It asks for card 01 (or one more than the highest number already in
`--out`; `--start N` sets it), measures the card as soon as its volume
mounts, ejects it and asks for the next. Write the number on each card
when asked, and note per number brand, model, capacity and the speed
marks (class, U1/U3, V30, A1/A2). Ctrl-C ends the series; a later run
with the same `--out` continues the numbering.

One card by hand:

```
python3 tools/sdcard-survey.py --label 07-sandisk-max-64 \
    --out ~/sdcard-survey.jsonl /Volumes/CARD
```

Calibration: also run the cards whose board values are known, the
SH64G (now in the Pico) and, when the rig cards are out anyway, the
rig's NCard. Their Mac values against their board values (above and
in `docs/manual/src/introduction.md`) show how the Mac's numbers carry
over.

Limits of the Mac measurement:

- The Mac's reader runs UHS-I cards at 1.8 V in UHS modes (up to
  SDR104); the boards run them at 3.3 V in high speed (25 MHz, trials up
  to 40 MHz). Sequential rates on the Mac are therefore far above what a
  board gets; the access times, the card's own latency, carry over
  better. Rank by those.
- Whether a card keeps its data at 33–40 MHz on the board (OQ-PLT-25)
  only the rig shows. The SanDisk SL08G and SS04G failed at 33 MHz on
  2026-12-12 before the command fix; they belong in stage 2 as the
  hardest cases, whatever their Mac ranking.
- A random read median under 50 µs comes from a cache; the script
  warns. Writes of 512 bytes may go through a read of the surrounding
  page on macOS; the calibration cards show whether that skews them.

Ranking: random 512-byte and 4 KiB read median first, then random
write median and p95, then sequential read. Take the best three or four
to stage 2, plus the calibration cards and the two old SanDisk cards.

## Stage 2: the chosen cards on the rig

On each card: one exFAT partition with `HD4.hda`, 64 MB (upload it
through the web page or copy it on the Mac: `mkfile -n 64m HD4.hda`
gives a sparse file, so write it with `dd if=/dev/zero of=HD4.hda bs=1m
count=64` instead). Put the rig's own card aside, labelled, and put it
back afterwards; CI's smoke suite needs the rig cards' images.

Per card and board, with the board lock held (`hil/lib.sh`,
`hil_lock`) and no CI job on the board:

1. Flash the trial build (`hil/flash.sh ELF`).
2. Attach ID 4 (`adapter_paths`, then `$PRIV --id 4 scan`), agree the
   fastest period (`$PRIV --id 4 min-period 12`, `revalidate`).
3. Write 32 MB of random data to ID 4 with `dd oflag=direct` and read
   it back twice with `iflag=direct`, compared with `cmp`.
4. `python3 hil/cardbench.py /dev/sdX -w`: throughput and access time
   (TST-14 method).
5. Read the board log for SD errors: `timeout`, `CRC`, `rejected`,
   `retry` (the log endpoint or `log.txt`; filter WiFi lines out).

The trial builds (local, in `target/sdcards/`, not in git; rebuild with
the build variables of `firmware/src/sdio.rs`, `cargo fw-rp2040
--target-dir target/sdx` and so on):

| File | Board | SD clock | Cycles per clock |
|---|---|---|---|
| `rp2040-25mhz.elf` | Pico | 25 MHz | release default (25 MHz limit) |
| `rp2040-33mhz.elf` | Pico | 33.3 MHz | 6 |
| `rp2040-40mhz.elf` | Pico | 40 MHz | 5 |
| `rp2350-25mhz.elf` | Pico 2 | 25 MHz | release default (25 MHz limit) |
| `rp2350-30mhz.elf` | Pico 2 | 30 MHz | 5 |
| `rp2350-37mhz-rising.elf` | Pico 2 | 37.5 MHz | 4, CLK past the synchronizer |
| `rp2350-37mhz-falling.elf` | Pico 2 | 37.5 MHz | 4, as rising, lines change on the falling edge |

`SPORK_SD_HS_CYCLES` sets the cycles; 4 needs `SPORK_SD_CLK_BYPASS=1`
and `SPORK_SD_HS_HIGH=2`, the falling build adds
`SPORK_SD_TX_FALLING=1`. The receive and send delays of each build
(`SPORK_SD_RX_DELAY`, `SPORK_SD_TX_DELAY`) were not recorded with the
files; the board logs its SD clock at start-up, and a rebuild for the
default change goes through the PIO simulator tests in
`crates/spork-pio/tests/sd.rs` first, which check the margins of each
setting.

The other `rp2350-250-*` builds run the system clock at 250 MHz
(`SPORK_SYS_MHZ`); there the bus agrees only 108 ns, so they are out.

Then the comparison (TST-15) with the best card on both boards:
`hil/refbench.sh` as in `docs/testing/hil-runner.md`.

## Results so far

SanDisk Max Endurance 64 GB (SH64G, exFAT) in the Pico, 2026-12-15/16,
data equal twice at every clock, no SD errors:

| Pico, SH64G | 25 MHz | 33 MHz | 40 MHz |
|---|---|---|---|
| Card read at start-up | 4.5 MB/s | 4.5 MB/s | 4.8 MB/s |
| Read 256 KiB | 4.61 MB/s | 4.94 MB/s | 4.96 MB/s |
| Write 256 KiB | 4.39 MB/s | 4.73 MB/s | 4.82 MB/s |
| Random read 512 B | 2.00 ms | 2.04 ms | 2.04 ms |
| Random read 4 KiB | 2.89 ms | 2.85 ms | 2.80 ms |
| Random write 512 B | 3.78 ms | 3.70 ms | 3.71 ms |

BlueSCSI with the SH64G in the Pico: its log on the card shows it
started (SD clock 41 MHz), found `HD4.hda` and configured ID 4, and ends
there; ID 4 never answered the host. With the NCard its long write
series failed with "LU communication failure". The Pico 2 trial at
37.5 MHz with the SH64G is still to be run.

## After the survey

1. Raise the default SD clock where all chosen cards pass (Pico 40 MHz;
   Pico 2 37.5 MHz with the better edge) and tighten
   `hil/perf-baseline.json`.
2. Choose the rig cards by the survey and record their models in
   `docs/testing/hil-runner.md`.
3. Run `hil/refbench.sh` on both boards and update the manual's table.
4. RP2040 access time: CRC on core 1, encoding off the CPU (roadmap).


## Survey of 2026-12-16 (Mac)

`sdcard-survey-2026-12-16.jsonl`, 12 cards (no 04). Medians in ms; the
4 KiB write column also gives the 95th percentile.

| Card | Volume | Read 512 B | Read 4 KiB | Write 512 B | Write 4 KiB (p95) | Seq. write / read MB/s | Card |
|---|---|---|---|---|---|---|---|
| 01 | NO NAME | 0.356 | 0.475 | 0.68 | 0.72 (1.44) | 8.6 / 91.0 |  |
| 02 | INTENSO | 0.271 | 0.422 | 0.95 | 0.96 (1.91) | 9.4 / 20.9 |  |
| 03 | MacPack | 0.410 | 0.389 | 0.63 | 0.64 (1.31) | 31.1 / 46.7 |  |
| 05 | 4GB | 0.370 | 0.460 | 0.75 | 0.76 (1.52) | 4.9 / 44.0 |  |
| 06 | Untitled | 0.383 | 0.407 | 0.57 | 0.59 (1.18) | 50.2 / 83.9 | SanDisk Max Endurance (SH64G or SH32G), now in the rig |
| 07 | MS-DOS_6 | 0.416 | 0.416 | 9.15 | 9.95 (18.93) | 12.9 / 44.1 |  |
| 08 | NO NAME | 0.360 | 0.392 | 0.55 | 0.56 (1.14) | 19.0 / 84.4 | SanDisk Max Endurance (SH64G or SH32G), now in the rig |
| 09 | NO NAME | 0.515 | 0.697 | 1.24 | 1.25 (2.50) | 4.6 / 23.0 |  |
| 10 | UNTITLED | 0.347 | 0.508 | 1.07 | 1.08 (2.15) | 9.1 / 21.1 |  |
| 11 | SD | 0.524 | 0.803 | 1.07 | 1.10 (2.31) | 8.9 / 41.5 |  |
| 12 | PRUSAI3MK3 | 0.599 | 0.638 | 1.04 | 1.06 (2.00) | 3.0 / 42.7 |  |
| 13 | PCDOS_6 | 0.290 | 0.574 | 166.47 | 168.30 (178.03) | 3.1 / 14.9 |  |

Cards 07 and 13 write too slowly for disks (9 and 166 ms per random
write). 06, 08 and 03 rank best overall; 02 reads 512 bytes fastest and
runs at 21 MB/s sequential, which suggests it lacks UHS modes.

## Rig cards since 2026-12-16

Survey cards 06 and 08, both SanDisk Max Endurance: SH64G (64 GB,
exFAT) in the Pico, SH32G (32 GB, FAT32) in the Pico 2. The smoke suite
creates their image at ID 4 itself (`hil/cardprep.py`). The Pico 2's
256 KiB card read floor went from 7.52 to 7.0 MB/s with the SH32G
(7.26 to 7.96 MB/s measured).

BlueSCSI (the 2026-12-03 universal release) does not answer at ID 4
with either card on either board: its log ends after the list of
configured devices, at 41 MHz SD clock as well as with `SpeedGrade = B`
(30 MHz). With the earlier rig card it went on to "Initialization
complete". A BlueSCSI run with a card of another make tells whether it
is these cards.
