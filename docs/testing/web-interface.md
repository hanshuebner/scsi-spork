# Web interface over USB: how to try it

The RP2350 firmware (Pico 2 on the BlueSCSI v2 Desktop board) serves a
status, log and configuration page over a USB network link (WEB-1). RP2040
builds have no web interface yet (WEB-1).

Without a board, `cargo run -p spork-websim` serves the same page and
API from a simulated board at `http://127.0.0.1:8080/`, for working on
the page in a desktop browser: `docs/testing/web-simulator.md`.

## Setup

1. Flash the RP2350 firmware: the CI artifact `firmware` holds
   `scsi-spork-<version>-<commit>-rp2350.uf2`. Hold BOOTSEL while plugging
   the Pico 2 in and copy the file to the `RP2350` drive, or flash the ELF
   with a debug probe.
2. Connect the Pico 2's own USB port to the computer. The board can be
   powered from the SCSI bus or from USB.
3. The computer finds a composite USB device `scsi-spork` (VID/PID
   1209:0001, the pid.codes test ID until the product has its own,
   OQ-WEB-5) with three functions:
   - a network adapter (CDC-NCM): no driver installation on macOS and
     Windows 11; Linux uses `cdc_ncm`;
   - a serial console (CDC ACM): the text log as it is written, and the
     key `i` prints the network status and the URLs;
   - a small read-only drive `SPORK` with `OPEN-SPORK.html`, which opens
     the page, and `README.TXT` with the addresses.
4. The device's DHCP server gives the computer `10.83.0.2/24`, with no
   router and no DNS server, so the computer's other connections are
   untouched.

## Opening the page

Type the address with `http://` in front (browsers otherwise try HTTPS,
OQ-WEB-7):

- `http://10.83.0.1/`
- `http://spork.local/`
- `http://spork-XXXX.local/`, XXXX from the board's unique ID (shown on
  the console, in the log and on the status page)

## What the page shows

The header line names the board (`spork-XXXX`), the firmware version and
the connection state; it and the tab bar below it have the content's
width and stay at the top while the content scrolls. The selected tab is in the URL (`#status`, `#log`,
`#config`, `#board`). When the device has not answered for 3 s, the
header says `reconnecting…` with the time of the last update and the
content stays visible, dimmed; the page retries by itself, also by the
device address when `spork.local` no longer resolves, and after a
restart of the board it says so.

- **Status**:
  - *This board*: label and value lines for the role, the SCSI IDs it
    answers, the hosts seen, bus resets, the card configuration source
    with its messages, RAM disk and passthrough with a badge for where
    each comes from, and the board settings.
  - *SD card*: name, size, file system, speed; "No SD card" without one.
  - When the card has no images and passthrough is off, a note says
    that the card is not on the bus and what names the board looks for.
  - *Devices on the SCSI bus*: one row per ID with the device in words,
    the INQUIRY identity, the medium (path, or RAM disk, card sectors,
    whole card, ejected; read-only tag; where it came from), capacity,
    the synchronous agreement and the initiator that made it, and the
    last command with its age and the command, byte and CHECK CONDITION
    counts.
  - *Hardware* (chip and clock, WiFi chip, SCA connector), *Firmware*
    (version, uptime, board configuration saves) and *Network* (the links
    that serve the page, names, addresses, the computer's address,
    request counts).
  - *Diagnostics* (collapsed): free stack of both cores, slot checks,
    state generation and boot identifier.
  Changes show within a second; the activity refreshes every 2 s while
  the Status tab is visible.
- **Log**: the sub-tabs *RAM log*, new lines as they are written, and
  *log.txt*, its last 16 KiB on the card (with a card). The view follows
  new lines while it is at its end; scrolled up it stays put and shows
  "new lines ↓".
- **Configuration**: the board settings with their values and sources,
  read-only (change them with `:set` on the USB console), and `spork.toml`
  in a text editor. *Save* writes the file
  to the card; *Save and apply* also reloads the settings and the images
  between SCSI commands, as a card insertion does. With only
  `bluescsi.ini` on the card, the page shows it read-only and starts a
  new `spork.toml`. The firmware stores the file without checking it;
  the log shows what the settings parser reports when it is applied.
  Files up to 16 KiB. Without a card the buttons are off and the edits
  stay in the page.

## JSON API

The page uses these endpoints; every response closes the connection.

| Request | Answer |
|---|---|
| `GET /api/status` | `firmware`, `boot`, `chip`, `clock_khz`, `uptime_ms`, `network`, `core1_stack_unused`, `selection_gap_us` (core 0's longest stretch between two waits for a selection since the first connection ended, PLT-161), `wifi` (`module`, `ready`, `serving`, `state` 0 off, 1 joining, 2 joined, 3 failed and waiting, 4 on without a network, 5 off after a chip fault; `why`, `reason`, `ssid`, `ip`, `rssi` in dBm, `ioctl_errors`, `urls`), and core 0's snapshot: `card`, `config`, `board`, `bus` (`ids`, `hosts` as a bit mask, `resets`), `load` (`messages`, `no_images`), `targets`, `activity`, `slot`, `main_stack_unused`, `published_ms`, `reloads`, `gen` |
| `GET /api/events?gen=N&log=P` | Waits up to 20 s until the state generation differs from N or the RAM log end passes P; `{"gen","log","boot","busy"}`. Without `gen` it answers at once; without `log` log lines do not end the wait. With two requests waiting already it answers at once with `"busy":true` |
| `GET /api/log?from=N` | `{"start","end","text"}`: the RAM log from position N; pass `end` as the next N |
| `GET /api/logfile[?offset=N]` | `{"offset","size","text"}`: `log.txt` from N, by default its last 16 KiB |
| `GET /api/config[?file=spork.toml\|bluescsi.ini]` | `{"source","file","toml","ini","max_bytes","text"}`: the active file by default |
| `PUT /api/config` | Body: the new `spork.toml`. `{"saved","bytes","validated","diagnostics"}` |
| `DELETE /api/config` | Removes `spork.toml` |
| `POST /api/reload` | Reloads settings and images; `{"reloaded","targets"}` |
| `GET /api/board` | `{"file","saves","settings":[{"key","value","src","line"}]}`: every board key, its value in TOML syntax (secrets `[set]`), its source `default`, `board` or `card` (with the card file's line) |

API responses carry `Access-Control-Allow-Origin: *`, and `OPTIONS`
answers preflight requests.

A target's `medium.kind` is `file` (with `path`, `from`: `config`,
`dir` or `name`, and `index`), `sectors` (`first`, `last`),
`passthrough`, `ram` or `ejected`; `ro` marks a read-only medium. `sync`
holds the period factor, offset and width exponent, and `by`, the
initiator that negotiated them (`null` before any negotiation). Each
`activity` entry holds the command count `n`, the CHECK CONDITION count
`chk`, the last operation code `op`, the uptime `at` of the snapshot that
saw the last command, and the bytes read (`rd`) and written (`wr`).

The page's script is checked with `node firmware/src/web/page-test.cjs`
against the recorded status in `crates/spork-web/testdata`, and with
`node crates/spork-websim/page-sim-test.cjs` against the web simulator's
answers.

Requests that read or write the card run on core 0 when the SCSI bus is
free; the HTTP server, the network stack, the RAM log reads and the
waiting event requests run on core 1 (WEB-3, WEB-72).

## Example session (Linux)

```
nmcli dev connect enx<mac>            # or: dhclient enx<mac>
curl http://10.83.0.1/api/status
curl http://10.83.0.1/api/config
curl -X PUT --data-binary @spork.toml http://10.83.0.1/api/config
curl -X POST http://10.83.0.1/api/reload
```

## Known limits of this version

- Four HTTP workers; WEB-16 asks for eight listening sockets.
- No validation of `spork.toml` before saving, no format-preserving
  editing (WEB-12, WEB-13), no image management, trace control or
  firmware update yet (WEB-2).
- The fixed subnet `10.83.0.0/24` (OQ-WEB-2) and the host name `spork`;
  `[web]` keys are not read yet.
- On the lab PC the debug probe and the Pico share one USB 1.1
  controller: while probe-rs polls RTT, the Pico does not enumerate.
- Linux is not verified yet. On the lab PC (Debian 12, UHCI controller)
  the device enumerated as `enx<mac>` with `cdc_ncm`; bringing the link up
  with `nmcli dev connect` made the PC stop answering on its LAN
  interface within seconds, and it needed a power cycle. Until that is
  understood, test Linux hosts with the device unplugged from machines
  that must stay up, and remove a NetworkManager profile created for the
  link (`nmcli con delete enx<mac>`) so it does not come up at boot.
