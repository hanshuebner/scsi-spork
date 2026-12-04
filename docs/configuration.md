# Configuration

The firmware reads `spork.toml` from the SD root (SCF-1, TOML v1.0 without
date and time values). Without it, it reads `bluescsi.ini` and converts it
in RAM; without either, it uses the built-in defaults (SCF-2). It never
writes `bluescsi.ini` (SCF-3). The keys mean what their `bluescsi.ini`
equivalents in `requirements/configuration-files.md` mean; this page
lists the `spork.toml` names, value types and the mapping (SCF-30).

## Tables

| Table | Content |
|---|---|
| `[system]` | System preset, quirks, bus settings, delays, logging, LED, USB, image directories |
| `[defaults]` | Device keys for every ID |
| `[device.<id>]` | One SCSI ID, decimal 0–15; `[device.<id>.lun.0]` is the same table |
| `[wifi]` | Network, passphrase, security, MAC address; used while the board configuration has no WiFi network (BCF-32) |
| `[initiator]` | Initiator mode |
| `[timing]` | Custom speed grade: the `[settings]` keys of `bluescsi_timings.ini`, its other sections as `[timing.pll]`, `[timing.scsi]`, `[timing.scsi-20]`, `[timing.scsi-10]`, `[timing.scsi-5]`, `[timing.sdio]`, `[timing.audio]`; names in kebab case |

`[web]`, `[ramdisk]`, `[passthrough]` and `[board]` are board
configuration: they are stored in the board's flash, not on the card
(`requirements/board-configuration.md`), and are edited in the web
interface, with the console's `:set` command or through
`spork-board-import.toml` on the card (BCF-63). On the card they are
reported and ignored (BCF-30). The board also holds defaults for
`[system]` keys that describe the board (`invert-status-led`,
`disable-status-led`, `sca-model-led-enable`, `debug`, `speed-grade`,
`disable-i2c`, `enable-front-panel`, `enable-usb-mass-storage`); the card's
value wins when it sets one (BCF-31).

The board configuration keeps `[wifi] password` and `[web] password` as
plain text in flash; anyone holding the board can read them with a debug
probe or `picotool` (OQ-BCF-3). Exports leave them out unless asked for
(`:export secrets`, BCF-62).

Console line commands (`:` on the USB console, BCF-80 to BCF-83):
`:board` shows every board key with its value and source, `:set
ramdisk.id 3` and `:unset ramdisk.id` change one key, `:export`,
`:export secrets` and `:import` exchange `spork-board.toml` with the
card, `:reset-board` returns to factory defaults after `y`,
`:wifi-from-card` stores the card's WiFi keys on the board, `:help` lists
them. A change is saved to flash once the SCSI bus has been free for 1 s.

Settings apply in the order of CFG-010: built-in defaults, the preset of
`[system] system`, the other `[system]` keys, `[defaults]`, the device
preset (`device` in `[device.<id>]`, else in `[defaults]`), then
`[device.<id>]` (SCF-14).

## Keys without a bluescsi.ini equivalent

| Table | Key | Value |
|---|---|---|
| `[system]` | `card-mode` | `"compatible"` (default) or `"native"` (SCF-51); native mode starts without the quirks of `original-defaults` |
| `[system]` | `scan` | boolean, default `true`: find images by file name (SCF-13) |
| `[system]` | `enable-front-panel` | boolean: drive the front panel (CFG-022) |
| `[defaults / device.<n>]` | `image` | path, or `"RAW:<first>:<last>"`: a one-image `images` list |
| `[timing]` | `extends-speed-grade`, `boot-with-sync-value`, `boot-with-offset-value`, `clk-hz`, `disable` | the `[settings]` keys of `bluescsi_timings.ini` |

## Board keys

The board configuration (`spork-board.toml` syntax, BCF-21) has these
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
| `[wifi]` | `ssid`, `password`, `security`, `mac-address` | as on the card | none |
| `[board]` | `reset-sensing` | `"shared"`, `"gpio17"`, `"off"` | `"shared"` |
| `[board]` | `export-on-change` | boolean | `true` |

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
  `[device.<id>] image = "path"` is a one-image `images` list (SCF-13).

## Quirks

`quirks` is an array of profile and quirk names; `-name` removes one
(SCF-21). The card mode gives the starting set (SCF-54): in compatible
mode the quirks of `original-defaults` (`quirks.md`, QRK-1a), in native
mode none. `[system] quirks` adds to and removes from it for every
device; without it the system preset decides the quirk mode, and without
a preset it is `apple` in compatible mode (SCF-24). `quirks` in
`[defaults]` and `[device.<id>]` add to and remove from that set
(SCF-22). `enable-unit-attention = false` adds `no-unit-attention` and
`true` removes it; `enable-sel-latch = true` adds `late-selection`.

| Set | Quirks |
|---|---|
| `original-defaults` | `late-selection`, `scsi1-selection-delay`, `inquiry-scsi2-features`, `no-unit-attention`, `reset-ascq`, `lenient-mode-select`, `mode-saved-current`, `icd-prefix`, `omti-commands` |

| Profile | Quirks |
|---|---|
| `apple` | `apple-identity`, `apple-mode-page`, `apple-cd-audio`, `apple-image-check` |
| `omti` | `omti-status-id`, `omti-link`, `omti-sense`, `omti-commands` |
| `xebec` | `xebec-selection`, `xebec-status`, `xebec-sense` |
| `vms` | `inquiry-254` |
| `x68000` | `x68000-tur` |
| `ewsd` | `ewsd-status-delay`, `ewsd-unit-attention`, `sense-22` |
| `pc-9801-55` | `pc98-mode-pages`, `pc98-block-count`, `pc98-format-page` |
| `as400` | `as400` |

`xebec-selection`, `ewsd-status-delay`, `late-selection` and
`scsi1-selection-delay` act on the bus and are accepted only in
`[system]`. One `quirks` array holds one status format
(`omti-status-id`, `xebec-status`) and one sense format (`omti-sense`,
`xebec-sense`, `sense-22`); a later one replaces an earlier one with a log
line (SCF-23). The disk, optical and tape units act on the profile that
stands for a device's set: the first of `as400`, `pc-9801-55`, `ewsd`,
`x68000`, `xebec`, `omti`, `apple` with a quirk in the set; the VMS quirk
applies per ID.

## Messages

Each syntax error is logged with line and column, and its statement is
skipped; unknown tables, keys and names are logged with the closest known
name; a repeated key is logged and its first value is used. The rest of
the file applies (SCF-10). For a converted `bluescsi.ini` the messages
name the original line.

## Mapping from bluescsi.ini

`[SCSI]` global keys go to the table below, device keys in `[SCSI]` to
`[defaults]`, `[SCSIn]` to `[device.<n>]` (SCF-30). `MaxSyncSpeed` in
`[SCSI]` sets both `[system]` and `[defaults]`. A value the CFG- rules
reject is left out, so the default stays as with `bluescsi.ini` (SCF-31).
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
