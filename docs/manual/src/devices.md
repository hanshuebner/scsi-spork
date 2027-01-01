# Devices

The board serves up to eight devices on the bus, one per SCSI ID, from
image files on the SD card. This chapter describes each device type;
[Configuration](configuration.md) lists every key. Keys are given as
`spork.toml` key / `bluescsi.ini` key.

## Hard disks

Image files named `HD<id>…` (`HD0.hda`, `HD1-System7.img`), or any image
with `type = "fixed"` / `Type = 0`.

- **Raw images** (`.hda`, `.img`, `.bin` and others): the file is the
  disk, block by block.
- **VHD images**: fixed VHDs with 512-byte blocks are served read-write.
  Dynamic VHDs are served read-only; with an
  [overlay](overlays-and-kiosk.md) the host can write to them.
- **Block size**: from the name (`HD0_1024.hda`) or `block-size` /
  `BlockSize`; 512 by default.
- **Read-only**: a file with the read-only attribute is a
  write-protected disk.
- **Geometry** for hosts that ask for it: `sectors-per-track` /
  `SectorsPerTrack`, `heads-per-cylinder` / `HeadsPerCylinder`.

Removable disks (`RE`), magneto-optical disks (`MO`), floppies (`FD`) and
Zip disks (`ZP`) are disks with a removable medium. They can be ejected by
the host; `reinsert-after-eject` / `ReinsertAfterEject` puts the medium
back.

### Two images and a switch

A switch at the board can choose between two images of a disk, for
example one with CP/M and one with MS-DOS. Connect it to the Qwiic
connector J6 of the BlueSCSI v2 Desktop board, between pin 1 (GND, black
in most cables) and pin 3 (SDA, blue). Leave pin 2 (3.3 V, red) and pin 4
(yellow) unconnected and insulated. A front panel uses the same connector
and cannot be connected together with the switch.

Without a matching plug, connect the switch at the Pico itself, between
pin 21 (GP16) and pin 23 (GND). Pin 21 is the last pin of the right row,
seen from above with the USB connector at the top; pin 23 is two pins
further up. Leave pin 22 between them unconnected.

The switch needs a card in native mode;
[convert the card](configuration.md#converting-between-the-modes) first if
it is in compatible mode, where the board always uses the image for the
open switch. In the web interface, open the ID on the SD card tab and choose the image
source "Two images, chosen by a switch", or write in `spork.toml`:

```toml
[system]
card-mode = "native"

[device.0]
type = "fixed"
image = "cpm.img"            # switch open
switch-image = "dos.img"     # switch closed
switch-on-reset = false
block-size = 256             # for both images; 512 without it
```

Both images use the block size set here; their file names do not change
it.

The board reads the switch when it starts. Moving it while the computer
runs changes nothing until the next start; the Status tab then says so.
With `switch-on-reset = true` a SCSI bus reset changes the image too, for
computers whose reset button resets the bus. Such a reset while the
computer writes then changes the disk under it. One switch serves every ID that has a `switch-image`, so two
drives can change together.

Install firmware 0.1.12 or later before you connect the switch. Earlier
versions take a board that starts with the switch closed for an older
revision and drive the pin against ground.

### LUNs

A device can have logical units 1 to 7 beside LUN 0, for hosts that use
them: in compatible mode the fourth character of the name
(`HD31.img` is ID 3, LUN 1), in native mode a table
`[device.<id>.lun.<n>]`. LUNs are disks only, at most four on the board.

`map-luns-to-ids` / `MapLunsToIDs` instead serves LUN *n* of the selected
ID from the device at ID *n*, for host adapters that address drives as
LUNs, such as the Atari Mega STE with its ICD adapter. The `MegaSTE`
preset turns it on.

### SASI

For hosts from before SCSI, a disk can stand in for a SASI controller
(`device = "xebec-s1410"`, `"omti-5000"`, `"dtc-510"` and others; see
[Configuration](configuration.md#sasi-controllers)). A geometry the host
sets is kept next to the image in `<image>.geometry.txt`.

## CD-ROM drives

Images named `CD<id>…`, or `type = "cdrom"` / `Type = 2`:

- `.iso`: one data track;
- `.bin` with a `.cue` of the same name, or a folder with a `.cue` sheet
  and its files: several tracks, also audio tracks, which the drive plays
  when `enable-cd-audio` / `EnableCDAudio` is on.

A drive can hold several discs and change them when the host ejects
one: an image list (`images = [...]` / `IMG0` … `IMG9`), an image folder
(`image-dir` / `ImgDir`, or a folder `CD<id>`), or several images whose
names start the same (`CD3-a.iso`, `CD3-b.iso`). After the last disc the
first comes back; a bus reset returns to the first. `start-ejected` /
`StartEjected` starts with the tray open.

## Tape drives

Images named `TP<id>…`, a folder `TP<id>` of tapes changed on eject, or
`type = "tape"` / `Type = 5`:

- **SIMH TAP** (`.tap` or any file in that format) and **TPC** (`.tpc`)
  keep records and filemarks;
- **raw** files are one tape file of fixed-size records; a **folder
  tape** (a folder like `TP0 - backup`) holds one file per tape file.

An empty file is a blank tape that grows as the host writes. The drive
supports filemarks, spacing in both directions, LOCATE and READ POSITION,
erase and the density in MODE SELECT (`tape-density` / `TapeDensity`).
Presets such as `TZ30` or `TDC3820` set the identity of a particular
drive.

## Printers

A folder `PR<id>`, a file `PR<id>`, or `type = "printer"` / `Type = 9`
puts an Apple Personal LaserWriter SC on the bus. Every print job is
saved in the folder `PR<id>` as `print_0001.bin`, `print_0002.bin`, …:
the commands and data the host sent, for conversion on a computer
afterwards.

## RAM disk

A small disk in the board's memory, independent of the card: up to
64 KiB on the Pico, 128 KiB on the Pico 2, empty at every power-up. Set
it on the SD card tab at a free ID ("Put the RAM disk here") or with
`:set ramdisk.id 3` on the console. On the Pico W it shares memory with
WiFi: one or the other.

## SD card passthrough

With `[passthrough] enabled` (Board, Passthrough), a card without any
image is served whole as one disk, at ID 1 unless set otherwise,
including a card without a file system. This lets a host format and use
the card directly. The board writes nothing to such a card, not even its
log.

## Time

The board keeps the time of day for file times and log lines. Over WiFi
it takes the time from NTP servers (`[time] ntp-servers`, else those
DHCP names, else `pool.ntp.org`); otherwise from the browser showing the
web page, or as an estimate from the newest file on the card.
`[time] timezone` sets the local zone; the Board tab offers the
browser's.
