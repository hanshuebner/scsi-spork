# scsi-spork

scsi-spork is firmware for SCSI device emulators with a Raspberry Pi
Pico. It serves hard disks, CD-ROM drives, tape drives and printers to
vintage computers from image files on an SD card, and it is managed from
a web browser over USB or WiFi. In initiator mode it works the other way
round and copies the drives of a machine onto the card.

The first supported board is the BlueSCSI v2 Desktop 50-pin board with a
Pico, Pico W, Pico 2 or Pico 2 W. SD cards made for BlueSCSI work as they
are.

![Status view](images/web-status.png)

## This manual

- [Getting started](getting-started.md): from a bare board to a disk on a
  vintage computer.
- [The web interface](web-interface.md) and [Console](console.md): the
  two ways to manage the board.
- [Devices](devices.md): disks, CD-ROMs, tapes, printers, RAM disk.
- [Overlays and kiosk mode](overlays-and-kiosk.md): keeping images
  unchanged.
- [Initiator mode](initiator.md): imaging the drives of a machine.
- [The USB device](usb.md): console, network link and card-reader mode.
- [Configuration](configuration.md): every key of `spork.toml` and
  `bluescsi.ini`.
- [Updating the firmware](updating.md) and
  [Troubleshooting](troubleshooting.md).

## Performance

Measured on 2026-12-15 with Linux on the same SD card image and the same
host, the Pico on an Adaptec 2940 (Fast-10) and the Pico 2 on a 2940UW,
scsi-spork 0.1.8 against BlueSCSI v2 2026-12-03 (14cf349) on the same
board. Throughput in MB/s with direct I/O, sequential; access time in ms,
the median of 300 single requests at random positions of the image (the
time a host waits for a block it did not ask for before):

| Measurement | Pico, scsi-spork | Pico, BlueSCSI | Pico 2, scsi-spork | Pico 2, BlueSCSI |
|---|---|---|---|---|
| Read, 512 bytes | 0.34 | 0.32 | 1.39 | 0.36 |
| Read, 4 KiB | 1.39 | 1.83 | 3.21 | 2.14 |
| Read, 32 KiB | 4.03 | 6.28 | 6.70 | 7.05 |
| Read, 256 KiB | 5.71 | 9.23 | 9.26 | 9.38 |
| Write, 512 bytes | 0.14 | 0.16 | 0.28 | 0.20 |
| Write, 4 KiB | 0.86 | 1.14 | 1.85 | 1.41 |
| Write, 32 KiB | 2.63 | failed | 4.75 | 3.93 |
| Write, 256 KiB | 4.20 | failed | 6.26 | 7.19 |
| Access, read 512 bytes | 2.21 ms | 2.06 ms | 0.55 ms | 1.76 ms |
| Access, read 4 KiB | 3.14 ms | 2.23 ms | 1.31 ms | 1.91 ms |
| Access, write 512 bytes | 6.18 ms | failed | 1.61 ms | 2.30 ms |
| Access, write 4 KiB | 6.86 ms | failed | 2.05 ms | 2.72 ms |

"failed": not measured. On the rig's Pico with its one SD card, a
WRITE during the 32 KiB writes (in one run already during the 4 KiB
writes) ended with an error from BlueSCSI's SD card ("logical unit
communication failure") in each of three runs, and BlueSCSI then answered
with errors until it was restarted; the measurements after that point
did not run. Its smaller writes and all its reads worked, and on the
Pico 2 it ran without an error. Whether the card, the board or the
test's long series of writes causes it is not known yet. BlueSCSI runs
the SD card at 41 MHz, scsi-spork at 25 MHz, which explains its faster
large reads on the Pico.

## License

The firmware is MIT licensed. Its source, issues and releases are at
[github.com/hanshuebner/scsi-spork](https://github.com/hanshuebner/scsi-spork).
