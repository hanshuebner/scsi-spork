# Configuration files (CFG-, SCF-)

Configuration the firmware reads from the SD card. `spork.toml` (§15,
SCF-) is the configuration file of the firmware; `bluescsi.ini` (§1) is
read when `spork.toml` is absent. Sections 1 to 14 specify the keys,
presets, image discovery and processing rules in `bluescsi.ini` syntax;
their `spork.toml` equivalents (SCF-30) have the same meaning. Image
discovery by file name (§8) applies in compatible card mode; in native
card mode the card configuration assigns every device (SCF-50).

## 1. Configuration file format and loading

Informative: the firmware's own configuration file is `spork.toml`
(SCF-). This section specifies `bluescsi.ini`, which the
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
  shall still use the defaults, with the board's values of BCF-22.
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

## 2. Processing order and precedence

- **CFG-010** Settings shall be applied in this order. A later step
  overrides an earlier one.
  1. Built-in defaults (§3, §4), then the board's values for the keys of
     BCF-22 (BCF-31).
  2. The system preset named by `[SCSI] System` (§5).
  3. Global keys in `[SCSI]`. These include the device defaults that apply
     to every ID.
  4. For each SCSI ID n, a copy of the device defaults from step 3.
  5. The drive personality named by `drive` (DRV-50, `spork.toml`
     only), else the device preset named by `[SCSIn] Device` (§6). If
     neither is named, the default drive identity for the device type
     (§7), which depends on the quirks setting.
  6. Keys in `[SCSIn]`.
  7. Values encoded in the image file name. These are the block size (§8)
     and, where no `Type` key is present, the device type.
  8. Values taken from the image file itself. These are VHD geometry and
     serial number (DSK-) and CUE sheets (CDR-).
- **CFG-011** The device type shall come from the image file name prefix
  (§8). If `[SCSIn] Type` is set, it shall override the prefix.
- **CFG-012** The block size shall be resolved in this order: the number
  after the first `_` in the image file name (§8); else `[SCSIn]
  BlockSize`; else `[SCSI] BlockSize`; else 2048 for optical devices and
  512 for everything else.
- **CFG-013** If `[SCSI] Vendor`, `Product` or `Version` is set, it shall
  replace the type-specific default identity string for every device
  except network devices. Network devices always use their own defaults
  unless `[SCSIn]` sets the string.
- **CFG-014** On Ultra and Ultra Wide, the hardware switches (§12) shall
  be ORed with the ini settings. `Debug`, `InitiatorMode` and
  `InitiatorMSC` are on if either the ini file or the switch turns them on.
  A switch cannot turn off something the ini file turned on.

## 3. Global keys, section `[SCSI]`

- **CFG-020** The firmware shall support the following global keys with the
  defaults and meaning given.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `System` | string | empty | System preset (§5). Unknown name: log `Unknown System preset name <x>, using default settings`. |
| `Quirks` | int | 1 (Apple) | Host quirks profile (§13). The Apple default is part of `original-defaults` (QRK-1a) and serves classic Macintosh hosts (CFG-130). |
| `SelectionDelay` | int ms | 255 | Delay after selection before responding. 255 = automatic: none; with the quirk `scsi1-selection-delay` (QRK-202, in `original-defaults`) 1 ms when the host has not shown SCSI-2 behavior. 0 = none. Any other value = that many ms. The XEBEC quirk always uses 1 ms (TGT-13). |
| `MaxSyncSpeed` | int MB/s | 20 | Highest synchronous rate offered. <5: asynchronous only; <10: Fast-5 cap; <20: Fast-10 cap; ≥20: Fast-20. |
| `PhyMode` | int | 0 | Accepted and logged, so files that set it load without error. Has no effect. |
| `InitPreDelay` | int ms | 0 | Delay after SD mount and reclock, before SCSI initialization. |
| `InitPostDelay` | int ms | 0 | Delay after SCSI initialization. |
| `EnableUnitAttention` | bool | No | Yes reports UNIT ATTENTION after reset and medium change (TGT-87); No selects the quirk `no-unit-attention` (QRK-301), a member of `original-defaults`. |
| `EnableSCSI2` | bool | Yes | Enable SCSI-2 features: sync/wide negotiation and SCSI-2 INQUIRY (TGT-). |
| `EnableSelLatch` | bool | No | Yes selects the quirk `late-selection` (QRK-201, TGT-12): complete a selection the host aborted before BSY (Mac Plus style hosts). `original-defaults` holds the quirk, so No does not remove it in compatible mode. |
| `MapLunsToIDs` | bool | No | Map LUN n of the selected ID to SCSI ID n (Atari Mega STE style). |
| `EnableParity` | bool | Yes | Check parity on data received from the host. |
| `UseFATAllocSize` | bool | No | Report capacity from the contiguous FAT allocation instead of the file length (DSK-25). |
| `EnableCDAudio` | bool | RP2040: No; RP2350: Yes | Enable CD audio playback output. |
| `MaxVolume` | int 0–100 | 100 | Master audio volume in percent. Applied on top of the per-device CD volume. |
| `EnableUSBMassStorage` | bool | No | Allow USB card-reader mode at power-up (PLT-USB, OQ-PLT-26). |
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
| `WiFiSSID` | string ≤ 32 | empty | Wi-Fi network (NET-). Logged. |
| `WiFiPassword` | string ≤ 64 | empty | Wi-Fi passphrase of 8–63 characters, or a 64-hex-digit PSK (NET-). Logged as `[set]`. |
| `WiFiSecurity` | `WPA2`, `WPA2AES`, `WPA3`, `WPA3WPA2` | `WPA2` | Wi-Fi security mode (NET-). Unknown values log a message and use WPA2. |
| `WiFiMACAddress` | `xx:xx:xx:xx:xx:xx` | chip default | MAC address override (NET-). A malformed value logs `Invalid WiFiMACAddress format` and is ignored. |
| `SCAModelLEDEnable` | bool | No | Ultra Wide SCA model only: drive the activity LED through the SCA connector's LED line (§12). |
| `DisableI2C` | bool | No | v2 boards from 2023_09a on: turn off the I2C bus on GPIO16/17 and use those pins as two plain buttons (PLT-BTN). Ignored when initiator mode is active. |
| `InitiatorMode` | bool | No | Start in initiator mode (INI-, `initiator.md`). |
| `InitiatorID` | int 0 to N−1 | 7 | Own SCSI ID in initiator mode. |
| `InitiatorMaxRetry` | int | 5 | Read retries per failed block before skipping a sector. |
| `InitiatorUseRead10` | bool | auto-detect | Force READ(10) on (Yes) or off (No). Leaving the key out means auto-detect. |
| `InitiatorIdentify` | bool | Yes | Select with ATN and send IDENTIFY. |
| `InitiatorVHD` | bool | No | Write fixed-VHD images (INI-, `initiator.md` §5). |
| `InitiatorImageHandling` | int 0–2 | 1 | What to do when the output file exists: 0 skip, 1 new numbered copy, 2 overwrite. |
| `InitiatorParity` | bool | Yes | Check parity on data from the target (INI-015). |
| `InitiatorBusWidth` | int 0–1 | Ultra Wide: 1 | Requested bus width in initiator mode. Setting the key explicitly makes it mandatory (INI-034). |
| `InitiatorMSC` | bool | No | Expose the targets on the bus as USB mass storage (INI-, `initiator.md` §6). |
| `InitiatorMSCInitDelay` | int ms | 300 | Delay before entering USB MSC initiator mode. |
| `InitiatorMSCDisablePrefetch` | bool | No | Turn off read-ahead in MSC initiator mode. |
| `InitiatorMSCPrefetchSectors` | int | 32 | Read-ahead depth in sectors. Bounded by the 64 KiB buffer. |
| `InitiatorMSCStatusInterval` | int ms | 5000 | Throughput log interval in MSC initiator mode. 0 = off. |
| `InitiatorMSCReadOnly` | bool | No | Refuse host writes in MSC initiator mode. |

- **CFG-021** All device keys of §4 shall also be accepted in `[SCSI]`.
  There they set the default for every ID.
- **CFG-022** Builds with front panel support add `EnableFrontPanel` (bool;
  default Yes on Ultra and Ultra Wide, No on v2 boards) (PNL-003). Initiator
  mode adds `AudioMode`, `AudioFrameSize` and `InitiatorMaxNullFrames`
  (INI-091) and `Density` (INI-090).

## 4. Per-device keys, section `[SCSIn]`

n is the SCSI ID in decimal, `0`–`7`, or `0`–`15` on Ultra Wide.

- **CFG-030** The firmware shall support the following per-device keys.
  Each one may also appear in `[SCSI]` (CFG-021).

| Key | Type | Default | Meaning |
|---|---|---|---|
| `Type` | int | from file name | Device type: 0 fixed disk, 1 removable disk, 2 optical, 3 floppy 1.44 MB, 4 magneto-optical, 5 tape, 6 network (DaynaPORT), 7 Iomega ZIP 100, 8 Amiga Wi-Fi network, 9 printer. |
| `TypeModifier` | int | 0 | Byte 1 of the INQUIRY data (DSK-). |
| `Device` | string | empty | Device preset (§6). |
| `Vendor` | string ≤ 8 | per type (§7) | INQUIRY vendor. |
| `Product` | string ≤ 16 | per type | INQUIRY product. |
| `Version` | string ≤ 4 | per type | INQUIRY revision. |
| `Serial` | string ≤ 16 | SD card serial | Unit serial number. |
| `RightAlignStrings` | bool | No | Right-align Vendor, Product and Version in their fields. |
| `NameFromImage` | bool | No | Take Vendor from the first 8 characters of the image base name and Product from the next 8. |
| `BlockSize` | int | 512 (2048 optical) | Logical block size. The supported range is open question OQ-DSK-1 in `open-questions.md`. |
| `SectorsPerTrack` | int | auto | Geometry reported in MODE SENSE (DSK-). |
| `HeadsPerCylinder` | int | auto | Geometry reported in MODE SENSE. |
| `PrefetchBytes` | int | 8192 | Read prefetch buffer size. 0 = off; logs `---- Read prefetch disabled`. |
| `ImgDir` | path | none | Image directory for this ID (§8.4). |
| `IMG0` … `IMG9` | path | none | Ordered list of images for this ID (§8.5). |
| `EjectButton` | int bitmask | 0 | Physical button(s) that eject this device: 1 = button 1, 2 = button 2, 3 = either (PLT-BTN). |
| `EjectBlinkTimes` | int | 20 | Number of LED blinks shown on eject. |
| `EjectBlinkPeriod` | int ms | 50 | LED blink period on eject. |
| `CDAVolume` | int 0–255 | 63 (0x3F) | Initial CD audio volume, both channels. |
| `ReinsertCDOnInquiry` | bool | Yes | Close an ejected tray when the host sends INQUIRY (CDR-, DSK-). |
| `ReinsertAfterEject` | bool | Yes | Reinsert media automatically after eject. |
| `StartEjected` | bool | No | Optical devices start with the tray open. |
| `DisableMacSanityCheck` | bool | No | Skip the Apple-image sanity warnings (DSK-47). |
| `SectorSDBegin` | int | 0 | First card sector of the device's range (SCF-95). |
| `SectorSDEnd` | int | 0 | Last card sector of the device's range; 0 for none (SCF-95). |
| `VendorExtensions` | int bitmask | 0 | Bit 0: Plextor 0xD8 CD-DA read command (CDR-). |
| `TapeCapacityMB` | int | 0 | Tape capacity limit in MB. 0 = unlimited (TAP-). |
| `TapeEarlyWarningKB` | int | 1 MiB or 1 % of the capacity, at most half of it | Early-warning zone before the capacity limit, in KiB, at most the capacity (TAP-8, TAP-96). |
| `TapeCreateVolumes` | bool | Yes | Unloading a full last tape volume creates and loads the next one (TAP-98). |
| `MaxSyncSpeed` | int MB/s | system `MaxSyncSpeed` | The highest synchronous rate this ID offers, with the system key's steps. Below 5 the ID answers SDTR with offset 0 (asynchronous). For hosts whose synchronous transfers fail with one device: VMS 7.3 through an InfoServer 1000 negotiates SDTR (200 ns, offset 15) with tapes only and its synchronous DATA IN to them stalls. |
| `TapeDensity` | int | 0x13 | Density code reported until the host selects one (TAP-). |
| `InitiatorStartSector` | int (decimal) | 0 | Initiator mode only: start imaging ID n at this LBA (INI-055). |

- **CFG-031** Before use, Vendor (8), Product (16), Version (4) and Serial
  (16) shall each be converted to their fixed field width:
  - Longer values are truncated.
  - Bytes outside 0x20–0x7E are replaced by space.
  - Fields are left-aligned and space-padded, or right-aligned when
    `RightAlignStrings` is set.
  - Serial is always right-aligned and space-padded, with leading and
    trailing spaces trimmed first.
- **CFG-032** If no serial number is configured, the serial shall be the
  SD card's 32-bit product serial number from its CID register, as 8
  upper-case hex digits, right-aligned in its 16-character field. A card
  whose CID can't be read gives `00000000`.

## 5. System presets (`[SCSI] System`)

- **CFG-040** Preset names shall be matched case-insensitively. Each preset
  changes defaults before ini keys are applied, as follows. Settings not
  listed keep the built-in default.

| Preset | Changes |
|---|---|
| (empty) | none |
| `Mac` | Quirks = Apple |
| `MacPlus` | Quirks = Apple; EnableSelLatch = Yes; EnableUnitAttention = No; EnableSCSI2 = No; SelectionDelay = 0. Debug is forced off, logging `Debug can not be enabled on the MacPlus preset.` |
| `MPC3000` | InitPreDelay = 700 (Quirks stay Apple) |
| `MegaSTE` | Quirks = None; MapLunsToIDs = Yes; EnableParity = No; quirk `icd-prefix` (QRK-801) |
| `X68000` or `X68000-SCSI` | SelectionDelay = 0; Quirks = X68000; EnableSCSI2 = No; MaxSyncSpeed = 5 |
| `X68000-SASI` | as X68000, plus EnableParity = No |
| `NeXT` | Quirks = None; SectorsPerTrack = 139; HeadsPerCylinder = 4 |
| `PC-9801-55` | Quirks = PC-9801-55; EnableSCSI2 = No; SectorsPerTrack = 25; HeadsPerCylinder = 8; default Vendor = `NECBLUE` (the host requires Vendor to start with `NEC`) |
| `Generic` | Quirks = None |
| `AS400` | Quirks = AS/400; EnableUnitAttention = Yes; EnableSCSI2 = Yes (IBM AS/400 hosts, TGT- Section 16) |

- **CFG-041** When a non-empty known preset is active, the firmware shall
  log `Using system preset "<name>"`.

## 6. Device presets (`[SCSIn] Device`)

- **CFG-045** Supported device presets:
  - Empty: no preset.
  - `ST32430N`: Vendor `SEAGATE`, Product `ST32430N`, Version = platform
    revision (PLT-001), Type fixed disk, SectorSDBegin 0, SectorSDEnd
    4397055 (2147 MB).
  - `TDC3820`: the Tandberg TDC 3820 tape personality (TAP-100).
  - `TZ30`, `TZK10`, `TLZ04`, `TZ85`, `TZ86`, `TZ87`: DEC tape drives,
    with identity, `TapeCapacityMB` and `TapeDensity` per TAP-97.
  - In `spork.toml` only: the SASI controller personalities of SAS-2
    (`sasi`, `xebec-s1410`, `xebec-s1420`, `omti-5000`, `dtc-510`,
    `sa1400`, `wd1002-shd`, `acb-4000`), SAS-8.

  An unknown name shall log
  `Unknown Device preset name <x>, using default settings`. When a preset
  is used for an image, the firmware shall log
  `---- Using device preset: <name>`.

## 7. Default drive identity

- **CFG-050** With no Vendor, Product or Version configured, the defaults
  shall depend on device type and quirks. Rev = the platform revision
  string (PLT-001). The board name in the Apple fixed-disk product depends
  on the board: `scsi-spork Pico` on v2, `scsi-spork Ultra` on Ultra and
  `scsi-spork Wide` on Ultra Wide.

| Type | Quirks ≠ Apple: Vendor / Product / Version / Serial | Quirks = Apple |
|---|---|---|
| Fixed | `SPORK` / `HARDDRIVE` / Rev / – | `QUANTUM` / `scsi-spork Pico` / Rev / `1.0` |
| Removable | `SPORK` / `REMOVABLE` / Rev / – | `IOMEGA` / `BETA230` / Rev / `2.02` |
| Optical | `SPORK` / `CDROM` / Rev / – | `SPORK` / `CD-ROM CDU-55S` / `1.9a` / – |
| Floppy | `SPORK` / `FLOPPY` / Rev / – | `IOMEGA` / `Io20S         *F` / `PP33` / – |
| MO | `SPORK` / `MO_DRIVE` / Rev / – | `MOST` / `RMD-5200` / Rev / `1.0` |
| Network | `Dayna` / `SCSI/Link` / `2.0f` / – | same |
| Amiga Wi-Fi | `AmigaNET` / `SCSI/Link` / `1.0f` / – | same |
| Tape | `SPORK` / `TAPE` / Rev / – | `SPORK` / `APPLE_TAPE` / Rev / – |
| ZIP 100 | `IOMEGA` / `ZIP 100` / `D.13` / – | same |
| Printer | `APPLE` / `PERSONAL LASER` / `1.00` / – | same |
| Optical, AS/400 quirk | `IBM` / `CDRM00203` / Rev / – | – |

  "–" means no default; the SD serial is used (CFG-032).

## 8. Image discovery

### 8.1 Order of discovery

- **CFG-060** At every (re)initialization the firmware shall configure
  images in this order:
  1. For each ID 0 to N−1: image directories and image lists configured
     for that ID (§8.4, §8.5). Each opens that ID's first image.
  2. A scan of `[SCSI] Dir` (default `/`), then `Dir1` to `Dir9` in order,
     skipping missing keys. Each file found is treated as described in
     §8.2.
  3. ROM drive activation (DSK-). The ROM drive is skipped when its ID is
     already in use.
  4. If no image was configured from the card and initiator mode is not
     requested: the RAW fallback (§10).

  The RAM disk of the board configuration (BCF-40) is set up before step 1
  and holds its ID (BCF-33). In native card mode (SCF-60) step 1 takes
  the device tables, steps 2 and 3 are left out (the ROM drive is
  presented where a table names `ROM:`), and step 4 applies.
- **CFG-061** A directory that cannot be opened shall be logged
  (`Could not open directory: <dir>`) and skipped.
- **CFG-062** Within a directory, entries shall be processed in on-card
  directory order. Entries are not sorted.
- **CFG-063** An image whose ID is already taken shall be skipped with
  `-- Ignoring <path>, SCSI ID <n> is already in use!`. The first claim
  wins, in discovery order.
- **CFG-064** Full image paths, directory plus name, shall be supported up
  to 64 characters. The firmware should support longer names.

### 8.2 Image file names in scanned directories

- **CFG-070** In a scanned directory, these entries shall be considered:
  - regular files;
  - directories that contain a `.cue` file (multi-file CD, CDR-);
  - tape folders: names longer than 3 characters starting with `TP` plus
    an ID character, e.g. `TP0 - tape 01` (TAP-);
  - printer folders: names starting with `PR` plus an ID character (PRN-).

  Other directories shall be ignored.
- **CFG-071** Special names, checked first and case-insensitively:
  - `CLEAR_ROM`: erase the ROM drive header, then delete the file (DSK-).
  - Names starting with `create`: image creation command (§9).
  - `SCA_HD.hda` on the Ultra Wide SCA model: a fixed disk at the SCSI ID
    given by the SCA connector (§12), block size 512. It is processed in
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
  name, so `HDfoo.img` and `CDaudio.iso` carry no ID.
  - If the name has more than 2 characters but the third is not a valid ID
    character, the firmware shall assign IDs from a counter that starts at
    0 and goes up by one per such file (open question OQ-PLT-1). It then
    logs `Some images did not specify a SCSI ID. Last file will be used at
    ID <n>`.
  - If the name has exactly 2 characters, the ID shall be 1.
- **CFG-074** The fourth character, when it is a digit, is the LUN digit.
  A digit d from 1 to 7 makes the image LUN d of its ID (TGT-2,
  SCF-71), with the ID's device settings, and the load logs
  `<name>: LUN <d> (the name's LUN digit)`. Another image with the same ID
  and LUN digit gets the message of an ID in use. Digits 8 and 9 make
  no LUN: the image is not served, logged as `-- LUN <d> in <name> is
  not supported`.
- **CFG-075** Block size: if the name contains `_`, the decimal number
  right after the first `_` shall be the block size, provided it lies in
  the supported block size range (open question OQ-DSK-1
  in `open-questions.md`). Example: `HD10_512.hda` gives ID 1, LUN 0, 512
  bytes. Otherwise CFG-012 applies.
- **CFG-076** Files with these extensions shall be ignored silently:
  `.rom_loaded`, `.cue`, `.txt`, `.rtf`, `.md`, `.nfo`, `.pdf`, `.doc`,
  `.ini`, `.mid`, `.midi`, `.aiff`, `.mp3`, `.m4a`, `.ori`, `.ovl`
  (overlays, DSK-101), `.chg` (change sets, BAK-11), `.toml` (configuration, drive personalities and
  saved mode pages, DRV-41, DRV-62a). Files with
  these archive extensions shall be ignored and logged as
  `-- Ignoring compressed file <name>`: `.tar`, `.tgz`, `.gz`, `.bz2`,
  `.tbz2`, `.xz`, `.zst`, `.z`, `.zip`, `.zipx`, `.rar`, `.lzh`, `.lha`,
  `.lzo`, `.lz4`, `.arj`, `.dmg`, `.hqx`, `.cpt`, `.7z`, `.s7z`, `.wav`,
  `.mar`. Names that do not start with a letter or digit, and hidden
  entries, shall be ignored.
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

### 8.3 Special image names

- **CFG-085** An image path of the form `RAW:<first>:<last>` shall map the
  device directly onto SD card sectors first to last inclusive. The numbers
  may be decimal or `0x` hex. `last` shall be clamped to the card size,
  with a log line. The block size must be a multiple of 512. These names
  may be used in `IMGn` keys.
- **CFG-086** An image path starting with `ROM:` shall refer to the ROM
  drive (DSK-).

### 8.4 Image directories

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
    in name order: case-insensitive, with each run of digits compared by
    its numeric value, so `2-x` comes before `10-x`; names equal that way
    (`01-x`, `1-x`) follow case-insensitive byte order.
  - Candidates follow CFG-076, and hidden entries are skipped with a log
    line.
  - Subdirectories count only if they contain a `.cue` file. In a tape
    image directory other than `/`, every subdirectory counts as a folder
    tape.
  - For optical IDs, if the directory contains any `.cue` file, `.cue`
    files shall be the candidates and `.bin` files shall be skipped.
- **CFG-092** Moving to the next image, on eject (PLT-BTN, DSK-, CDR-) or a
  web interface or panel request, shall select the entry that sorts next after
  the current one in the name order of CFG-091. After the last entry it wraps to the
  first. The current entry is the image file, the `.cue` file or the cue
  folder as listed in the directory, never the image directory itself.
  - An empty directory logs `Image directory '<dir>' was empty`.
  - A missing default directory turns image-directory mode off for that ID.

### 8.5 Image lists

- **CFG-095** If `[SCSIn] IMG0` … `IMG9` are set and no image directory
  applies, ID n shall start with the first non-empty entry. Each eject
  advances to the next non-empty entry and wraps after the last.
  - Device type comes from `[SCSIn] Type`, fixed disk when absent.
  - Block size comes from the file name or the configuration.
- **CFG-096** For an image found by prefix in a scanned directory, where the
  name has a valid ID character, eject shall cycle through all files in the
  SD root whose first three characters match, case-insensitively, using
  the order of CFG-092. Example: `CD3-a.iso` → `cd3-b.bin` → `CD3-a.iso`.

## 9. Image creation and kiosk restore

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
- **CFG-105** Kiosk restore: at the first start after power-up, before
  images are configured, every file `<name>.ori` in the SD root shall be
  copied to `<name>`. The board's own restarts (applying a
  configuration, a conversion, a card change, a console or web restart)
  do not restore (OQ-CFG-15).
  - The target is first checked: if it exists with the same size it is
    reused; otherwise it is deleted and recreated, preallocated where
    possible.
  - Progress shall be logged every 10 MB, and the LED shall show a pattern
    while copying.
  - A failed read shall be retried, falling back to 512-byte reads with a
    100 ms delay, giving up after 10 errors.
  - Each restore shall log success or failure, with time taken and kB/s.
  - `.ori` files are never treated as images.

## 10. RAW fallback

- **CFG-110** Without direct mode (DSK-41), if discovery configures no
  image from the card (no configured image, no image file found, no ROM
  drive) and initiator mode is not requested:
  - With SD card passthrough on in the board configuration (BCF-45), the
    firmware shall present the whole SD card as a fixed disk at
    `[passthrough] id` (default 1; on the SCA model the SCA connector ID)
    with 512-byte blocks (`RAW:0:0xFFFFFFFF`), log `No images found,
    enabling RAW fallback partition`, and show blink code 3 (PLT-083).
  - With passthrough off, the default, the card shall not be presented on
    the SCSI bus, so a host cannot overwrite a card that holds other data.
    The firmware shall log:
    - `No images found on the SD card, the card is not presented on the
      SCSI bus`;
    - the names it looked for: the image name prefixes of CFG-072 with the
      board's ID characters (`HD0`–`HD7`, …), the scanned directories
      (CFG-060), the image directories `HDn` to `ZPn` (CFG-090) and the
      configuration file read, or `no configuration file`;
    - `SD card passthrough is off (board configuration: passthrough.enabled)`.

    It shows blink code 3. The web status says the same (WEB-82, WEB-85).
  - The RAM disk (BCF-40) answers in both cases.
- **CFG-111** While a RAW mapping is presented (the passthrough of
  CFG-110, direct mode (DSK-41) or a `RAW:` image path, CFG-085), the firmware shall not create,
  write, rename or delete files on the card: no `log.txt` or `err.txt`, no
  saves of the card configuration (the web interface shows it read-only),
  no board configuration export (BCF-61) or import results (BCF-65), no
  image creation (CFG-100). The host's view of the card stays as the host
  left it.

## 11. Network

The WiFi keys (`WiFiSSID`, `WiFiPassword`, `WiFiSecurity`,
`WiFiMACAddress`) are specified in NET-5 to NET-9. They are board
configuration (BCF-50); the card's values apply while the board has no
WiFi network (BCF-32). When the WiFi hardware starts is NET-3.

## 12. Hardware switches (Ultra, Ultra Wide)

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

## 13. Quirks selection

- **CFG-130** `Quirks` shall select one host compatibility profile for all
  devices. In `spork.toml`, profiles are sets of individual quirks that can
  be combined, trimmed and set per device (SCF-20 to SCF-25). The profile's behavior is specified in TGT-, DSK-, TAP-. The
  default is Apple (1) in compatible card mode, as a member of
  `original-defaults` (QRK-1a), because classic Macintosh hosts need the
  Apple INQUIRY identities and mode page 30h; in native card mode it is
  None (TGT-113). Other hosts select their profile with `Quirks` or
  `System`.

| Value | Name |
|---|---|
| 0 | None |
| 1 | Apple (default in compatible mode) |
| 2 | OMTI |
| 4 | XEBEC |
| 8 | VMS |
| 16 | X68000 |
| 32 | EWSD |
| 64 | PC-9801-55 |
| 128 | AS/400 (TGT- Section 16) |

## 14. Custom timing file

- **CFG-140** `SpeedGrade = Custom` keeps the base clock with a log line
  (PLT-041): the speed grade applies from the board configuration before
  the card is mounted (PLT-040), so `bluescsi_timings.ini` on the card is
  not read. CFG-141 to CFG-143 describe that file for reference.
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

## 15. `spork.toml` (SCF-)

The firmware has its own configuration file, `spork.toml`. `bluescsi.ini`
(CFG-) is read only when `spork.toml` is absent, and the firmware never
writes it.

### 15.1 File and import

- SCF-1: The configuration file is `spork.toml` in the SD root. Its format
  is TOML (v1.0) without date and time values (OQ-CFG-1).
- SCF-2: Source selection at every (re)initialization (CFG-007):
  - `spork.toml` present: it is the only configuration. If `bluescsi.ini`
    exists too, the log says `bluescsi.ini ignored, spork.toml is used`.
  - Only `bluescsi.ini` present: the firmware reads it by the CFG- rules and
    converts it in RAM by SCF-30, and the log says so. Nothing is written to
    the card.
  - Neither present: built-in defaults (CFG-002 log line).

  The card mode (SCF-51) is compatible in the last two cases.
- SCF-3: The firmware never creates, changes or deletes `bluescsi.ini` or
  `bluescsi_timings.ini`.
- SCF-4: Conversion to a file happens only on request: the web interface
  and the console command `c` write `spork.toml` converted from
  `bluescsi.ini` (SCF-30), with each converted key's original line as a
  comment above it. An existing `spork.toml` is never overwritten by a
  conversion.
- SCF-5: Files up to 16 KiB shall be supported. Lines end in LF or CRLF; a
  UTF-8 byte-order mark is ignored.

### 15.2 Structure

- SCF-10: Keys are lower case with `-` between words (`selection-delay`).
  An unknown key, table or value is reported in the log and the web
  interface with the line number and the closest known name, and is
  otherwise ignored; the rest of the file still applies. Every message
  about a value or name that is ignored, replaced or clamped is a
  problem; the status counts the problems of the last load (WEB-80).
  Notices about what the configuration selects (the system preset in
  use, CFG-041) go to the log only.
- SCF-11: Tables:

| Table | Content | CFG- equivalent |
|---|---|---|
| `[system]` | System preset, host quirks, bus settings, delays, logging, LED, USB, image directories | `[SCSI]` global keys |
| `[defaults]` | Device keys that apply to every ID; compatible mode only (SCF-62) | device keys in `[SCSI]` |
| `[device.<id>]` | One SCSI ID, `<id>` decimal 0–15 | `[SCSIn]` |
| `[device.<id>.lun.<n>]` | One LUN of that ID | LUN digit in image names |
| `[wifi]` | Network, passphrase, security, MAC address; used while the board configuration has no WiFi network (BCF-32) | `WiFi*` keys |
| `[initiator]` | Initiator mode | `Initiator*` keys |
| `[timing]` | Custom speed grade | `bluescsi_timings.ini` |
| `[mechanics.<name>]` | Drive timing profile (MEC-2, MEC-3) | none |

  The device keys `mechanics` (MEC-1), `sound`, `sound-volume`,
  `sound-pan` (SND-2, SND-3), `drive` and `drive-file` (DRV-50),
  `overlay` (DSK-100) and `backup` (BAK-2) have no CFG- equivalent.

  The tables `[web]`, `[ramdisk]`, `[passthrough]` and `[board]` are board
  configuration (BCF-11); on the card they are reported and ignored
  (BCF-30).

- SCF-12: Value types:
  - Enumerations are names, not numbers: `type = "cdrom"`,
    `system = "mac-plus"`. Names are matched case-insensitively.
  - Durations are an integer in the key's base unit or a string with a
    unit: `"400us"`, `"1ms"`, `"2s"`. `"auto"` where the CFG- key had an
    automatic value.
  - Sizes are an integer in bytes or a string with `K`, `M`, `G` (powers of
    1024): `"650M"`.
  - Sync rates are MB/s or the names `"async"`, `"fast-5"`, `"fast-10"`,
    `"fast-20"`.
  - Bit masks of the CFG- format become arrays of names or numbers
    (`eject-buttons = [1, 2]`, `debug-ids = [0, 3]`).
- SCF-13: Images for an ID: `image = "path"` for one image, `images = [...]`
  for an ordered list (CFG-095), `image` with `switch-image` for two
  images a switch at the board selects (DSK-120; native mode only,
  DSK-120a), `image-dir = "path"` for a directory
  (CFG-090), `image = "RAW:<first>:<last>"` for a range of card sectors
  (CFG-085). In compatible mode image discovery by file name (CFG-060 to
  CFG-081) fills IDs without a `[device.<id>]` image, and `[system] scan
  = false` turns it off (SCF-55); native mode assigns images by the
  device tables alone (SCF-60). The RAM disk is board configuration (BCF-40); an image
  path `RAM:` is reported and ignored.
- SCF-15: `enabled = false` in `[device.<id>]` takes the ID off the bus
  in both card modes: the ID does not answer selection, its image is
  neither opened nor counted as in use, and in compatible mode discovery
  by file name (CFG-060) skips the ID, so an image named for it stays on
  the card unused. The device's other keys stay in the file and apply
  again with `enabled = true` or the key removed (default `true`). A
  tape or CD-ROM taken off the bus frees its media slot (PLT-155). The
  load logs `SCSI ID <n>: off the bus (enabled = false)`. Rationale: a
  real tape drive or CD-ROM drive joins a bus whose IDs are all in use.
- SCF-14: Precedence follows CFG-010 with `[system]` for `[SCSI]`,
  `[defaults]` for the device defaults and `[device.<id>]` for `[SCSIn]`.

### 15.3 Host quirks

- SCF-20: A quirk is one named host-compatibility behavior. Each quirk
  requirement in TGT-, DSK-, CDR- and TAP- has a stable name; the profiles
  of CFG-130 are named sets of quirks:

| Profile | Quirks |
|---|---|
| `apple` | `apple-identity` (TGT-114), `apple-mode-page` (TGT-115), `apple-cd-audio` (TGT-116), `apple-image-check` (DSK-47) |
| `omti` | `omti-status-id` (TGT-117), `omti-link` (TGT-118), `omti-sense` (TGT-119) |
| `xebec` | `xebec-selection` (TGT-120), `xebec-status` (TGT-121), `xebec-sense` (TGT-122), `xebec-no-atn` (TGT-122a) |
| `vms` | `inquiry-254` (TGT-123) |
| `x68000` | `x68000-tur` (TGT-124) |
| `ewsd` | `ewsd-status-delay` (TGT-125), `ewsd-unit-attention` (TGT-126), `sense-22` (TGT-127) |
| `pc-9801-55` | `pc98-mode-pages` (TGT-128), `pc98-block-count` (TGT-129), `pc98-format-page` (TGT-130) |
| `as400` | `as400` (TGT- Section 16) |

- SCF-21: `quirks` is an array of profile and quirk names. A name
  prefixed with `-` removes that quirk or profile:
  `quirks = ["apple", "-apple-cd-audio"]`.
- SCF-22: Scope: `[system] quirks` applies to every device;
  `[device.<id>] quirks` adds to or removes from it for that ID. Quirks
  that act on the bus (`xebec-selection`, `ewsd-status-delay`) are
  accepted only in `[system]`; in a device table they are reported and
  ignored.
- SCF-23: Quirks that answer the same question differently (status byte
  format: `omti-status-id`, `xebec-status`; sense format: `omti-sense`,
  `xebec-sense`, `sense-22`) cannot be combined in one scope; the later
  name in the array wins and the conflict is reported.
- SCF-24: Without a `quirks` key the system preset decides, as in CFG-040;
  without a preset the set is `["apple"]` (TGT-113) in compatible mode,
  where it is part of `original-defaults`, and empty in native mode
  apart from the quirks on by default (QRK-1b, SCF-54).
- SCF-25: The effective quirk set per ID is logged at startup (CFG-008)
  and shown in the web interface.

### 15.4 Conversion from bluescsi.ini

- SCF-30: Every CFG- key has a `spork.toml` equivalent. Conversion rules:
  - `[SCSI]` global keys go to `[system]` (or `[wifi]`, `[initiator]` for
    their prefixes), device keys in `[SCSI]` to `[defaults]`, `[SCSIn]` to
    `[device.<n>]`, `bluescsi_timings.ini` to `[timing]`.
  - Key names: CamelCase becomes kebab-case (`SelectionDelay` →
    `selection-delay`); prefixes that the table names already carry are
    dropped (`WiFiSSID` → `[wifi] ssid`, `InitiatorMaxRetry` →
    `[initiator] max-retry`).
  - Numeric enumerations become names (`Type = 2` → `type = "cdrom"`,
    `Quirks = 64` → `quirks = ["pc-9801-55"]`); bit masks become arrays;
    the 255 and 0 "automatic" values become `"auto"`; `IMG0`…`IMG9` become
    `images`.
  - The full mapping is a table in the configuration documentation and is
    checked by a test that converts every CFG- key.
  - Other keys, among them `EnableToolbox` and `ToolBoxSharedDir`, are
    reported as unknown keys and not converted.
- SCF-31: Conversion preserves meaning: the converted configuration
  produces the same effective settings per ID as `bluescsi.ini` (tested
  per key and on sample files).

### 15.5 Parser

- SCF-40: The parser is `no_std` without an allocator, in `spork-config`,
  and reports errors with line and column.
- SCF-41: The parser supports format-preserving edits: changing, adding or
  removing a key keeps comments, blank lines, key order and the formatting
  of untouched lines. The web interface edits through it (WEB-12).
- SCF-41a: After edits the text's blank lines are tidied: none before the
  first line or at the end, and at most one in a row, so removed keys and
  tables leave no gaps behind. A text with a multi-line string keeps its
  blank lines.

### 15.6 Card modes

- SCF-50: A card is read in one of two card modes:
  - **compatible**: image file names assign images to SCSI IDs by the
    rules of §8 (CFG-060 to CFG-096), the naming `bluescsi.ini` cards use;
    the card configuration adds to what the names say (SCF-55, SCF-56);
  - **native**: the card configuration assigns every device, and file
    names carry no meaning (SCF-60 to SCF-63).
- SCF-51: The mode is the key `[system] card-mode`, `"compatible"` or
  `"native"`. It is a `[system]` key because it is a setting of the whole
  card that the firmware needs before it reads any device table, and the
  schema, the form and the format-preserving editor (SCF-41) handle it
  like every other system key; the name `card-mode` keeps it apart from
  the initiator role and USB mass-storage mode. A card without
  `spork.toml`, a `spork.toml` without the key and a card read from
  `bluescsi.ini` alone (SCF-2) are in compatible mode. An unknown value is
  reported (SCF-10) and the card is read in compatible mode.
- SCF-52: The mode changes through a conversion (SCF-80 to SCF-91), which
  writes the key together with the renames and the explicit configuration
  the new mode needs. A `card-mode` changed by hand (text view, card
  reader) takes effect at the next load like any key; the web check
  reports the change as a warning that names the IDs whose device changes
  (WEB-126).
- SCF-53: At every load the firmware logs the mode, `Card mode:
  compatible` or `Card mode: native`, and the status shows it (WEB-80).
- SCF-54: The mode also sets the protocol defaults. In compatible mode
  the quirk set `original-defaults` of `quirks.md` is in effect for every
  ID: the quirks that reproduce the default behaviour of `bluescsi.ini`
  cards (the Apple quirk mode, unit attention suppressed, lenient MODE
  SELECT and the others `quirks.md` lists), so hosts such as classic
  Macintosh computers work as with those cards. `quirks` in `[system]`,
  `[defaults]` and the device tables add to and remove from that set
  (SCF-21, SCF-22). In native mode the target behaves as the standards
  say, and each quirk is in effect only where a `quirks` key, a system
  preset or a device personality selects it (QRK-1). The quirks on by
  default (QRK-1b, `wdtr-keeps-sync`) are in effect in both modes until
  `quirks` removes them by name; `"-original-defaults"` leaves them on.

### 15.7 Compatible mode

- SCF-55: In compatible mode the firmware configures images by §8 and §9:
  image directories (`image-dir`, and the directories `HDn` to `ZPn` of
  CFG-090), image lists (`images`; `image` is a list of one; entries may
  be `RAW:` ranges, CFG-085), discovery by file name in the scan
  directories (`[system] dirs`, `scan`, CFG-070 to CFG-081), the prefix
  cycles of CFG-096 and the special names of CFG-071. `[defaults]` holds
  the device defaults (SCF-14). The LUN digit of a name follows CFG-074.
- SCF-56: For an ID whose image is found by its name (a file, a cue
  folder, a folder tape, or a directory `HDn` to `ZPn`), the name decides:
  - ID and LUN (CFG-073, CFG-074);
  - the device type, from the prefix, or from `type` when the ID's table
    sets it (CFG-011);
  - the block size, when the name carries one (CFG-075).

  The web form shows these values read-only with their source (WEB-104a).
  Every other device key of CFG-030 for that ID is editable: `device`,
  the identity keys (`vendor`, `product`, `version`, `serial`,
  `right-align-strings`, `name-from-image`), `type-modifier`,
  `max-sync-speed`, `quirks`, the geometry, prefetch, eject, reinsert,
  CD audio and tape keys, `vendor-extensions`,
  `disable-mac-sanity-check`, and `block-size` when the name carries no
  block size. For an ID whose images come from the configuration
  (`image`, `images`, a configured `image-dir`), every device key is
  editable, `type` and `block-size` included (CFG-095).

### 15.8 Native mode

- SCF-60: In native mode each device is a `[device.<id>]` table (LUN 0,
  SCF-70) with one image source:
  - `image`: a file, a cue folder (CDR-3) or a folder tape (TAP-30);
  - `images`: an ordered list, cycled on eject (CFG-095);
  - `image-dir`: an image directory, its entries chosen and cycled by
    CFG-091 and CFG-092;
  - `image = "RAW:<first>:<last>"`: a range of card sectors (CFG-085);
  - `image = "ROM:"`: the ROM drive (CFG-086), which is presented only at
    an ID whose table names it.

  Network and printer devices need no image: `type = "network"`,
  `"amiga-network"` or `"printer"` alone makes the device (NET-2,
  PRN-1); a printer spools to `/PRn` of its ID (PRN-1).
- SCF-61: `type` sets the device type. A table with an image and without
  `type` gives a fixed disk, and the check reports a warning (WEB-126).
  `block-size` sets the block size, else 512, or 2048 for optical
  devices. An entry of `images` is a path or an inline table with its
  own block size, `{ path = "x.iso", block-size = 2048 }`; the images of
  an `image-dir` take the device's `block-size` (OQ-CFG-10).
- SCF-61a: In both card modes the check and the log warn when the name of
  an image configured with `image`, `images` or `switch-image` holds 256,
  512, 1024, 2048 or 4096 after a `_`, none of these is the block size in
  use, and no key sets one: `CPM_HD0_256.hda: the name looks like 256-byte
  blocks, 512 is used; set block-size`. The warning sets nothing and is no
  problem; there is one for a device. It does not apply to tapes
  and devices without an image.
- SCF-62: File and directory names carry no meaning in native mode: the
  firmware assigns no image by name (CFG-070 to CFG-075, the `HDn` to
  `ZPn` directories of CFG-090, CFG-096) and takes neither type nor block
  size from a name (CFG-011, CFG-012). `name-from-image` still reads the
  identity from the image's name. `[defaults]`, `[system] scan` and
  `[system] dirs` are reported and ignored (SCF-10); the web interface
  offers to fold `[defaults]` into the devices (WEB-105).
- SCF-63: In native mode, kiosk restore (CFG-105), `CLEAR_ROM` and the
  image creation commands (CFG-100) run as in compatible mode; a created
  file is assigned to no ID. A `.rom` file is programmed into the ROM
  drive by an explicit action: "Program into ROM drive" on the file in
  the Images sub-tab (WEB-164) and the console command `:rom <path>`,
  both confirmed; the name of a `.rom` file alone programs nothing
  and the file keeps its name (OQ-CFG-7). The header (PLT-121) takes the
  ID, type and block size of the device table that names `image =
  "ROM:"`, else ID −1, a fixed disk and 512-byte blocks. The table `[device.sca]` configures the SCA drive of the
  Ultra Wide SCA model: it takes the ID the SCA connector gives (CFG-122)
  and holds the device keys of a device table; the compatible-to-native
  conversion writes `SCA_HD.hda` there (OQ-CFG-8). With no device
  from the card, the RAW fallback of CFG-110 applies. The RAM disk
  (BCF-40) and the SD card passthrough (BCF-45) are board devices in both
  modes and keep their IDs (BCF-33).

### 15.9 LUNs

- SCF-70: `[device.<id>.lun.<n>]`, n from 0 to 7, configures LUN n of the
  ID, in both modes. `[device.<id>.lun.0]` and `[device.<id>]` are the
  same table. A LUN table holds an image source and the device keys; the
  keys that act on the target as a whole, `max-sync-speed` and the bus
  quirks (SCF-22), belong in `[device.<id>]` and are reported and ignored
  in a LUN table. A LUN table takes every device key it does not set
  from `[device.<id>]`, its image source excepted (OQ-CFG-6). A LUN
  table without keys configures the LUN with the keys it takes from
  `[device.<id>]` and no image source.
- SCF-71: A LUN from 1 to 7 is served (TGT-2) when its table, or in
  compatible mode its image name (CFG-074), gives it an image, its ID
  serves LUN 0, and the board has room: the board keeps 4 LUN tables
  in all, in the order of the file, and each served LUN takes a target
  slot of its own (8 in all, LUN 0 of every ID first). Each load logs
  `SCSI ID <id> LUN <n>: <path>, <type>, <block size>-byte blocks` for a
  served LUN, and once per LUN that is not served `SCSI ID <id> LUN <n>
  configured, not served: <reason>`, the reason one of `no image`, `the
  ID serves no LUN 0`, `the board serves 4 LUN tables` or `no free
  target slot`. A tape, CD-ROM, printer, network or ROM drive device
  type is not served at a LUN from 1 to 7 (`only disks are served at
  LUNs 1 to 7`). The not-served line is a notice and counts as no problem
  (SCF-10). The web interface shows each LUN's state (WEB-104c).

### 15.10 Conversion between the modes

  Once the target serves LUNs, an image name whose LUN digit d is not 0
  (CFG-074) gives LUN d of its ID in compatible mode, and each load logs
  `<name>: LUN <d> (the name's LUN digit)` (OQ-CFG-9).
- SCF-80: A conversion runs on an explicit request from the web interface
  (WEB-145) or the console (SCF-90), never by itself. Conditions:
  - the card configuration is `spork.toml`, or, for a conversion to
    native mode, `bluescsi.ini` alone; the latter is first converted by
    SCF-30 in RAM, and the conversion writes `spork.toml` with the
    comments of SCF-4;
  - the card is writable and no RAW mapping is presented (CFG-111);
  - no conversion journal is on the card (SCF-86);
  - the SD card tab has no unsaved changes (the page asks to save or
    discard them first).
- SCF-81: Plan. The firmware first computes a plan, which changes no
  configuration and no image: each rename (old and new path), the new
  `spork.toml`, each ID's device before and after, warnings and
  conflicts. A conflict blocks the conversion and says what to change on
  the card; a warning does not block. The plan goes onto the card as two
  files: `spork-convert.new`, the journal the run installs (SCF-85) with
  the plan as the dialog and the console show it, and
  `spork-convert.cfg`, the new configuration. The dialog and the console
  read the plan from there in pieces (WEB-145, SCF-90). The next plan
  replaces both files, and the next (re)initialization removes them when
  no run installed them (SCF-86). The plan is computed again when the
  run starts; when it differs from the plan shown, the run stops before
  any change and the new plan is shown.
  - The plan and the run are computed in the start-up (PLT-057b): the
    web interface or the console writes the request to
    `spork-convert.req` (the target mode, the names to keep, the option
    of SCF-88, and for a run the fingerprint of the plan shown) and the
    board restarts. The start-up removes the request, completes a
    journal by SCF-86, then computes the plan; for a run it compares the
    plan with the one shown and runs it (SCF-85) before it reads the card
    configuration, so the converted configuration is the one it loads.
    Rationale: the plan's discovery takes the deepest stack of the
    firmware; in the start-up it runs on the stack of the load (PLT-057b)
    and the main stack holds only the paths of serving the bus.
- SCF-82: Compatible to native, configuration. The new `spork.toml`
  holds the effective mapping explicitly, written through the
  format-preserving editor (SCF-41), so comments and untouched lines
  stay:
  - every ID with a device from the card gets `[device.<id>]` with its
    image source, `type` and `block-size` set to their effective values;
  - an image found by its name becomes `image` with its new path
    (SCF-83); a directory `HDn` to `ZPn` becomes `image-dir` with its new
    path;
  - a prefix cycle (CFG-096), starting with the image open now, and an
    image list (`images`, `IMG0` to `IMG9`, CFG-095) become an image
    directory: the folder `scsi<id>-<type>` in the card root (SCF-84)
    takes the files, which the run moves into it (SCF-85), and the
    device gets `image-dir` with it. A cycle's files take their names of
    SCF-83, a list's keep theirs. When the name order of CFG-091 differs
    from the cycle's or the list's order, each file's name starts with
    its position and `-` (`1-`, `2-`, …), so the directory keeps the
    order. A cycle or list stays
    `images`, with a warning, when an entry is a directory, a cue sheet
    or an image a cue sheet names, a `RAW:` or `ROM:` entry, an entry
    with a block size of its own (SCF-61), or when two entries share a
    name;
  - `image`, `image-dir` and `RAW:` entries from the configuration stay,
    with their paths;
  - an active ROM drive becomes `image = "ROM:"` at its ID;
  - `name-from-image = true` becomes `vendor` and `product` with the
    values it gives now;
  - each key of `[defaults]` is copied into every device table that does
    not set it, the RAM disk's ID included (BCF-33); `quirks` arrays are
    joined, the `[defaults]` entries first; then `[defaults]` is
    removed;
  - the quirks the card relied on are written by name: `[system] quirks`
    lists every quirk of `original-defaults` (SCF-54) in effect, together
    with the card's own, and a quirk on by default (QRK-1b) only as a
    removal (`-<quirk>`) where `[system]` removed it, since native mode
    has it too; the device tables keep their additions and
    removals; every key whose effective value came from a compatible-mode
    default that native mode does not have is written with that value, so
    the host keeps working after the conversion;
  - `[system] scan` and `[system] dirs` are removed, and `[system]
    card-mode = "native"` is set.

  Every ID keeps its effective settings (tested per key and on sample
  cards, as SCF-31), so the apply after the conversion reloads no
  target.
- SCF-83: Compatible to native, renames. Each file and directory whose
  name assigned it to an ID (CFG-070 to CFG-075, CFG-090, CFG-096) is
  renamed, its extension (after the last `.`, files only) kept; the files
  of a cycle or list move into their folder (SCF-82), the others stay in
  their directory:
  1. From the base name remove the two-letter prefix (CFG-072), the ID
     character (CFG-073), the LUN digit (CFG-074), and the `_<number>`
     that gives the block size (CFG-075).
  2. Remove spaces, `-`, `_` and `.` at the start and the end of the
     rest; a leading `.` would hide the file.
  3. When nothing remains, the base is `scsi<id>-<type>`, the ID in
     decimal and `<type>` the type name of SCF-12.

| Old name | ID | New name |
|---|---|---|
| `HD10_512.hda` | 1 | `scsi1-fixed.hda` |
| `HD.img` | 1 | `scsi1-fixed.img` |
| `HD1-MacOS9_512.img` | 1 | `MacOS9.img` |
| `HDfoo.img` | counter (CFG-073) | `foo.img` |
| `CD3-a.iso`, `cd3-b.bin` | 3 | `a.iso`, `b.bin` |
| `CD3/` (CFG-090) | 3 | `scsi3-cdrom/` |
| `TP0 - tape 01/` | 0 | `tape 01/` |
| `HDA.hda` (Ultra Wide) | 10 | `scsi10-fixed.hda` |
| `HD0.hda.vhd` | 0 | `hda.vhd` |

  These keep their names and are listed as warnings: images that
  discovery skipped (CFG-063, the networking rule of CFG-072, CFG-079);
  an image whose cue sheet `<base>.cue` names it (CDR-2); placeholder
  files of network and printer devices and printer spool directories
  (NET-2, PRN-1); files of configured lists and directories. A kiosk
  copy `<name>.ori` (CFG-105) of a renamed file is renamed to
  `<new name>.ori`. `bluescsi.ini` stays unchanged (SCF-3) and is ignored
  from then on (SCF-2).
- SCF-84: Collisions. A new name that exists in its directory, compared
  without regard to case, or that another rename of the plan takes, gets
  `-2`, `-3`, … appended to its base until it is free (`a-2.iso`). A
  name longer than the file system allows is a conflict.
- SCF-85: Run. The start-up after the request's restart (SCF-81) runs it
  to its end:
  1. The plan is computed again (SCF-81), which writes
     `spork-convert.new` and `spork-convert.cfg`; then
     `spork-convert.new` is renamed to `spork-convert.toml`, the journal.
     It holds the target mode, the renames in order, the CRC-32 of the
     `spork.toml` it replaces (none for a card without one) and of the
     new one, and the plan as shown: the fingerprint, the devices before
     and after, the warnings and conflicts and the quirks.
  2. A `spork.new` on the card is removed, and `spork-convert.cfg` is
     renamed to `spork.new`.
  3. The renames, one per step, in plan order, each read from the
     journal on the card. A rename into a folder that does not exist yet
     makes the folder first.
  4. `spork.new` becomes `spork.toml` (WEB-130).
  5. The journal is removed.
  6. The start-up loads the new configuration. The outcome (`Converted
     to <mode> mode: <n> files renamed`, or why the run stopped) goes to
     the log, and the web interface and the status show it.

  No target is served during the run; hosts see the board's targets go
  away for the restart and come back converted.
- SCF-86: Power loss and card removal. At the next (re)initialization,
  before kiosk restore and image configuration, a journal on the card is
  completed: an interrupted rename of step 1 or 2 of SCF-85 (both names
  on the same data) keeps the new name; a rename whose old name exists
  and whose new name does not is done; one whose new name exists and
  whose old name does not counts as done; then steps 4 and 5 of SCF-85.
  When neither `spork.new` nor `spork.toml` holds the new configuration
  (its CRC-32 differs from the journal's), the renames done are undone
  instead, which moves files back out of the folders the run made (the
  folders stay), and the journal is removed. The log says `Completing card
  conversion to <mode>: <n> of <m> renames were done`. A
  `spork-convert.new` or `spork-convert.cfg` without
  `spork-convert.toml` is a plan that did not run and is removed, and so
  is a `spork-convert.cfg` beside a completed journal. While a journal
  is on the card, the `spork.new` rule of WEB-130 waits for it.
- SCF-87: Errors. When a rename fails (both names exist, neither exists,
  a write error) or `spork.new` cannot be installed, the firmware undoes
  the renames done, in reverse order, removes `spork.new` and the
  journal, keeps the old `spork.toml`, and reports the failed rename with
  its reason in the log, the console and the web interface. When the
  undo fails as well, the journal stays, the card is read by the
  `spork.toml` on it, the status counts a problem, and the web interface
  offers to try the completion again (WEB-146).
- SCF-88: Native to compatible. The renames and the new `spork.toml`
  make discovery reproduce the mapping:
  - a device whose `image` is a file, cue folder or folder tape in the SD
    root is renamed to
    `<prefix><ID character>[_<block size>][-<base>].<extension>`: the
    prefix of its type (CFG-072), the ID character (CFG-073), the block
    size when it differs from the type's default or the base contains
    `_`, and as base the whole native base name after step 2 of SCF-83,
    left out when it is empty or equals the generated `scsi<id>-<type>`
    of that device. Nothing in a native name is taken for a prefix, ID
    or block size (SCF-62). `MacOS9.img` at ID 1 becomes
    `HD1-MacOS9.img`, `scsi1-fixed.hda` becomes `HD1.hda`, `a.iso` at
    ID 10 with 2048-byte blocks becomes `CDA-a.iso`, `hda.vhd` at ID 0
    becomes `HD0-hda.vhd`. The device table loses `image`, `type`
    and `block-size` when the name gives them;
  - an image directory in the SD root of a type with a directory name
    (CFG-090) is renamed to `<prefix><ID character>` when that name is
    free, and `image-dir` is removed;
  - these stay in `spork.toml` as configured keys with their names,
    listed as "kept in the card configuration, file names cannot express
    it": image lists, other image directories, `RAW:` ranges, the ROM
    drive, images outside the SD root, LUN tables (SCF-70), and network
    and printer devices (`type` alone, NET-2, PRN-1);
  - of an image switch (DSK-120) the image of the open switch stays, in
    whatever position the switch is; `switch-image` and
    `switch-on-reset` are removed, and a warning names the image left
    out (DSK-120a);
  - every other device key stays in its device table;
  - `[system] card-mode = "compatible"` is set.

  In compatible mode the set `original-defaults` applies again (SCF-54).
  The plan lists, per ID, each quirk that comes into effect through it,
  with a switch "keep the current protocol behaviour" that writes those
  quirks as removals (`-<quirk>`) into `[system] quirks`. A quirk on by
  default (QRK-1b) is in effect in both modes, so it comes into effect
  through no conversion; that array names it only as a removal, where
  `[system]` removed it.

  The plan runs discovery (CFG-060 to CFG-096) on the card as the renames
  will leave it. A file that discovery would assign and that is not part
  of the mapping (an unused `HD5.img`, a list entry in the root named
  `reboot.img`) gets a leading `_`, which discovery skips (CFG-076), and
  its references are updated; the plan lists each with a switch that
  keeps its name and shows the device it then makes. A mapping that
  discovery does not reproduce is a conflict. Collisions follow SCF-84;
  the run follows SCF-85 to SCF-87.
- SCF-89: A conversion renames image files, image directories and their
  `.ori` copies only, and writes `spork.toml` only through `spork.new`.
- SCF-99: Names survive round trips. Converting a native card to
  compatible mode and back gives every renamed file and directory its
  native name again: SCF-83 takes off exactly the prefix, ID character
  and block size that SCF-88 added. A compatible name that SCF-88 would
  not produce (`HD40_512.hda` becomes `scsi4-fixed.hda`, then `HD4.hda`)
  changes in its first round trip only; from then on further round trips
  keep the names in both modes. Collision suffixes (SCF-84) are part of
  the name and stay.
- SCF-90: Console line commands (BCF-83 lists them):
  - `:mode` prints the card mode and the configuration source;
  - `:convert native` and `:convert compatible` ask for the plan, which
    the start-up after the restart computes (SCF-81) and writes into the
    log (renames, warnings, conflicts) with the line that runs it;
    the console shows it when it attaches again. `:convert native y`
    and `:convert compatible y` run the plan the start-up computed last
    (SCF-85); each rename and the outcome go to the log.
  - `:rom <path>` names the file, its size and the ROM drive's current
    content and capacity, and waits for `y` to program the file into the
    ROM drive (SCF-63, CFG-077, PLT-122); the console prints the start
    and the outcome. In compatible mode the header takes the ID, type
    and block size from the file's name (CFG-073, CFG-075), ID −1 when
    the name has none, and the file is renamed as DSK-44 says.
- SCF-91: Working memory. A conversion runs on every board, whatever
  holds the region of BCF-48, within a fixed budget:
  - the plan, the run, the completion and each page of the plan use a
    work area of 32 KiB of the RAM that the PHY's chunk buffers and the
    disks' transfer buffer leave idle while the bus is free or the card
    loads, and a stack of at most 32 KiB: on the RP2350 the chunk
    buffers, on the RP2040 the stack of the load (PLT-057b) for the plan
    and the run;
  - the work area holds the configuration text (16 KiB, SCF-5), the
    plan (about 10 KiB: at most 64 renames in 4 KiB of paths, 32
    warnings and conflicts in 1.5 KiB, the devices before and after in
    2 KiB, and the edits of the new configuration in 2 KiB) and the
    result of a discovery; a plan beyond that is a conflict;
  - the plan reads the configuration from the card and writes the new
    one to `spork-convert.cfg` between its passes, so one text buffer
    holds in turn the configuration, its parsed copy, the new
    configuration and the parsed copy that discovery runs on (SCF-88);
  - between the start-up's plan and the dialog the firmware keeps the
    target mode and the plan's fingerprint in RAM; the plan, the new
    configuration and the journal stay on the card.

### 15.11 Sector format cards

- SCF-95: A sector format card holds devices as ranges of card sectors
  where the other modes hold image files: `SectorSDBegin` and
  `SectorSDEnd` per ID of `bluescsi.ini`, `sector-sd-begin` and
  `sector-sd-end` per device table of `spork.toml` (decided 2026-12-19):
  - an ID whose `SectorSDEnd` is above 0 and that has no image
    directory and no image list is presented on card sectors
    `SectorSDBegin` to `SectorSDEnd` inclusive, as with
    `RAW:<first>:<last>` (CFG-085), with its type and block size from
    its keys; it takes the ID before discovery by file name, and logs
    `SCSI ID <n>: card sectors <first> to <last> (SectorSDBegin,
    SectorSDEnd)`;
  - a range that ends before it begins, or that overlaps the card's file
    system volume, is not presented and logs `SCSI ID <n>: card sectors
    <first> to <last> not presented: <reason>` (warning); so the
    `ST32430N` preset's range (CFG-045) on a card whose file system
    starts within it presents nothing.
  The SCSI2SD layout is not read (OQ-CFG-14).
- SCF-96: A card with a device on a range is in the mode "sector format"
  beside compatible and native (SCF-50): the start-up logs `Card mode:
  sector format (devices on ranges of card sectors)`, the status reports
  `"mode":"sector format"` and the System sub-tab's card mode group says
  so without a conversion button.
- SCF-97: A range lies clear of the file system, so CFG-111 does not
  apply to it: the board writes its log, saves and file operations on
  the card as in the other modes, and a `spork.toml` stays editable. A
  `bluescsi.ini` card is shown read-only as always (WEB-140), with a
  note that names the sector format instead of the offer to convert.
- SCF-98: A sector format card stays in its mode: a conversion request
  (SCF-80) is refused with `the card is in sector format (SCF-98)`.
