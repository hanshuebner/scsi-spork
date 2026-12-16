# Troubleshooting

## The host doesn't find the disk

1. **LED code** after power-up ([Getting started](getting-started.md#4-check-that-it-works)):
   5 blinks: no card found, check that it sits in the slot. 3 blinks: no
   image on the card the board can use.
2. **log.txt** on the card, or the log in the web interface or on the
   console: each image found has a line `== Opening <file> for ID:<n>`,
   and the end of the start-up says `<n> targets ready`. Lines starting
   with `--` explain what was left out and why.
3. **Names:** `HD0.hda` is a disk at ID 0. A configuration file named
   `bluescsi.ini.txt` (as some editors save it) is not read; the log
   warns. An empty (0-byte) file is not an image.
4. **IDs:** two images for the same ID: the first one found wins, the
   log names the other. The ID must also be free on the bus.
5. **Termination:** both ends of the bus terminated, and only those; the
   host adapter supplies termination power.

## The host sees the disk but has trouble with it

- Choose the **system preset** of the machine (`System = MacPlus` and so
  on; [Configuration](configuration.md#quirks)). Presets set the
  departures from the SCSI standard that a host expects.
- Some hosts fail with fast synchronous transfers: lower
  `max-sync-speed` / `MaxSyncSpeed` for that ID.
- Hosts that fail when they reset the bus (VAXstation 2000, AS/400): set
  the board setting `[board] reset-sensing = "off"`.
- Log lines `Parity error at ID …`: with an old host that supplies no
  parity, set `enable-parity = false` in `[system]` (`EnableParity = 0`);
  with any other host check cables and termination.
- The log line `WARNING: Detected supply voltage drop` points to weak
  power: a USB supply alone may not suffice with WiFi.

## WiFi doesn't start

Press `i` on the console:

- `[web] password is not set`: WiFi starts only with a web password.
- On a Pico W, WiFi settings on the card are taken over only by
  `:wifi-from-card` (or the web page's "Store in the board's flash
  memory").
- On a Pico W, a RAM disk and WiFi exclude each other.
- "network not found", "authentication failed", "no answer from DHCP":
  check the network's name, password and security setting.

## Reset the board settings

Hold BOOTSEL for 10 seconds while the board runs (the LED blinks fast in
the last 3), use `:reset-board` on the console, Board, "Import, export,
reset" in the web interface, or put an empty file `spork-board-reset` on
the card. The old settings are saved to `spork-board.old` on the card.

## Reporting a problem

The quickest way is [Get help](web-interface.md#log) in the web
interface's log view, or <https://scsi-spork.classic-computing.de/> for a
board without it: an AI assistant looks into the report. It needs an
account in the VzEkC forum, open to non-members of the club.

Problems and questions go to the
[issue tracker](https://github.com/hanshuebner/scsi-spork/issues). A
report that can be acted on holds:

- the firmware version (status view, or the first line of `log.txt`);
- `log.txt`, and `lastlog.txt` when the problem came before a restart:
  each start renames `log.txt` to `lastlog.txt` (and older ones to
  `lastlog2.txt` and so on), so copy both before restarting the board
  twice. The web page's file view downloads them while the board runs;
- the configuration: `spork.toml` or `bluescsi.ini`, and the board
  settings ("Download the board configuration", without passwords);
- the host: machine, operating system, SCSI adapter, the other devices
  on the bus, and the steps that lead to the problem.

**Debug logging** adds every command and the sense data of every error to
the log, which is what most problems need. Turn it on with `debug = true`
in `[system]` of `spork.toml`, `Debug = Yes` in `bluescsi.ini`, the board
setting on the web page, or `d` on the console (until the next restart).
Small transfers get about a quarter slower with it.
