# Updating the firmware

## From the web interface

Board, Firmware (`#board/firmware`) shows the running version and, if you
allow the check, the newer releases with their changes:

![Firmware](images/web-firmware.png)

- **Check for new versions:** the first visit asks whether the page may
  look for new versions. The browser, not the board, fetches the list
  from `updates.netzhansa.com`; the request carries the firmware
  version, the chip and a random board number, and nothing else. The
  answer can be changed here at any time.
- **Install:** "Install <version>" downloads the release in the browser,
  sends it to the board and installs it. "Install from a file…" takes a
  `.uf2` or `.bin` file of a release downloaded before.
- The board needs an SD card with room for the image
  (`spork-update.bin`, deleted afterwards). It leaves the bus while
  installing and restarts with the new version; the page waits for it.
- Only images signed by the project are installed. To install a build
  of your own, set `[web] allow-unsigned-firmware` (over USB or the
  console, not over WiFi).

The board settings, the card and the transfer settings the hosts agreed
stay as they are.

## Over USB

Hold BOOTSEL while plugging the Pico into the computer, or press `b`,
then `y` on the [console](console.md). A drive named `RPI-RP2` (Pico) or
`RP2350` (Pico 2) appears; copy the `.uf2` file of the release onto it.
This also works when the firmware doesn't start.

## When an update was interrupted

If the power fails during the installation, the Pico starts with its
boot loader drive at the next power-up. Copy the `.uf2` file onto it as
above. The board settings are kept.
