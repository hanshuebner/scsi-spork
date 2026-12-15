# Getting started

From a bare board to a disk on a vintage computer: install the firmware,
prepare an SD card, connect the board to the bus, check that it works,
and set up WiFi.

## What you need

- A **BlueSCSI v2 Desktop 50-pin board**, revision 2023_09a or later (the
  October 2023 design), with a **Pico, Pico W, Pico 2 or Pico 2 W**.
  Older boards are not supported.
- An **SD card**, Class 10 or faster, formatted FAT32 or exFAT. FAT12 and
  FAT16 work too; partitioned (MBR or GPT) and unpartitioned cards both
  do. Card images on FAT32 are limited to 4 GiB each; use exFAT for larger
  ones.
- A **USB cable** and a computer for the installation and the setup.

The modules differ in what they offer:

| | Pico | Pico W | Pico 2 | Pico 2 W |
|---|---|---|---|---|
| WiFi | – | yes | – | yes |
| USB network link | yes, when no RAM disk is set | without WiFi only | yes | yes, beside WiFi |
| RAM disk | 64 KiB | 64 KiB, without WiFi | 128 KiB | 128 KiB |
| [Overlays](overlays-and-kiosk.md) at once | 1 | 1 | 2 | 2 |

The Pico 2 is the faster board; see the
[performance figures](introduction.md#performance).

## 1. Install the firmware

1. Download the UF2 file for your chip from the
   [releases page](https://github.com/hanshuebner/scsi-spork/releases):
   `scsi-spork-<version>-rp2040.uf2` for a Pico or Pico W,
   `scsi-spork-<version>-rp2350.uf2` for a Pico 2 or Pico 2 W.
2. Hold the **BOOTSEL** button on the Pico while plugging it into the
   computer. A drive named `RPI-RP2` (Pico) or `RP2350` (Pico 2) appears.
3. Copy the UF2 file onto that drive. The Pico restarts with scsi-spork.

One file serves all modules of a chip: the firmware finds out by itself
whether the module has WiFi. Later versions install from the web
interface ([Updating the firmware](updating.md)).

## 2. Prepare the SD card

Copy disk images into the card's top directory and name them so that the
name says what they are. This is the naming of BlueSCSI cards; a card
that works with BlueSCSI works with scsi-spork as it is.

| Name | Meaning |
|---|---|
| `HD0.hda` | hard disk at SCSI ID 0 |
| `HD10_512.hda` | hard disk at ID 1, LUN 0, 512-byte blocks |
| `CD3.iso` | CD-ROM drive at ID 3 |
| `TP5.tap` | tape drive at ID 5 |
| `RE2.img`, `MO2.img`, `FD2.img`, `ZP2.img` | removable disk, magneto-optical disk, floppy, Zip disk |

The two letters give the device type, the next digit the SCSI ID (0–7),
an optional second digit the LUN, and a number after `_` the block size.
The chapter [Devices](devices.md) describes each type, and
[Configuration](configuration.md) the files that configure more than the
names can say: `bluescsi.ini` from BlueSCSI, and `spork.toml`, the
firmware's own configuration file. A new card needs neither.

To make a blank disk, create it later in the web interface
([Files and images](web-interface.md#images)), or put an empty file
named `create_1024M_HD4.txt` on the card: at the next start the board
makes `HD4.bin` of 1 GiB from it.

## 3. Connect the board to the bus

- **Termination:** the SCSI bus needs a terminator at each of its two
  ends, and only there. If the board sits at the end of the cable, set
  its termination jumper to on; otherwise to off, and terminate the end
  of the cable. The firmware can't see or change this jumper.
- **Termination power:** the host adapter normally supplies it (pin 26 of
  the 50-pin cable). The board's back-feed jumper (`TERM_BCKF`) lets the
  board supply it as well. While the board is also powered over USB,
  leave the back-feed jumper and the `EPWR` jumper open, so the host's
  termination power doesn't feed into the computer's USB port.
- **SCSI IDs:** the image names (or the configuration) choose the IDs;
  the board has no ID switch. Each ID must be free on the bus: the host
  adapter is usually ID 7, and other drives keep theirs.
- **Initiator jumper:** the `ACK_En` jumper (J11) stays open for normal
  use. It is only for [initiator mode](initiator.md).

Insert the SD card, connect the SCSI cable, and switch on the computer.

## 4. Check that it works

The Pico's LED blinks a code after the start:

| Blinks | Meaning |
|---|---|
| 1 | images loaded, the board serves the bus |
| 2 | the board's settings were reset to their defaults |
| 3 | the card holds no image the board can serve |
| 5, repeating | no SD card found |

While the host talks to one of the board's devices, the LED is lit. On
the Pico W and Pico 2 W it also blinks once when WiFi starts, once when
it joins a network, and three times when it has joined.

The board writes what it does into `log.txt` on the card; the previous
run's log moves to `lastlog.txt`. The first line names the firmware
version, then each image follows with its ID, and a line like
`2 targets ready at 213 ms`. The same log appears on the
[USB console](usb.md#serial-console) and in the web interface.

When the host doesn't find a disk, see [Troubleshooting](troubleshooting.md).

## 5. Open the web interface

Connect the board to a computer over USB and open `http://10.83.0.1/` or
`http://spork.local/`. This works on every Pico 2 and Pico 2 W, and on a
Pico or Pico W without WiFi set up. Over USB the page needs no password.
See [The USB device](usb.md#network-link).

## 6. Set up WiFi (Pico W, Pico 2 W)

The WiFi network is stored in the board's flash memory, not on the card,
and survives card changes and firmware updates. The web interface over
WiFi always asks for a password, so WiFi needs one before it starts.

**From the web interface** (over USB): Board, WiFi, "Find networks",
choose the network, enter its password. If the board has no web password
yet, the same dialog asks for one. "Connect" stores both and joins the
network.

![WiFi settings](images/web-wifi.png)

On a Pico W the network list comes from a search at start-up, and WiFi
takes over from the USB network link at the next restart.

**From the USB console**, with any terminal:

```
:set wifi.ssid My Network
:set wifi.password secret-wifi-password
:set web.password secret-web-password
```

then `r` and `y` to restart. See [Console](console.md).

**From the SD card:** a file `spork-board-import.toml` on the card with

```toml
[wifi]
ssid = "My Network"
password = "secret-wifi-password"

[web]
password = "secret-web-password"
```

is read into the board's flash at the next start and renamed to
`spork-board-import.toml.done`; `spork-board-import.txt` reports what was
taken. Delete the `.done` file afterwards: it holds the passwords.

Once joined, the board is `http://spork.local/` in your network, and
`http://spork-xxxx.local/` by its unique name. Over WiFi the browser asks
for the web password; any user name works. The password crosses the
network unencrypted, as the page is served over plain HTTP: choose one
you don't use elsewhere.

When the board doesn't join, the console's `i` key and the Board, WiFi
view say why: network not found, wrong password, no address from DHCP.
The board keeps trying.
