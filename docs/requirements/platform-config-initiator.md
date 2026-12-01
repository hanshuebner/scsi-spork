# Platform, configuration and initiator mode

Prefixes: **CFG-** configuration, **PLT-** platform, **PNL-** front panel
(part of the platform), **INI-** initiator mode.

This document specifies configuration, platform support, the front panel
and initiator mode of the firmware. The front panel (§2.17), tape imaging
and DAT audio imaging (§3.7) are candidate features: they are specified so
they can be implemented, and the other requirements do not depend on them.

"Shall" marks a requirement. "Informative" marks background the implementer
needs, but which is not itself a requirement. Questions that remain open are
collected in `open-questions.md` and referenced as "open question
OQ-PLT-n".

Related documents: SCSI target protocol (TGT-), block and optical devices
including the ROM drive and CD audio playback (DSK-, CDR-), tape, printer,
network and Toolbox (TAP-, PRN-, NET-, TBX-).

## Terms

- **v2 board**: BlueSCSI v2 carrier PCB with a Raspberry Pi Pico-family module
  plugged in. The module can be a Pico (RP2040), Pico W (RP2040 + CYW43
  Wi-Fi), Pico 2 (RP2350A) or Pico 2 W (RP2350A + CYW43). Covers desktop,
  internal 50-pin, DB25 and other v2 form factors.
- **Pre-09a board**: a v2 board revision older than 2023_09a.
- **Ultra**: BlueSCSI Ultra narrow (RP2350B, 50-pin SCSI).
- **Ultra Wide**: BlueSCSI Ultra Wide (RP2350B, 68-pin, 16-bit bus). The SCA
  variant is an Ultra Wide with an 80-pin SCA connector.
- **N**: number of SCSI IDs: 8 on narrow builds, 16 on Ultra Wide.
- **ID character**: a single character encoding a SCSI ID: `0`–`9` for IDs
  0–9, `A`–`F` (either case) for IDs 10–15.
- **SD root**: the root directory of the first FAT12/16/32 or exFAT volume
  on the SD card.

---

# 1. Configuration (CFG-)

## 1.1 Configuration file format and loading

Informative: the firmware's own configuration file is `spork.toml`
(new-capabilities SCF-). This chapter specifies `bluescsi.ini`, which the
firmware reads only when `spork.toml` is absent (SCF-2) and never writes
(SCF-3). The keys, presets and processing rules here are also the meaning of
their `spork.toml` equivalents (SCF-30).

- **CFG-001** The firmware shall read its configuration from `bluescsi.ini`
  in the SD root when `spork.toml` is absent (SCF-2).
- **CFG-002** If neither `spork.toml` nor `bluescsi.ini` is present, the
  firmware shall log
  `bluescsi.ini not found, using defaults` and use built-in defaults. If
  `bluescsi.ini.txt` or `bluescsi.ini.rtf` exists instead, it shall log a
  warning that the config file has the wrong extension. In both cases it
  shall still use the defaults.
- **CFG-003** File syntax:
  - Sections are `[Name]`.
  - Entries are `Key=Value`, or `Key:Value` as the alternative separator.
  - Section and key names are case-insensitive.
  - Leading and trailing whitespace around keys and values is ignored.
  - `;` and `#` start a comment, either on a whole line or after a value,
    unless they are inside double quotes.
  - A value in double quotes has the quotes removed.
  - Lines may end in LF or CRLF.
  - Lines up to 512 characters shall be supported.
- **CFG-004** Integer values shall be decimal. A value whose second
  character is `x` or `X` (for example `0x1F`) shall be read as
  hexadecimal. A missing or empty key shall give the default.
- **CFG-005** Boolean values shall be true if the first character is `1`,
  `y`, `Y`, `t` or `T`. They shall be false if it is `0`, `n`, `N`, `f` or
  `F`. Anything else shall give the default.
- **CFG-006** The firmware should cache a configuration file of up to
  4096 bytes in RAM. It shall read the file again after every SD card
  (re)mount, so edits made while the card was out take effect on the next
  mount.
- **CFG-007** Configuration shall be read again in full whenever the SD
  card is remounted (hot-plug, PLT-SD) and after leaving USB mass-storage
  mode (PLT-USB). Changes made over USB take effect without a power cycle.
- **CFG-008** After applying configuration, the firmware shall log every
  system and per-device setting whose value differs from its post-preset
  default. The format is `-- Key = Value`, under a `[SCSIn]` header for
  per-device settings. `WiFiPassword` is logged only as `[set]`.

## 1.2 Processing order and precedence

- **CFG-010** Settings shall be applied in this order. A later step
  overrides an earlier one.
  1. Built-in defaults (§1.3, §1.4).
  2. The system preset named by `[SCSI] System` (§1.5).
  3. Global keys in `[SCSI]`. These include the device defaults that apply
     to every ID.
  4. For each SCSI ID n, a copy of the device defaults from step 3.
  5. The device preset named by `[SCSIn] Device` (§1.6). If none is named,
     the default drive identity for the device type (§1.7), which depends
     on the quirks setting.
  6. Keys in `[SCSIn]`.
  7. Values encoded in the image file name. These are the block size (§1.8)
     and, where no `Type` key is present, the device type.
  8. Values taken from the image file itself. These are VHD geometry and
     serial number (DSK-) and CUE sheets (CDR-).
- **CFG-011** The device type shall come from the image file name prefix
  (§1.8). If `[SCSIn] Type` is set, it shall override the prefix.
- **CFG-012** The block size shall be resolved in this order: the number
  after the first `_` in the image file name (§1.8); else `[SCSIn]
  BlockSize`; else `[SCSI] BlockSize`; else 2048 for optical devices and
  512 for everything else.
- **CFG-013** If `[SCSI] Vendor`, `Product` or `Version` is set, it shall
  replace the type-specific default identity string for every device
  except network devices. Network devices always use their own defaults
  unless `[SCSIn]` sets the string.
- **CFG-014** On Ultra and Ultra Wide, the hardware switches (§1.12) shall
  be ORed with the ini settings. `Debug`, `InitiatorMode` and
  `InitiatorMSC` are on if either the ini file or the switch turns them on.
  A switch cannot turn off something the ini file turned on.

## 1.3 Global keys, section `[SCSI]`

- **CFG-020** The firmware shall support the following global keys with the
  defaults and meaning given.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `System` | string | empty | System preset (§1.5). Unknown name: log `Unknown System preset name <x>, using default settings`. |
| `Quirks` | int | 1 (Apple) | Host quirks profile (§1.13). The Apple default serves classic Macintosh hosts, the largest user group (CFG-130). |
| `SelectionDelay` | int ms | 255 | Delay after selection before responding. 255 = automatic: 1 ms when the host has not shown SCSI-2 behavior, otherwise 0. 0 = none. Any other value = that many ms. The XEBEC quirk always uses 1 ms. |
| `MaxSyncSpeed` | int MB/s | 20 | Highest synchronous rate offered. <5: asynchronous only; <10: Fast-5 cap; <20: Fast-10 cap; ≥20: Fast-20. |
| `PhyMode` | int | 0 | Accepted and logged so existing configuration files load without error. Has no effect. |
| `InitPreDelay` | int ms | 0 | Delay after SD mount and reclock, before SCSI initialization. |
| `InitPostDelay` | int ms | 0 | Delay after SCSI initialization. |
| `EnableUnitAttention` | bool | No | Report UNIT ATTENTION after reset and medium change (TGT-). |
| `EnableSCSI2` | bool | Yes | Enable SCSI-2 features: sync/wide negotiation and SCSI-2 INQUIRY (TGT-). |
| `EnableSelLatch` | bool | No | Latch a selection seen during a busy period (Mac Plus style hosts). |
| `MapLunsToIDs` | bool | No | Map LUN n of the selected ID to SCSI ID n (Atari Mega STE style). |
| `EnableParity` | bool | Yes | Check parity on data received from the host. |
| `UseFATAllocSize` | bool | No | Report capacity from the contiguous FAT allocation instead of the file length. Compatibility with images made by very old firmware. |
| `EnableCDAudio` | bool | RP2040: No, except Yes on S/PDIF builds; RP2350: Yes | Enable CD audio playback output. |
| `MaxVolume` | int 0–100 | 100 | Master audio volume in percent. Applied on top of the per-device CD volume. |
| `EnableUSBMassStorage` | bool | Yes | Allow USB card-reader mode at boot (PLT-USB). |
| `USBMassStorageWaitPeriod` | int ms | 1000 | How long to wait for USB enumeration before giving up on card-reader mode. |
| `USBMassStoragePresentImages` | bool | No | In card-reader mode, present the configured images as USB LUNs instead of the raw SD card. |
| `InvertStatusLED` | bool | No | Invert the status LED polarity. |
| `DisableStatusLED` | bool | No | Turn the status LED off permanently. Logs `-- DisableStatusLED = Yes`. |
| `SpeedGrade` | string | `Default` | MCU clock profile (PLT-041). |
| `MaxBusWidth` | int | Ultra Wide: 1; others: 0 | 0 = 8-bit; 1 = 16-bit. Values above what the board supports are clamped with a log line. |
| `PhaseChangeDelay` | int µs | 0 | Extra delay on every bus phase change. 0 = automatic: 100 µs when the host has not shown SCSI-2 behavior. |
| `DataPhaseDelay` | int µs | 0 | Delay before entering DATA IN or DATA OUT. 0 = automatic: 400 µs when the host has not shown SCSI-2 behavior. |
| `BusFreeDelay` | int µs | 0 | Delay when going to BUS FREE. 0 = automatic: 2 µs when the host has not shown SCSI-2 behavior. |
| `Dir` | path | `/` | Main directory to scan for image files. |
| `Dir1` … `Dir9` | path | none | Extra directories to scan after `Dir`. |
| `Debug` | bool | No | Enable debug logging (PLT-LOG). Forced off by the `MacPlus` preset. |
| `DebugLogMask` | int bitmask | all IDs | With debug on, only log debug messages for selected targets whose bit is set. Masked to N bits. |
| `DebugIgnoreBusyFree` | bool | No | With debug on, suppress BUS_FREE/BUS_BUSY trace lines. |
| `DisableROMDrive` | bool | No | Do not activate a programmed ROM drive (DSK-). |
| `ROMDriveSCSIID` | int 0 to N−1 | from ROM header | Override the ROM drive SCSI ID. A value outside the board's ID range is logged and ignored. |
| `EnableToolbox` | bool | Yes (No under the `AS400` preset) | Enable the BlueSCSI Toolbox vendor commands (TBX-). |
| `ToolBoxSharedDir` | path | `/shared` | Toolbox shared-file directory (TBX-). |
| `WiFiSSID` | string ≤ 32 | empty | Wi-Fi network (NET-). Logged. |
| `WiFiPassword` | string ≤ 64 | empty | Wi-Fi passphrase of 8–63 characters, or a 64-hex-digit PSK (NET-). Logged as `[set]`. |
| `WiFiSecurity` | `WPA2`, `WPA2AES`, `WPA3`, `WPA3WPA2` | `WPA2` | Wi-Fi security mode (NET-). Unknown values log a message and use WPA2. |
| `WiFiMACAddress` | `xx:xx:xx:xx:xx:xx` | chip default | MAC address override (NET-). A malformed value logs `Invalid WiFiMACAddress format` and is ignored. |
| `SCAModelLEDEnable` | bool | No | Ultra Wide SCA model only: drive the activity LED through the SCA connector's LED line (§1.12). |
| `DisableI2C` | bool | No | v2 boards from 2023_09a on: turn off the I2C bus on GPIO16/17 and use those pins as two plain buttons (PLT-BTN). Ignored when initiator mode is active. |
| `InitiatorMode` | bool | No | Start in initiator mode (§3). |
| `InitiatorID` | int 0 to N−1 | 7 | Own SCSI ID in initiator mode. |
| `InitiatorMaxRetry` | int | 5 | Read retries per failed block before skipping a sector. |
| `InitiatorUseRead10` | bool | auto-detect | Force READ(10) on (Yes) or off (No). Leaving the key out means auto-detect. |
| `InitiatorIdentify` | bool | Yes | Select with ATN and send IDENTIFY. |
| `InitiatorVHD` | bool | No | Write fixed-VHD images (§3.5). |
| `InitiatorImageHandling` | int 0–2 | 1 | What to do when the output file exists: 0 skip, 1 new numbered copy, 2 overwrite. |
| `InitiatorParity` | bool | Yes | Check parity on data from the target (INI-015). |
| `InitiatorBusWidth` | int 0–1 | Ultra Wide: 1 | Requested bus width in initiator mode. Setting the key explicitly makes it mandatory (INI-034). |
| `InitiatorMSC` | bool | No | Expose the targets on the bus as USB mass storage (§3.6). |
| `InitiatorMSCInitDelay` | int ms | 300 | Delay before entering USB MSC initiator mode. |
| `InitiatorMSCDisablePrefetch` | bool | No | Turn off read-ahead in MSC initiator mode. |
| `InitiatorMSCPrefetchSectors` | int | 32 | Read-ahead depth in sectors. Bounded by the 64 KiB buffer. |
| `InitiatorMSCStatusInterval` | int ms | 5000 | Throughput log interval in MSC initiator mode. 0 = off. |
| `InitiatorMSCReadOnly` | bool | No | Refuse host writes in MSC initiator mode. |

- **CFG-021** All device keys of §1.4 shall also be accepted in `[SCSI]`.
  There they set the default for every ID.
- **CFG-022** Builds with front panel support add `EnableFrontPanel` (bool;
  default Yes on Ultra and Ultra Wide, No on v2 boards) (PNL-003). Initiator
  mode adds `AudioMode`, `AudioFrameSize` and `InitiatorMaxNullFrames`
  (INI-091) and `Density` (INI-090).

## 1.4 Per-device keys, section `[SCSIn]`

n is the SCSI ID in decimal, `0`–`7`, or `0`–`15` on Ultra Wide.

- **CFG-030** The firmware shall support the following per-device keys.
  Each one may also appear in `[SCSI]` (CFG-021).

| Key | Type | Default | Meaning |
|---|---|---|---|
| `Type` | int | from file name | Device type: 0 fixed disk, 1 removable disk, 2 optical, 3 floppy 1.44 MB, 4 magneto-optical, 5 tape, 6 network (DaynaPORT), 7 Iomega ZIP 100, 8 Amiga Wi-Fi network, 9 printer. |
| `TypeModifier` | int | 0 | Byte 1 of the INQUIRY data (DSK-). |
| `Device` | string | empty | Device preset (§1.6). |
| `Vendor` | string ≤ 8 | per type (§1.7) | INQUIRY vendor. |
| `Product` | string ≤ 16 | per type | INQUIRY product. |
| `Version` | string ≤ 4 | per type | INQUIRY revision. |
| `Serial` | string ≤ 16 | SD card serial | Unit serial number. |
| `RightAlignStrings` | bool | No | Right-align Vendor, Product and Version in their fields. |
| `NameFromImage` | bool | No | Take Vendor from the first 8 characters of the image base name and Product from the next 8. |
| `BlockSize` | int | 512 (2048 optical) | Logical block size. The supported range is open question OQ-DSK-1 in `open-questions.md`. |
| `SectorsPerTrack` | int | auto | Geometry reported in MODE SENSE (DSK-). |
| `HeadsPerCylinder` | int | auto | Geometry reported in MODE SENSE. |
| `PrefetchBytes` | int | 8192 | Read prefetch buffer size. 0 = off; logs `---- Read prefetch disabled`. |
| `ImgDir` | path | none | Image directory for this ID (§1.8.4). |
| `IMG0` … `IMG9` | path | none | Ordered list of images for this ID (§1.8.5). |
| `EjectButton` | int bitmask | 0 | Physical button(s) that eject this device: 1 = button 1, 2 = button 2, 3 = either (PLT-BTN). |
| `EjectBlinkTimes` | int | 20 | Number of LED blinks shown on eject. |
| `EjectBlinkPeriod` | int ms | 50 | LED blink period on eject. |
| `CDAVolume` | int 0–255 | 63 (0x3F) | Initial CD audio volume, both channels. |
| `ReinsertCDOnInquiry` | bool | Yes | Close an ejected tray when the host sends INQUIRY (CDR-, DSK-). |
| `ReinsertAfterEject` | bool | Yes | Reinsert media automatically after eject. |
| `StartEjected` | bool | No | Optical devices start with the tray open. |
| `DisableMacSanityCheck` | bool | No | Skip the Apple-image sanity warnings (§1.13). |
| `SectorSDBegin` | int | 0 | Raw SD start sector for the device preset raw mapping (§1.6). |
| `SectorSDEnd` | int | 0 | Raw SD end sector for the same mapping. |
| `VendorExtensions` | int bitmask | 0 | Bit 0: Plextor 0xD8 CD-DA read command (CDR-). |
| `TapeCapacityMB` | int | 0 | Tape capacity limit in MB. 0 = unlimited (TAP-). |
| `TapeEarlyWarningKB` | int | 1 MiB or 1 % of the capacity, at most half of it | Early-warning zone before the capacity limit, in KiB, at most the capacity (TAP-8, TAP-96). |
| `TapeCreateVolumes` | bool | Yes | Unloading a full last tape volume creates and loads the next one (TAP-98). |
| `MaxSyncSpeed` | int MB/s | system `MaxSyncSpeed` | The highest synchronous rate this ID offers, with the system key's steps. Below 5 the ID answers SDTR with offset 0 (asynchronous). For hosts whose synchronous transfers fail with one device: VMS 7.3 through an InfoServer 1000 negotiates SDTR (200 ns, offset 15) with tapes only and its synchronous DATA IN to them stalls. |
| `TapeDensity` | int | 0x13 | Density code reported until the host selects one (TAP-). |
| `InitiatorStartSector` | int (decimal) | 0 | Initiator mode only: start imaging ID n at this LBA (INI-055). |

- **CFG-031** Before use, Vendor, Product and Version shall each be
  converted to their fixed field width:
  - Bytes outside 0x20–0x7E are replaced by space.
  - Fields are left-aligned and space-padded, or right-aligned when
    `RightAlignStrings` is set.
  - Serial is always right-aligned and space-padded, with leading and
    trailing spaces trimmed first.
- **CFG-032** If no serial number is configured, the serial shall be the
  SD card's 32-bit product serial number from its CID register, as 8
  upper-case hex digits. A card whose CID can't be read gives
  `00000000`.

## 1.5 System presets (`[SCSI] System`)

- **CFG-040** Preset names shall be matched case-insensitively. Each preset
  changes defaults before ini keys are applied, as follows. Settings not
  listed keep the built-in default.

| Preset | Changes |
|---|---|
| (empty) | none |
| `Mac` | Quirks = Apple |
| `MacPlus` | Quirks = Apple; EnableSelLatch = Yes; EnableSCSI2 = No; SelectionDelay = 0. Debug is forced off, logging `Debug can not be enabled on the MacPlus preset.` |
| `MPC3000` | InitPreDelay = 700 |
| `MegaSTE` | Quirks = None; MapLunsToIDs = Yes; EnableParity = No |
| `X68000` or `X68000-SCSI` | SelectionDelay = 0; Quirks = X68000; EnableSCSI2 = No; MaxSyncSpeed = 5 |
| `X68000-SASI` | as X68000, plus EnableParity = No |
| `NeXT` | Quirks = None; SectorsPerTrack = 139; HeadsPerCylinder = 4 |
| `PC-9801-55` | Quirks = PC-9801-55; EnableSCSI2 = No; SectorsPerTrack = 25; HeadsPerCylinder = 8; default Vendor = `NECBLUE` (the host requires Vendor to start with `NEC`) |
| `Generic` | Quirks = None |
| `AS400` | Quirks = AS/400; EnableUnitAttention = Yes; EnableSCSI2 = Yes; EnableToolbox = No (IBM AS/400 hosts, TGT- Section 16) |

- **CFG-041** When a non-empty known preset is active, the firmware shall
  log `Using system preset "<name>"`.

## 1.6 Device presets (`[SCSIn] Device`)

- **CFG-045** Supported device presets:
  - Empty: no preset.
  - `ST32430N`: Vendor `SEAGATE`, Product `ST32430N`, Version = platform
    revision (PLT-001), Type fixed disk, SectorSDBegin 0, SectorSDEnd
    4397055 (2147 MB).
  - `TDC3820`: the Tandberg TDC 3820 tape personality (TAP-100).
  - `TZ30`, `TZK10`, `TLZ04`, `TZ85`, `TZ86`, `TZ87`: DEC tape drives,
    with identity, `TapeCapacityMB` and `TapeDensity` per TAP-97.

  An unknown name shall log
  `Unknown Device preset name <x>, using default settings`. When a preset
  is used for an image, the firmware shall log
  `---- Using device preset: <name>`.

## 1.7 Default drive identity

- **CFG-050** With no Vendor, Product or Version configured, the defaults
  shall depend on device type and quirks. Rev = the platform revision
  string (PLT-001). The board name in the Apple fixed-disk product depends
  on the board: `BlueSCSI Pico` on v2, `BlueSCSI Ultra` on Ultra and
  `BlueSCSI UltraW` on Ultra Wide.

| Type | Quirks ≠ Apple: Vendor / Product / Version / Serial | Quirks = Apple |
|---|---|---|
| Fixed | `BLUESCSI` / `HARDDRIVE` / Rev / – | `QUANTUM` / `BlueSCSI Pico` / Rev / `1.0` |
| Removable | `BLUESCSI` / `REMOVABLE` / Rev / – | `IOMEGA` / `BETA230` / Rev / `2.02` |
| Optical | `BLUESCSI` / `CDROM` / Rev / – | `BlueSCSI` / `CD-ROM CDU-55S` / `1.9a` / – |
| Floppy | `BLUESCSI` / `FLOPPY` / Rev / – | `IOMEGA` / `Io20S         *F` / `PP33` / – |
| MO | `BLUESCSI` / `MO_DRIVE` / Rev / – | `MOST` / `RMD-5200` / Rev / `1.0` |
| Network | `Dayna` / `SCSI/Link` / `2.0f` / – | same |
| Amiga Wi-Fi | `AmigaNET` / `SCSI/Link` / `1.0f` / – | same |
| Tape | `BLUESCSI` / `TAPE` / Rev / – | `BlueSCSI` / `APPLE_TAPE` / Rev / – |
| ZIP 100 | `IOMEGA` / `ZIP 100` / `D.13` / – | same |
| Printer | `APPLE` / `PERSONAL LASER` / `1.00` / – | same |

  "–" means no default; the SD serial is used (CFG-032).

## 1.8 Image discovery

### 1.8.1 Order of discovery

- **CFG-060** At every (re)initialization the firmware shall configure
  images in this order:
  1. For each ID 0 to N−1: image directories and image lists configured
     for that ID (§1.8.4, §1.8.5). Each opens that ID's first image.
  2. A scan of `[SCSI] Dir` (default `/`), then `Dir1` to `Dir9` in order,
     skipping missing keys. Each file found is treated as described in
     §1.8.2.
  3. ROM drive activation (DSK-). The ROM drive is skipped when its ID is
     already in use.
  4. If no device was configured and initiator mode is not requested: the
     RAW fallback (§1.10).
- **CFG-061** A directory that cannot be opened shall be logged
  (`Could not open directory: <dir>`) and skipped.
- **CFG-062** Within a directory, entries shall be processed in on-card
  directory order. Entries are not sorted.
- **CFG-063** An image whose ID is already taken shall be skipped with
  `-- Ignoring <path>, SCSI ID <n> is already in use!`. The first claim
  wins, in discovery order.
- **CFG-064** Full image paths, directory plus name, shall be supported up
  to 64 characters. The firmware should support longer names.

### 1.8.2 Image file names in scanned directories

- **CFG-070** In a scanned directory, these entries shall be considered:
  - regular files;
  - directories that contain a `.cue` file (multi-file CD, CDR-);
  - tape folders: names longer than 3 characters starting with `TP` plus
    an ID character, e.g. `TP0 - tape 01` (TAP-);
  - printer folders: names starting with `PR` plus an ID character (PRN-).

  Other directories shall be ignored.
- **CFG-071** Special names, checked first and case-insensitively:
  - `CLEAR_ROM`: erase the ROM drive header, then delete the file (DSK-).
  - Names starting with `create`: image creation command (§1.9).
  - `SCA_HD.hda` on the Ultra Wide SCA model: a fixed disk at the SCSI ID
    given by the SCA connector (§1.12), block size 512. It is processed in
    addition to the prefix rules.
- **CFG-072** A file shall be used as an image only if its name starts
  with one of these two-letter prefixes, case-insensitive:

| Prefix | Device type |
|---|---|
| `HD` | fixed disk |
| `CD` | optical |
| `FD` | floppy 1.44 MB |
| `MO` | magneto-optical |
| `RE` | removable disk |
| `TP` | tape |
| `ZP` | Iomega ZIP 100 |
| `PR` | printer |
| `NE` | network (DaynaPORT); network builds only |
| `AM` | Amiga Wi-Fi network; network builds only |

  On builds or boards without Wi-Fi hardware, `NE`/`AM` images shall be
  skipped with `-- Ignoring <path>, networking is not supported on this
  hardware`.
- **CFG-073** The character after the prefix shall be the SCSI ID
  character. On narrow builds only `0`–`7` are valid. On Ultra Wide
  `0`–`9` and `A`–`F` are valid. `HD10` is ID 1, LUN 0; ID 10 is written
  `HDA0` or `HDA`. A letter `A`–`F` counts as an ID character only when it
  is followed by a digit, a non-alphanumeric character or the end of the
  name, so `HDfoo.img` and `CDaudio.iso` carry no ID (DSK-14).
  - If the name has more than 2 characters but the third is not a valid ID
    character, the firmware shall assign IDs from a counter that starts at
    0 and goes up by one per such file (open question OQ-PLT-1). It then
    logs `Some images did not specify a SCSI ID. Last file will be used at
    ID <n>`.
  - If the name has exactly 2 characters, the ID shall be 1.
- **CFG-074** The fourth character, when it is a digit, is the LUN digit.
  Only LUN 0 is supported (TGT-2). A non-zero LUN digit shall be treated as
  LUN 0 and logged as `-- LUN <d> in <name> is not supported, using LUN 0`.
- **CFG-075** Block size: if the name contains `_`, the decimal number
  right after the first `_` shall be the block size, provided it lies in
  the supported block size range (open question OQ-DSK-1
  in `open-questions.md`). Example: `HD10_512.hda` gives ID 1, LUN 0, 512
  bytes. Otherwise CFG-012 applies.
- **CFG-076** Files with these extensions shall be ignored silently:
  `.rom_loaded`, `.cue`, `.txt`, `.rtf`, `.md`, `.nfo`, `.pdf`, `.doc`,
  `.ini`, `.mid`, `.midi`, `.aiff`, `.mp3`, `.m4a`, `.ori`. Files with
  these archive extensions shall be ignored and logged as
  `-- Ignoring compressed file <name>`: `.tar`, `.tgz`, `.gz`, `.bz2`,
  `.tbz2`, `.xz`, `.zst`, `.z`, `.zip`, `.zipx`, `.rar`, `.lzh`, `.lha`,
  `.lzo`, `.lz4`, `.arj`, `.dmg`, `.hqx`, `.cpt`, `.7z`, `.s7z`, `.wav`,
  `.mar`. Names that do not start with a letter or digit shall be ignored.
  The `.cue` rule does not apply when a directory is treated as a CD image
  set (CDR-).
- **CFG-077** A matching file with extension `.rom` shall be programmed
  into the ROM drive instead of being opened from the SD card. The ROM
  drive uses that file's ID, block size and type (DSK-).
- **CFG-078** A `.vhd` image shall be accepted only as a fixed disk with
  block size 512. Other cases shall be rejected with a log line (DSK-).
- **CFG-079** An empty (0-byte) image file shall be rejected with
  `---- Error: image file <name> is empty`. Tape, network and printer
  devices are exempt.
- **CFG-080** An image file with the FAT read-only attribute shall be
  opened read-only, logging `---- Image file is read-only, writes disabled`.
  Writes to it shall fail (DSK-).
- **CFG-081** For each opened image, the firmware shall log:
  - `== Opening <path> for ID:<n> LUN:<l>`;
  - the device type configured;
  - whether the file is contiguous (with its SD sector range) or
    fragmented (with its fragment count);
  - on failure, `---- Failed to load image`.

### 1.8.3 Special image names

- **CFG-085** An image path of the form `RAW:<first>:<last>` shall map the
  device directly onto SD card sectors first to last inclusive. The numbers
  may be decimal or `0x` hex. `last` shall be clamped to the card size,
  with a log line. The block size must be a multiple of 512. These names
  may be used in `IMGn` keys.
- **CFG-086** An image path starting with `ROM:` shall refer to the ROM
  drive (DSK-).

### 1.8.4 Image directories

- **CFG-090** If `[SCSIn] ImgDir` is set, ID n shall take its images from
  that directory. The firmware logs `SCSI<n> using image directory '<dir>'`.
  - If it is not set, the firmware shall look for directories named
    `HDn`, `CDn`, `REn`, `MOn`, `TPn`, `FDn`, `ZPn` in the current working
    directory, which is the SD root, where n is the ID character. The first
    of these found, in that order, sets the device type and makes that
    directory the image directory. A second match logs
    `-- Already found an image directory, skipping '<dir>'`.
- **CFG-091** In an image directory:
  - If `[SCSIn] Img0` is set, that name shall be the first image.
  - Otherwise the first image shall be the entry whose name sorts first
    case-insensitively.
  - Candidates follow CFG-076, and hidden entries are skipped with a log
    line.
  - Subdirectories count only if they contain a `.cue` file. In a tape
    image directory other than `/`, every subdirectory counts as a folder
    tape.
  - For optical IDs, if the directory contains any `.cue` file, `.cue`
    files shall be the candidates and `.bin` files shall be skipped.
- **CFG-092** Moving to the next image, on eject (PLT-BTN, DSK-, CDR-) or a
  Toolbox or panel request, shall select the entry that sorts next after
  the current one, case-insensitively. After the last entry it wraps to the
  first.
  - An empty directory logs `Image directory '<dir>' was empty`.
  - A missing default directory turns image-directory mode off for that ID.

### 1.8.5 Image lists

- **CFG-095** If `[SCSIn] IMG0` … `IMG9` are set and no image directory
  applies, ID n shall start with the first non-empty entry. Each eject
  advances to the next non-empty entry and wraps after the last.
  - Device type comes from `[SCSIn] Type`.
  - Block size comes from the file name or the configuration.
- **CFG-096** For an image found by prefix in a scanned directory, where the
  name has a valid ID character, eject shall cycle through all files in the
  SD root whose first three characters match, case-insensitively, using
  the order of CFG-092. Example: `CD3-a.iso` → `cd3-b.bin` → `CD3-a.iso`.

## 1.9 Image creation and kiosk restore

- **CFG-100** A file in a scanned directory whose name starts with `create`
  (case-insensitive) shall be treated as a command to create an empty image.
  - Grammar: `create`, optional separators (space, `-`, `_`), a decimal
    size, an optional unit, optional separators, then the target file name.
  - Units, case-insensitive: `k`, `m`, `g`, optionally followed by `i`
    and/or `b`. They are powers of 1024. With no unit, the size is in MiB.
  - A trailing `.txt` is removed from the target name.
  - If the target name then has no extension, `.bin` is added.
  - Example: `Create_1024M_HD40.txt` creates `HD40.bin` of 1 GiB.
- **CFG-101** The new file shall be filled with zeros. The firmware first
  tries to preallocate it contiguously; if that fails it logs a message and
  continues.
  - During creation the LED shall toggle every 128 ms, and the watchdog
    shall be fed.
  - On success it shall log the write speed in kB/s and delete the command
    file. The new file is then processed as a normal image name in the same
    scan.
  - The command shall be refused, with a log line, if the target exists,
    the target name is 5 characters or fewer, or the size can't be parsed.
- **CFG-105** Kiosk restore: at every boot, before images are configured,
  every file `<name>.ori` in the SD root shall be copied to `<name>`.
  - The target is first checked: if it exists with the same size it is
    reused; otherwise it is deleted and recreated, preallocated where
    possible.
  - Progress shall be logged every 10 MB, and the LED shall show a pattern
    while copying.
  - A failed read shall be retried, falling back to 512-byte reads with a
    100 ms delay, giving up after 10 errors.
  - Each restore shall log success or failure, with time taken and kB/s.
  - `.ori` files are never treated as images.

## 1.10 RAW fallback

- **CFG-110** If no image is configured after discovery and initiator mode
  is not requested, the firmware shall present the whole SD card as a fixed
  disk at ID 1 with 512-byte blocks (`RAW:0:0xFFFFFFFF`). On the SCA model
  it uses the SCA connector ID instead. It shall log
  `No images found, enabling RAW fallback partition` and show blink code 3
  (PLT-LED).
- **CFG-111** While any RAW mapping is active, the firmware shall not open
  or write `log.txt` or `err.txt`, so the host's view of the card is not
  disturbed.

## 1.11 Network

- **CFG-115** When an `NE` or `AM` image is configured and the board has
  Wi-Fi hardware, the firmware shall start Wi-Fi with the configured MAC
  address. If an SSID is configured it shall join it; otherwise it logs a
  hint to configure Wi-Fi with the Toolbox desk accessory.
- **CFG-116** When an SSID is configured but no network device is,
  the firmware shall log that no SCSI ID is assigned to a network device,
  suggest creating `NEx.hda`, and shut the Wi-Fi hardware down.

## 1.12 Hardware switches (Ultra, Ultra Wide)

- **CFG-120** Ultra and Ultra Wide have an 8-bit I2C I/O expander at 7-bit
  address 0x20 on I2C1 at 100 kHz (PLT pin maps). Its bits mean:

| Bit | Dir | Meaning |
|---|---|---|
| 0 | out | SD card power: 1 = on |
| 1 | out | SD signalling voltage: 1 = 3.3 V, 0 = 1.8 V |
| 2 | out | Initiator output enable, active low (INI-HW) |
| 3 | in | DEBUG switch, active low |
| 4 | ext | Expander A, external |
| 5 | ext | Expander B, external |
| 6 | in | INITIATOR switch, active low |
| 7 | in | USB INITIATOR switch, active low |

- **CFG-121** If `Debug` is off in the ini file, the DEBUG switch shall turn
  debug logging on. If `InitiatorMode` is off, the INITIATOR switch shall
  turn initiator mode on. If `InitiatorMSC` is off, the USB INITIATOR switch
  shall turn MSC initiator mode on. A failed expander read counts as
  "switch off".
- **CFG-122** Ultra Wide SCA model detection:
  - At boot the firmware shall probe I2C1 address 0x22 with a 1-byte read
    (production model).
  - Failing that, it shall probe address 0x21 by writing command byte 0x00
    and then reading one byte (prototype).
  - A response marks the board as the SCA model. The firmware logs
    `SCA Model Detected, Assigned SCSI ID: <n>`.
- **CFG-123** On the SCA model, bits 0–3 of the SCA expander input are the
  SCSI ID from the backplane, inverted (ID = bitwise NOT of bits 0–3). Bit
  4 is the SCA LED output, active low. The prototype uses register access:
  command 0x00 for input, 0x01 for output, 0x02 for configuration.
- **CFG-124** v2 boards have no firmware-readable configuration switches.
  Termination is set by a hardware jumper or switch, and the firmware
  neither reads nor controls it.

## 1.13 Quirks selection

- **CFG-130** `Quirks` shall select one host compatibility profile for all
  devices. In `spork.toml`, profiles are sets of individual quirks that can
  be combined, trimmed and set per device (SCF-20 to SCF-25). The profile's behavior is specified in TGT-, DSK-, TAP-. The
  default is Apple (1), because classic Macintosh hosts are the most common
  hosts and need the Apple INQUIRY identities and mode page 30h; other
  hosts select their profile with `Quirks` or `System`.

| Value | Name |
|---|---|
| 0 | None |
| 1 | Apple (default) |
| 2 | OMTI |
| 4 | XEBEC |
| 8 | VMS |
| 16 | X68000 |
| 32 | EWSD |
| 64 | PC-9801-55 |
| 128 | AS/400 (TGT- Section 16) |

- **CFG-131** With Quirks = Apple, at image open, the firmware shall check
  each fixed-disk image unless `DisableMacSanityCheck` is set:
  - If the image is a bare HFS volume (bytes `0x42 0x44` at offset 1024),
    it shall log `---- ERROR: This is a bare HFS Volume. Use DiskJockey to
    convert it to a Device image.`
  - If the driver partition named in the driver descriptor contains the
    signature `CMS_` (the LIDO driver), it shall log a warning recommending
    DiskJockey.
  - If the ID is 7, it shall warn
    `---- WARNING: Quirks set to Apple so can not use SCSI ID 7!`.

  These are warnings only; the image is still used.

## 1.14 Custom timing file

- **CFG-140** With `SpeedGrade = Custom`, the firmware shall read
  `bluescsi_timings.ini` from the SD root, unless that file is missing or
  `[settings] disable` is true. In either of those cases it logs that the
  file was not found or is disabled, and does not reclock.
- **CFG-141** `bluescsi_timings.ini` keys (cc = system clock cycles):
  - `[settings]`:
    - `extends_speed_grade`: base grade name, default `Default`;
    - `boot_with_sync_value`: 0–255; 0 means don't force;
    - `boot_with_offset_value`: 0–15, default 15;
    - `clk_hz`: 1 to 252000000.
  - `[pll]`: `refdiv` 1–63, `vco_freq_hz`, `pd1` 1–7, `pd2` 1–7.
    vco/pd1/pd2 must equal `clk_hz` exactly and must be ≤ 252 MHz.
  - `[scsi]`: `clk_period_ps`, `req_delay_cc` 2–31, `delay_100ns_cycles`.
    The default for `delay_100ns_cycles` is the clock in units of 10 MHz,
    rounded.
  - `[scsi_20]`, `[scsi_10]`, `[scsi_5]`: `delay0_cc`, `delay1_cc`,
    `total_period_adjust_cc` (−128 to 127), `max_sync`, `read_delay1_cc`,
    `read_total_period_adjust_cc`.
  - `[sdio]`: `clk_div_pio`, `clk_div_1mhz`, `delay0`, `delay1`.
  - `[audio]`: `clk_div_pio`, `clk_for_audio` (bool).

  A value out of range shall log `Invalid value for [<sec>] <key> in
  bluescsi_timings.ini: <v> (expected <min>..<max>)`, and the whole file
  shall be rejected.
- **CFG-142** A non-zero `boot_with_sync_value` shall force that sync
  period, and `boot_with_offset_value` that offset, for every negotiation.
  The period shall be raised to the nearest value the PHY can sustain,
  with a log line.
- **CFG-143** The firmware shall accept the file and all its keys and
  apply `clk_hz`, the PLL values, the forced sync settings and the
  `[scsi_20]`, `[scsi_10]` and `[scsi_5]` `max_sync` floors. The cycle-count
  keys (`req_delay_cc`, `delay0_cc`, `delay1_cc`, the `*_adjust_cc` keys,
  `read_delay1_cc`, `delay_100ns_cycles`, `clk_period_ps`) and the `[sdio]`
  and `[audio]` divider keys describe PIO programs of a particular PHY
  design; the firmware shall apply those its PHY has an equivalent for and
  log each key it ignores as `-- bluescsi_timings.ini: <key> ignored`.

---

# 2. Platform (PLT-)

## 2.1 Supported boards and builds

- **PLT-001** The firmware shall support the following builds. The
  firmware name prefix is the leading part of the update image file name
  (PLT-FW).

| Build | MCU / module | Board | Features | Name prefix | Platform name / USB PID string / revision |
|---|---|---|---|---|---|
| Pico | RP2040, Pico | v2 | base | `BlueSCSI_Pico` | `BlueSCSI` / `Pico1` / `1.0` |
| Pico_DaynaPORT | RP2040, Pico W (also runs on Pico) | v2 | Wi-Fi | `BlueSCSI_Pico_DaynaPORT` | same |
| Pico_Audio_SPDIF | RP2040, Pico W | v2 | Wi-Fi, S/PDIF audio | `BlueSCSI_Pico_Audio_SPDIF` | same |
| Pico_2 | RP2350A, Pico 2 | v2 | base | `BlueSCSI_Pico_2` | `BlueSCSI` / `Pico2` / `1.0` |
| Pico_2_DaynaPORT | RP2350A, Pico 2 W | v2 | Wi-Fi | `BlueSCSI_Pico_2_DaynaPORT` | same |
| Pico_2_Audio_SPDIF | RP2350A, Pico 2 W | v2 | Wi-Fi, S/PDIF | `BlueSCSI_Pico_2_Audio_SPDIF` | same |
| Ultra | RP2350B, 16 MB flash | Ultra | I2S audio, optional RM2 Wi-Fi module | `BlueSCSI_Ultra` | `BlueSCSI Ultra` / `Narrow` / `2.3B` |
| Ultra_Wide | RP2350B, 16 MB flash | Ultra Wide (incl. SCA) | 16-bit bus, I2S audio, no Wi-Fi | `BlueSCSI_Ultra_Wide` | `BlueSCSI Ultra` / `Wide` / `2.3W` |

- **PLT-002** All builds shall support target mode, initiator mode,
  USB serial console, USB mass storage, the ROM drive, firmware update from
  SD, and reclocking.
- **PLT-003** At boot the firmware shall log:
  - `Platform: <name> (<pid>[/W])`, with `/W` when a wireless Pico module
    is detected;
  - `FW Version: <version> <build date> <build time>`;
  - `Flash chip size: <n> kB`, from the flash JEDEC ID;
  - after initialization, `Clock set to: <MHz>MHz` and
    `Initialization complete!`.

## 2.2 Board and revision detection

- **PLT-010** Wireless module detection (v2): the firmware shall read
  GPIO29 as an analog input (ADC channel 3) once at boot.
  - A raw 12-bit value below 200 means a wireless module (Pico W or
    Pico 2 W), because the CYW43 clock line holds the pin low. On a
    non-wireless Pico the pin carries VSYS/3.
  - The pin's previous function shall be restored afterwards.
  - This detection shall run in every build, including builds without
    Wi-Fi support.
- **PLT-011** v2 revision detection:
  - At boot the firmware shall configure GPIO16 and GPIO17 as inputs with
    internal pulls off, then read them.
  - Both high means external I2C pull-ups are present: revision 2023_09a
    or later. These boards get I2C buses, initiator mode and the current
    pin map.
  - Otherwise the board is pre-09a and shall use the pre-09a pin map
    (PLT-021). On it the firmware shall:
    - log `I2C not supported on this rev of hardware` (debug);
    - turn initiator mode off;
    - read buttons from the option switch lines;
    - send the log to UART0 TX on GPIO16, except on S/PDIF builds
      (PLT-075a).
  - S/PDIF builds on 2023_09a and later log
    `SPDIF Mode Enabled - I2C Disabled`. Other builds log `I2C Supported`.
- **PLT-012** Ultra and Ultra Wide have no earlier revision. They always
  support initiator mode.
- **PLT-013** RM2 Wi-Fi module (Ultra):
  - The firmware shall set up the CYW43 driver on the RM2 pins (PLT-022).
  - At 155.25 MHz it shall probe the module, logging `RM2 found` or
    `RM2 not found, upclocking`.
  - Wi-Fi is available only when the probe succeeds.
  - Informative: a fitted module pulls GPIO43 high through 4.7 kΩ. This
    may be used as a presence test.
- **PLT-014** SCA model detection: CFG-122.

## 2.3 Pin maps

Signals are active low on the SCSI bus. Unless stated, a GPIO reads 0 when
the corresponding bus signal is asserted, and writing 0 asserts an output.

### 2.3.1 v2 boards (Pico, Pico W, Pico 2, Pico 2 W)

- **PLT-020** Pin map, revision 2023_09a and later:

| GPIO | Target mode | Initiator mode | Other use |
|---|---|---|---|
| 0–7 | DB0–DB7 | DB0–DB7 | — |
| 8 | DBP | DBP | — |
| 9 | DATA_DIR: high = the board drives the data bus through the transceiver | same | — |
| 10 | SD CLK | | SPI SCK |
| 11 | SD CMD | | SPI MOSI |
| 12 | SD D0 | | SPI MISO |
| 13 | SD D1 | | |
| 14 | SD D2 | | |
| 15 | SD D3 | | SPI CS |
| 16 | I2C0 SDA (front panel, PNL) | same | S/PDIF builds: eject button 1 input, active low. `DisableI2C`: button 2 |
| 17 | I2C0 SCL | same | S/PDIF builds: S/PDIF output. `DisableI2C`: button 1 |
| 18 | SEL input; C/D output | C/D input | — |
| 19 | REQ output | REQ input | — |
| 20 | BSY input; MSG output | BSY input | — |
| 21 | RST input | SEL output | — |
| 22 | I/O output; RST output (shared) | I/O input | — |
| 23 | not used. Pico: regulator mode pin. W module: CYW43 power | | |
| 24 | USB VBUS sense input (non-W). W module: CYW43 data | | |
| 25 | status LED (non-W). W module: CYW43 chip select | | |
| 26 | ACK input | ACK output | — |
| 27 | BSY output | BSY output | — |
| 28 | ATN input | MSG input | — |
| 29 | non-W: VSYS/3 analog (W detection). W: CYW43 clock | nominal ATN output, not connected | — |

- **PLT-021** Pre-09a boards differ from PLT-020 as follows:

| GPIO | Pre-09a use |
|---|---|
| 16 | UART0 TX log at 115200 baud, or S/PDIF output on S/PDIF builds |
| 17 | REQ output |
| 19 | SEL output |
| 21 | RST input only |
| 26 | ACK input; also option switch / button 2 (SW2) |
| 28 | ATN input; also option switch / button 1 (SW1) |

  Pre-09a boards have no I2C and no initiator mode.
- **PLT-022** On wireless modules, the status LED is CYW43 GPIO 0 and USB
  VBUS is CYW43 GPIO 2.
- **PLT-023** Pull and drive settings at boot:
  - Data bus GPIOs: internal pull-ups, inputs, fast slew.
  - REQ output: pull-up, so a switch between the state machine and
    software control cannot glitch.
  - ACK, ATN and RST inputs: pull-ups.
  - SD pins: internal pull-ups.
  - DATA_DIR, RST output and BSY output: configured first, as outputs at
    the inactive level, before any other SCSI pin. The board has external
    pull-ups on these. The inactive level of DATA_DIR is the receive
    direction (low on boards where high means the board drives the bus), so
    the transceiver never drives the bus while the data GPIOs are still
    inputs. DATA_DIR shall be set to drive only immediately before the
    firmware drives data onto the bus.

### 2.3.2 Ultra (RP2350B, narrow)

- **PLT-025** Pin map:

| GPIO | Function |
|---|---|
| 0–7 | DB0–DB7 |
| 8 | DBP |
| 9 | DATA_DIR (high = board drives) |
| 10 | SD DAT_DIR (level-shifter direction for D0–D3) |
| 11 | SD CMD_DIR (level-shifter direction for CMD) |
| 12 | SD CLK |
| 13 | SD CMD |
| 14–17 | SD D0–D3 |
| 18 | I2C1 SDA (I/O expander 0x20) |
| 19 | I2C1 SCL |
| 20 | RST input |
| 21 | I/O output (target) / I/O input (initiator) |
| 22 | REQ output (target) / REQ input (initiator) |
| 23 | SEL input & C/D output (target) / C/D input (initiator) |
| 24 | SEL output |
| 25 | BSY input & MSG output (target) / MSG input (initiator) |
| 26 | ACK input (target) / ACK output (initiator) |
| 27 | BSY output |
| 28 | ATN input (target) / ATN output (initiator) |
| 29 | RST output; high asserts RST (inverted) |
| 30 | status LED |
| 31 | UART0 TX (debug) |
| 32–35 | front panel SPI0: 32 RX, 33 CS, 34 SCK, 35 TX (PNL-020) |
| 37 | I2S BCLK |
| 38 | I2S WS (S/PDIF builds: spare button input) |
| 39 | I2S DOUT (S/PDIF builds: S/PDIF output) |
| 40 | RM2 WL_ON |
| 41 | RM2 data in/out and host wake |
| 42 | RM2 CS |
| 43 | RM2 CLK; RM2 presence (pulled up by the module) |

- **PLT-026** On Ultra, the SD interface pins shall have no internal pulls.
  The board has external ones.

### 2.3.3 Ultra Wide (RP2350B, 16-bit)

- **PLT-030** Pin map:

| GPIO | Function |
|---|---|
| 0–15 | DB0–DB15 |
| 16 | DBP (low byte) |
| 17 | DBP1 (high byte) |
| 18 | DATA_DIR (active high) |
| 19 | SD DAT_DIR |
| 20 | SD CMD_DIR |
| 21 | SD CLK |
| 22 | SD CMD |
| 23–26 | SD D0–D3 |
| 27 | REQ output (target) / REQ input (initiator) |
| 28 | ACK input (target) / ACK output (initiator) |
| 29 | RST input |
| 30 | I/O output (target) / I/O input (initiator) |
| 31 | SEL input & C/D output (target) / C/D input (initiator) |
| 32 | SEL output |
| 33 | BSY input & MSG output (target) / MSG input (initiator) |
| 34 | BSY output |
| 35 | ATN input (target) / ATN output (initiator) |
| 36 | RST output (inverted) |
| 37 | I2S BCLK |
| 38 | I2S WS |
| 39 | I2S DOUT |
| 40 | status LED; also defined as the debug UART pin |
| 41, 44, 46, 47 | front panel SPI1: 41 CS, 44 RX, 46 SCK, 47 TX (open question OQ-PLT-3) |
| 42 | I2C1 SDA (I/O expander 0x20, SCA expander 0x22/0x21) |
| 43 | I2C1 SCL |
| 44 | reserved for a future eject button (also listed as panel SPI RX; open question OQ-PLT-3) |

- **PLT-031** Ultra Wide shall calculate SCSI parity in software: odd
  parity per byte, DBP for DB0–7 and DBP1 for DB8–15.
  - An 8-bit transfer uses only DB0–7 and DBP.
  - In a 16-bit transfer the low byte goes on DB0–7 and comes first in
    memory.

## 2.4 Clocks and speed grades (PLT-CLK)

- **PLT-040** After SD mount, the firmware shall reclock to the build's base
  clock. It shall apply `SpeedGrade` after reading the configuration, then
  remount the SD card and log the clocks before and after.

| Build | Base clock at boot |
|---|---|
| RP2040, all builds | 203.2 MHz |
| Pico 2, Pico 2 W (non-audio) | 155.25 MHz |
| Pico 2 S/PDIF | 203.2 MHz |
| Ultra, Ultra Wide | 155.25 MHz |

- **PLT-041** `SpeedGrade` names are case-insensitive. An unknown name
  logs that it doesn't match any speed grade and uses `Default`. Every
  clock profile the firmware supports shall be selectable by a name. Grades
  map to system clocks as follows ("–" means no reclock):

| Grade | RP2040 | RP2350 (Pico 2 builds) | Ultra / Ultra Wide |
|---|---|---|---|
| `Default` | – | – | – |
| `TurboMax`, `A` | 250 MHz | 250 MHz | 251.2 MHz |
| `B` | 150 MHz | 200.4 MHz | 200.4 MHz |
| `C` | 133 MHz | 175 MHz | 175 MHz |
| `AudioSPDIF` | 203.2 MHz | 203.2 MHz | 203.2 MHz |
| `AudioI2S` | 203.2 MHz | 203.2 MHz | 155.25 MHz |
| `WifiRM2` | 150 MHz | 150 MHz | 150 MHz |
| `Base203` | 203.2 MHz | 203.2 MHz | 203.2 MHz |
| `Base155` | 155.25 MHz | 155.25 MHz | 155.25 MHz |
| `Custom` | from `bluescsi_timings.ini` (CFG-140) | same | same |

- **PLT-042** On Ultra with a detected RM2 module, the firmware shall
  override any `SpeedGrade`, including `Default`, with `WifiRM2` (150 MHz).
  It logs `RM2 detected: overriding SpeedGrade "<x>" with "WifiRM2" - the
  RM2 does not respond at higher clocks`. Informative: the RM2's PIO-SPI
  link scales with the system clock and stops responding by 251 MHz.
- **PLT-043** For clocks of 200 MHz and above, the core voltage regulator
  shall be set to 1.15 V before reclocking.
- **PLT-044** During a reclock, the system and peripheral clocks shall be
  moved temporarily to the 48 MHz USB PLL, so USB and UART keep running.
- **PLT-045** PLL settings for the predefined clocks, as reference
  divider / VCO / post-divider 1 / post-divider 2:

| Clock | Settings |
|---|---|
| 125 MHz | 1 / 1500 MHz / 6 / 2 |
| 133 MHz | 1 / 1596 / 6 / 2 |
| 150 MHz | 1 / 1500 / 5 / 2 |
| 155.25 MHz | 3 / 1242 / 4 / 2 |
| 175 MHz | 2 / 1050 / 6 / 1 |
| 200.4 MHz | 2 / 1002 / 5 / 1 |
| 203.2 MHz | 3 / 1016 / 5 / 1 |
| 250 MHz | 1 / 1500 / 6 / 1 |
| 251.2 MHz | 3 / 1256 / 5 / 1 |

- **PLT-046** Audio compatibility:
  - S/PDIF output shall work only at 203.2 MHz.
  - I2S output shall use an integer divider from the system clock to the
    44.1 kHz frame rate. Clocks within 0.02 % count as audio-compatible:
    155.25, 175, 200.4, 203.2 and 251.2 MHz. 125, 133, 150 and 250 MHz
    don't.
  - When reclocking to a clock that isn't audio-compatible, the firmware
    shall log that audio playback may be too fast or slow.
- **PLT-047** On RP2350, the flash interface shall be set to quad-I/O
  XIP read mode with clock divider 3: 50 MHz flash clock at 150 MHz, 83 MHz
  at 250 MHz. The flash device maximum is 133 MHz.
- **PLT-048** Informative: SCSI bus timing figures the PHY must achieve
  (TGT- has the details):
  - Data setup before REQ assertion: at least 55 ns (deskew plus cable
    skew) in asynchronous transfers.
  - Synchronous minimums per mode:

| Mode | Assertion / negation | Data hold |
|---|---|---|
| Fast-20 | 15 ns | 11.5 ns |
| Fast-10 | 30 ns | 25 ns |
| Fast-5 | 80 ns | 25 ns |

  - At each clock, the device shall not offer a synchronous period shorter
    than it can sustain on DATA OUT. A PIO receive path of about 15 clock
    cycles per byte on RP2040 and 13 on RP2350 narrow gives ~16.7 MB/s
    (60 ns period) on RP2040 and ~19 MB/s (52 ns) on RP2350 at about
    250 MHz.
  - Base sync period limits per clock: Fast-20 12 (48 ns), or 14 (56 ns)
    at 155.25 MHz; Fast-10 25 (100 ns); Fast-5 50 (200 ns) at every clock,
    including TurboMax (TGT-38).

## 2.5 SD card (PLT-SD)

- **PLT-050** Interface:
  - v2 boards: SD in 4-bit SDIO mode on GPIO10–15, using a PIO state
    machine pair.
  - Ultra boards: SDIO through a level-shifting buffer with direction
    pins, with firmware-controlled card power and signalling voltage
    (CFG-120).
  - The SPI pin assignment of PLT-020 is a hardware fact and may be used
    as a fallback.
  - SDIO shall be used for normal operation, the crash handler and the
    bootloader.
- **PLT-051** Card initialization:
  - Begin at 400 kHz or less.
  - Retry the CMD8/ACMD41 sequence up to 5 times. Use HCS = 1, and on
    Ultra request S18R (1.8 V).
  - Read the CID and CSD, get the RCA, select the card, set 4-bit bus
    width and read the SD Status register.
  - Then switch to the full data clock.
  - On Ultra, a failed attempt shall be retried once after switching back
    to 3.3 V and power-cycling the card.
- **PLT-052** Ultra SD autoconfiguration:
  - Before mounting, the firmware shall try each mode in turn, with a
    power-cycle between modes. A mode is accepted when the card
    initializes and three multi-sector reads succeed (8 sectors each, at
    sectors 0, 0x100 and 0x10000).
  - Modes tried: 3.3 V default speed; 3.3 V high speed; 3.3 V UHS
    waveform; 1.8 V; 1.8 V high speed; 1.8 V UHS; 1.8 V high speed with
    power limit D; 1.8 V UHS with power limit D.
  - The firmware shall log the result bitmask as `SD Config Result: <n>`,
    plus a list of working modes when debug is on.
  - It then picks a mode, preferring higher entries in this list:
    1. 1.8 V UHS + power mode D, only if the system clock is above
       240 MHz;
    2. 1.8 V UHS, only if the system clock is above 240 MHz;
    3. 1.8 V high speed + power mode D;
    4. 1.8 V high speed;
    5. 1.8 V;
    6. 3.3 V high speed;
    7. otherwise 3.3 V standard.
  - It logs the chosen mode, e.g. `SDIO 1.8v High Speed, Mode D`.
  - The speed switch uses CMD6 with access mode SDR25 or SDR50/104 and a
    power-limit field.
  - The voltage switch uses CMD11, then sets expander bit 1 low and checks
    that CMD and DAT0 return to the right state. On failure it logs
    `1.8v transition FAIL` and goes back to 3.3 V.
- **PLT-053** SD card power cycle (Ultra):
  1. Drive all SDIO lines low.
  2. Set expander bit 0 to 0 and bit 1 to 1 (3.3 V).
  3. Wait 50 ms.
  4. Set bit 0 to 1.
  5. Wait 30 ms.
  6. Hand the SDIO lines back to the PIO.
- **PLT-054** SD clock rates:
  - The SD data clock shall not exceed 25 MHz unless the card has been
    switched to High Speed (SDR25, up to 50 MHz) with CMD6, or to a UHS-I
    mode (SD Physical Layer Specification, bus speed modes). On v2 boards
    the firmware shall switch a card that supports High Speed to it before
    raising the clock above 25 MHz, and otherwise keep the clock at or
    below 25 MHz.
  - Informative: on v2 a data clock of the system clock divided by 5 gives
    40.6 MHz at 203.2 MHz (about 20 MB/s) and 31 MHz at 155.25 MHz. On
    Ultra the default and high-speed waveforms divide by 5 and the UHS
    waveform by 3; UHS is only selected above 240 MHz, where it gives about
    84 MHz.
- **PLT-055** Mounting:
  1. Try the first partition (MBR/GPT) with FAT12/16/32 or exFAT.
  2. If that fails, try the whole card as a FAT volume with no partition
     table.
  3. If the card answers but has no usable file system, treat it as
     present. Log `SD card without filesystem!`. Images can only be RAW
     then (CFG-110).
- **PLT-056** After a successful mount the firmware shall log:
  - `=== SD Card Info ===`;
  - file system type and volume size in MB;
  - card name, manufacturer ID with a manufacturer name where known,
    OEM ID;
  - date and serial number (debug only);
  - if the SD Status speed class is below 10, a warning recommending Class
    10 or better.

  Manufacturer IDs to name: 0x01 Panasonic, 0x02 Kioxia/Toshiba,
  0x03 SanDisk, 0x09 ATP, 0x1B Samsung, 0x1D ADATA, 0x27 Phison,
  0x28 Lexar, 0x30 SanDisk, 0x31 Silicon Power, 0x33 Toshiba,
  0x41 Kingston, 0x6F STMicroelectronics, 0x74 Transcend, 0x76 Patriot,
  0x82 Sony, 0x9C Angelbird, 0xAD Lexar/Raspberry Pi.
- **PLT-057** No card at boot:
  - Before waiting for a card, the firmware shall decide between target
    mode, initiator mode and MSC initiator mode from the hardware switches
    (CFG-121); without a card the ini file is not available. MSC initiator
    mode then starts without a card (INI-086).
  - The firmware shall log `No SD card detected, please check SD card slot
    to make sure it is in correctly`. In initiator mode it logs `... imaging
    to SD card not possible` instead.
  - Then it logs the SD error code and data.
  - If a ROM drive is programmed, it shall configure SCSI with the ROM
    drive alone and continue (`Enabled ROM drive without SD card`).
  - Otherwise it shall repeat blink code 5 and retry the mount until a card
    appears, feeding the watchdog. It then logs `SD card init succeeded
    after retry`.
- **PLT-058** Hot-plug:
  - While the bus is free, the firmware shall check card presence every
    5 s. On SDIO it reads the card status; a failure must repeat twice in a
    row.
  - On removal it shall log `SD card removed, trying to reinit`, close all
    images, and retry the mount every 5 s, showing blink code 5. Exception:
    with a ROM drive active, it keeps serving the ROM drive without
    blinking.
  - When the card is back, it logs `SD card reinit succeeded`, prints the
    card info, and reloads configuration and images. It does not reclock
    again.
  - In MSC initiator mode, hot-plug handling is off.
- **PLT-059** SD read/write errors shall be logged with the sector, the
  sector count and an error code. Error handling toward the SCSI host is
  specified in DSK-.
- **PLT-060** Writes to the SD card should be issued in 32–64 KiB units,
  8 KiB for the last part, to keep SCSI and SD transfers overlapped.

## 2.6 Logging (PLT-LOG)

- **PLT-070** The firmware shall keep log messages in a RAM ring buffer:

| Build | Buffer size |
|---|---|
| Ultra | 64 KiB |
| Ultra Wide | 32 KiB |
| others | 16 KiB |

  Every line shall end in CRLF.
- **PLT-071** With debug off, normal lines are written as-is. With debug
  on, normal lines are prefixed `[<ms>ms] ` and debug lines `[<ms>ms] DBG `.
  `<ms>` is milliseconds since boot. Numbers shall be formatted as follows:
  - signed integers: decimal;
  - unsigned 8- and 32-bit values: `0x`-prefixed upper-case hex with 2 or
    8 digits;
  - byte arrays: hex bytes separated by spaces, cut after 33 bytes with
    `... (total <n>)`.
- **PLT-072** Log file `log.txt` in the SD root:
  - On the first open after power-up or reset, an existing `log.txt` shall
    be renamed to `lastlog.txt`, replacing any older `lastlog.txt`. A new
    `log.txt` is then started.
  - Reopens after SD reinsertion shall append.
  - The log shall not be written in RAW mode (CFG-111) or when no card is
    present.
- **PLT-073** Log flushing in target mode:
  - New log data shall be written to `log.txt` only during the STATUS
    phase, so SD latency doesn't stall data transfers. At most once per
    second with debug off; on every STATUS phase with debug on.
  - With debug on, the firmware shall also flush every 2 s while no SCSI
    command arrives.
  - In initiator mode it shall flush at most once per second.
- **PLT-074** Debug can be turned on by:
  - `Debug = Yes`;
  - the DEBUG switch on Ultra;
  - the USB console `d` command, which toggles it.

  With `DebugLogMask` other than all ones, debug lines produced while a
  target is selected shall be suppressed unless that target's bit is set.
- **PLT-075** Every log line shall also go to the USB CDC serial port when
  a terminal is connected (PLT-USB), and to UART0 when it is in use
  (PLT-011).
  - USB output shall be sent in packets of up to 64 bytes, without
    blocking.
  - If the USB reader falls more than the buffer size behind, output shall
    skip ahead to the next line break about 512 bytes past the oldest
    retained byte.
- **PLT-075a** The UART log shall run at 115200 baud, 8N1, on every board
  that has a UART log pin, and shall keep that rate across reclocking
  (the UART divider is recomputed for each system clock).
- **PLT-076** Bootloader log hand-over:
  - The bootloader shall copy the last up to 2 KiB of its log into a RAM
    region that survives a software reset, marked with a magic value.
  - The main firmware shall replay that log at start between the lines
    `=== Bootloader Log ===` and `=== End Bootloader Log ===`, then clear
    the magic.
- **PLT-077** Supply voltage monitoring:
  - The firmware shall measure the 3.3 V rail continuously using the ADC
    temperature-sensor channel (channel 4 on RP2040, 8 on RP2350B) as a
    0.7 V reference: VDD = 0.7 V × 4096 / reading.
  - It shall log the first reading as `INFO: Pico Voltage: <v>V.`.
  - Each time a new minimum below 2.8 V is seen (at least 50 mV below the
    previous one), it shall log, after a 1 s delay, `WARNING: Detected
    supply voltage drop to <mV>mV. Verify power supply is adequate.`.
  - Monitoring shall pause while S/PDIF audio is playing. ADC reads glitch
    the S/PDIF DMA.

## 2.7 Status LED (PLT-LED)

- **PLT-080** LED location:

| Board | LED |
|---|---|
| v2, non-wireless module | GPIO25 |
| v2, wireless module | CYW43 GPIO 0 |
| Ultra | GPIO30 |
| Ultra Wide | GPIO40 |
| Ultra Wide SCA with `SCAModelLEDEnable` | SCA expander bit 4, active low |

  `InvertStatusLED` inverts the output. `DisableStatusLED` turns the LED
  off and sets its pin to input.
- **PLT-081** On builds with Wi-Fi support and a wireless module, the
  firmware shall turn the status LED off after initialization. Driving the
  CYW43 LED during SCSI activity interferes with it.
- **PLT-082** The LED shall be on while the device is selected and off at
  bus free (TGT-).
- **PLT-083** Blink code n shall be: n pulses of 250 ms on and 250 ms off,
  with the first pulse starting 250 ms after the code begins, then 1250 ms
  off. A blink code shall override normal LED activity until it finishes.

| Code | Meaning |
|---|---|
| 1 | Initialization finished OK; also initiator mode ready |
| 3 | No images found (RAW fallback active) |
| 4 | Reserved (direct/raw hardware-switch mode, unused) |
| 5 | No SD card, repeated while waiting |
| EjectBlinkTimes pulses of EjectBlinkPeriod/2 on and off | A device was ejected |

- **PLT-084** Crash indication: PLT-WDG.
- **PLT-085** Other LED patterns are specified where they occur: image
  creation (CFG-101), kiosk restore (CFG-105), firmware flashing
  (PLT-FW), USB mass storage (PLT-USB) and initiator progress (INI-060).

## 2.8 Buttons and eject (PLT-BTN)

- **PLT-090** Button inputs, all active low with pull-ups:

| Board / build | Button inputs |
|---|---|
| Pre-09a v2 | button 1 = GPIO28 (SW1), button 2 = GPIO26 (SW2) |
| 2023_09a+ v2 with `DisableI2C` | button 1 = GPIO17, button 2 = GPIO16 |
| v2 S/PDIF builds on 2023_09a+ | button 1 = GPIO16 |
| Ultra, Ultra Wide | no physical buttons; the front panel takes their place |

- **PLT-090a** On pre-09a boards, where buttons share the ATN and ACK input
  pins, button inputs shall be sampled only while the bus is free (BSY and
  SEL negated) and the board is not selected. ATN and ACK are negated
  during bus free, so bus activity cannot look like a button press.
- **PLT-090b** On 2023_09a and later v2 boards, GPIO16/17 belong to the I2C
  bus unless `DisableI2C` is set; without `DisableI2C` (and on non-S/PDIF
  builds) the board has no physical eject buttons, and the front panel
  (§2.17) is the eject control.
- **PLT-091** Button states shall be debounced for 50 ms. A press (released
  to pressed) of button b shall eject every removable device (optical,
  removable, MO, floppy, ZIP, tape) whose `EjectButton` mask contains b.
  - Optical devices toggle the tray (CDR-).
  - Others toggle ejected/loaded and move to the next image (DSK-).
  - With no matching device, the firmware shall log `Eject button <b>
    pressed, but no drives with EjectButton=<b> setting found!`.
- **PLT-092** Automatic assignment: on boards with physical buttons where
  no device has `EjectButton` set, the firmware shall assign button 1 to
  the lowest-ID removable device and button 2 to the next. It logs
  `ID: <n>, Eject button: #<b>`.
- **PLT-093** After discovery, the firmware shall log which IDs have eject
  buttons. If removable devices exist with no button, it shall log a hint
  pointing to the `EjectButton` setting.

## 2.9 USB (PLT-USB)

- **PLT-100** The USB device shall be a full-speed composite device:
  - VID 0x1209, PID 0x2023, bcdDevice 0x0100, USB 2.0, device class
    Miscellaneous with IAD.
  - Interface 0/1: CDC ACM, interface string `BlueSCSI Serial`;
    notification EP 0x81, data EP 0x02 OUT / 0x82 IN, 64-byte packets.
  - Interface 2: MSC bulk-only, string `BlueSCSI Storage`; EP 0x03 OUT /
    0x83 IN, 64 bytes.
  - Manufacturer and product strings `BlueSCSI`; serial string `123456`.
  - Bus-powered, 100 mA.
- **PLT-101** USB shall be serviced from the start of boot. On RP2040 a
  1 ms periodic interrupt at the lowest priority does this, so enumeration
  completes during long initialization steps.
- **PLT-102** USB serial console: a character received over CDC shall act
  as follows. Case-insensitive; LF is ignored.

| Key | Action |
|---|---|
| `h` | Print the command list |
| `d` | Toggle debug logging |
| `r` | Arm a normal reboot; `y` confirms (watchdog reboot after 2 s) |
| `m` | Arm a reboot into USB mass storage; `y` confirms |
| `b` | Arm a reboot into the ROM USB (UF2) bootloader; `y` confirms |
| any other | Clear an armed reboot, logging `Cleared reboot setting` |

  The reboot into mass storage shall, when `y` confirms, write 0x005EEDED
  to watchdog scratch register 0, wait 200 ms while still serving USB, then
  do a system reset request, which keeps the scratch register. Pressing `m`
  alone shall not write the magic. Informative: a watchdog reset
  can power-cycle some boards (Ultra Wide) and lose the scratch value.
- **PLT-103** Entering USB mass-storage (card reader) mode:
  - Card-reader mode shall be entered at most once per power-up, during
    the first boot initialization, when at least one of these holds.
    Initiator mode (from the ini file or a switch) is decided first, and
    card-reader mode shall not be entered when initiator mode is enabled.
    - the scratch magic is set (it is cleared on reading);
    - `EnableUSBMassStorage` is true;
    - `USBMassStoragePresentImages` is true.
  - It also needs USB to be present:
    - On v2, VBUS must be present: GPIO24 on non-wireless modules, CYW43
      GPIO 2 on wireless ones. Without VBUS, card-reader mode is skipped
      silently.
    - Then the host must enumerate the device within
      `USBMassStorageWaitPeriod` ms. On timeout, debug logs suggest
      raising the setting.
- **PLT-104** In card-reader mode:
  - The firmware shall log `Entering USB Mass storage mode. Eject the USB
    disk(s) to exit.` and turn the LED on steadily.
  - The LED goes off briefly (5 ms) for each read and longer (20 ms) for
    writes.
  - The card shall be flushed about 500 ms after the last write.
  - Card presence shall be checked every 5 s. A missing card logs an error
    and leaves the mode.
- **PLT-105** LUNs:
  - With `USBMassStoragePresentImages` false, the whole SD card shall be
    one LUN of 512-byte sectors.
  - Otherwise each open fixed, removable, MO or ZIP image shall be a LUN.
    Its block size is the image's block size and its capacity is file
    size / block size. It is read-only if the image file is read-only.
    Each mapping shall be logged as `USB LUN <k> => <image>`.
  - Block sizes other than 512 and 4096 shall log a compatibility warning.
  - With no eligible image, the firmware shall fall back to the SD card
    with a log line.
  - If the LUN count changes after the host has already read it, the
    device shall detach for 250 ms and re-attach.
- **PLT-106** MSC command handling:
  - INQUIRY shall return vendor `BlueSCSI`, the product PID string and the
    revision from PLT-001.
  - PREVENT/ALLOW MEDIUM REMOVAL shall be accepted.
  - Any command not handled by the MSC class shall fail with ILLEGAL
    REQUEST, ASC 0x20 (invalid command operation code).
  - START STOP UNIT with LoEj and Start = 0 marks that LUN not ready.
  - When every LUN is not ready, the firmware shall leave card-reader
    mode, log `USB Mass Storage mode exited: resuming standard
    functionality.`, flush the card, leave the LED off for 1 s, and run
    the full SD/config/image initialization again (`Re-processing
    filenames and bluescsi.ini config parameters`).
- **PLT-107** While in card-reader mode the watchdog shall be fed and the
  USB console stays active. SCSI is not serviced.

## 2.10 Firmware update (PLT-FW)

- **PLT-110** Update package:
  - At every boot with an SD card present, before configuration is read,
    the firmware shall look in the SD root for a file named
    `BlueSCSI_update.zip`, or for a file whose name starts with
    `BlueSCSI_v` and ends in `.zip` (both case-insensitive). The first
    match in directory order is used.
  - It logs `Found firmware package <name>`.
- **PLT-111** Inside the package, the firmware shall find a **stored
  (uncompressed)** zip entry for its own build. An entry whose compression
  method (local header offset 8) is not 0 (stored) shall be skipped with a
  log line naming it. The entry name must:
  - start with the build's name prefix (PLT-001); and
  - be exactly as long as the prefix plus 23 characters, e.g.
    `BlueSCSI_Ultra_Wide_2026-08-18_1a2b3c4.bin`.

  The length rule stops one build's prefix from matching another build
  that has a longer name. Entries that don't match shall be skipped.
- **PLT-112** If a matching entry is found:
  1. Extract it to `<prefix>.bin` in the SD root.
  2. Re-open the file and check that its size and CRC-32 (PKZIP
     polynomial, initial 0xFFFFFFFF, final XOR) match the zip header.
  3. On success, delete the package, log `Update extracted from package,
     rebooting MCU`, and reboot.
  4. On any failure (write error, truncation, size or CRC mismatch), delete
     the extracted `.bin`, keep the package, and log `Firmware update
     failed, keeping the package - power cycle to retry`, with the failure
     detail.
  - If no matching entry exists, the firmware logs `A firmware file for
    this board model was not found in <name>` and continues booting.
- **PLT-113** Bootloader:
  - The first 128 KiB of flash holds a bootloader that runs at every
    reset.
  - It mounts the SD card over SDIO, with one retry and the no-partition
    fallback.
  - It looks in the SD root for the first file whose name is either
    `<prefix>.bin` or `<prefix>` followed by exactly 23 characters ending
    in `.bin` (the naming rule of PLT-111), case-insensitively. Names of
    any other length are not candidates, so another build's image with a
    longer prefix never matches. It logs `Bootloader version: <date> <time>
    <platform>` and `Looking for firmware: <prefix>*.bin`.
- **PLT-114** Firmware image layout:
  - The `.bin` is a raw image of flash starting at flash offset 0, with
    the bootloader in the first 128 KiB.
  - The bootloader shall program only the part from offset 128 KiB on, in
    4 KiB sectors (erase, program, read back and verify). The final short
    page is padded with 0xFF.
  - The LED toggles on every page.
  - It shall reject a file that is not larger than 128 KiB, or larger
    than the build's main firmware region (PLT-120).
  - It shall reject an image whose first word at offset 128 KiB is not an
    initial stack pointer in SRAM (byte 3 = 0x20) or whose second word is
    not a reset vector in flash (byte 7 = 0x10). It logs `Invalid firmware
    file, starts with: ...`.
  - USB shall be turned off while flashing.
- **PLT-115** After a successful flash the bootloader shall delete the
  `.bin` file. After a failure it shall rename it to `<name>.bad`, or delete
  it if the rename fails, so it is not retried. It also logs `Copy the
  firmware .zip to the SD card again to retry the update` and writes
  `err.txt`. In both cases it then starts the main firmware.
- **PLT-116** The bootloader shall start the main firmware with a system
  reset request, plus a flag in RAM that sends the reset vector straight to
  the application at flash offset 128 KiB. This guarantees clean
  peripheral state.
- **PLT-117** Updates can also be done over USB: the `b` console command or
  the BOOTSEL button starts the ROM UF2 bootloader, and the user drags the
  build's `.uf2` file onto it.
- **PLT-118** On builds with front panel support the update package may
  also carry the panel firmware (PNL-089).

## 2.11 Flash layout

- **PLT-120** Flash layout:

| Region | Range |
|---|---|
| Bootloader | 0 – 128 KiB |
| Main firmware | up to 1,273,856 bytes from offset 0 on Pico / Pico 2 builds; up to 4 MiB on Ultra builds |
| ROM drive (DSK-) | from the end of the main firmware region to the end of the flash chip; flash size from the JEDEC ID, assumed 2 MiB if that can't be read |

- **PLT-121** ROM drive storage format:
  - A 4 KiB header page followed by the image data.
  - The header starts with the 8-byte magic `ROMDRIVE`, then:
    - SCSI ID (int32, valid 0 to N−1 of the board; another value makes
    the ROM drive use ID from `ROMDriveSCSIID` or, without it, fail to
    activate with a log line);
    - image size in bytes (uint32);
    - block size (uint32);
    - device type (uint32, CFG-030 numbering);
    - 128 reserved bytes.
  - All values are little-endian.
  - Maximum image size is region size minus 4 KiB.
  - After programming, the source file shall be renamed to
    `<name>_loaded`.

## 2.12 Watchdog and crash handling (PLT-WDG)

- **PLT-130** Software watchdog:
  - The main loop, and any long-running operation, shall feed the
    watchdog.
  - The watchdog shall check once per second.
  - After more than 1 s without feeding, it starts pushing pending log
    data to USB from the timer context.
- **PLT-131** After 15 s without feeding:
  - The firmware shall log `WATCHDOG TIMEOUT, attempting bus reset`, along
    with the platform, firmware version, GPIO output, output-enable and
    input registers, the current CDB and bus phase, PHY state and 8 lines
    of stack.
  - It shall then request a SCSI bus reset of its own state: target state
    reset in target mode; host PHY reset (INI-018) in initiator mode.
- **PLT-132** After 30 s without feeding:
  - The firmware shall log `WATCHDOG TIMEOUT, already attempted bus reset,
    rebooting` with the same diagnostics.
  - It writes the log to `err.txt` (PLT-134) and restarts.
- **PLT-133** A command with a declared long duration shall keep the
  watchdog fed for that duration. Examples: initiator START STOP UNIT
  60 s, rewind 120 s.
- **PLT-134** Crash log `err.txt`:
  - On a hard fault or watchdog reboot, the firmware shall re-initialize
    the SD card (up to 10 tries).
  - It then writes the whole retained log buffer, oldest first, to
    `err.txt` in the SD root, truncating any previous file.
  - Skipped in RAW mode.
- **PLT-135** On a hard fault the firmware shall log:
  - `CRASH!`, platform, firmware version, CDB, phase, SP, PC, LR, R0–R3;
  - on RP2350, CFSR, HFSR, MMFAR/BFAR when valid, and decoded causes:
    stack overflow, invalid state, undefined instruction, imprecise or
    precise bus fault, data or instruction access violation;
  - 8 lines of stack.

  Then it writes `err.txt` and flashes the faulting PC on the LED forever:
  32 bits MSB first, each bit as 500 ms off then on for 500 ms (0) or
  1500 ms (1), then 5 s off. USB log output continues.
- **PLT-136** On RP2350, both cores shall have hardware stack-limit
  protection, so a stack overflow causes a fault instead of silent
  corruption. The fault handler shall run on a fresh stack.

## 2.13 Audio outputs (PLT-AUD)

- **PLT-140** Audio output hardware:

| Build | Output |
|---|---|
| v2 S/PDIF builds (Pico W, Pico 2 W) | Consumer S/PDIF, biphase-mark coded, 44.1 kHz 16-bit stereo, on GPIO17 (2023_09a+) or GPIO16 (pre-09a). Generated by a PIO state machine at 128 × 44.1 kHz = 5.6448 MHz bit-cell rate from the 203.2 MHz system clock. |
| Ultra, Ultra Wide | I2S to an external DAC on GPIO37 (BCLK), 38 (WS) and 39 (DOUT). 16-bit stereo at 44.1 kHz, generated by a PIO (block 2 on RP2350). |
| other builds | none |

  Ultra Wide has no S/PDIF output: its GPIO30/31 carry SCSI I/O and C/D.
  CD audio playback behavior is specified in CDR-.
- **PLT-141** At audio setup:
  - S/PDIF builds log `BlueSCSI CD Audio Enabled - Use SPDIF on I2C SCL
    pin`; the RP2350 variant also mentions a DAC.
  - I2S builds log `BlueSCSI CD Audio enabled - requires DAC`.
  - If S/PDIF is not at 203.2 MHz, the firmware shall log `!!! SPDIF
    CONFIGURATION MISMATCH !!!` with advice to remove `SpeedGrade`, and
    disable audio.
  - If `EnableCDAudio` is false, the firmware shall skip audio setup with
    a log line.
- **PLT-142** Output sample = input sample × channel volume (0–255) ×
  `MaxVolume` (0–100) / 25500. A muted channel outputs zero.
- **PLT-143** Sample encoding (S/PDIF biphase coding or I2S volume scaling)
  shall run on core 1, double-buffered, fed by DMA. Audio buffers are
  refilled from the SD card in the main loop.
- **PLT-144** When initiator mode is enabled on an S/PDIF
  build, the S/PDIF state machine and pin shall be released and audio shall
  stay off, because the initiator read accelerator needs that PIO.

## 2.14 Core, PIO and DMA usage

- **PLT-150** Core 1 shall run a dispatcher that runs work items posted
  from core 0. Users:
  - audio encoding (PLT-143);
  - on Ultra Wide, the SCSI DMA buffer-swap and parity interrupt handler,
    which is set up on core 1 and falls back to core 0 with `ERROR: Failed
    to setup core1 SCSI DMA IRQ, falling back to core 0!` if core 1 doesn't
    take it within 1 ms.
- **PLT-151** Flash programming (ROM drive, firmware update) shall block
  core 1 work and interrupts while XIP is off.
- **PLT-152** PIO and DMA resource facts:

| User | Resource |
|---|---|
| SCSI target accelerator | PIO block 0 |
| Initiator read accelerator | PIO 0, state machine 0 |
| SDIO | PIO 1, state machines 0 and 1. On Ultra Wide the PIO GPIO base is set to 16 to reach pins above 31. |
| S/PDIF | a free state machine on PIO 1 |
| I2S | PIO 2, state machine 1 |
| CYW43 Wi-Fi | its own PIO state machine |
| USB background service on RP2040 | lowest interrupt priority, so SCSI DMA and selection interrupts always preempt it |

  The CYW43 driver must not hold PIO 0 state machine 0 when initiator mode
  is active.
- **PLT-153** RAM placement: SCSI fast-path code and lookup tables shall
  run from SRAM, not flash. On RP2040 the 8-bit parity tables live in a
  separate SRAM bank to avoid bus contention.

## 2.15 Performance

- **PLT-160** Throughput targets, measured with sequential `dd` reads from
  Linux:

| Board / clock | Target |
|---|---|
| RP2040 v2 at 125 MHz, Fast-20 negotiated | at least 10.2 MB/s |
| RP2350 at 150–155 MHz | at least 10.8 MB/s |
| RP2350 narrow at ~250 MHz | ~19 MB/s sync |
| RP2040 at ~250 MHz | ~16.7 MB/s sync |
| Initiator imaging | limited by the target; log per-batch kB/s (INI-058) |

## 2.16 Test mode

- **PLT-170** Self-test and manufacturing test features are specified in
  TST- and DIA- (`new-capabilities.md`).

---

## 2.17 Front panel (PNL-)

The front panel is an external ESP32-C3 "open-retro-storage front panel".
Panel firmware v0.5.0 is the pinned counterpart; the wire format of this
section is the one that firmware implements (protocol version 1).

**Terms.** The **panel** is the ESP32 board. It is always the bus master,
has its own display, controls and Wi-Fi web UI, and runs the
open-retro-storage-frontpanel firmware. The **board** is the BlueSCSI
controller, always the bus slave. The **device index** is the SCSI target
ID. Multi-byte wire values are little-endian unless stated.

### 2.17.1 Builds and enabling

- **PNL-001** Panel support shall be built into:
  - Ultra and Ultra Wide (SPI);
  - v2 Pico (RP2040, non-wireless build) (I2C);
  - every v2 Pico 2 build, including wireless and S/PDIF (I2C).
- **PNL-002** The RP2040 wireless and RP2040 S/PDIF builds shall not
  include panel support. The panel needs about 16 KB of static RAM, and on
  the S/PDIF build its clock pin is the S/PDIF output.
- **PNL-003** `[SCSI] EnableFrontPanel` (bool) shall turn the panel link
  on or off on every board. Default: Yes on Ultra and Ultra Wide, whose
  panel SPI pins have no other use; No on v2 boards, where GPIO16/17 are
  shared. When it is off, GPIO16/17 keep their other uses.
- **PNL-004** On Ultra and Ultra Wide, the SPI panel link shall start when
  `EnableFrontPanel` is on.
- **PNL-004a** The firmware shall refuse to enable the I2C panel link, logging
  the reason, when:
  - the board is pre-09a (GPIO17 is the REQ output there);
  - the build is an S/PDIF build (GPIO17 is the S/PDIF output);
  - `DisableI2C` is set (GPIO16/17 are buttons).
- **PNL-005** The link shall be set up once per boot: after SD mount (or
  after the no-card wait has started, PLT-057) and reclocking, before SCSI
  starts. Without an SD card at boot the configuration file is unavailable,
  so the build default of `EnableFrontPanel` applies. Commands that need
  the card report their file errors until a card is inserted (PLT-058).
- **PNL-006** With a non-default `EnableFrontPanel`, the settings dump
  shall show `-- EnableFrontPanel = Yes`.
- **PNL-007** On a build without panel support with `EnableFrontPanel` set,
  the firmware shall log `EnableFrontPanel is set, but this firmware has no
  front panel support` and `-- the front panel needs the Pico (non-network)
  build, or any Pico 2 board`.
- **PNL-008** There shall be no explicit handshake.
  - Liveness and compatibility come from the status reads: the 0x85 and
    0x87 replies start with alive marker 0xA5 and protocol version 1. A
    dead bus reads as all 0x00 or all 0xFF.
  - The protocol version shall increase whenever a shared structure
    changes layout.
- **PNL-009** On the first panel transaction handled, the board shall log
  `Panel SPI: First transaction received - front panel connected` (SPI) or
  `Panel I2C: first write command dispatched (cmd=0x<NN>) - front panel
  connected` (I2C, first write command only).
- **PNL-010** Ultra boards report having no physical eject buttons. The
  panel is the intended control surface.

### 2.17.2 I2C link (v2)

- **PNL-011** The board shall be an I2C slave:
  - controller I2C0, 7-bit address 0x50;
  - SDA GPIO16, SCL GPIO17, internal pull-ups on;
  - set up for 1 MHz Fast-mode Plus. The panel drives the clock.
- **PNL-012** A command is one master write: the 5-byte header (§2.17.4),
  plus the payload for write commands.
- **PNL-013** The response is read in a separate master read transaction.
  Sync responses are prepared in interrupt context when the header write
  ends.
- **PNL-014** For operation-ready (0x81):
  - The next read returns the 3-byte status.
  - If the status is READY with size > 0, the read after that returns the
    async result with no header in between.
  - The async state then returns to IDLE.
- **PNL-015** A read returns at most the header length, capped at 128
  bytes for sync responses and at 4096 for async results. Reads past the
  staged data return 0x00. A sync read never takes data from the async
  result buffer (PNL-029).
- **PNL-016** Write payload bytes beyond 4096 shall be discarded. The
  payload length used is the smaller of the header length and the bytes
  received. A header write shorter than 5 bytes shall be ignored.
- **PNL-017** The board shall compute the payload CRC-16 itself.
- **PNL-018** While an initiator-mode command is in progress (selection to
  bus free), the board shall disable the panel I2C interrupt. When the
  command ends, it clears partial transaction state, drains the receive
  FIFO and re-enables the interrupt. The panel sees NACKs or timeouts
  during that window.
- **PNL-019** At startup the board shall log `Panel I2C: Initializing slave
  (7-bit addr=<n> i2c0, SDA=<n> SCL=<n>)` and `Panel I2C: Initialized
  successfully`.

### 2.17.3 SPI link (Ultra, Ultra Wide)

- **PNL-020** The board shall be an SPI slave: 8-bit frames, MSB first,
  mode 1 (CPOL 0, CPHA 1).
  - Ultra: SPI0; RX (panel → board) GPIO32, CS GPIO33, SCK GPIO34,
    TX GPIO35.
  - Ultra Wide: SPI1; RX GPIO44, CS GPIO41, SCK GPIO46, TX GPIO47.
  - CS has an internal pull-up. Data and clock pins have no pulls.
- **PNL-021** The board shall use two DMA channels (RX, TX) and one DMA
  interrupt: DMA_IRQ_3 on Ultra, DMA_IRQ_0 on Ultra Wide. If it cannot
  claim the channels, it logs `Panel SPI: Failed to claim DMA channels` and
  leaves the panel disabled.
- **PNL-022** Transaction phases, set up back to back from interrupt
  context (CS framing and the header-to-data gap: open question
  OQ-PLT-2):
  1. 5-byte header from the master. The board sends 5 zero bytes at the
     same time.
  2. Read command with non-zero length, other than 0x81: the board sends
     exactly that many bytes. Bytes the master sends are ignored.
  3. 0x81 with non-zero length: the board sends 3 status bytes. If READY
     with size N > 0, it then sends N result bytes, and the state returns
     to IDLE.
  4. Write command with non-zero length: the board receives exactly that
     many payload bytes. Its outgoing bytes are undefined.
  5. Length 0: no data phase.
- **PNL-023** A data phase longer than 4096 bytes shall be refused, and the
  board returns to waiting for a header. A read with length 0 gets no
  response.
- **PNL-024** The CRC-16 of each received write payload shall be computed
  as the payload arrives.
- **PNL-025** On SPI, the panel interrupt shall stay enabled during
  initiator SCSI activity. The measured throughput cost is about 1 %.
- **PNL-026** Startup logs: `Panel SPI: Initializing on GPIO RX=<n> TX=<n>
  SCK=<n> CS=<n>`, `Panel SPI: DMA channels RX=<n> TX=<n>`, `Panel SPI:
  Initialized successfully`.

### 2.17.4 Framing

Header, 5 bytes:

| Offset | Size | Meaning |
|---|---|---|
| 0 | 1 | Command. Bit 7 = 1: read (sync). Bit 7 = 0: write. Bit 6 = 1: async. |
| 1 | 2 | Argument (LE). 0xFFFF = use payload; 0x0000 = unused. |
| 3 | 2 | Data-phase length (LE) |

- **PNL-027** The maximum data phase shall be 4096 bytes.
- **PNL-028** Read commands (0x80–0x87) shall be answered synchronously
  from interrupt context, without touching the SD card or the SCSI bus.
- **PNL-029** Sync responses shall use their own 128-byte buffer, separate
  from the 4096-byte async result buffer. A sync read with a length above
  128 bytes shall return the sync response followed by 0x00 bytes and
  shall leave the async result buffer and state untouched.
- **PNL-030** Write commands (0x42–0x7F, bit 6 set) shall be accepted in
  interrupt context, which sets the state to PROCESSING. They run in the
  main loop.
- **PNL-031** Async state values: 0 IDLE, 1 PROCESSING, 2 READY, 3 ERROR.
  The state byte of 0x81 carries these four values. There is one async
  result buffer.
- **PNL-032** Operation-ready (0x81) returns the state byte, then the
  result size (u16 LE). The size is non-zero only when READY.
- **PNL-033** A command with an empty result reports READY with size 0. A
  protocol-level failure reports ERROR with size 0. Some commands report
  failures as a READY result carrying a status byte instead.
- **PNL-034** The panel shall not send a new write before the previous one
  has left PROCESSING. A write that arrives while the payload buffer is
  busy shall be dropped silently. On SPI, a second zero-length write
  replaces a pending zero-length write.
- **PNL-035** Payload strings shall be NUL-terminated within the payload.
  Unterminated strings shall be refused.
- **PNL-036** Fixed-width response string fields shall be NUL-terminated
  and zero-padded.
- **PNL-037** CRC: CRC-16-CCITT, polynomial 0x1021, initial 0xFFFF, no
  reflection, no final XOR, over the payload only. Checked only for upload
  chunks (0x53).

### 2.17.5 Read commands (synchronous)

| Opcode | Command | Arg | Response |
|---|---|---|---|
| 0x80 | Poll status | – | 1 byte, 0x00 (OK). 0x01–0x03 are reserved by the protocol and not sent. |
| 0x81 | Poll operation ready | – | 3 bytes (PNL-032) |
| 0x83 | Device status | index | 1 byte: 0 no image, 1 loaded |
| 0x84 | Panel firmware info | – | 49 bytes (cached result of 0x50) |
| 0x85 | Playback/target status | index | 75 bytes |
| 0x86 | Command status | – | 4 bytes |
| 0x87 | Initiator summary | – | 45 bytes |

- **PNL-038** For an unknown read opcode, the board shall reply with
  undefined content, count the occurrence, and later log `Panel: Unknown
  read cmd 0x<NN> (<count> occurrences)`. 0x82 is unassigned.
- **PNL-039** 0x83:
  - For an enabled target, report 1 if an image is open, else 0.
  - For index 0 when target 0 is disabled, report 1 if any target has an
    image.
  - Otherwise report 0.
- **PNL-040** 0x85 layout:

| Offset | Size | Field |
|---|---|---|
| 0 | 1 | Alive marker 0xA5 |
| 1 | 1 | Protocol version 1 |
| 2 | 1 | Flags: bit 0 image inserted, bit 1 CD audio playing on this target, bit 2 tray open/ejected |
| 3 | 1 | Disc type: 0 none, 1 data CD (optical target whose first track is data, or without a cue sheet), 2 audio CD (optical target whose cue sheet has only audio tracks), 3 mixed-mode CD (data and audio tracks), 4 hard disk (any other type) |
| 4 | 1 | Audio status of this target as READ SUB-CHANNEL reports it (CDR-52): 0x11 playing, 0x12 paused, 0x13 completed, 0x14 error, 0x15 no status |
| 5 | 1 | Device status: 0 no image, 1 loaded, 6 tray open. 2–5 reserved. |
| 6 | 1 | Operating mode: 0 target, 1 initiator |
| 7 | 1 | Current track number while audio plays or is paused, else 0 |
| 8 | 3 | Current audio position M/S/F (absolute, binary) while audio plays or is paused, else 0 |
| 11 | 64 | Loaded image name |

  The tray-open flag shall be set when the target is enabled, ejectable
  (PNL-065) and ejected. When it is set, the name shall be the image
  waiting behind the open tray.
- **PNL-041** The mode byte shall always be accurate. It is how the panel
  detects initiator mode.
- **PNL-042** 0x85 shall be answered from a per-target snapshot kept by
  the main loop (PNL-098), never from live image state.
- **PNL-043** 0x86 shall return: the last async opcode, the async state
  of PNL-031, progress (0 while PROCESSING; for an upload, received bytes
  × 100 / declared size; 100 once READY or ERROR) and result (0 for READY,
  1 for ERROR, 0 otherwise).
- **PNL-044** 0x87 layout:

| Offset | Size | Field |
|---|---|---|
| 0 | 1 | 0xA5 |
| 1 | 1 | Version |
| 2 | 1 | Mode |
| 3 | 1 | Phase (PNL-093) |
| 4 | 1 | Current ID, 0xFF for none |
| 5 | 1 | Progress 0–100 |
| 6 | 1 | Targets found |
| 7 | 1 | Targets imaged |
| 8 | 2 | Last read speed, kB/s |
| 10 | 1 | Peripheral type |
| 11 | 4 | Sector count |
| 15 | 4 | Sector size |
| 19 | 9 | Vendor |
| 28 | 17 | Product |

  In target mode, everything shall be zero except mode 0 and current ID
  0xFF.
- **PNL-045** 0x87 shall be built only from initiator bookkeeping in RAM,
  so it is available during imaging.

### 2.17.6 Write commands (asynchronous, run in the main loop)

| Opcode | Command | Arg | Payload | Result |
|---|---|---|---|---|
| 0x42 | Directory entry count | – | – | 4 bytes, **big-endian** u32 (the pinned panel firmware reads it big-endian) |
| 0x43 | Entry info | entry index | – | 68 bytes |
| 0x44 | Select entry | s16 index; −1 = parent | optional 1 byte: device index | 1 byte code |
| 0x45 | Current path | – | – | NUL-terminated path |
| 0x46 | Device list | – | – | variable |
| 0x47 | Eject/close | index | – | empty, or ERROR |
| 0x48 | Loaded image status | index | – | 216 bytes |
| 0x49 | Previous image | index | – | empty, or ERROR |
| 0x4A | Next image | index | – | empty, or ERROR |
| 0x4B | Load image by name | – | path, optional 1 byte after the NUL: device index | empty, or ERROR |
| 0x50 | Check panel firmware | – | – | 49 bytes |
| 0x51 | Read panel firmware chunk | chunk index (if payload < 4 bytes) | optional u32 byte offset | ≤ 4096 bytes |
| 0x52 | Start upload | – | size u32, name length u16, name | empty, or ERROR |
| 0x53 | Upload chunk | CRC-16 of payload | 1–4096 bytes | empty, or ERROR |
| 0x54 | Finish upload | – | – | 33 bytes |
| 0x55 | Main firmware status | – | – | 10 bytes |
| 0x56 | Reboot for main firmware update | – | – | empty, then reboot |
| 0x57 | Start download | – | path | 5 bytes |
| 0x58 | Download chunk | chunk index (if payload < 4 bytes) | optional u32 chunk index | ≤ 4096 bytes |
| 0x59 | Initiator status | – | – | variable |
| 0x5A | Delete file | – | path | 1 byte |
| 0x5B | Rename | – | `old\0new\0` | 1 byte |
| 0x5C | Create empty file | – | path | 1 byte |
| 0x5D | Make directory | – | path | 1 byte |
| 0x7F | Reset panel session | – | – | empty |

- **PNL-046** For an unknown write opcode, the board shall log `Panel:
  Unknown write cmd <n>` and set ERROR.
- **PNL-047** Browse cursor:
  - There is one browse cursor. It starts at `/` and holds up to 127
    characters.
  - Panel reset and protocol start-up return it to `/`.
- **PNL-048** Directory listing cache: when the cursor directory changes or
  the cache is invalidated, the board shall read and cache up to 128
  entries in on-card order, as follows.
  - Entry 0 is `..` (a directory) unless the cursor is at `/`.
  - Names starting with `.` and names of 64 characters or more are left
    out.
  - Directories have type 0. Files have type 1.
  - If any `.cue` file is present, `.bin` files are hidden.
  - `bluescsi.ini`, `log.txt`, `lastlog.txt` and `err.txt` are flagged
    0x01 (not loadable).
  - Log lines:
    - after a scan: `Panel: Scanned <path>, found <n> entries`;
    - when cut at 128 entries: `Panel: Directory '<path>' listing
      truncated to 128 entries`;
    - when the directory cannot be opened: `Panel: Failed to open dir
      <path>`.
- **PNL-049** Entry info layout: name (64), type (1: 0 directory, 1 file),
  flags (1), reserved (2). An out-of-range index returns name `(invalid
  index)` with type file.
- **PNL-050** The cache shall be invalidated by a successful finish-upload,
  delete, rename, create-file or make-directory.
- **PNL-051** Device list header: count, max devices (8/16), mode, 0.
- **PNL-052** One 68-byte device list entry per enabled target:
  - index (u16);
  - type (CFG-030 numbering);
  - status (0 no image, 1 loaded, 6 tray open);
  - label of 32 bytes, `SCSI <id> (<T>)`, where T is HD, CD, REM, TAPE,
    MO, FD, NET, ZIP, WiFi or Printer;
  - image name, 32 bytes, truncated to fit.
- **PNL-053** In initiator mode the device list shall be the header only,
  with count 0 and mode 1.
- **PNL-054** Loaded image status (0x48) layout:
  - loaded (1);
  - device type, always 2 = SCSI (0 ATAPI and 1 IDE are reserved);
  - reserved (2);
  - name (64);
  - directory (128), always `/`;
  - image index (u32);
  - total images (u32);
  - C/H/S (u16, u8, u8), always 0;
  - reserved (8).
- **PNL-055** Index and total images in 0x48:
  - Image index is the position in the target's image cycle.
  - For `IMGn` lists, total is found by walking the list once (bounded,
    position restored) and is at least 1.
  - For directory- and prefix-based cycles, total is index + 1.
- **PNL-056** For index 0 with no image on target 0, report the first
  target that has an image. If none has one but images are configured,
  report the name `[SCSI Image]`.
- **PNL-057** In initiator mode, 0x48 shall report no image loaded.
- **PNL-058** Select with −1 goes to the parent (or stays at `/`) and
  returns 0.
- **PNL-059** Select result codes:
  - 0 OK;
  - 1 index out of range;
  - 2 cannot enter directory;
  - 3 device not enabled;
  - 4 image load failed;
  - 5 entry not loadable, logged as `Panel: <name> is not a disc image`.
- **PNL-060** Selecting a directory enters it.
- **PNL-061** Selecting a file loads `<cursor>/<name>` onto the payload's
  device index, or onto the lowest enabled target when there is no
  payload.
  - The board logs `Panel: Loading image <path> to SCSI ID <n>`, then
    `Panel: Image loaded successfully` or `Panel: Failed to load image`.
  - An open optical tray is closed after a successful load, which posts a
    media-change UNIT ATTENTION.
  - A directly loaded `.cue` presents that CD. Later next/eject moves to
    the next sibling `.cue`.
- **PNL-062** Previous and next work only on an enabled target in
  image-directory mode. Otherwise they log the reason and report ERROR.
- **PNL-063** Next uses the next image in the cycle, preferring `.cue` on
  optical targets. Previous walks the cycle once, at most 128 steps, to
  find the predecessor, wrapping to the last image.
- **PNL-064** Load by name:
  - Refuses paths with a `..` component and firmware-owned files.
  - Loads onto the device index given after the path's NUL, or onto the
    lowest enabled target when the payload ends at the NUL.
  - Closes an open optical tray after success.
  - Reports ERROR on failure.
- **PNL-065** The ejectable types shall match the physical button:
  optical, removable, ZIP, floppy, MO and tape. Eject on any other type,
  a disabled target or an empty target shall report ERROR.
- **PNL-066** On optical targets, eject toggles the tray. Opening it
  advances to the next image, preferring `.cue`, and flags a media-removal
  event.
- **PNL-067** On other ejectable types, eject toggles exactly like the
  physical button.

### 2.17.7 Files and panel firmware relay

- **PNL-068** Any path with a component equal to `..` (separator `/` or
  `\`) shall be refused.
- **PNL-069** A file counts as in use if any of these hold:
  - its first data sector matches the start of an open image;
  - the panel's firmware, upload or download handle holds it;
  - it is a directly loaded `.cue` with a matching base name.

  When the sector can't be used, matching falls back to a case-insensitive
  base-name match.
- **PNL-070** The panel firmware image is `/firmware/frontpanel.bin`.
- **PNL-071** 0x50 opens the image and returns 49 bytes: size (u32),
  packed version (u32), SHA-256 (32), available (1), reserved (8).
  - Missing file: available 0, everything else 0, log `Panel: No firmware
    at /firmware/frontpanel.bin`.
  - Present file: log `Panel: Found firmware /firmware/frontpanel.bin,
    size=<n>`.
  - 0x84 returns the cached copy until the next check.
- **PNL-072** Version:
  - Read from the 32-byte string at offset 0x30 of the ESP32 app image:
    optional `v`/`V`, then `MAJ.MIN.PAT`, then optional `-preN` (N ≤ 254).
  - Packed as `MAJ<<24 | MIN<<16 | PAT<<8 | P`, with P = 0xFF for a final
    release and N for a pre-release.
  - 0 if MAJ, MIN or PAT is over 255, or the read fails.
- **PNL-073** The SHA-256 shall be cached, keyed on size and FAT
  modification date and time.
  - Log `Panel: Calculated SHA256 for <path>` when hashed, and `Panel:
    SHA256 cache hit for <path>` (debug) on a hit.
  - The watchdog shall be fed every 64 KiB while hashing.
  - If the RP2350 hardware SHA engine is busy with an upload, the hash is
    zeros, logged as `Panel: SHA256 hardware busy, skipping firmware hash`
    and `Panel: SHA256 calculation failed`.
- **PNL-074** 0x51 returns up to 4096 bytes from the given byte offset
  (default arg × 4096). The byte offset (0x51) and the chunk index (0x58)
  are the addressing the pinned panel firmware uses for each command. An offset past the end, or an I/O error, reports
  ERROR.
- **PNL-075** The board shall never flash, check or reboot the panel. The
  panel decides for itself from the version and hash.
- **PNL-076** Start upload (the u32 size limits uploads to less than
  4 GiB):
  - The name length must be 1–63 and fully present, otherwise `Panel:
    Invalid filename length` and ERROR. A payload under 6 bytes logs
    `Panel: Invalid upload start payload size` and ERROR.
  - A leading `/` makes the name an absolute path. Otherwise the file goes
    in `/shared/<name>`, creating `/shared` if needed.
  - Traversal paths and in-use files are refused.
  - The file is created or truncated, logging `Panel: File upload started:
    <path> (<n> bytes)`.
- **PNL-077** Upload chunk: 1–4096 bytes, appended in order. If the header
  argument isn't the payload's CRC-16, the board logs `Panel: Chunk CRC
  mismatch expected=… computed=… size=…`, reports ERROR and writes
  nothing.
- **PNL-078** Finish upload: sync and close, then return a code byte plus
  the SHA-256 of all received bytes.
  - Code 0 means the declared size was reached and the data was hashed.
  - Otherwise code 3 with a zero hash.
  - Codes 1, 2 and 4 are reserved.
- **PNL-079** An upload idle for 60 s shall be abandoned, logging `Panel:
  Abandoned file upload timed out, releasing SHA-256 and file handle`.
- **PNL-080** Uploads of 512 MiB or more shall still hash correctly.
- **PNL-081** Start download: close any earlier download, open the path,
  and return a code (0 OK, 1 not found/bad path, 2 file too large: 4 GiB or
  more, which the u32 size cannot express) and the size (u32, 0 for codes
  1 and 2). Log `Panel: File download started: <path> (<n> bytes)`.
- **PNL-082** Download chunk:
  - Returns up to 4096 bytes at chunk index × 4096. Past the end, with no
    download active, or on an I/O error it reports ERROR.
  - The download closes after the chunk that reaches end-of-file.
  - An idle download closes after 60 s, logging `Panel: Idle file download
    timed out, releasing file handle`.
- **PNL-083** Delete result:
  - 0 OK;
  - 1 not found;
  - 2 in use;
  - 3 I/O error;
  - 4 bad path.
- **PNL-084** Rename result:
  - 0 OK;
  - 1 source missing;
  - 2 destination exists;
  - 3 source in use;
  - 4 I/O error;
  - 5 bad path.
- **PNL-085** Create-file result and make-directory result, same codes for
  both:
  - 0 OK;
  - 1 exists;
  - 2 bad path;
  - 3 I/O error.

  Every outcome logs a `Panel: …` line naming the path.
- **PNL-086** 0x55 returns 10 bytes:
  - current version packed as `(YYYY−2000)<<16 | MM<<8 | DD` from the
    firmware version;
  - available version 0;
  - progress 0;
  - result 0.
- **PNL-087** 0x56 logs `Panel: Firmware update requested, rebooting...`,
  posts an empty READY result, and reboots about 2 s later. A main
  firmware update from the panel is an update package uploaded to the SD
  root with 0x52–0x54 followed by 0x56; the reboot applies it (PLT-110).
- **PNL-088** 0x7F returns the cursor to `/`, closes all panel file
  handles, clears the snapshot, logs `Panel: Reset` and completes as READY
  with size 0.
- **PNL-089** Panel firmware in the update package:
  - On panel builds, when processing an update package (PLT-110), the board
    shall first look for a stored entry named exactly
    `bluescsi-frontpanel.bin`.
  - If found, it creates `/firmware` if needed, writes the entry to
    `/firmware/frontpanel.tmp`, deletes the old `/firmware/frontpanel.bin`
    and renames the temporary file to that name.
  - On failure the temporary file is deleted and the old image is kept.
  - Log lines:
    - `Extracted front panel firmware to /firmware/frontpanel.bin`;
    - `No front panel firmware (bluescsi-frontpanel.bin) in package`;
    - `Failed to open /firmware/frontpanel.tmp for front panel firmware`;
    - `Failed to move front panel firmware to /firmware/frontpanel.bin`.
- **PNL-090** This extraction shall run whether or not a panel is present.
  If the package has no image for the board, the package stays on the card
  and the extraction repeats at every boot.
- **PNL-091** One panel image shall serve both transports. The panel
  detects I2C or SPI at runtime.
- **PNL-092** Release packaging:
  - The release package shall include `bluescsi-frontpanel.bin`, stored,
    from the pinned panel release.
  - The packager rejects the file unless its first byte is 0xE9 (ESP32
    image magic).
  - Text in the package that names the panel entry shall name it
    `bluescsi-frontpanel.bin`.
  - A release build fails if the pinned asset can't be downloaded.

### 2.17.8 Initiator reporting to the panel

- **PNL-093** Phase values:
  - 0 idle: target mode, or initiator mode before the first probe;
  - 1 scanning;
  - 2 imaging;
  - 3 complete: every ID 0 to N−1 other than the initiator's own imaged or
    skipped. Logged once as `Initiator: all SCSI IDs imaged - imaging
    complete`, after which probing stops;
  - 4 error: imaging cannot proceed because no usable SD card is present
    (INI-003).
- **PNL-094** Per-target status values: 0 not found, 1 found, 2 imaging,
  3 done, 4 error/skipped. Each value shall be produced in its state.

  Skip reasons:
  - 0 none;
  - 1 capacity ≥ 4 GiB on a card that isn't exFAT;
  - 2 unsupported peripheral type;
  - 3 file exists and `InitiatorImageHandling` = 0;
  - 4 out of numbered names;
  - 5 not enough SD space.

  The last sense key, ASC and ASCQ after a failed read shall be recorded,
  and cleared when the target is found again.
- **PNL-095** 0x59 layout:
  - A 42-byte header:
    - phase (1);
    - current ID (1), 0xFF if none;
    - own ID (1);
    - targets found (1);
    - targets imaged (1);
    - imaged bitmask for IDs 0–7 (1), including its own bit;
    - last speed in kB/s (2), 0 when idle;
    - image path (32);
    - imaged bitmask for IDs 8–15 (1), 0 on narrow buses;
    - reserved (1).

  In target mode the header shall report phase 0 and current ID 0xFF.
  - Then, for each ID other than its own with status ≠ 0, a 50-byte entry:
    - ID, peripheral type, ANSI version, status (1 byte each);
    - sector count, sector size, sectors done, bad sectors (u32 each);
    - vendor (9), product (17);
    - sense key, ASC, ASCQ, skip reason (1 byte each).

  This layout is shared byte-for-byte with the panel firmware.
- **PNL-096** The panel shall use 0x87 for live progress and 0x59 for
  per-target detail, which may lag.

### 2.17.9 Timing and concurrency

- **PNL-097** Panel write commands shall not run while the target-mode bus
  is busy: any phase other than bus free, or a selection that is pending.
  They run once the bus is free.
- **PNL-098** The main loop shall refresh the per-target snapshot only
  while the bus is idle:
  - presence, loaded, ejected and type on every pass;
  - image names every 250 ms, and immediately when a target becomes
    loaded.
- **PNL-099** The 60 s upload and download reclaim shall run from that
  refresh.
- **PNL-100** In initiator mode, panel work (including deferred writes)
  shall run between SCSI commands and inside initiator delay loops.
  - The initiator flags the bus busy from selection to bus free and polls
    the panel at the end of each command.
  - On SPI the panel interrupt stays active (PNL-025). On I2C it is
    suspended during each command (PNL-018; open question OQ-PLT-4).
- **PNL-101** The SPI panel interrupt shares priority with the SCSI DMA
  buffer-swap interrupt. Its interrupt-context work shall be limited to
  DMA setup and capturing the CRC.
- **PNL-102** Panel code shall run from flash and shall not slow the SCSI
  fast path.

---

# 3. Initiator mode (INI-)

## 3.1 Enabling

- **INI-001** Initiator mode shall be enabled when any of these holds:
  - `[SCSI] InitiatorMode = Yes`;
  - on Ultra boards, the INITIATOR switch is on (CFG-121);
  The MSC variant (§3.6) is chosen by `InitiatorMSC` or the Ultra USB
  INITIATOR switch, but only once initiator mode is enabled by one of the
  above. The board must support initiator mode: v2 boards from 2023_09a on, and
  Ultra boards. Otherwise the firmware logs `SCSI Initiator Mode requested
  but not supported.` and stays in target mode.
- **INI-002** When initiator mode starts:
  - the firmware shall log `SCSI Initiator Mode`;
  - log the initiator ID (`InitiatorID set to ID <n>`; a value above N−1
    logs an "illegal value" message and uses 7);
  - switch the GPIOs to initiator directions (§2.3);
  - perform a bus reset (INI-018);
  - show blink code 1.
  In initiator mode, no target devices are configured and the RAW fallback
  is suppressed. On v2 boards, `DisableI2C` and automatic eject-button
  assignment are skipped.
- **INI-003** The SD card is needed for imaging. Without one, the firmware
  shall log `No SD card detected, imaging to SD card not possible` and keep
  retrying the mount every 5 s. Imaging starts once a card is present.
- **INI-004** Builds with front panel support report initiator progress to
  the panel (§2.17.8).

## 3.2 Bus-level behavior

- **INI-010** Selection:
  1. The initiator shall wait until BSY and SEL have both been negated for
     at least a bus settle delay plus a bus free delay (1.2 µs, SCSI-2
     5.7.4, 5.7.6, 6.1.1), then release all outputs and assert BSY.
  2. It shall watch the data bus for 10 µs. If any data bit is asserted
     (another device arbitrating), it shall back off: log `bus is busy`
     (debug), release everything, and report "no response". It always
     yields to other initiators.
  3. It shall assert SEL, wait 5 µs, drive the target and initiator ID
     bits onto the data bus, wait 5 µs, then release BSY.
  4. It shall wait up to 250 ms, polling every 100 µs, for the target to
     assert BSY. With no response it releases all signals and reports "no
     response".
  5. On response it shall release the data bus and then SEL.

  Selection is always done in 8-bit mode. The boards drive the data bus
  as a whole through one direction-controlled transceiver, so they cannot
  assert only their own ID bit during arbitration; SCSI-2 priority
  arbitration (SCSI-2 6.1.2) is therefore not performed. Instead the
  initiator yields whenever another device is on the bus (step 2), which
  makes it safe on buses with other initiators and makes it lose every
  contention.
- **INI-011** With `InitiatorIdentify` on (default), ATN shall be asserted
  before selection.
  - In the first MESSAGE OUT phase, the initiator shall negate ATN before
    the byte's ACK, then send IDENTIFY 0x80 (LUN 0, no disconnect
    privilege).
  - Further MESSAGE OUT phases in the same command shall send NO OPERATION
    (0x08).
  - If the target goes straight to COMMAND, ATN shall be negated and the
    command sent.
  Informative: SCSI-3 targets reject commands selected without IDENTIFY.
- **INI-012** Phase detection:
  - A phase shall be accepted only while REQ is asserted. It shall be
    sampled twice, 1 µs apart; both samples must agree with REQ asserted.
  - Phases with MSG asserted and C/D negated are invalid and ignored.
  - Rejected samples shall count as "bus busy". The first 20 misreads, and
    every 100th after that, are logged at debug level.
- **INI-013** Bus free shall be detected when C/D, I/O, MSG and REQ have all
  been negated for more than 100 µs and BSY is negated. On Ultra boards,
  the initiator output buffers shall be turned off and the firmware waits
  20 µs before sampling BSY (INI-102).
- **INI-014** Asynchronous handshake (target to initiator):
  1. Wait for REQ.
  2. Latch the data.
  3. Assert ACK.
  4. Wait for REQ to be negated.
  5. Negate ACK.

  Initiator to target:
  1. Wait for REQ.
  2. Drive the data.
  3. Wait at least 100 ns of setup time.
  4. Assert ACK.
  5. Wait for REQ to be negated.
  6. Release the data.
  7. Negate ACK.

  Each wait shall end early on a reset request. Writes shall stop when the
  target leaves the phase: I/O asserted, or C/D or MSG changed.
- **INI-015** Received data shall be parity-checked (odd parity). A parity
  error shall fail the transfer, which then returns zero bytes.
  `InitiatorParity = No` shall turn this check off and log `Initiator Mode
  Skipping Parity Check.`.
- **INI-016** Reads with an even length into an even address should use a
  hardware-accelerated receive path. It shall be functionally the same as
  INI-014.
  - It aborts if no byte arrives for 10 s, if a reset is requested, or if
    the phase changes.
  - It confirms a phase change with up to 100 samples 100 µs apart (about
    10 ms) before aborting.
  - Byte-by-byte reads shall give up waiting for REQ after 10 s.
- **INI-017** Command execution:
  1. Select.
  2. Loop over phases until bus free or COMMAND COMPLETE:
     - MESSAGE IN: read one byte. COMMAND COMPLETE (0x00) ends the command;
       other bytes are ignored.
     - MESSAGE OUT: see INI-011.
     - COMMAND: send the CDB.
     - DATA IN / DATA OUT: transfer the buffer at the negotiated width. A
       data phase with no buffer is an error (status −3). A short transfer
       is an error (status −2).
     - STATUS: read the status byte.
  3. Negate ATN and wait for bus free.

  The command returns the status byte, or −1 if there was no selection
  response. The watchdog shall be kept fed for the command's declared
  timeout (default 30 s).
- **INI-018** Bus reset:
  1. Release all outputs.
  2. Assert RST for 2 ms.
  3. Release RST.
  4. Wait 250 ms.

  This is done when initiator mode starts, and whenever a reset has been
  requested (by the watchdog, PLT-131) before the next command, logging
  `Executing BUS RESET after aborted command`. On Ultra boards the RST
  output GPIO (29 on Ultra, 36 on Ultra Wide) shall be configured as an
  output in initiator mode; it is active-high at the GPIO (PLT-025,
  PLT-030), and the release path shall drive it low. v2 boards have no RST
  driver: there the firmware shall skip steps 2–3, log `Bus reset not
  possible on this board`, release all signals and wait for bus free
  (INI-019).
- **INI-019** Waiting for bus free after a command:
  - Release all signals and wait for BSY to be negated.
  - If the target asserts REQ while still busy, read and discard bytes
    (dummy ACK cycles), for up to 10 s in total. Some drives ask for extra
    bytes after READ(6). Debug logs `---- Target requested <n> extra bytes
    after command complete`.
  - If BSY is held for more than 10 s, the firmware shall log `Target is
    holding BSY for unexpectedly long, running reset.` and do a bus reset.

## 3.3 Imaging loop

- **INI-030** The firmware shall work through IDs 0 to N−1 in round-robin
  order. It skips its own ID and IDs already marked as imaged. Before each
  probe it waits 1 s (still serving USB, panel and LED) and logs `Scanning
  SCSI ID <n>`.
- **INI-031** Probe sequence for a target:
  1. TEST UNIT READY, up to 2 attempts.
     - On CHECK CONDITION, the firmware shall send REQUEST SENSE.
       - UNIT ATTENTION: send INQUIRY to clear it.
       - NOT READY: send START STOP UNIT (start), except in MSC initiator
         mode.
     - No response to selection ends the probe.
  2. START STOP UNIT with Start = 1 and Immed = 0, timeout 60 s.
     - If it fails with NOT READY, wait 1 s and send STOP (Immed = 1),
       which helps drives that only start after being stopped.
     - The probe continues only if both step 1 and step 2 succeed.
  3. Ultra Wide only: bus width negotiation (INI-034).
  4. READ CAPACITY(10). Sector count = last LBA + 1.
  5. INQUIRY with allocation length 36.
  The LED shall be on during the probe.
- **INI-032** If READ CAPACITY fails but steps 1 and 2 succeeded, the
  firmware shall log `Possibly SCSI-1 drive? Attempting to read up to
  1 GB.` and assume 512-byte sectors, 2,097,152 sectors, and at most 128
  sectors per transfer.
- **INI-033** The firmware shall log:
  - capacity (`SCSI ID <n> capacity <sectors> sectors x <size> bytes`,
    `Drive total size is <n> MiB`);
  - SCSI version;
  - `[SCSI<n>]` with Vendor, Product and Version from INQUIRY;
  - `SCSI Device Type = <name>`.
- **INI-034** Bus width (Ultra Wide):
  - After a successful start, the initiator shall send IDENTIFY plus a
    WIDE DATA TRANSFER REQUEST for `InitiatorBusWidth` (default 1 =
    16-bit), in a select-with-ATN message exchange.
  - If the target agrees to the same width, the initiator shall confirm it
    with an INQUIRY at that width.
  - If the target refuses, answers with another width, doesn't answer, or
    the INQUIRY fails, the initiator shall send IDENTIFY + SDTR (offset
    0) + WDTR (8-bit) to reset the target to 8-bit asynchronous and use
    8 bits.
  - If `InitiatorBusWidth` is set explicitly in the ini file and the
    requested width isn't reached, the firmware shall log `-- Refusing to
    connect at lower bus width` and not image that target.
  - Synchronous transfer is never negotiated in initiator mode.
- **INI-035** Peripheral types (INQUIRY byte 0, bits 0–4):

| Type | Treatment |
|---|---|
| 0x00 direct access | Disk, or Removable when the RMB bit is set |
| 0x05 CD/DVD | Optical |
| 0x07 optical memory | MO |
| 0x01 sequential (tape) | Tape imaging (INI-090), or DAT audio capture with `AudioMode` (INI-091) |
| 0x04 write-once | Imaged as a direct-access device |
| 0x08 media changer | Imaged as a direct-access device |
| 0x0C disk array | Imaged as a direct-access device |
| any other | Skipped: `SCSI Peripheral device type id <t> unsupported. Skipping this device`; marked imaged |

  Types 0x04, 0x08 and 0x0C log `No specific handler for the device
  type, treating as Direct Access Device.`
- **INI-036** If the image would be 4 GiB or larger (more than 0xFFFFFFFF
  bytes, the FAT32 maximum file size) and the card isn't exFAT, the
  firmware shall log that the target is too large for the file system,
  advise exFAT, and mark the target imaged (skipped). Log messages shall
  not describe a partial image of such a target.
- **INI-037** READ command selection:
  - Unless `InitiatorUseRead10` is set, the firmware shall test READ(10)
    by reading LBA 0, 1 sector. Success means READ(10) is used.
  - Otherwise it uses READ(6), with at most 256 sectors per command.
  - READ(10) commands carry at most 512 sectors.
  - Both limits are further capped at 64 KiB / sector size.
  - READ(6) is used only when the LBA is below 0x1FFFFF and the count is
    256 or less; otherwise READ(10) is used.
  - Any sector size reported by READ CAPACITY shall be supported, e.g. 520
    or 2048.

### 3.3.1 Output files

- **INI-040** Output file name: `<PP><i>0_imaged<suffix><ext>` in the SD
  root, where `<i>` is the target's ID character.

| Device | PP | ext |
|---|---|---|
| Disk (fixed) | `HD` | `.hda`, or `.vhd` with VHD output (§3.5) |
| Optical | `CD` | `.iso` |
| MO | `MO` | `.img` |
| Removable direct access | `RM` | `.img` |

  Examples: `HD20_imaged.hda`, `CD30_imaged(1).iso`.
- **INI-041** For removable media (RMB bit set), `<suffix>` shall include
  `(k)`, where k counts media imaged from that ID since boot, starting at 1.
  After imaging, the medium shall be ejected (INI-052). The ID is not
  marked imaged, so the next inserted medium is imaged as `(k+1)`.
- **INI-042** If the file already exists, `InitiatorImageHandling` decides:
  - **0**: log that the file exists, mark the ID imaged, skip.
  - **1** (default): try `<base>-002<ext>` through `<base>-999<ext>`
    (`<base>(k)-NNN<ext>` for removable media), using the first free name.
    If all are taken, log `Max images created from SCSI ID <n>, skipping
    image creation` and mark the ID imaged.
  - **2**: delete the existing file and log it.
  - Any other value: log `InitiatorImageHandling is set to, <v>, which is
    invalid` once and image nothing.
- **INI-043** If the card's free space is less than the image size (plus
  512 bytes for VHD), the firmware shall log `SD Card only has <n> MiB -
  not enough free space to image SCSI ID <id>` and mark the ID imaged.
- **INI-044** The output file shall be created, or truncated if it
  exists. On exFAT it shall be preallocated to full size; on FAT32 it
  shall not be, so an interrupted copy can't leave a full-size file of
  stale data. If the file can't be created, the firmware shall log `Failed
  to open file for writing: <name>` and try again on the next pass (open
  question OQ-PLT-7).
- **INI-045** Imaging start shall be logged as `Starting to copy drive data
  to <name>`.

### 3.3.2 Copy loop

- **INI-050** Copy loop:
  - Read batches of up to the per-command maximum (INI-037) and write each
    batch to the file in order.
  - Each successful batch shall flush the file and log `SCSI read
    succeeded, sectors done: <done> / <total> speed <kB/s> kB/s - <pct>%`.
  - SCSI reading and SD writing shall overlap: while one part of a 64 KiB
    ring buffer is written to the card, the next part is read from the
    bus.
  - SD writes shall be whole multiples of the least common multiple of the
    sector size and 512 where possible. Example: 33,280 bytes for 520-byte
    sectors.
- **INI-051** Error handling, applied by default:
  - A read that fails or comes back incomplete shall be logged (`Failed to
    transfer <n> sectors starting at <lba>`). The firmware then retries:
    up to `InitiatorMaxRetry` times (default 5), 400 ms apart, logging
    `Retrying.. <k>/<max>`, rewinding the file to the batch start each
    time.
  - From the second retry of a multi-sector batch on, that range shall be
    read one sector at a time (`Multiple failures, retrying
    sector-by-sector`).
  - When the retries run out, the firmware shall skip one sector (`Retry
    limit exceeded, skipping one sector`), count it as bad and move the
    file position past it. The skipped sector's content in the file is
    left as zero or preallocated data.
  - After a failed command or transfer, REQUEST SENSE shall be sent. The
    firmware logs the 18-byte sense data, sense key, ASC and ASCQ, and a
    line `-- <command> on target <n> failed with status <s> and sense_key
    <k> (<name>)`.
  - A CHECK CONDITION whose sense key is RECOVERED ERROR or UNIT ATTENTION
    shall count as success.
- **INI-052** Completion:
  - The firmware shall send START STOP UNIT with Start = 0, Immed = 1.
    For removable media it also sets LoEj (eject), logging `Ejecting media
    on SCSI ID: <n>`.
  - It shall log `Finished imaging drive with id <n>`, plus `NOTE: There
    were <n> bad sectors …` when any sector was skipped.
  - For non-removable targets it logs that the ID is marked imaged and will
    not be asked again, and does so.
  - For VHD output it then appends the VHD footer (§3.5).
  - Finally it closes the file.
- **INI-053** Once every ID other than its own has been imaged or skipped,
  the initiator shall stop probing, log `Initiator: all SCSI IDs imaged -
  imaging complete` once, and report phase "complete" to the front panel
  (PNL-093). It keeps serving USB, the panel and the LED.
- **INI-055** If `[SCSIn] InitiatorStartSector` is set for the target, the
  copy shall start at that LBA. It is logged as `Using Alternate Start
  Sector <lba> For SCSI ID <n>`. The file offset for that LBA is open
  question OQ-PLT-6.

### 3.3.3 LED and logging

- **INI-060** While copying, the LED shall show progress: in each 256 ms
  period it is on for (done / total) × 256 ms, clamped to 50–206 ms. The LED
  shall keep updating during delays and between commands.
- **INI-061** The log shall be saved to the card at most once per second
  while imaging (PLT-073).

## 3.4 Data integrity rules

- **INI-070** Data written to the image shall be exactly the bytes received
  in the DATA IN phase, in LBA order. The image shall start at LBA 0, or at
  `InitiatorStartSector`.
- **INI-071** A transfer counts as successful only when:
  - all expected bytes were received;
  - no parity error occurred (unless parity checking is off);
  - the SD write succeeded;
  - the status was GOOD, or CHECK CONDITION with RECOVERED ERROR or UNIT
    ATTENTION.

## 3.5 VHD output

- **INI-075** With `InitiatorVHD = Yes`, a non-removable direct-access
  target with 512-byte sectors shall be written as `.vhd`. The raw sectors
  are followed by a 512-byte fixed-disk VHD footer, logging `VHD output
  enabled for SCSI ID <n>`. Targets with other sector sizes shall be
  written raw as `.hda`, logging `WARNING: VHD requested but drive uses <n>
  -byte sectors (VHD requires 512). Writing raw .hda instead.`
- **INI-076** VHD footer contents (big-endian):

| Offset | Size | Value |
|---|---|---|
| 0 | 8 | cookie `conectix` |
| 8 | 4 | features 0x00000002 |
| 12 | 4 | version 0x00010000 |
| 16 | 8 | data offset 0xFFFFFFFFFFFFFFFF |
| 24 | 4 | timestamp 0 |
| 28 | 4 | creator application `bsci` |
| 32 | 4 | creator version 0x00010000 |
| 36 | 4 | creator OS `Wi2k` |
| 40 | 8 | original size = image byte count |
| 48 | 8 | current size = image byte count |
| 56 | 4 | geometry C (u16), H (u8), S (u8), per the Microsoft VHD specification's geometry algorithm |
| 60 | 4 | disk type 2 (fixed) |
| 64 | 4 | checksum = one's complement of the byte sum of the footer with this field zero |
| 68 | 16 | unique ID, generated deterministically from SCSI ID and size |
| 84 | 1 | saved state 0 |
| 85 | 427 | zero |

  The firmware logs `VHD footer written successfully` or `WARNING: Failed
  to write VHD footer`.

## 3.6 USB MSC initiator

- **INI-080** If `InitiatorMSC = Yes`, or on Ultra the USB INITIATOR switch
  is on, initiator mode shall expose SCSI targets as USB mass-storage LUNs
  instead of imaging them.
  1. The firmware waits `InitiatorMSCInitDelay` ms (default 300; a
     non-default value is logged). This lets the USB serial console attach
     first.
  2. It logs `Entering USB MSC initiator mode` and `SCSI Initiator:
     activating USB MSC mode`.
  3. It logs the prefetch depth or that read-only mode is on.
  4. It scans for targets.
  On boards with a wireless module, the status LED shall be turned off in
  this mode. The CYW43 LED access conflicts with USB servicing.
- **INI-081** Target scan:
  - For each ID except its own, the firmware shall send INQUIRY. A target
    that answers becomes the next LUN, in ID order. Empty removable drives
    are included.
  - It then sends TEST UNIT READY and, if ready, READ CAPACITY and the
    READ(10) test (INI-037).
  - It logs `Found SCSI drive with ID <n>: <vendor> <product> (<DISK |
    REMOVABLE | CD-ROM | MO | OTHER>) capacity <n> MB`.
  - If the target is ready but READ CAPACITY fails, it assumes 1 GB of
    512-byte sectors with READ(6).
  - If the target is not ready, it logs `- no media present` and records
    capacity 0.
  - START STOP UNIT shall not be sent during the scan.
  - The total is logged: `SCSI Initiator: found <n> SCSI drives`.
  - With no target found, the scan shall repeat every 5 s.
- **INI-082** USB MSC command mapping per LUN:
  - **INQUIRY**: passed through to the target. Vendor, product and
    revision come from the target's INQUIRY data.
  - **Writability**: the firmware shall send MODE SENSE(6) with DBD and
    allocation length 4. The LUN is write-protected when header byte 2
    bit 7 is set, or when `InitiatorMSCReadOnly` is on.
  - **TEST UNIT READY**: as INI-031 step 1, without START STOP UNIT.
  - **READ CAPACITY**: sent to the target. On failure or a zero count, the
    last good capacity shall be returned, so the host doesn't see the
    device flap to 0 blocks while media loads. A successful capacity is
    stored.
  - **START STOP UNIT**: passed through with Start, power condition and
    LoEj. LoEj shall be sent only to removable devices (CD, MO,
    direct-access with RMB), logging `Loading removable media` or
    `Ejecting removable media`.
  - **Other commands**: the CDB is passed through. CDB length comes from
    the opcode group: 6, 10, 10, 6, 16, 12, 6, 6.
  - **READ(10) from the host**: becomes READ(6) or READ(10) to the target
    (INI-037 rules), using the target's sector size.
  - **WRITE(10) from the host**: becomes WRITE(6) or WRITE(10) to the
    target, following the READ(10) choice. Refused when read-only,
    logging `--- Refusing host write request, InitiatorMSCReadOnly is
    set.`.
  - A status of RECOVERED ERROR or UNIT ATTENTION shall count as success.
    Other errors shall be logged and reported to the host as failures.
- **INI-083** Read-ahead:
  - After serving a host read, the firmware shall schedule a read-ahead of
    `InitiatorMSCPrefetchSectors` (default 32) sectors following it. The
    read-ahead is limited by the 64 KiB buffer and the end of the disk.
  - The main loop performs it while USB transfers the previous data.
  - Later host reads shall be served from the read-ahead buffer when it is
    for the same target, the same sector size and covers the LBA. The
    buffer is not re-fetched while it still covers the next LBA.
  - A host write shall invalidate the read-ahead.
  - If a read-ahead fails, read-ahead shall stay off for (window size +
    64) host reads, logging `Prefetch of sector <lba> + <n> failed: status
    <s>`.
  - `InitiatorMSCDisablePrefetch` turns read-ahead off.
- **INI-084** Sector sizes larger than the 512-byte USB transfer chunk,
  e.g. 2048-byte MO or CD media:
  - Reads shall fetch the whole sector (plus read-ahead where possible)
    into the buffer and hand it to USB in chunks. If a multi-sector fetch
    fails, retry with a single sector.
  - Writes shall gather chunks for one sector in order and write the
    sector once complete. A chunk out of sequence logs `USB write chunk out
    of sequence at LBA <lba> offset <o>` and fails.
  - No callback shall return zero bytes; the USB stack retries that
    forever and starves the watchdog.
- **INI-085** Every `InitiatorMSCStatusInterval` ms (default 5000; 0 = off),
  the firmware shall log `USB MSC: <n> commands, <kB/s> kB/s` when commands
  were handled. The LED shall be on during each target access.
- **INI-086** USB MSC initiator mode shall not need an SD card, and SD
  hot-plug handling shall be off in this mode. When it is selected by a
  hardware switch, it shall start without a card (PLT-057).

## 3.7 Tape imaging and DAT audio

Both are candidate features (see the introduction).

- **INI-090** Tape imaging (sequential device, type 0x01):
  - The probe shall skip READ CAPACITY and send READ BLOCK LIMITS (0x05)
    instead. Maximum = bytes 1–3, minimum = bytes 4–5. Equal values mean
    fixed-block mode.
  - Output name `TP<i>0_imaged.tap`, a SIMH TAP image (TAP-40): each
    record as a 4-byte little-endian length, the data padded to an even
    length, and the length again; each filemark as a zero length word; an
    end-of-medium marker (`FFFFFFFF`) after end of data. No space check; no
    preallocation.
  - Before reading, MODE SELECT(6) shall select variable-block mode and the
    density. The parameter list is 12 bytes: header `00 00 10 08`, block
    descriptor `<density> 00 00 00 00 00 00 00` (block length 0 selects
    variable-block mode, SCSI-2 10.3.3). The density comes from `[SCSI]
    Density`; default 0x00 (the drive's default density).
  - Reads shall be variable-block READ(6) commands with the transfer
    length in bytes. On a drive reporting min = max (fixed-block only),
    reads shall be fixed-block READ(6) commands (FIXED = 1) of whole blocks
    of that length.
  - Each read shall append one record (the bytes transferred) to the
    image; a read ending with FILEMARK appends its data, then a filemark.
  - BLANK CHECK after data has been read marks the end of data and ends
    imaging. BLANK CHECK before any data logs `Reload Tape!` and fails.
  - A read ending with FILEMARK set is not an error: the filemark is
    already passed (SCSI-2 10.2.4), and reading continues with the next
    tape file.
  - Other errors shall log the sense key, ASC/ASCQ and the FILEMARK and EOM
    bits, then SPACE (0x11) over one block and continue.
- **INI-091** DAT audio mode (`[SCSI] AudioMode = Yes`):
  - For DDS/DAT drives, the firmware shall skip READ CAPACITY. It reads
    frames of `AudioFrameSize` bytes (default 5822) with variable-length
    READ(6), assuming an unknown length.
  - Before reading it shall set audio mode with MODE SELECT(6), density
    0x80 (0x13 = DDS data mode), check it with MODE SENSE(6) (12 bytes,
    density at byte 4), log the position from READ POSITION (0x34) and
    REWIND (0x01, 120 s timeout).
  - One frame shall be read per command.
  - For each frame (5820 bytes or more), the firmware shall decode
    timecodes from the DAT subcode area, all BCD:
    - program time h:m:s:f at offsets 0x1683–0x1686;
    - absolute time at 0x168B–0x168E;
    - date/time Y M D h m s at 0x16A1–0x16A6.
    - It shall also read the interpolation flags at 0x16BB: bit 6 left,
      bit 5 right, both = both channels, neither = good frame.
  - It shall log each frame's ABS and PRG time and interpolation
    counters.
  - A frame whose absolute time, program time and date-hour are all zero
    is a null frame. After `InitiatorMaxNullFrames` (default 300; 0 = off)
    consecutive null frames, capture ends (`Consecutive null frame maximum
    reached, ending capture`).
  - BLANK CHECK with ASC/ASCQ 00/05 (end of data) ends capture normally
    (`End of data detected on tape`).
  - At the end, the firmware shall log the interpolation and good/total
    frame statistics and truncate the file to the data written.
  - Sense errors shall be logged with decoded sense key and ASC/ASCQ text.

## 3.8 Hardware limitations in initiator mode (INI-HW)

- **INI-100** v2 boards have no ATN output. The pin assigned to it (GPIO29)
  is not connected to the bus: it is VSYS sense on Pico and the CYW43 clock
  on W modules.
  - Selection with ATN and IDENTIFY (INI-011) therefore has no effect on
    v2. Targets see a selection without ATN and go straight to COMMAND,
    which INI-011 handles.
  - The firmware shall not drive GPIO29 as an output, which would fight
    the Wi-Fi chip on W modules.
  - SCSI-3 targets that require IDENTIFY cannot be imaged from v2 boards.
- **INI-101** Shared pins on v2: in initiator mode, the GPIOs used for
  target outputs are read as initiator inputs, and the reverse:
  - GPIO18: SEL in → C/D in;
  - GPIO19: REQ out → REQ in;
  - GPIO20: BSY in → BSY in;
  - GPIO21: RST in → SEL out;
  - GPIO22: I/O out → I/O in;
  - GPIO26: ACK in → ACK out;
  - GPIO28: ATN in → MSG in.

  The firmware shall reconfigure pin directions on entering initiator
  mode. In initiator mode RST cannot be read (GPIO21 drives SEL).
- **INI-102** Ultra and Ultra Wide route the initiator outputs (SEL, ACK,
  ATN) through a buffer enabled by I/O expander bit 2 (active low, I2C at
  100 kHz).
  - The firmware shall enable the buffer before arbitration.
  - It shall disable the buffer after releasing BSY during selection, so
    the target can drive BSY, and enable it again once the target answers.
  - It shall disable the buffer when releasing the bus, and around each
    bus-free check (with a 20 µs settle time).
  - Each switch costs an I2C transaction of about 100 µs or more. If one
    fails, the firmware logs `------ ERROR: Failed To Enable Initiator
    Signals` (or `Disable`) and abandons the selection.
- **INI-103** The initiator read accelerator needs PIO 0 state machine 0.
  - The Wi-Fi driver must not claim it. On W modules, Wi-Fi shall be shut
    down when no network device is configured, before initiator mode
    starts.
  - On RP2040 S/PDIF builds, the S/PDIF output shall be released when
    initiator mode starts (PLT-144).
- **INI-104** Pre-09a v2 boards cannot run initiator mode. Their REQ input
  pin (GPIO19) is the SEL output, and they have no I2C.
- **INI-105** In initiator mode the board shall not supply termination
  power or change termination. Termination is set by hardware jumpers or
  switches.
- **INI-106** Initiator transfers shall be 8-bit, or 16-bit on Ultra Wide
  after negotiation, and always asynchronous. Commands, messages and status
  shall always use 8 bits.
