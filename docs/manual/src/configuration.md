# Configuration

The firmware [reads `spork.toml`](../../requirements/configuration-files.md#scf-1) from the SD root (TOML v1.0
without date and time values). Without it, it [reads `bluescsi.ini`](../../requirements/configuration-files.md#scf-2)
and converts it in RAM; without either, it uses the built-in defaults. It
[never writes `bluescsi.ini`](../../requirements/configuration-files.md#scf-3). The keys mean what their
`bluescsi.ini` equivalents mean in the
[requirements](../../requirements/configuration-files.md); this page lists
the `spork.toml` names, value types and the
[mapping](../../requirements/configuration-files.md#scf-30).

## Tables

| Table | Content |
|---|---|
| `[system]` | System preset, quirks, bus settings, delays, logging, LED, USB, image directories |
| `[defaults]` | Device keys for every ID; compatible mode only |
| `[device.<id>]` | One SCSI ID, decimal 0–15; `[device.<id>.lun.0]` is the same table |
| `[device.<id>.lun.<n>]` | LUN 1 to 7 of an ID: [a disk served beside LUN 0](../../requirements/configuration-files.md#scf-70) |
| `[device.sca]` | The SCA drive of an Ultra Wide SCA board, [at the ID its connector gives](../../requirements/configuration-files.md#scf-63) |
| `[wifi]` | Network, passphrase, security, MAC address; [used while the board configuration has no WiFi network](../../requirements/board-configuration.md#bcf-32) |
| `[initiator]` | Initiator mode |
| `[timing]` | Custom speed grade: the `[settings]` keys of `bluescsi_timings.ini`, its other sections as `[timing.pll]`, `[timing.scsi]`, `[timing.scsi-20]`, `[timing.scsi-10]`, `[timing.scsi-5]`, `[timing.sdio]`, `[timing.audio]`; names in kebab case |

`[web]`, `[ramdisk]`, `[passthrough]`, `[board]`, `[time]` and `[log]` are board
configuration: they are stored in the board's flash, not on the card
([requirements](../../requirements/board-configuration.md)), and are edited
in the web interface, with the console's `:set` command or through
[`spork-board-import.toml`](../../requirements/board-configuration.md#bcf-63) on the card. On the card they are
[reported and ignored](../../requirements/board-configuration.md#bcf-30). The board also holds defaults for
`[system]` keys that describe the board (`invert-status-led`,
`disable-status-led`, `sca-model-led-enable`, `debug`, `speed-grade`,
`disable-i2c`, `enable-front-panel`, `enable-usb-mass-storage`);
[the card's value wins](../../requirements/board-configuration.md#bcf-31) when it sets one.

The board configuration keeps `[wifi] password` and `[web] password` as
plain text in flash; anyone holding the board can read them with a debug
probe or `picotool` ([why](../../requirements/open-questions.md#oq-bcf-3)). [Exports leave them out](../../requirements/board-configuration.md#bcf-62)
unless asked for (`:export secrets`).

[Console line commands](../../requirements/board-configuration.md#bcf-80) (`:` on the USB console):
`:board` shows every board key with its value and source, `:set
ramdisk.id 3` and `:unset ramdisk.id` change one key, `:export`,
`:export secrets` and `:import` exchange `spork-board.toml` with the
card, `:reset-board` returns to factory defaults after `y`,
`:wifi-from-card` stores the card's WiFi keys on the board, `:help` lists
them. A change is saved to flash once the SCSI bus has been free for 1 s.

Settings apply [in this order](../../requirements/configuration-files.md#cfg-010): built-in defaults, the preset of
`[system] system`, the other `[system]` keys, `[defaults]`, the device
preset (`device` in `[device.<id>]`, else in `[defaults]`), then
[`[device.<id>]`](../../requirements/configuration-files.md#scf-14).

## Card modes

`[system] card-mode` chooses [how the card is read](../../requirements/configuration-files.md#scf-50);
every load logs `Card mode: compatible` or `Card mode: native`, and the
status shows it.

- **compatible** (the default, and every card without `spork.toml`):
  image file names assign images to SCSI IDs as on `bluescsi.ini` cards
  (`HD1_512.hda`, `CD3/`, prefix cycles), and the quirks of
  `original-defaults` apply. The card configuration adds settings; for an
  image found by its name, the ID, LUN, type and block size come from the
  name, and the web page shows them read-only.
- **native**: each device is a `[device.<id>]` table with one image
  source, `image` (a file, cue folder or folder tape), `images` (a list
  cycled on eject), `image` with `switch-image` ([two images and a
  switch](devices.md#two-images-and-a-switch), with `switch-on-reset`),
  `image-dir`, `image = "RAW:<first>:<last>"` or
  `image = "ROM:"`. Names carry no meaning: no image is assigned by its
  name, and neither type nor block size come from one. `type` sets the
  device type (without it an image is a fixed disk, with a warning);
  `block-size` sets the block size, else 512 or 2048 for optical drives.
  `[defaults]`, `[system] scan` and `[system] dirs` are reported and
  ignored. Image creation commands and `CLEAR_ROM` still run in the root;
  a created image is assigned to no ID. No quirk applies unless a key, a
  preset or a device personality selects it.

```toml
[system]
card-mode = "native"

[device.0]
type = "fixed"
image = "MacOS9.img"

[device.3]
type = "cdrom"
images = ["discs/a.iso", { path = "discs/b.bin", block-size = 2352 }]
```

An `images` entry is a path or an inline table with
[its own `block-size`](../../requirements/configuration-files.md#scf-61); the images of an `image-dir` take the device's.

`enabled = false` in `[device.<id>]` [takes the ID off the bus](../../requirements/configuration-files.md#scf-15):
it does not answer, its image stays on the card unused and no image
found by its file name takes the ID. A tape or CD-ROM taken off the bus
frees its media slot. The other keys of the table stay and apply again
with `enabled = true` or the key removed. The web interface's ID
sub-tab writes it with the switch "Device enabled".

The key `overlay`, set to `true` in `[device.<id>]` or `[defaults]`, keeps the image
unchanged: the host's writes go to `<image>.ovl` next to it, made when
the ID loads, and [reads take each block from there](../../requirements/block-and-optical.md#dsk-100) once
written. It applies to fixed, removable and magneto-optical disks, raw or
VHD; [a dynamic VHD becomes writable this way](../../requirements/block-and-optical.md#dsk-36b).
An overlay made for another image (its size or first cluster changed)
is not used, and the ID is then write-protected. `.ovl` files are never
served as images.

The key `kiosk`, set to `true` in the same places, gives the disk an
overlay as `overlay` does and [empties it at the first start after each power-up](../../requirements/block-and-optical.md#dsk-113):
after a power cycle the host finds the disk as its image is. The board's
own restarts keep the overlay. It is the kiosk mode without the
[copy of `.ori` files](../../requirements/configuration-files.md#cfg-105), and it counts against the board's
overlays like `overlay`.

LUN tables `[device.<id>.lun.<n>]` (n 1 to 7) take every key they do not
set from `[device.<id>]`, their image source excepted; `max-sync-speed`
and `enabled` belong to the ID and are ignored there. A LUN is served
as a disk (fixed, removable, floppy, magneto-optical or Zip) when its
table gives it an image and its ID serves LUN 0; in compatible mode an
image name's LUN digit does the same (`HD31.img` is LUN 1 of ID 3). The
board serves 4 LUN tables, and each served LUN takes one of the 8 target
slots. A LUN that is not served gets a log line with the reason
`SCSI ID <id> LUN <n> configured, not served: <reason>` (a notice, no
problem).

### Converting between the modes

A conversion runs only on request: the SD card tab's System sub-tab
("Convert to native mode…", "Convert to compatible mode…") or the console
(`:convert native`, `:convert compatible`, confirmed with `y`). It first
shows its plan: every rename, each ID's device afterwards, warnings and
conflicts; a conflict blocks it.

- To native mode, images found by their names are renamed without the
  prefix, ID, LUN and block size (`HD1-MacOS9_512.img` becomes
  `MacOS9.img`, `HD10_512.hda` becomes `scsi1-fixed.hda`, `CD3/` becomes
  `scsi3-cdrom/`), with `-2`, `-3` on collisions; kiosk copies `.ori`
  follow; cue sheets and the files they name keep their names. The new
  `spork.toml` names every device explicitly, copies `[defaults]` into
  the device tables, lists the quirks the card relied on in `[system]
  quirks` and turns `name-from-image` into `vendor` and `product`.
  `bluescsi.ini` stays on the card unchanged; firmware that reads it does
  not find the renamed images.
- To compatible mode, root images and image directories get names that
  assign them (`MacOS9.img` at ID 1 becomes `HD1-MacOS9.img`, a 1024-byte
  disk `HD5_1024.hda`); lists, other directories, `RAW:` ranges, the ROM
  drive, images in folders, LUN tables and network and printer devices
  stay in `spork.toml`. Files discovery would assign outside the mapping
  get a leading `_` unless kept. The quirks of `original-defaults` apply
  again; the plan lists them, and a switch keeps the current behaviour by
  writing them as removals.

The run installs the journal `spork-convert.toml` (the target mode, the
CRCs of the old and new `spork.toml` and the renames), the new
configuration as `spork.new`, renames one file per step between SCSI
commands, installs `spork.new` as `spork.toml`, removes the journal and
applies the configuration. Targets keep answering and keep their open
images. After a power loss or card removal the next start-up completes
the journal (`Completing card conversion to <mode>: <n> of <m> renames
were done`), or rolls the renames back when the new configuration was
not yet complete. A failed rename undoes the renames done; when the undo
fails too, the journal stays and the SD card tab offers "Try again".

Every board converts, whatever [holds the RAM region](../../requirements/board-configuration.md#bcf-48): the plan
and the run use [32 KiB of the RAM the SCSI transfers leave idle](../../requirements/configuration-files.md#scf-91)
between commands. The plan is written onto the card as
`spork-convert.new` (the journal to be, with the plan as shown) and
`spork-convert.cfg` (the new configuration); the run installs both by
renames and reads each rename from the journal. A plan that does not run
is removed at the next start-up. Every board completes a journal at
start-up.

Console: `:mode` names the card mode and the configuration source;
`:rom <path>` names the file, its size and the ROM drive's content and
capacity, and programs the file after `y` (in native mode it keeps its
name; in compatible mode it becomes `<name>_loaded`).

The ROM drive sits in the board's flash between the firmware and the board
configuration: 372 KiB of image on a Pico or Pico W, 1,012 KiB on a
Pico 2. In compatible mode a `.rom` file named like an image
(`HD5_1024.rom`) is programmed at the next load, one 4 KiB sector at a
time between SCSI commands, and the drive then answers read-only at the
name's ID, also without a card. In native mode a device table with
`image = "ROM:"` presents it. `CLEAR_ROM` in the root empties it.

## Keys without a bluescsi.ini equivalent

| Table | Key | Value |
|---|---|---|
| `[system]` | `card-mode` | `"compatible"` (default) or `"native"` ([modes](../../requirements/configuration-files.md#scf-51)); native mode starts without the quirks of `original-defaults` |
| `[system]` | `scan` | boolean, default `true`: [find images by file name](../../requirements/configuration-files.md#scf-13) |
| `[system]` | `enable-front-panel` | boolean: [drive the front panel](../../requirements/configuration-files.md#cfg-022) |
| `[defaults / device.<n>]` | `image` | path, or `"RAW:<first>:<last>"`: a one-image `images` list |
| `[timing]` | `extends-speed-grade`, `boot-with-sync-value`, `boot-with-offset-value`, `clk-hz`, `disable` | the `[settings]` keys of `bluescsi_timings.ini` |

## Board keys

The [board configuration](../../requirements/board-configuration.md#bcf-21) (`spork-board.toml` syntax) has these
keys; `[system]` holds the board defaults listed above.

| Table | Key | Value | Default |
|---|---|---|---|
| `[ramdisk]` | `id` | SCSI ID | unset: no RAM disk |
| `[ramdisk]` | `size` | size | the board's RAM disk buffer |
| `[ramdisk]` | `type` | `"fixed"`, `"removable"` | `"fixed"` |
| `[ramdisk]` | `block-size` | power of two, 64 to 8192 | 512 |
| `[passthrough]` | `enabled` | boolean | `false` |
| `[passthrough]` | `id` | SCSI ID | 1 |
| `[passthrough]` | `read-only` | boolean | `false` |
| `[web]` | `enabled` | boolean | `true` |
| `[web]` | `usb` | boolean | `true` |
| `[web]` | `hostname` | letters, digits, `-`, up to 32 | `"spork"` |
| `[web]` | `usb-address` | IPv4 address | `"10.83.0.1"` |
| `[web]` | `password` | string up to 64 | empty |
| `[web]` | `wifi-address`, `wifi-netmask`, `wifi-gateway` | IPv4 addresses, all three or none | DHCP |
| `[web]` | `update-check` | boolean; [the page asks on first use](../../requirements/web-interface.md#web-172i) | unset |
| `[web]` | `update-feed` | URL of the release list, up to 64 | `"https://updates.netzhansa.com/scsi-spork/releases.json"` |
| `[web]` | `update-id` | 16 hex digits, set by the opt-in; not exported or imported | unset |
| `[web]` | `allow-unsigned-firmware` | boolean; not settable over WiFi | `false` |
| `[web]` | `help-url` | URL of the support service, up to 64; empty hides [Get help](web-interface.md#log) | `"https://scsi-spork.classic-computing.de/"` |
| `[wifi]` | `ssid`, `password`, `security`, `mac-address` | as on the card | none |
| `[board]` | `reset-sensing` | `"shared"`, `"gpio17"`, `"off"` | `"shared"` |
| `[board]` | `export-on-change` | boolean | `true` |
| `[time]` | `timezone` | POSIX TZ string up to 64, like `"CET-1CEST,M3.5.0,M10.5.0/3"`, not an IANA name; Board settings offer the browser's zone | `"UTC0"` |
| `[time]` | `from-browser` | boolean | `true` |
| `[time]` | `ntp-servers` | array of up to 4 host names or IPv4 addresses, like `["ntp.example.org"]`; empty uses the servers DHCP names, then `pool.ntp.org` | `[]` |
| `[log]` | `time-of-day` | boolean | `false` |
| `[log]` | `file-size` | size from `"64K"` to `"1024M"`: `log.txt` starts anew before it passes it | `"16M"` |
| `[log]` | `keep` | 1 to 20: older logs kept as `lastlog.txt`, `lastlog2.txt`, … | `3` |
| `[initiator]` | `auto-image` | boolean: in initiator mode, image every device found; `false` waits for a copy started in the web page | not set: `true` with a card in compatible mode, `false` in native mode |

## Value types

- Booleans are `true` and `false`; integers are decimal or `0x`, `0o`,
  `0b`.
- Names (device types, presets, quirks, security modes) match without
  case; preset and security names also without `-` (`"MacPlus"` and
  `"mac-plus"`).
- Durations: an integer in the key's unit, or a string with `us`, `ms` or
  `s` that is a whole number of that unit (`"400us"`, `"1ms"`, `"2s"`);
  `"auto"` for the automatic value.
- Sizes: an integer in bytes, or a string with `K`, `M` or `G` (powers of
  1024): `"650M"`.
- `max-sync-speed`: MB/s, or `"async"`, `"fast-5"`, `"fast-10"`,
  `"fast-20"`.
- Device types: `"fixed"`, `"removable"`, `"cdrom"`, `"floppy"`, `"mo"`,
  `"tape"`, `"network"`, `"zip100"`, `"amiga-network"`, `"printer"`.
- An empty string leaves a key unset.
- `[system] scan = false` turns off image discovery by file name;
  `[device.<id>] image = "path"` is [a one-image `images` list](../../requirements/configuration-files.md#scf-13).

## Quirks

`quirks` is an array of profile and quirk names; [`-name` removes one](../../requirements/configuration-files.md#scf-21).
[The card mode gives the starting set](../../requirements/configuration-files.md#scf-54): in compatible
mode the quirks of [`original-defaults`](../../requirements/quirks.md#qrk-1a), in native
mode none; in both modes [the quirks on by default](../../requirements/quirks.md#qrk-1b), so far
[`wdtr-keeps-sync`](../../requirements/quirks.md#qrk-204), which `quirks = ["-wdtr-keeps-sync"]`
removes. `[system] quirks` adds to and removes from it for every
device; without it the system preset decides the quirk mode, and without
a preset it is [`apple` in compatible mode](../../requirements/configuration-files.md#scf-24). `quirks` in
`[defaults]` and `[device.<id>]` [add to and remove from that set](../../requirements/configuration-files.md#scf-22). `enable-unit-attention = false` adds `no-unit-attention` and
`true` removes it; `enable-sel-latch = true` adds `late-selection`.

| Set | Quirks |
|---|---|
| `original-defaults` | `late-selection`, `scsi1-selection-delay`, `inquiry-scsi2-features`, `no-unit-attention`, `reset-ascq`, `lenient-mode-select`, `mode-saved-current`, `icd-prefix`, `omti-commands` |

| Profile | Quirks |
|---|---|
| `apple` | `apple-identity`, `apple-mode-page`, `apple-cd-audio`, `apple-image-check` |
| `omti` | `omti-status-id`, `omti-link`, `omti-sense`, `omti-commands` |
| `xebec` | `xebec-selection`, `xebec-status`, `xebec-sense`, `xebec-no-atn` |
| `vms` | `inquiry-254` |
| `x68000` | `x68000-tur` |
| `ewsd` | `ewsd-status-delay`, `ewsd-unit-attention`, `sense-22` |
| `pc-9801-55` | `pc98-mode-pages`, `pc98-block-count`, `pc98-format-page` |
| `as400` | `as400` |

`xebec-selection`, `ewsd-status-delay`, `late-selection` and
`scsi1-selection-delay` act on the bus and are accepted only in
`[system]`. One `quirks` array holds one status format
(`omti-status-id`, `xebec-status`) and one sense format (`omti-sense`,
`xebec-sense`, `sense-22`); [a later one replaces an earlier one](../../requirements/configuration-files.md#scf-23)
with a log line. The disk, optical and tape units act on the profile that
stands for a device's set: the first of `as400`, `pc-9801-55`, `ewsd`,
`x68000`, `xebec`, `omti`, `apple` with a quirk in the set; the VMS quirk
applies per ID.

## SASI controllers

`device` in `[device.<id>]` names a [SASI controller personality](../../requirements/sasi-acsi.md#sas-8)
for that ID: `"sasi"` (generic SASI), `"xebec-s1410"`, `"xebec-s1420"`,
`"omti-5000"`, `"dtc-510"`, `"sa1400"`, `"wd1002-shd"` or `"acb-4000"`.
The ID becomes a fixed disk in SASI target mode with
[the controller's command set, status byte and sense layout](../../requirements/sasi-acsi.md#sas-2).
[A geometry the host sets](../../requirements/sasi-acsi.md#sas-3) with the controller's parameter
command limits the capacity; [the file `<image>.geometry.txt`](../../requirements/sasi-acsi.md#sas-3a)
keeps it with the image across restarts. For the
Xebec selection timing add `quirks = ["xebec-selection"]` to `[system]`.

```toml
[device.0]
device = "xebec-s1410"
image = "xt-10mb.img"
```

### Philips P2000C

The P2000C was built for the Xebec S1410 controller. It expects 256-byte
blocks and addresses its second drive as LUN 1 of ID 0, which
`map-luns-to-ids` serves from ID 1. Its SASI interface has no parity, and
it holds the S1410's spare pin 32, ATN on SCSI, asserted, so it needs the
parity check off and [the Xebec profile](../../requirements/quirks.md#qrk-103),
which ignores ATN. Without the profile the board takes every command
byte for a message and the connection stalls; with the parity check on
the log shows `Parity error at ID 0 …`. Either way the machine keeps
asking for a system disk. In a `spork.toml`:

```toml
[system]
quirks = ["xebec"]
enable-parity = false
map-luns-to-ids = true
enable-sel-latch = true
enable-scsi2 = false
enable-unit-attention = false
max-sync-speed = 0

[device.0]
image = "HD0.img"
block-size = 256

[device.1]
image = "HD1.img"
block-size = 256
```

## Messages

Each syntax error is logged with line and column, and its statement is
skipped; unknown tables, keys and names are logged with the closest known
name; a repeated key is logged and its first value is used. The rest of
[the file applies](../../requirements/configuration-files.md#scf-10). For a converted `bluescsi.ini` the messages
name the original line.

## Mapping from bluescsi.ini

`[SCSI]` global keys go to the table below, device keys in `[SCSI]` to
`[defaults]`, [`[SCSIn]` to `[device.<n>]`](../../requirements/configuration-files.md#scf-30). `MaxSyncSpeed` in
`[SCSI]` sets both `[system]` and `[defaults]`. A value the
[`bluescsi.ini` rules](../../requirements/configuration-files.md) reject
[is left out](../../requirements/configuration-files.md#scf-31), so the default stays as with `bluescsi.ini`.
The test `scf_30_the_mapping_table_lists_every_key` checks this table
against the converter. Keys outside the table, among them `EnableToolbox`
and `ToolBoxSharedDir`, are reported as unknown keys and not converted.

| bluescsi.ini | Table | Key | Value |
|---|---|---|---|
| `System` | `[system]` | `system` | preset name |
| `Quirks` | `[system]` | `quirks` | array of profile names |
| `SelectionDelay` | `[system]` | `selection-delay` | duration in ms; 255 becomes `"auto"` |
| `MaxSyncSpeed` | `[system]` | `max-sync-speed` | integer |
| `PhyMode` | `[system]` | `phy-mode` | integer |
| `InitPreDelay` | `[system]` | `init-pre-delay` | integer |
| `InitPostDelay` | `[system]` | `init-post-delay` | integer |
| `EnableUnitAttention` | `[system]` | `enable-unit-attention` | boolean |
| `EnableSCSI2` | `[system]` | `enable-scsi2` | boolean |
| `EnableSelLatch` | `[system]` | `enable-sel-latch` | boolean |
| `MapLunsToIDs` | `[system]` | `map-luns-to-ids` | boolean |
| `EnableParity` | `[system]` | `enable-parity` | boolean |
| `UseFATAllocSize` | `[system]` | `use-fat-alloc-size` | boolean |
| `EnableCDAudio` | `[system]` | `enable-cd-audio` | boolean |
| `MaxVolume` | `[system]` | `max-volume` | integer |
| `EnableUSBMassStorage` | `[system]` | `enable-usb-mass-storage` | boolean |
| `USBMassStorageWaitPeriod` | `[system]` | `usb-mass-storage-wait-period` | integer |
| `USBMassStoragePresentImages` | `[system]` | `usb-mass-storage-present-images` | boolean |
| `InvertStatusLED` | `[system]` | `invert-status-led` | boolean |
| `DisableStatusLED` | `[system]` | `disable-status-led` | boolean |
| `SpeedGrade` | `[system]` | `speed-grade` | string |
| `MaxBusWidth` | `[system]` | `max-bus-width` | integer |
| `PhaseChangeDelay` | `[system]` | `phase-change-delay` | duration in µs; 0 becomes `"auto"` |
| `DataPhaseDelay` | `[system]` | `data-phase-delay` | duration in µs; 0 becomes `"auto"` |
| `BusFreeDelay` | `[system]` | `bus-free-delay` | duration in µs; 0 becomes `"auto"` |
| `Dir`, `Dir1` … `Dir9` | `[system]` | `dirs` | array of paths |
| `Debug` | `[system]` | `debug` | boolean |
| `DebugLogMask` | `[system]` | `debug-ids` | array of IDs |
| `DebugIgnoreBusyFree` | `[system]` | `debug-ignore-busy-free` | boolean |
| `DisableROMDrive` | `[system]` | `disable-rom-drive` | boolean |
| `ROMDriveSCSIID` | `[system]` | `rom-drive-scsi-id` | integer |
| `SCAModelLEDEnable` | `[system]` | `sca-model-led-enable` | boolean |
| `DisableI2C` | `[system]` | `disable-i2c` | boolean |
| `WiFiSSID` | `[wifi]` | `ssid` | string |
| `WiFiPassword` | `[wifi]` | `password` | string |
| `WiFiSecurity` | `[wifi]` | `security` | mode name |
| `WiFiMACAddress` | `[wifi]` | `mac-address` | string |
| `InitiatorMode` | `[initiator]` | `mode` | boolean |
| `InitiatorID` | `[initiator]` | `id` | integer |
| `InitiatorMaxRetry` | `[initiator]` | `max-retry` | integer |
| `Density` | `[initiator]` | `density` | integer |
| `InitiatorUseRead10` | `[initiator]` | `use-read10` | boolean |
| `InitiatorIdentify` | `[initiator]` | `identify` | boolean |
| `InitiatorVHD` | `[initiator]` | `vhd` | boolean |
| `InitiatorImageHandling` | `[initiator]` | `image-handling` | `"skip"`, `"copy"`, `"overwrite"` |
| `InitiatorParity` | `[initiator]` | `parity` | boolean |
| `InitiatorBusWidth` | `[initiator]` | `bus-width` | integer |
| `InitiatorMSC` | `[initiator]` | `msc` | boolean |
| `InitiatorMSCInitDelay` | `[initiator]` | `msc-init-delay` | integer |
| `InitiatorMSCDisablePrefetch` | `[initiator]` | `msc-disable-prefetch` | boolean |
| `InitiatorMSCPrefetchSectors` | `[initiator]` | `msc-prefetch-sectors` | integer |
| `InitiatorMSCStatusInterval` | `[initiator]` | `msc-status-interval` | integer |
| `InitiatorMSCReadOnly` | `[initiator]` | `msc-read-only` | boolean |
| `Type` | `[defaults / device.<n>]` | `type` | device type name |
| `TypeModifier` | `[defaults / device.<n>]` | `type-modifier` | integer |
| `Device` | `[defaults / device.<n>]` | `device` | preset name |
| `Vendor` | `[defaults / device.<n>]` | `vendor` | string |
| `Product` | `[defaults / device.<n>]` | `product` | string |
| `Version` | `[defaults / device.<n>]` | `version` | string |
| `Serial` | `[defaults / device.<n>]` | `serial` | string |
| `RightAlignStrings` | `[defaults / device.<n>]` | `right-align-strings` | boolean |
| `NameFromImage` | `[defaults / device.<n>]` | `name-from-image` | boolean |
| `BlockSize` | `[defaults / device.<n>]` | `block-size` | integer |
| `SectorsPerTrack` | `[defaults / device.<n>]` | `sectors-per-track` | integer |
| `HeadsPerCylinder` | `[defaults / device.<n>]` | `heads-per-cylinder` | integer |
| `PrefetchBytes` | `[defaults / device.<n>]` | `prefetch` | integer |
| `ImgDir` | `[defaults / device.<n>]` | `image-dir` | string |
| `IMG0` … `IMG9` | `[defaults / device.<n>]` | `images` | array of paths |
| `EjectButton` | `[defaults / device.<n>]` | `eject-buttons` | array of button numbers |
| `EjectBlinkTimes` | `[defaults / device.<n>]` | `eject-blink-times` | integer |
| `EjectBlinkPeriod` | `[defaults / device.<n>]` | `eject-blink-period` | integer |
| `CDAVolume` | `[defaults / device.<n>]` | `cda-volume` | integer |
| `ReinsertCDOnInquiry` | `[defaults / device.<n>]` | `reinsert-cd-on-inquiry` | boolean |
| `ReinsertAfterEject` | `[defaults / device.<n>]` | `reinsert-after-eject` | boolean |
| `StartEjected` | `[defaults / device.<n>]` | `start-ejected` | boolean |
| `DisableMacSanityCheck` | `[defaults / device.<n>]` | `disable-mac-sanity-check` | boolean |
| `SectorSDBegin` | `[defaults / device.<n>]` | `sector-sd-begin` | integer |
| `SectorSDEnd` | `[defaults / device.<n>]` | `sector-sd-end` | integer |
| `VendorExtensions` | `[defaults / device.<n>]` | `vendor-extensions` | array of extension names and bit numbers |
| `TapeCapacityMB` | `[defaults / device.<n>]` | `tape-capacity` | size, `"<n>M"` |
| `TapeEarlyWarningKB` | `[defaults / device.<n>]` | `tape-early-warning` | size, `"<n>K"` |
| `TapeCreateVolumes` | `[defaults / device.<n>]` | `tape-create-volumes` | boolean |
| `MaxSyncSpeed` | `[defaults / device.<n>]` | `max-sync-speed` | integer |
| `TapeDensity` | `[defaults / device.<n>]` | `tape-density` | integer |
| `InitiatorStartSector` | `[defaults / device.<n>]` | `initiator-start-sector` | integer |
