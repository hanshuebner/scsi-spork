# Changes

One section per release, newest first: a summary, then the notes in the
groups Action needed, New, Changed and Fixed. The release pages and the
web interface's Firmware view show them; `docs/release-notes.md` says
how to write them, and `tools/release-feed.py check` checks the format.
Changes collect under `Unreleased` until the release renames it to
`<version> (<date>)` and adds the summary.

## 0.1.12-rc2 (2027-01-01)

The second prerelease to test the image switch: the switch now needs a
card in native mode, and very short bus resets, like those of the Philips
P2000C, change the image too. Install it if you use the switch or want to
try it; the detection of short resets has been tested on a Pico and a
Pico 2, not yet in a computer.

### Action needed

- The image switch of 0.1.12-rc1 now needs a card in native mode. If you
  use it with a card in compatible mode, convert the card on the SD card
  tab under System; until then the board always uses the image for the
  open switch.

### Changed

- The web interface and the log warn when the name of an image you
  configured looks like another block size than the one in use, for
  example `CPM_HD0_256.hda` on a disk with 512-byte blocks.

### Fixed

- On the BlueSCSI v2 Desktop board, a very short SCSI bus reset is no
  longer missed while the bus is idle. The Philips P2000C resets the bus
  for about a microsecond, so its reset button did not change the image
  with "Switch at bus reset" turned on.
- Converting a card with an image switch to compatible mode keeps the
  image for the open switch, in whatever position the switch is, and names
  the image it leaves out.

## 0.1.12-rc1 (2026-12-31)

A prerelease to test the new image switch: a switch at the board chooses
between two images of a disk. Install it if you want to try the switch;
it has not been tested with a real switch yet.

### New

- A switch at the BlueSCSI v2 Desktop board can choose between two images
  of a disk, for example a CP/M and an MS-DOS disk in the same computer.
  It connects to the board's Qwiic connector and applies when the board
  starts or, if you turn that on, at a SCSI bus reset.

## 0.1.11 (2026-12-30)

Initiator mode improvements: you start and follow the copy of a drive in
the web interface, which now stays reachable all the time, and the page
shows which drives are on the bus and starts and stops them. The file
list can delete several files at once. Install this release if you copy
drives with the board.

### Action needed

- With an SD card in native mode, a board in initiator mode no longer
  copies drives by itself: start each copy in the web interface. To have
  every drive copied as before, turn on "Image automatically" in the
  board settings. With a card in compatible mode nothing changes.

### New

- In initiator mode, the web interface shows a drive within a few seconds
  of being switched on, as ready, stopped, starting or without a medium.
  Buttons start and stop each drive. This replaces the "Scan bus" button.
- The file list of the SD card has checkboxes and one row of buttons, so
  you can delete several files and folders in one go.

### Changed

- The copy of a drive has a window of its own with its progress, speed
  and remaining time, which you can hide while the copy goes on. Stopping
  a copy deletes the incomplete image unless you choose to keep it.
- A drive now also spins down when you stop its copy, as it does when the
  copy is complete.
- The SD card can be converted between compatible and native mode while
  the board is in initiator mode.
- "Use at ID…" and "Rename for ID…" no longer show for logs, configuration
  files and other files that can't be images. In initiator mode the file
  list says that the IDs apply once the mode is switched off.

### Fixed

- The web interface stays reachable while the board copies a drive in
  initiator mode. When the page was opened while the board was still
  examining the drive, it stopped answering until the copy was over.
- Deleting or renaming an image in the web interface no longer restarts
  the board in initiator mode. The restart began a new copy of the drive
  each time.
- Reading a file on the board's USB drive no longer hangs on macOS after
  the board's state has changed, or on any computer while a drive is
  copied in initiator mode. During a copy `STATUS.TXT` shows its progress,
  and the configuration files can be read again when it ends.
- Deleting a folder in the web interface removes it also on a card that
  needs a while to find the folder. The page kept trying, and the folder
  and its files stayed.
- The web page keeps updating while a file downloads. Until now it stood
  still until the download was complete.
- `log.txt` keeps the lines written just before the board restarts, such
  as the reason for the restart.

## 0.1.10 (2026-12-28)

The Pico 2 W now gives the host computer a network connection over WiFi,
as a DaynaPORT for the Macintosh or as an Amiga network device, and the
board configuration can raise the processor's clock. This release also
fixes the board revision check and restarts on the Pico 2, and a USB
console that fell silent.

### New

- On the Pico 2 W, an image file named `NE` and a SCSI ID, such as
  `NE4.hda`, makes the board a DaynaPORT SCSI/Link network adapter. The
  host uses the board's WiFi connection, and the web interface stays
  reachable beside it. One network device is possible per board.
- On the Pico 2 W, an image file named `AM` and a SCSI ID, such as
  `AM6.hda`, makes the board an Amiga network device.
- `speed-grade` in the `[system]` section of the board configuration
  sets the processor's clock when the board starts. With `TurboMax` a
  Pico runs at 250 MHz and moves data faster. A Pico 2 is fastest
  without it, because grades above 156 MHz lose Fast-20; the log says
  so.
- Cards in sector format: a device whose `SectorSDBegin` and
  `SectorSDEnd` (`sector-sd-begin`, `sector-sd-end` in `spork.toml`)
  name a range of card sectors outside the file system is presented on
  those sectors. The status names the card mode "sector format"; such a
  card is not converted. A range over the card's file system is refused
  with a log line.
- The firmware builds from source for the scsi-spork Basic board, with
  `cargo fw-basic`. The board works as a device and as an initiator;
  disconnecting from the bus during a command is still to come. The
  files of this release are for BlueSCSI v2 boards.
- The firmware has CD audio for scsi-spork boards with an audio output:
  a CD-ROM drive plays the audio tracks of its disc, with pause, volume
  and channel selection. BlueSCSI v2 boards have no audio output, so the
  files of this release play no sound.

### Fixed

- The Pico 2 recognizes boards from revision 2023_09a on again. It had
  taken every board for an older revision, so its log went to GPIO16
  instead of the I2C pins being free, and initiator mode was refused.
- A restart of a Pico 2 board from the web page, the console or after a
  configuration change restarts the whole chip. Since 0.1.0 the
  processor cores were left out of the restart.
- The web interface sends no more requests at once than the board can
  answer. On a Pico 2 W over WiFi, and on any board right after a file
  upload, an action could get no answer or the page briefly showed "not
  connected".
- Creating a folder on the SD card no longer fails now and then on a
  Pico or Pico W with the message that the folder cannot be made. A write
  the card refuses is also tried once more, and the log says so.
- Creating a blank image from the Images tab shows when the image is
  written. The dialog could stay without the result, though the image
  was on the card.
- What is typed into the form for a blank image stays when the board
  reports its free space. A name or size entered at that moment was lost.
- The USB console and the USB network link keep answering after the
  computer gives up on a request. They could stay silent until the board
  was plugged in again.
- Restarting the board from the web page over WiFi shows the answer
  before the board restarts. The answer was lost at times, and the page
  waited until it timed out.

## 0.1.9 (2026-12-18)

The SPORK USB drive now shows the board's status, configuration and log
on every Pico, and the web forms cover LUN mapping, card reader mode and
initiator mode. This release fixes the network search on the Pico 2 W,
the start-up delays of the MPC3000 preset and large blank images on
FAT32 cards.

### New

- The SPORK drive that the board presents over USB holds the board's
  status (`STATUS.TXT`), its configuration (`spork-board.toml` and the
  card's `spork.toml` or `bluescsi.ini`) and the end of the log
  (`LOG-TAIL.TXT`), and the board keeps them current. Its README lists
  the ways to reach the board.
- The Pico and Pico W present the SPORK drive too. Without a network
  link, its `OPEN-SPORK.html` explains the serial console and creates a
  `spork-board-import.toml` to put on the SD card.
- LUN mapping (Map LUNs to IDs) and card reader mode, with its wait time
  and image settings, can be set in the web forms.
- Initiator mode and its settings have their own Initiator sub-tab on the
  SD card tab.
- "Get help" in the log view sends the logs and the configuration to a
  support service, where an AI assistant looks into the problem.
- The log says more when something goes wrong: it records each network
  search with the networks found, the time it took and its status, names
  the ID, phase and byte of each parity error, and, when the host stops
  responding for 5 seconds, the bus phase, the bytes received so far and
  the levels of REQ, ACK, ATN and the data lines.

### Changed

- Short reads reach the host while the card is still delivering them: a
  random 4 KiB read takes 0.96 ms instead of 1.31 ms on the Pico 2.
- The `.uf2` files of a release carry the release signature, so the web
  interface installs them without allowing unsigned firmware.
- A command received with bad parity ends with an error the host can
  read.
- The Xebec profile ignores ATN, as a real Xebec S1410 does. The Philips
  P2000C keeps ATN asserted, and the board took every command byte for a
  message.

### Fixed

- "Find networks" on the Pico 2 W lists the networks around it. It ended
  at once with an empty list.
- `init-pre-delay` and `init-post-delay` (`InitPreDelay`,
  `InitPostDelay`) hold back the board's first answer on the bus, as the
  MPC3000 preset needs. They had no effect.
- `use-fat-alloc-size` (`UseFATAllocSize`) makes a contiguous disk image
  report the size its clusters hold. It had no effect.
- Large blank images on FAT32 cards are created. They stayed at 0 %.
- Editing `spork.toml` or the board configuration as text keeps the
  file's first character, which was dropped. A rejected save of
  `spork.toml` lists the errors.
- A development build's `.uf2` installs from the Firmware view. The board
  refused it as too long.
- Importing a board configuration while a host is active keeps the
  report and the Import button on the page. They disappeared at the next
  status change.
- Saving the board configuration keeps the result and its Restart button
  on the page. They often disappeared at once.
- A blank image created in the Images view shows up in the folder list
  even when it was written quickly.
- Cancelling a firmware upload leaves no partial upload on the board.

## 0.1.8 (2026-12-15)

Kiosk mode becomes a single setting, and the user manual is online. This
release also fixes corrupted writes after the board restarted while the
host kept running, and makes random reads faster.

### New

- Kiosk mode with `kiosk = true` in a device table: the disk gets an
  overlay that is emptied at every power-up, so the host finds the disk
  as its image after each power cycle. No `.ori` copy is needed.
- The user manual is online at https://scsi-spork.netzhansa.com/. It
  covers getting started, the web interface, the devices, overlays and
  kiosk mode, initiator mode, the USB device, the console, configuration,
  updating and troubleshooting, with the requirements as an appendix.

### Changed

- Random reads are faster: a disk reads ahead only when a read continues
  the one before. A random 512-byte read takes 2.2 ms instead of 3.2 ms
  on the Pico.
- In initiator mode the status view names the board's role as initiator.

### Fixed

- Writes were corrupted after the board was switched off and on, or
  updated with a UF2 file, while the host kept running. The host still
  transferred synchronously, and every write landed shifted by one byte
  until it negotiated again. Seen with an Adaptec 2940UW at Fast-20 on
  the Pico 2.

## 0.1.7 (2026-12-14)

A fix release: small sequential reads are as fast as in 0.1.5 again.

### Fixed

- Small sequential reads are fast again. 0.1.6 discarded the read-ahead
  after every command, so 512-byte reads ran at about two thirds of
  their speed in 0.1.5.

## 0.1.6 (2026-12-14)

Initiator mode arrives: the board images the disks and tapes on a SCSI
bus onto its SD card, with an Imaging view in the web interface.
Copy-on-write overlays, kiosk mode, USB card reader mode, printers,
LUNs 1 to 7 and dynamic VHD images are new as well. Configuration
changes now restart the board, and the Pico and Pico W run the SD card
at a lower clock so more cards work.

### New

- Initiator mode: on the v2 Desktop board, the board images the disks
  and tapes on the bus onto its SD card. A 64 MiB disk takes about 38 s.
  WiFi, the web interface and the console stay usable during a copy;
  configuration changes wait until it ends.
- The Imaging view in the web interface shows, in initiator mode, the
  devices found on the bus, the running copy with its file, speed and
  progress, and the free space on the card. It images a device by hand
  under a name of your choice and stops a running copy.
- With `auto-image = false` in the board settings' `[initiator]`
  section, initiator mode waits for the web interface instead of imaging
  every device it finds. `Density` in `bluescsi.ini`
  (`[initiator] density` in `spork.toml`) sets the tape density before a
  tape is imaged; 0, the default, keeps the drive's own.
- On a FAT32 card an image file shows size 0 until its copy is complete,
  so an interrupted copy is never taken for a finished image.
- Copy-on-write overlays: with `overlay = true` an ID's disk keeps its
  writes in `<image>.ovl` next to the image and never changes the image
  itself. A Pico serves one overlay, a Pico 2 two.
- The Images sub-tab marks an image that has an overlay and offers
  "Discard overlay", "Consolidate into the image" and "Consolidate into
  a new file…". Renaming or deleting an image takes its overlay along.
- Kiosk mode: a disk image with a `.ori` copy next to it is restored from
  the copy at the first start after each power-up. Restarts to apply a
  setting, a conversion or a card change leave it alone.
- USB card reader mode: the board presents its SD card, or with
  `USBMassStoragePresentImages` its disk images, as a USB drive. The
  console's `m` and `y` start it, as does power-up with
  `EnableUSBMassStorage` (off by default) when a computer enumerates the
  board within `USBMassStorageWaitPeriod`. Ejecting the drive restarts
  the board, which then serves the SCSI bus.
- LUNs 1 to 7 are served as disks, from `[device.<id>.lun.<n>]` tables
  or, in compatible mode, from an image name's LUN digit (`HD31.img` is
  LUN 1 of ID 3). The board serves up to 4 of them, in the target slots
  the IDs leave free.
- `MapLunsToIDs` and the `MegaSTE` preset work: a command for LUN n runs
  on the target at SCSI ID n, as Atari Mega STE and ICD host adapters
  address their drives.
- Printers: a `PRn` folder, a `PR` image name or `Type = 9` puts an Apple
  Personal LaserWriter SC on the ID, and its pages are saved as files in
  the `PRn` folder.
- Dynamic VHD images are served, write-protected. Sectors the image does
  not hold read as zeros.
- SASI disks keep the drive geometry the host sets, in
  `<image>.geometry.txt` next to the image.
- Over WiFi the board sets its clock from NTP. `[time] ntp-servers` in
  the board configuration names up to four servers; without them the
  board asks the servers its DHCP server names, then pool.ntp.org.
- Console commands: `c` writes a `spork.toml` converted from
  `bluescsi.ini`, as the web interface's Convert does; `:convert <mode>`
  puts a card conversion's plan into the log and `:convert <mode> y` runs
  it; `:profile` logs where the time of the SCSI connections went.
- The log shows the supply voltage at start-up and warns when it drops
  below 2.8 V.

### Changed

- A card inserted, a configuration applied, a file change that affects
  the configuration and the end of a card conversion restart the board,
  and the web interface waits for it. A card conversion's plan and its
  run each restart the board as well.
- The Pico and Pico W run the SD card at 25 MHz instead of 33 MHz, so
  cards that failed reads and writes at the higher clock work; that
  alone makes large reads about 15 % slower. They read from the card in
  8 KiB pieces instead of 4 KiB, which makes large reads about 25 %
  faster, and `spork.toml` can be edited in the web interface up to
  8 KiB.

### Fixed

- Waits on the bus last as long as set. The selection delay for SCSI-1
  computers took 3 ms instead of 1 ms on every command, and a restart
  waited 0.9 s instead of 0.3 s.
- An installation or restart started in the web interface waits until
  its answer has left the board, so the page gets it before WiFi stops.
- A board whose USB cable moves to another computer or port while it runs
  is found there again without a restart.

## 0.1.5 (2026-12-11)

Firmware updates from the web interface: the board lists new releases
with their notes and installs them over USB or WiFi, and releases are
signed. This release also fixes written data shifted by one byte with
Tekram host adapters under Linux and a bus that could stay busy on the
Pico 2.

### New

- The web interface lists new firmware releases with their changes and
  installs one after a confirmation, over USB or WiFi, on every Pico. It
  also installs firmware from a `.uf2` or `.bin` file.
- The web interface checks for new versions only after you agree; it
  asks once, on first use. The question says what the update server's
  privacy statement says: it keeps the request without a deletion date.
- Releases are signed. The web interface installs only signed releases
  unless you allow other firmware over the USB link.
- `log.txt` starts anew when it reaches a set size, 16 MB unless set.
  The older logs are kept as `lastlog.txt`, `lastlog2.txt` and so on, 3
  unless set.
- In native mode, a "Device enabled" checkbox on each SCSI ID turns its
  device on and off, and an unused ID shows no device settings. In
  compatible mode, an unused ID names the file name that would put a
  disk there.
- Board settings set the board's time zone to the computer's with one
  click, and refuse a time zone the board cannot read with an example of
  the format.

### Fixed

- Disks and tapes on a Tekram DC-395U/UW/F or DC-315U under Linux
  received written data shifted by one byte. A wide negotiation after
  the synchronous one now keeps the synchronous agreement: the quirk
  `wdtr-keeps-sync`, on by default, which `quirks = ["-wdtr-keeps-sync"]`
  turns off.
- On the Pico 2 and Pico 2 W the board now and then held the SCSI bus
  busy for good after answering a selection while it was busy with other
  work, until the computer reset the bus.
- With SD card passthrough, reading the last sectors of the card failed
  now and then with a medium error, so computers did not recognize the
  card's file system.
- A debug probe capturing the board's log slowed the board down or
  stopped it in the middle of a command.
- Converting a card to native mode gave an image like `HD0.hda.vhd` the
  hidden name `.hda.vhd`; it becomes `hda.vhd`. Image names survive
  converting a card to compatible mode and back: `hda.vhd` at ID 0
  becomes `HD0-hda.vhd`, then `hda.vhd` again.
- Downloading `log.txt` again gives the log up to its latest line. It
  stopped at the size of an earlier download.
- After a restart over WiFi, the web interface tried the USB link's
  address.

## 0.1.4 (2026-12-09)

The board knows the time of day, and an ID can be taken off the bus.

### New

- The board takes the time of day from the browser that shows the web
  interface and estimates it at start-up from the SD card. The status
  page shows it, log lines can carry it, and `log.txt` gets file
  timestamps.
- `enabled = false` takes an ID off the bus; the "On the bus" switch does
  the same in the web interface.

## 0.1.3 (2026-12-09)

A fix for boards that serve several tapes or CD-ROMs.

### Fixed

- A tape or CD-ROM that a reload removes frees its media slot, and the
  other tapes and CD-ROMs stay.

## 0.1.2 (2026-12-09)

Small improvements to the status page and the Images tab.

### Changed

- Hosts seen on the bus have their own row on the status page and show
  as host on their ID sub-tab.
- The status page warns only about CHECK CONDITIONs that report a fault.
- The Images tab shows the card's free space without being asked.

## 0.1.1 (2026-12-08)

The status page explains a tape or CD-ROM it cannot serve.

### Changed

- A tape or CD-ROM without system RAM for it is listed as not served on
  the status page, with the reason.

## 0.1.0 (2026-12-06)

The first release. The firmware emulates hard disks, tape drives and
CD-ROM drives from image files on the SD card of the v2 Desktop board
with a Pico, Pico W, Pico 2 or Pico 2 W, and is managed from a web
browser over WiFi or USB.
