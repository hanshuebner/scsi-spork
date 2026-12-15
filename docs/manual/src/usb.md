# The USB device

The Pico's USB port is the board's link to a computer. It powers the
board when the SCSI bus doesn't, and depending on the chip and the board
settings the computer finds a serial console, a network link to the web
interface, and a small drive that opens the web interface. In
[card-reader mode](#card-reader-mode) the board becomes a USB drive with
the SD card.

## What the computer sees

The board is a composite USB device, full speed (12 Mbit/s):

| | |
|---|---|
| Vendor and product ID | `1209:a711` (pid.codes) |
| Manufacturer and product | `scsi-spork` |
| Serial number | 16 hex digits, unique per board (from the flash chip on the Pico, from the chip itself on the Pico 2) |

Its parts:

| Part | Pico, Pico W | Pico 2, Pico 2 W |
|---|---|---|
| [Serial console](#serial-console) | always | always |
| [Network link](#network-link) | when the board's RAM is free for it, see below | always |
| [Launch drive](#launch-drive) | – | always |
| [Card reader](#card-reader-mode) | only in card-reader mode | only in card-reader mode |

On the Pico and Pico W the network link shares 64 KiB of RAM with WiFi
and the [RAM disk](devices.md#ram-disk). The first of these that is
configured gets it:

1. WiFi, when the board has a WiFi network set (`[wifi] ssid`);
2. the RAM disk, when it has one (`[ramdisk] id`);
3. otherwise the USB network link, unless `[web] usb = false`.

A Pico without board settings therefore has the network link; a Pico W
that joins a WiFi network has none, and its web interface is reached over
WiFi. The Pico 2 and Pico 2 W have room for all of them.

The Pico 2 appears on USB only after it has read the SD card, a fraction
of a second after power-up. The Pico's console appears at once.

## Serial console

A serial port: `/dev/ttyACM0` (or a higher number) on Linux,
`/dev/cu.usbmodem…` on macOS, `COM3` or similar on Windows. Any terminal
program works; the baud rate doesn't matter. The terminal must set DTR,
as `screen`, `minicom`, `picocom`, PuTTY and the Arduino serial monitor
do.

```
picocom /dev/ttyACM0
screen /dev/cu.usbmodem1101
```

On connecting, the console prints the network status, then the board's
log from its start (as far as the 16 KiB in RAM reach), then every new
log line. It is the place to see what the board does before WiFi and the
web interface are up, and to set up the board without them. The
[console reference](console.md) lists its keys and commands.

## Network link

The board is a USB network adapter (CDC-NCM). macOS, Windows 11 and Linux
bring their own driver; Linux names the interface `enx…` after its MAC
address.

| | |
|---|---|
| Board | `10.83.0.1`, names `spork.local` and `spork-xxxx.local` (the last four digits of the serial number) |
| Computer | gets `10.83.0.2` to `10.83.0.9` from the board's DHCP server |
| Routes, DNS | the board announces neither: the computer keeps its own Internet connection |

Open `http://10.83.0.1/` or `http://spork.local/` in a browser. The web
interface needs no password on the USB link: whoever holds the cable is
in charge of the board. Over WiFi it asks for the password.

On Linux, a desktop's network manager configures the interface on its
own. Without one, ask for an address with `dhclient enx…` or
`networkctl`, or set `10.83.0.2/24` by hand.

## Launch drive

On the Pico 2 and Pico 2 W the computer also finds a small read-only
drive named `SPORK` with two files:

- `OPEN-SPORK.html` opens the web interface in the browser;
- `README.TXT` lists the addresses under which the board answers.

## Card-reader mode

In card-reader mode the board stops serving the SCSI bus and shows its
SD card to the computer as a USB drive. Copy images onto the card, edit
`spork.toml`, back up the card, without taking it out of the board.

### Starting it

- From the [console](console.md): `m`, then `y` to confirm. The board
  restarts into card-reader mode.
- At power-up: with `EnableUSBMassStorage = 1` in `bluescsi.ini`
  (`enable-usb-mass-storage = true` in `[system]` of `spork.toml`), the
  board starts in card-reader mode when a computer is connected and
  takes the board as a drive within one second
  (`USBMassStorageWaitPeriod`, in milliseconds). Otherwise it starts
  normally. This happens once per power-up: after leaving card-reader
  mode the board serves the bus again.

The Pico W and Pico 2 W cannot tell whether a computer is connected: with
the setting on and no computer, they wait the full wait period once at
power-up.

The web interface does not start card-reader mode, since the web
interface stops when it starts. In [initiator mode](initiator.md) the
board doesn't enter card-reader mode; it restarts normally.

### What the computer gets

- Normally the whole SD card as one drive, readable and writable.
- With `USBMassStoragePresentImages = 1`
  (`usb-mass-storage-present-images = true`), each disk image the board
  serves instead, as a drive of its own: the computer sees the disk the
  vintage machine sees. A read-only image is a read-only drive.

### While it runs

- The SCSI bus is not served.
- WiFi, the network link and the web interface are off.
- The log goes to the serial console only, not to `log.txt`; nothing on
  the board writes to the card while the computer owns it.
- The LED is on and flickers with each read and write. On the Pico W and
  Pico 2 W it stays dark, because the WiFi chip that drives it is off.

Transfers run at full-speed USB, about 0.8–0.9 MB/s.

### Leaving it

Eject the drive (all of them, with images) on the computer. The board
writes what is pending, restarts, reads the card afresh and serves the
bus again. Pulling the SD card or restarting from the console ends the
mode too.

## Installing firmware over USB

Hold the BOOTSEL button on the Pico while plugging it in, or press `b`,
then `y` on the console: the Pico's own boot loader appears as a drive
named `RPI-RP2` (Pico, Pico W) or `RP2350` (Pico 2, Pico 2 W). Copy the
release's `.uf2` file for the chip onto it; the Pico restarts with the
new firmware. See [Updating the firmware](updating.md).
