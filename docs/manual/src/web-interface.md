# The web interface

The board serves a web page to see the bus, edit the configuration,
manage the files on the SD card, set up the board and install firmware,
without taking the card out of the machine. It works in desktop and
phone browsers.

![Status view](images/web-status.png)

Reach it over USB at `http://10.83.0.1/`
([The USB device](usb.md#network-link)) or over WiFi at
`http://spork.local/` ([Getting started](getting-started.md#6-set-up-wifi-pico-w-pico-2-w)).
Over WiFi the browser asks for the web password; any user name works.

The header shows the board's unique name (`spork-xxxx`), the firmware
version and the connection: `connected`, `reconnecting…` or
`restarting…`. While the connection is gone the page stays visible,
dimmed, keeps unsaved edits, and catches up when the board answers
again. Changes on the card or the bus show up within a second. A
palette menu offers several colour schemes, light and dark.

The page has four tabs. Each view has its own address (`#status`,
`#card/3`, `#board/wifi`, …), so a reload or a bookmark opens it again.

## Status

`#status` shows what the board does:

- **This board:** its role, the SCSI IDs it serves, the hosts it has
  seen, bus resets, where the configuration comes from and whether it
  has problems, and the board's own devices (RAM disk, passthrough, ROM
  drive).
- **Devices on the SCSI bus:** one row per device and host: ID, what the
  device is and reports itself as, its medium (with "read-only",
  "No medium (ejected)" or "2 of 3" for image lists), the capacity, the
  transfer settings each host agreed, and the activity with the last
  command. A ⚠ marks a command that reported a fault.
- **Hardware, Firmware, Network:** chip and module, firmware version
  (with "available" when a newer one is out, see
  [Updating](updating.md)), network addresses, and the time of day with
  its source.

In [initiator mode](initiator.md) the Imaging view takes the place of the
device table.

## SD card

`#card` edits the card's configuration, `spork.toml`. A card with only
`bluescsi.ini` shows it converted, read-only, with a button that writes
the `spork.toml`.

![SD card editor](images/web-card.png)

- **One sub-tab per SCSI ID** (`#card/0` … `#card/7`): the device type
  and image, the identity the device reports, the settings of its type,
  and its quirks. Each field shows its effective value and where it
  comes from (the file, a preset, a default); "↺" returns it to the
  default. In native card mode a switch takes the device off the bus
  without losing its settings, and further LUNs are added here.
- **Images** (`#card/images`): the [files on the card](#images).
- **Device defaults** (compatible card mode) and **System**: settings
  for all devices, the system preset, bus and log settings, and the
  [card mode](configuration.md#card-modes) with its conversion.
- **Initiator** (`#card/initiator`): switches [initiator mode](initiator.md)
  on and off, with its settings (own ID, retries, READ(10), VHD images,
  what happens to an existing image). "Save and apply" restarts the
  board in the new mode.

Edits are collected until **Save**; the tab shows how many are pending,
and **Discard** drops them. "Save and apply" restarts the board so that
it serves the new configuration (see [Restarts](#restarts)). Saving
changes `spork.toml` in place and keeps its comments and layout.
**Edit as text** edits the file directly, with the line and column of
each problem.

### Images

`#card/images` is a file manager for the card:

![Files on the card](images/web-files.png)

- browse folders, upload files (a button or drag and drop; an
  interrupted upload resumes) and make folders;
- check one or more files, then use the buttons above the list: download
  and rename for one file, delete for any number;
- create a blank disk image of a given size;
- assign an image to an ID: "Rename for ID…" in compatible card mode,
  "Use at ID…" in native mode; the "Used by" column shows which ID uses
  each file;
- program a file into the ROM drive (native mode);
- the [overlay](overlays-and-kiosk.md) of an image: its size, and the
  buttons to discard it or consolidate it.

## Board

`#board` holds the settings stored in the board's flash memory, which
stay with the board when the card changes:

- **Passthrough:** the SD card itself as a SCSI disk
  ([Devices](devices.md#sd-card-passthrough)).
- **Web interface:** the web password, the name in the network, a static
  WiFi address.
- **WiFi:** the connection state, "Find networks", connecting to a
  network.
- **Board settings:** bus reset sensing, time zone and log, initiator
  mode, and the defaults of the system settings for every card.
- **Firmware:** the running version, new releases, installing
  ([Updating the firmware](updating.md)).
- **Import, export, reset:** download the board configuration (without
  passwords), import one, or reset the board to factory settings.

## Log

`#log` shows the board's log: **RAM log**, the last 16 KiB in memory, and
**log.txt**, the file on the card. New lines are followed as they come;
scrolling up stops that until "new lines ↓".

![Log](images/web-log.png)

**Get help…** opens the support service of the
[VzEkC](https://www.classic-computing.de/) computer club in a new window
and fills in its form with this board's logs, configuration and settings,
without passwords. You add your computer and the problem, and can change
or remove anything before you send it. The service needs an account in the
club's forum; you don't have to be a member of the club to create one. An
AI model of Anthropic analyses the report and answers in a chat, after you
have agreed to that on the form. The board setting `help-url` changes the
address, or removes the button when it is empty.

## Restarts

Some changes take effect only when the board reads the card at start-up:
saving with "Save and apply", inserting a card, a rename or delete that
changes the configuration, a card mode conversion, and overlay actions.
The board then restarts, which takes one to two seconds (a few more with
WiFi). The page shows `restarting…`, reconnects by itself and says when
the board restarted. The hosts lose the board's devices for that time;
the transfer settings they agreed are kept.

## On a phone

The page fits a phone screen: tables become one block per row, and help
texts show under the field being edited.

<img src="images/web-phone.png" alt="Status view on a phone" width="300">
