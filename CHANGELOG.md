# Changes

One section per release, newest first. Each line is one user-facing
change in one short sentence; the web interface shows these lines as the
release's notes (PLT-119, WEB-172), and the release build fails without
a section for its version. Notes are plain text, without Markdown. The
section `Unreleased` collects changes until the release renames it to
`<version> (<date>)`.

## Unreleased

## 0.1.9 (2026-12-18)

- "Find networks" lists the networks around a Pico 2 W: the search ended at once with an empty list.
- The log (log.txt) records each network search with the networks found, the hidden ones, the time it took and its status.
- The SPORK drive holds STATUS.TXT, spork-board.toml, the SD card's spork.toml or bluescsi.ini and LOG-TAIL.TXT, and its README lists how to reach the board; the board refreshes the files after changes.
- The Pico (RP2040) has the SPORK drive too; without a network link its OPEN-SPORK.html explains the serial console and writes a spork-board-import.toml for the SD card.
- init-pre-delay and init-post-delay (InitPreDelay, InitPostDelay) hold back the first answer on the bus, as the MPC3000 preset needs; before, they had no effect.
- use-fat-alloc-size (UseFATAllocSize) makes a contiguous disk image report the size its clusters hold; before, it had no effect.
- LUN mapping (Map LUNs to IDs) and card reader mode with its wait and image settings are in the web forms; before, they were set in the text view alone.
- Initiator mode and its settings are on the SD card tab's new Initiator sub-tab; before, they were set in the text view alone.
- Short reads go to the host while the card still delivers them: a random 4 KiB read takes 0.96 instead of 1.31 ms on the Pico 2.
- Blank images on FAT32 cards are written: a large one stayed at 0 % before.
- A command received with bad parity ends with an error the host can read, and the log names the ID, the phase and the byte of each parity error.
- When the host stops responding for 5 seconds, the log names the phase, the bytes received before the stop and the levels of REQ, ACK, ATN and the data bus.
- The Xebec profile ignores ATN, as the Xebec S1410 does: the Philips P2000C holds that line asserted, and the board took every command byte for a message.
- "Get help" in the log view hands the logs and the configuration to a support service, where an AI assistant looks into the problem.
- Editing spork.toml or the board configuration as text no longer drops the file's first character, and a refused save of spork.toml lists the errors.
- A development build's .uf2 installs from the web page's Firmware view: the board refused it as too long.
- A release's .uf2 file carries the release signature, so the web page installs it without allowing unsigned firmware.
- Importing a board configuration keeps its report and the Import button while a host is active: they disappeared at the next status change.
- A blank image created in the Images view appears in the folder list when it is written quickly.
- Cancelling a firmware upload leaves no partial upload on the board.
- The result of saving the board configuration, with its Restart button, stays on the page: it often disappeared at once.

## 0.1.8 (2026-12-15)

- `kiosk = true` in a device table: the disk gets an overlay that is emptied at every power-up, so the host finds the disk as its image after each power cycle, without copying `.ori` files.
- User manual at https://scsi-spork.netzhansa.com/: getting started, the web interface, the devices, overlays and kiosk mode, initiator mode, the USB device, the console, configuration, updating and troubleshooting, with the requirements as an appendix.
- In initiator mode the status view names the board's role as initiator.
- Writes are no longer corrupted after the board was switched off and on, or updated with a UF2 file, while the host kept running: the host still sent synchronously, and every write landed shifted by one byte until it negotiated again. Seen with an Adaptec 2940UW at Fast-20 on the Pico 2.
- Random reads are faster: a disk reads ahead only when a read continues the one before, so a read elsewhere no longer waits for the card. A random 512-byte read takes 2.2 instead of 3.2 ms on the Pico.

## 0.1.7 (2026-12-14)

- Small sequential reads are fast again: 0.1.6 threw away the read-ahead after every command, so 512-byte reads ran at about two thirds of their speed in 0.1.5.

## 0.1.6 (2026-12-14)

- In initiator mode the web interface shows an Imaging view: the devices found on the bus, the running copy with its file, speed and progress, and the free space on the card. A device can be imaged by hand under a name of your choice, and a running copy can be stopped.
- With [initiator] auto-image = false in the board settings, initiator mode waits for the web interface instead of imaging every device it finds.
- While initiator mode images a device, the web interface and the console stay usable; changes to the configuration wait until the copy ends.
- Initiator mode reads the data from the bus in hardware and keeps WiFi on: a 64 MiB disk images in about 38 s instead of about 61 s.
- On a FAT32 card an image file shows size 0 until its copy is complete, so an interrupted copy is never taken for a finished image.
- Initiator mode logs its progress at most once per percent instead of after every read.
- Waits on the bus last as long as set: the selection delay for SCSI-1 computers took 3 ms instead of 1 ms on every command, and a restart waited 0.9 s instead of 0.3 s.
- Kiosk restore (`.ori` files) runs at the first start after power-up only, no longer after the board restarts to apply a setting, a conversion or a card change.
- USB card-reader mode: the board presents its SD card (or, with `USBMassStoragePresentImages`, its disk images) as a USB drive. It starts after the console's `m` and `y`, or at power-up when `EnableUSBMassStorage` is on (it is off by default) and a computer enumerates the board within `USBMassStorageWaitPeriod`. Ejecting the drive restarts the board, which then serves the SCSI bus.
- Copy-on-write overlays: with `overlay = true` an ID's disk keeps its writes in `<image>.ovl` next to the image and never changes the image itself. A Pico serves one overlay, a Pico 2 two.
- The Images sub-tab shows "Overlay active" at an image with an overlay and offers "Discard overlay", "Consolidate into the image" and "Consolidate into a new file…"; the board restarts to carry them out. Renaming or deleting an image takes its overlay along.
- An installation or restart asked for in the web interface waits until its answer has left, so the page gets it before WiFi stops.
- LUNs 1 to 7 are served as disks: from `[device.<id>.lun.<n>]` tables with an image, or in compatible mode from an image name's LUN digit (`HD31.img` is LUN 1 of ID 3). The board serves up to 4 of them, in the target slots the IDs leave free.
- `MapLunsToIDs` (and the `MegaSTE` preset) works: a command for LUN n runs on the target at SCSI ID n, as Atari Mega STE and ICD host adapters address their drives.
- Dynamic VHD images are served, write-protected: sectors the image does not hold read as zeros.
- SASI disks keep the drive geometry the host sets: it is stored next to the image as `<image>.geometry.txt` and read again when the image is mounted.
- Initiator mode selects the tape density from `Density` in `bluescsi.ini` (`[initiator] density` in spork.toml) before it images a tape; 0, the default, keeps the drive's own.
- NTP servers can be set in the board configuration (`[time] ntp-servers`, up to four names or addresses); without them the board asks the NTP servers its DHCP server names, then pool.ntp.org.
- Boards with an RP2040 (Pico, Pico W) run the SD card at 25 MHz instead of 33 MHz, so cards that failed reads and writes at the higher clock work; large reads from the card are about 15 % slower.
- Over WiFi the board sets its clock from NTP servers.
- A disk image with a .ori copy next to it is restored from the copy once after power-up (kiosk mode).
- Printers: a PRn folder, a PR image name or Type = 9 puts an Apple Personal LaserWriter SC on the ID, and its pages are saved as files in the PRn folder.
- Initiator mode on the BlueSCSI v2 board images the disks and tapes on the bus onto the SD card.
- A card inserted, a configuration applied, a file change that affects the configuration and the end of a card conversion now restart the board instead of reloading while it runs; the web interface waits for it.
- A board whose USB cable was moved to another computer or port while it ran is found there again without a restart.
- The console key c writes spork.toml converted from bluescsi.ini, as the web interface's Convert does.
- The log shows the supply voltage at start-up and warns when it drops below 2.8 V.
- A card conversion's plan and its run each restart the board, which plans or converts the card before it loads it; on the console, :convert <mode> puts the plan into the log and :convert <mode> y runs it.
- The console command :profile writes where the time of the SCSI connections went into the log and starts a new count.
- Boards with an RP2040 read from the card in pieces of 8 KiB instead of 4 KiB, so large reads are about 25 % faster; spork.toml can be edited in the web interface up to 8 KiB instead of 4 KiB there.

## 0.1.5 (2026-12-11)

- The web interface lists new firmware versions with their changes and installs one after a confirmation, over USB or WiFi.
- Firmware from a .uf2 or .bin file installs from the web interface as well.
- The web interface checks for new versions only after you agree to it; the question comes once, on first use of the web interface.
- Releases are signed, and the web interface installs only signed releases unless you allow other firmware over the USB link.
- After a restart over WiFi, the web interface no longer tries the USB link's address.
- Downloading log.txt again gives the log up to its latest line, not the size it had at an earlier download.
- log.txt starts anew when it reaches a settable size (16 MB unless set); the older logs are kept as lastlog.txt, lastlog2.txt and so on, as many as set (3 unless set).
- In native mode, a "Device enabled" checkbox on each SCSI ID turns its device on and off; an unused ID shows no device settings. In compatible mode the file names decide, and an unused ID names the file name that would put a disk there.
- Converting a card to native mode no longer gives an image like HD0.hda.vhd a hidden name (.hda.vhd); it becomes hda.vhd.
- Image names survive converting a card to compatible mode and back: a native name is kept whole in the compatible name (hda.vhd at ID 0 becomes HD0-hda.vhd, then hda.vhd again).
- Boards with an RP2350 (Pico 2, Pico 2 W) install firmware from the web interface too: a release with one click, or a .uf2 or .bin file.
- Board settings offer the computer's own time zone for the board's clock with one click, and a time zone the board cannot read is refused with an example of the format.
- A debug probe capturing the board's log no longer slows the board down or stops it in the middle of a command.
- Disks and tapes on a Tekram DC-395U/UW/F or DC-315U under Linux no longer receive written data shifted by one byte: a wide negotiation after the synchronous one keeps the synchronous agreement (quirk wdtr-keeps-sync, on by default; quirks = ["-wdtr-keeps-sync"] turns it off).
- A board no longer holds the SCSI bus busy for good after answering a selection while it was busy with other work; until now this could happen now and then on the RP2350 (Pico 2, Pico 2 W), and only a bus reset by the computer freed it.
- The question about checking for new versions says what the update server's privacy statement says: it keeps the request without a deletion date.
- With SD card passthrough, reading the last sectors of the card no longer fails now and then with a medium error, so computers recognize the card's file system.

## 0.1.4 (2026-12-09)

- The board takes the time of day from the browser that shows the web interface, and estimates it at start-up from the SD card.
- The status page shows the time of day, and log lines can carry it.
- log.txt gets file timestamps.
- enabled = false takes an ID off the bus; the "On the bus" switch does the same from the web interface.

## 0.1.3 (2026-12-09)

- A tape or CD-ROM that a reload removes frees its media slot while other tapes or CD-ROMs stay.

## 0.1.2 (2026-12-09)

- The Images tab shows the card's free space by itself.
- Only CHECK CONDITIONs that report a fault warn on the status page.
- Hosts seen on the bus have their own row on the status page and show as host on their ID sub-tab.

## 0.1.1 (2026-12-08)

- A tape or CD-ROM without system RAM for it is listed as not served on the status page, with the reason.

## 0.1.0 (2026-12-06)

- First release.
