# Board configuration (BCF-)

Settings that belong to the board rather than to the SD card: the RAM
disk, SD card passthrough, the network, and board-level defaults. They are
stored in the board's flash, so they hold without a card, and they are
edited through the web interface (WEB-), the USB console (§10) or a file on
the card (§8). The card configuration (`spork.toml`, `bluescsi.ini`,
`configuration-files.md`) holds everything that describes the emulated
devices and the host system.

## 1. Storage

- BCF-1: The board configuration shall be stored in a reserved region of
  the on-board flash: the last two 4 KiB sectors of the flash chip
  (PLT-120). Firmware updates (PLT-110 to PLT-117), the ROM drive
  (PLT-121) and the USB UF2 bootloader leave the region untouched.
- BCF-2: Each sector holds at most one copy. A copy is a 32-byte header
  followed by the payload:

  | Offset | Size | Field |
  |---|---|---|
  | 0 | 4 | Magic `SPBC` |
  | 4 | 2 | Format version, little-endian; this document specifies version 1 |
  | 6 | 2 | Header length (32) |
  | 8 | 4 | Sequence number, incremented on every save |
  | 12 | 4 | Payload length in bytes, at most 4064 |
  | 16 | 4 | CRC-32 (PKZIP polynomial, as PLT-112) over the payload |
  | 20 | 8 | Reserved, zero |
  | 28 | 4 | CRC-32 over header bytes 0–27 |

  The payload is the board configuration as UTF-8 text in the syntax of
  `spork-board.toml` (§2).
- BCF-3: A copy is valid when magic, header length, both CRCs and the
  payload length check out. At start-up the firmware shall use the valid
  copy with the higher sequence number (serial-number arithmetic, so the
  counter may wrap). A copy of a higher format version than the firmware
  knows is read like version 1; keys it does not know are reported
  (BCF-12) and kept.
- BCF-4: Saving shall be power-fail safe: the firmware erases the sector
  that does not hold the copy in use, programs the new copy with the next
  sequence number into it, and reads it back. Until the read-back
  succeeds the previous copy stays in use; a failed read-back is logged
  and the save reported as failed. The firmware never erases both sectors
  in one save.
- BCF-5: With no valid copy (empty flash, CRC errors, unknown magic) the
  firmware shall use the factory defaults of §3, log `Board configuration
  empty, using defaults` or `Board configuration invalid (<reason>),
  using defaults`, and leave the sectors as they are until the next save.
- BCF-6: Wear: the board configuration is written only when a user
  changes it (web interface, console, import, reset), never on a timer or
  at start-up. Changes made within 1 s are combined into one save. Each
  save erases one sector, alternating between the two, so the flash's
  rated erase cycles per sector (100 000 for the supported flash chips)
  allow twice as many saves. The sequence number is shown as the save
  count on the status page (WEB-86).
- BCF-7: A save happens while the SCSI bus is free. Flash programming
  follows PLT-151; a selection that arrives during the sector erase is
  answered when the erase ends (open question OQ-BCF-1).
- BCF-7a: A restart saves a pending change first: the console's reboot
  and bootloader keys, the web interface's restart and every other
  restart the firmware starts write the change that waits for its
  second of free bus (BCF-6), then flush the log (PLT-073) and restart.
  A change made right before a restart is kept.

## 2. Format

- BCF-10: The board configuration uses the TOML subset and value types of
  `spork.toml` (SCF-1, SCF-12) and the same parser (SCF-40). Its file form
  is `spork-board.toml` (§8).
- BCF-11: Tables of the board configuration:

  | Table | Content | Scope |
  |---|---|---|
  | `[ramdisk]` | RAM disk (§5) | board only |
  | `[passthrough]` | SD card passthrough (§6) | board only |
  | `[web]` | Web interface and USB network link (§7, WEB-) | board only |
  | `[wifi]` | WiFi network (§7, NET-5 to NET-9) | board; the card's WiFi keys are used while the board's flash memory holds no network (BCF-32) |
  | `[board]` | Board-level settings without a card equivalent (§3) | board only |
  | `[system]` | Board defaults for card keys (BCF-22) | board default, the card overrides (BCF-31) |

- BCF-12: An unknown table or key, or an invalid value, is reported in the
  log and the web interface with its line and the closest known name, and
  is otherwise ignored, as SCF-10. Edits keep comments, unknown keys and
  key order (SCF-41).

## 3. Keys and factory defaults

- BCF-20: Factory defaults are the built-in default of every key: no RAM
  disk, passthrough off, the web interface on over the USB link, no WiFi
  network, export on change on. On the RP2040 the USB network link holds
  the shared region of BCF-48 by factory default (WEB-25).
- BCF-21: Board-only keys:

  | Table | Key | Type | Default | Meaning |
  |---|---|---|---|---|
  | `[ramdisk]` | `id` | int 0 to N−1 | unset (no RAM disk) | SCSI ID of the RAM disk (BCF-40) |
  | `[ramdisk]` | `size` | size | board maximum | Capacity; at most the board's RAM disk buffer (BCF-41) |
  | `[ramdisk]` | `type` | `"fixed"`, `"removable"` | `"fixed"` | Device type |
  | `[ramdisk]` | `block-size` | int | 512 | Block size (OQ-DSK-1 range), divides `size` |
  | `[passthrough]` | `enabled` | bool | `false` | Present the whole card when no images are found (CFG-110) |
  | `[passthrough]` | `id` | int 0 to N−1 | 1 (SCA model: connector ID) | SCSI ID of the whole-card disk |
  | `[passthrough]` | `read-only` | bool | `false` | The whole-card disk refuses writes (`7/27/00`) |
  | `[web]` | `enabled` | bool | `true` | Web interface on (WEB-1) |
  | `[web]` | `usb` | bool | `true` | USB network link (WEB-20, WEB-25) |
  | `[web]` | `hostname` | string ≤ 32, letters, digits, `-` | `"spork"` | mDNS and DHCP host name (WEB-30, WEB-40) |
  | `[web]` | `usb-address` | IPv4 address | `"10.83.0.1"` | Device address on the USB link (WEB-23) |
  | `[web]` | `password` | string ≤ 64 | empty | Web interface password over WiFi; empty turns the WiFi server off (WEB-32) |
  | `[web]` | `backup-password` | string ≤ 64 | empty | Password of the backup server, opens only the backup requests (BAK-53) |
  | `[web]` | `wifi-address`, `wifi-netmask`, `wifi-gateway` | IPv4 address | empty | Static WiFi address; all three or none (WEB-30) |
  | `[web]` | `ethernet-address`, `ethernet-netmask`, `ethernet-gateway` | IPv4 address | empty | Static Ethernet address; all three or none (WEB-46) |
  | `[ethernet]` | `enabled` | bool | `true` | Ethernet link on when a controller is present (BCF-54, WEB-46) |
  | `[ethernet]` | `mac-address` | `xx:xx:xx:xx:xx:xx` | from the unique ID | The board's own Ethernet MAC address (WEB-47) |
  | `[ethernet]` | `network-devices` | bool | `true` | Network devices use Ethernet instead of WiFi (NET-45) |
  | `[wifi]` | `ssid` | string ≤ 32 | empty | Network to join (NET-5) |
  | `[wifi]` | `password` | string ≤ 64 | empty | Passphrase or PSK (NET-6) |
  | `[wifi]` | `security` | mode name | `"wpa2"` | NET-7 |
  | `[wifi]` | `mac-address` | `xx:xx:xx:xx:xx:xx` | NET-9 default | NET-8 |
  | `[time]` | `ntp` | bool | `true` | Set the time from NTP (PLT-192) |
  | `[time]` | `ntp-servers` | array of host names or IPv4 addresses | empty | NTP servers; empty uses DHCP option 42, then `pool.ntp.org` (PLT-192) |
  | `[time]` | `timezone` | POSIX TZ string ≤ 64 | `"UTC0"` | Time zone of log lines, file timestamps and the status page (PLT-197, PLT-197a, PLT-197b); set in the web interface with the browser's zone as a suggestion (WEB-158, WEB-158a) |
  | `[web]` | `update-check` | bool | unset | The web page looks for new releases in the update feed (WEB-172a); unset until the user answers the opt-in question (WEB-172i) |
  | `[web]` | `update-feed` | URL | `https://updates.netzhansa.com/scsi-spork/releases.json` | Update feed the web page reads (PLT-119, OQ-PLT-19) |
  | `[web]` | `allow-unsigned-firmware` | bool | `false` | The web interface installs images without a release signature (PLT-114b); not settable over the WiFi link |
  | `[web]` | `help-url` | URL | `https://scsi-spork.classic-computing.de/` | Support service "Get help" opens (WEB-180); empty hides the button |
  | `[web]` | `update-id` | 16 hex digits | unset | Anonymous board number sent with the feed request; set and removed by the opt-in (WEB-172j) |
  | `[time]` | `from-browser` | bool | `true` | Take the time from the browser showing the page until NTP succeeds (PLT-191a) |
  | `[log]` | `time-of-day` | bool | `false` | Prefix every log line with the time of day as well as the milliseconds since start-up (PLT-071) |
  | `[log]` | `file-size` | size, 64 KiB to 1 GiB | `"16M"` | `log.txt` rotates before it passes this size (PLT-072) |
  | `[log]` | `keep` | 1 to 20 | `3` | Older logs kept: `lastlog.txt`, `lastlog2.txt`, … (PLT-072) |
  | `[board]` | `reset-sensing` | mode name | board default | Bus reset sensing mode on the BlueSCSI v2 Desktop board (BRD-1a) |
  | `[board]` | `export-on-change` | bool | `true` | Write `spork-board.toml` after each change (BCF-61) |
  | `[initiator]` | `auto-image` | bool | unset | In initiator mode, image every device found without being asked (INI-005); `false` waits for a start from the web interface (WEB-177); unset, on with a card in compatible mode and off in native mode |

- BCF-22: Board defaults for card keys, in `[system]` with their
  `spork.toml` names: `invert-status-led`, `disable-status-led`,
  `sca-model-led-enable`, `debug`, `speed-grade`, `disable-i2c`,
  `enable-front-panel`, `enable-usb-mass-storage`. These describe the
  board's wiring, its clock and how it is debugged, and hold for every
  card. All other card keys exist only on the card.

## 4. Precedence

- BCF-30: Keys that exist only in the board configuration (BCF-21) are
  read only from it. The same tables or keys in a card configuration
  (`[ramdisk]`, `[passthrough]`, `[web]`, `[board]` in `spork.toml`) are
  reported as board settings (`<key>: board setting, ignored on the
  card`) and ignored, except `[wifi]` (BCF-32).
- BCF-31: For the keys of BCF-22 the effective value is the card's value
  when the card configuration sets it, else the board's value, else the
  built-in default. In the order of CFG-010 the board's values come right
  after the built-in defaults.
- BCF-32: WiFi: while the board configuration has no `[wifi] ssid`, the
  card's WiFi keys (`WiFiSSID`, `WiFiPassword`, `WiFiSecurity`,
  `WiFiMACAddress` in `bluescsi.ini`, `[wifi]` in `spork.toml`) apply,
  and the log says `WiFi settings taken from the SD card; store them on
  the board with :wifi-from-card`. Once the board has an SSID, the card's
  WiFi keys are reported and ignored.
- BCF-33: The card's `image`, `images` or `image-dir` for the RAM disk's
  ID, and image files found for that ID by discovery, are reported and
  skipped (`SCSI ID <n>: <path> skipped, the RAM disk has this ID`). The
  card's device keys for that ID (identity, quirks, eject buttons) apply
  to the RAM disk.
- BCF-34: Every place that shows an effective value names its source:
  `board`, `card` (with the file and line), the preset, or `default`. The
  CFG-008 settings log marks board values with `(board)`.

## 5. RAM disk

- BCF-40: With `[ramdisk] id` set, the firmware shall present a RAM disk
  at that ID: a direct-access device of `[ramdisk] type` whose image is a
  buffer in RAM. Without the key there is no RAM disk. The RAM disk is a
  test and diagnostic device: a disk without the SD card, for measuring
  the bus apart from the card and for the HIL suite (TST-7).
- BCF-41: The buffer is 128 KiB on the RP2350 and 64 KiB on the RP2040.
  On boards with WiFi and on every RP2040 it is the shared region of
  BCF-48. A
  larger `size` is reported and the buffer size used; a size that the
  block size does not divide is rounded down to a whole number of blocks.
- BCF-42: The contents start as zeros at power-up. They are kept across
  card removal and insertion, configuration reloads and applies, as long
  as ID, size, type and block size stay; a change of one of those starts
  a zeroed disk with a power-on unit attention.
- BCF-43: The RAM disk answers with and without an SD card; in card-reader
  mode it is not offered as a USB LUN. It is not an image for
  the RAW fallback (CFG-110): a card with no images and a RAM disk counts
  as a card with no images.
- BCF-44: The RAM disk works on RP2040 and RP2350 builds and needs no
  network: on boards without the web interface it is set with the console
  (§10) or by import (§8).
- BCF-48: The RAM disk buffer (64 KiB on the RP2040, 128 KiB on the
  RP2350) is a region the RAM disk shares: on boards with WiFi with WiFi,
  and on the RP2040 also with the USB network link (WEB-25). The board
  configuration decides at boot which use gets it: the RAM disk when
  `[ramdisk] id` is set, WiFi when `[wifi] ssid` is set; otherwise on the
  RP2040 the USB network link (BCF-20, WEB-25), after the start-up WiFi
  scan on a module with WiFi (WEB-155a), and on an RP2350 module
  with WiFi the WiFi link with its chip off until a network is set or
  looked for (WEB-155). With both keys set (by import or an older
  configuration) the RAM disk gets it and the log says that WiFi is off
  and why (OQ-WEB-19). Only the board's own `[wifi] ssid` enables WiFi on
  the RP2040; the card's WiFi keys (BCF-32) are reported with the hint to
  store them on the board (`:wifi-from-card`), which BCF-49 then checks.
  A change that gives the region to another use takes effect after a
  restart; the console, the log and the status view say so (WEB-25,
  WEB-80).
- BCF-49: On a module with WiFi (PLT-010), setting `[ramdisk] id` while
  `[wifi] ssid` is set, or `[wifi] ssid` while `[ramdisk] id` is set, is
  rejected and the key keeps its board value. The message names the
  reason and the way out (on the RP2350 with `128 KiB of RAM on the
  RP2350`):
  - `ramdisk.id: the RAM disk and WiFi share 64 KiB of RAM on the RP2040;
    unset wifi.ssid first`;
  - `wifi.ssid: WiFi and the RAM disk share 64 KiB of RAM on the RP2040;
    unset ramdisk.id first`.

  It appears as the answer to `:set` and `:wifi-from-card` on the console
  (BCF-81, BCF-82), as the check message of the key in the web interface
  (WEB-126, WEB-150), and in the import report (BCF-65). An import that
  sets both keys keeps the one already set on the board and rejects the
  other; with neither set on the board, `[wifi] ssid` is applied and
  `[ramdisk] id` is rejected. The USB network link takes the region only
  when neither key is set (WEB-25), so `[web] usb` conflicts with
  neither.

## 6. SD card passthrough

- BCF-45: `[passthrough] enabled = true` lets the firmware present the
  whole SD card as a fixed disk when discovery finds no images (CFG-110).
  With the default `false`, a card without images is not presented on the
  SCSI bus. Explicit `RAW:` image paths in the card configuration
  (CFG-085) work regardless of this setting. The direct mode jumper
  (HW-68) presents the whole card regardless of it (DSK-41).
- BCF-46: The whole-card disk uses `[passthrough] id`, 512-byte blocks and
  the sectors of the whole card (`RAW:0:0xFFFFFFFF` clamped by CFG-085).
  When the RAM disk has the same ID, the RAM disk keeps it and the
  passthrough is not presented (logged).
- BCF-47: Passthrough also applies to a card without a usable file system
  (PLT-055): with it on, such a card is presented whole; with it off, the
  log says `SD card without filesystem` and that passthrough is off.

## 7. Network

- BCF-50: The network settings (`[web]`, `[wifi]`, `[ethernet]`) are board
  configuration: the device keeps its name, addresses, password and WiFi
  network when cards are swapped.
- BCF-51: A change of a `[web]` or `[wifi]` key takes effect after a
  restart (WEB-131); the console and the web interface say so and offer
  the restart.
- BCF-52: The WiFi network is used by the web interface (WEB-30) and the
  network devices (NET-). NET-3 decides whether the WiFi hardware is
  powered: it stays on when a network device is configured or the web
  interface uses WiFi. With an SSID set, the device joins that network at
  boot for the web interface (WEB-30, WEB-34); on the RP2040 subject to
  BCF-48.
- BCF-53: A host JOIN over the WiFi vendor command (NET-36) changes the
  network for reconnection until reboot (NET-12) and is not saved to the
  board configuration.
- BCF-54: The Ethernet settings (`[ethernet]`, the `ethernet-` keys of
  `[web]`) are board configuration like the WiFi settings (BCF-50) and
  take effect after a restart (BCF-51). They apply on boards with an
  Ethernet controller (HW-44); on other boards they are kept, shown as
  not applicable, and have no effect.
- BCF-55: The time settings (`[time]`) are board configuration: the
  time zone and the servers belong to where the board is, not to the
  card. A change takes effect at once; a new server list starts a new
  NTP round (PLT-194).

## 8. Export and import through the SD card

Boards without a network interface (an RP2040 without WiFi, or the web
interface turned off) exchange the board configuration through files on the card; every
board uses them as a backup.

- BCF-60: Export writes `spork-board.toml` to the SD root: the board
  configuration with every key, values set on the board as keys and the
  other keys as comments with their defaults, headed by a comment with the
  firmware version, the board's unique name (WEB-41) and the save count.
  An existing file is replaced through `spork-board.new` as WEB-130.
- BCF-61: Export runs on request (console `:export`, web interface) and,
  with `[board] export-on-change = true`, after each save while a card
  with a writable file system is present and no RAW mapping is active
  (CFG-111).
- BCF-62a: `[web] update-id` (WEB-172j) is neither exported nor taken
  from an import, so a configuration copied to another board does not
  share its number.
- BCF-62: Secrets (`[wifi] password`, `[web] password`, `[web] backup-password`) are exported as a
  comment `# password = (set, not exported)` unless the export request
  asks for them (console `:export secrets`, a checkbox in the web
  interface). Automatic export never writes secrets.
- BCF-63: Import reads `spork-board-import.toml` from the SD root. It runs
  at every (re)initialization (CFG-007) when the file is present, before
  image discovery, and on request (console `:import`, web interface) from
  `spork-board-import.toml` or, when that is absent, `spork-board.toml`.
  `spork-board.toml` alone never triggers an import.
- BCF-64: The imported file becomes the board configuration: keys it sets
  take its values, keys it leaves out take their defaults, except secrets
  that the file leaves out, which keep their board values. A key with an
  invalid value is rejected and keeps its board value; a file with a
  syntax error in a table header rejects that table. The result is saved
  once (BCF-4).
- BCF-65: After an import from `spork-board-import.toml` the firmware
  renames it to `spork-board-import.done` (replacing an older one), so it
  is applied once, and writes `spork-board-import.txt` listing each key
  applied and each key rejected with line and reason. The log shows
  `Board configuration imported from <file>: <n> keys, <m> rejected`.
- BCF-66: The card-reader fallback of the web application (WEB-51) edits
  the board configuration by writing `spork-board-import.toml`.

## 9. Reset to defaults

- BCF-70: The board configuration returns to factory defaults (BCF-20) on
  any of:
  - the console command `:reset-board`, confirmed with `y`;
  - the web interface action "Reset board configuration", confirmed;
  - a file named `spork-board-reset` in the SD root at
    (re)initialization; the firmware renames it to
    `spork-board-reset.done`;
  - holding the BOOTSEL button for 10 s while the firmware runs, on
    modules whose BOOTSEL button the firmware can read (Pico, Pico W,
    Pico 2, Pico 2 W); the LED blinks fast for the last 3 s and then shows
    blink code 2.
- BCF-71: A reset saves the defaults as a new copy (BCF-4), logs `Board
  configuration reset to defaults (<trigger>)` and restarts the device.
  Before the reset the firmware exports the old configuration with
  secrets to `spork-board.old` when a writable card is present.

## 10. USB console

The console commands of PLT-102 act on a single key. A line command
starts with `:` and ends with Enter; Backspace edits the line, Esc
cancels it. Line commands work on every build.

- BCF-80: `:board` prints the effective board configuration in
  `spork-board.toml` syntax with the source of each value (BCF-34);
  secrets print as `[set]`.
- BCF-81: `:set <table>.<key> <value>` sets a board key, with the value in
  TOML syntax (`:set ramdisk.id 3`, `:set wifi.ssid "lab"`); `:unset
  <table>.<key>` returns it to its default. Each command is checked by
  BCF-12, saved (BCF-4, BCF-6), applied by its class (WEB-131), and
  answered with the new value or the message.
- BCF-81a: For a key that takes text, a name or an address, a value
  without quotes is the literal text of the rest of the line, trimmed
  (`:set wifi.security wpa3`, `:set web.wifi-address 10.99.0.50`,
  `:set wifi.ssid my lab`); a quoted value keeps TOML syntax. Numbers and
  booleans are unchanged. Rationale: the console refused bare names and
  addresses, and a script that did not check the answer ran with the old
  value.
- BCF-82: `:export`, `:export secrets` and `:import` run BCF-60 to BCF-65;
  `:reset-board` runs BCF-70; `:wifi-from-card` copies the card's WiFi
  keys into the board configuration (BCF-32).
- BCF-83: `:help` lists the line commands, the card mode commands of
  SCF-90 included; `h` (PLT-102) mentions them.
- BCF-84: `:profile` writes the bus path's profile since start-up or the
  previous `:profile` into the log and starts a new one: the number of
  connections, and per stage of a connection (wait for a selection,
  answer, phase entry, each phase's handshakes, engine and logical unit,
  release) the microseconds and bytes per connection. Encoding, decoding
  and synchronous bursts, which overlap the phases, show their time and
  bytes. `:profile cache` does the same, and the next profile also
  counts the flash cache's (XIP) accesses and misses per stage, and the
  zones of the card read (image read, card read, its command, first
  data, waits, CRC check and stop) with their calls, time and cache
  counts. Rationale: code that runs from the flash costs its cache
  misses; the profile shows which stage they come from without a debug
  probe, which halts the cores and breaks the timing of the bus, the
  card and WiFi. Only builds with the build option `profile-cache`
  count the cache; elsewhere `:profile cache` says so and logs the
  profile without it. The counting code in the bus path costs about 6 %
  of 4 KiB transfers on the RP2040, even while it is off.

## 11. Status and logging

- BCF-90: At start-up the firmware logs `Board configuration: <n> keys,
  save <seq>` or the message of BCF-5, then each board value that differs
  from its default, as CFG-008 (secrets as `[set]`).
- BCF-91: The status page (WEB-80) shows the board configuration state:
  the RAM disk, passthrough on or off, and the number of messages of the
  last load, with a link to the Board tab of the web interface.
