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

Measured with Linux, `dd` with direct I/O on the card image, the Pico on
an Adaptec 2940 and the Pico 2 on a 2940UW, firmware 0.1.7, in MB/s:

| Block size | Pico read | Pico write | Pico 2 read | Pico 2 write |
|---|---|---|---|---|
| 512 bytes | 0.35 | 0.11 | 1.4 | 0.28 |
| 4 KiB | 1.4 | 0.80 | 3.1 | 1.8 |
| 32 KiB | 4.0 | 2.7 | 6.6 | 4.7 |
| 256 KiB | 5.7 | 3.7 | 9.0 | 6.3 |

## License

The firmware is MIT licensed. Its source, issues and releases are at
[github.com/hanshuebner/scsi-spork](https://github.com/hanshuebner/scsi-spork).
