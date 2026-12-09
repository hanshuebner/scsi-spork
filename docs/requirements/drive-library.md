# Drive library (DRV-)

Requirements for drive personalities: a description of how one real drive
model answers a host, applied to an emulated target so it behaves as close
to that drive as the emulation allows. Personalities are files, so adding
a drive to the library means adding a file. Drive imaging (INI-) captures
one from every drive it images, and a capture-only run collects them
without imaging. Prefix `DRV-`.

Status: specified, not implemented.

- Informative: a personality is a measurement of a real device. It records
  the drive's answers (INQUIRY, VPD pages, mode pages, sense data, its
  supported commands) and its mechanical timing, so its source is the
  drive itself or its manual, as the clean-room rule requires.
- Informative: hosts that check the drive model are the reason for
  personalities: AIX matches INQUIRY strings in its device database, SGI
  `fx` and Sun `format` read the geometry pages, Apple HD SC Setup checks
  vendor strings and Apple's vendor page, and VMS and Ultrix tune by model
  (`docs/research/device-support-survey.md` §1.1).

## 1. Scope

- DRV-1: A personality shall describe a direct-access device (fixed disk,
  removable disk, magneto-optical, write-once) or a CD-ROM drive. Tape
  drives keep their personalities as device presets (TAP-97, TAP-100);
  the file format leaves room for them in a later version.
- DRV-2: Everything a personality does not describe follows the
  emulation's default behaviour for the device type, as without a
  personality.

## 2. File format

- DRV-10: A personality is a TOML file (TOML v1.0 without date and time
  values, as SCF-10 to SCF-12) with the extension `.drive.toml`. Binary
  data is written as strings of hex byte pairs separated by spaces
  (`"00 80 02 02 1F"`), so a diff between two files shows the bytes that
  differ.
- DRV-11: Tables and keys:

| Table | Keys | Content |
|---|---|---|
| `[drive]` | `format` (1), `vendor`, `product`, `revision`, `type` (device type name of SCF-12), `description`, `source` (`"capture"` or `"manual: <document>"`), `notes` | Identity and origin |
| `[capture]` | `firmware` (the scsi-spork version that captured it), `board`, `commands` (the opcodes sent), `complete` (bool) | How the file was made; absent for manual sources |
| `[inquiry]` | `data` | Standard INQUIRY data as the drive returned it to an allocation length of 255 |
| `[vpd.<page>]` | `data` | Each VPD page the drive lists on page 00h, `<page>` as two hex digits |
| `[mode.<page>]`, `[mode.<page>.<subpage>]` | `current`, `changeable`, `default`, `saved` | Each mode page in the four page controls, page code and length included |
| `[mode]` | `header`, `block-descriptor`, `long-lba` (bool) | The mode parameter header (medium type, device-specific parameter) and block descriptor of MODE SENSE(6) |
| `[capacity]` | `blocks`, `block-size`, `block-sizes` (array) | Capacity as READ CAPACITY reported it; the block sizes the drive accepts (from the block descriptor's changeable bits and the manual) |
| `[commands.<opcode>]` | `supported` (bool), `sense` | Per opcode probed (DRV-31): whether the drive implemented it, and the sense data it returned when it did not |
| `[sense]` | `invalid-opcode`, `invalid-field`, `lba-out-of-range`, `after-reset` | The full sense data of these conditions, which fixes the sense format, its length and the drive's vendor bytes |
| `[defects]` | `formats` (array of list formats), `header` | The READ DEFECT DATA formats the drive accepts and its header |
| `[log.<page>]` | `data` | Each LOG SENSE page the drive lists on page 00h |
| `[buffer]` | `descriptor` | The READ BUFFER descriptor (mode 3) |
| `[mechanics]` | the parameters of MEC-2 | Timing, measured (DRV-36) or from the manual |
| `[quirks]` | `names` (array) | Quirks the drive needs (QRK-) |
| `[unit]` | `serial`, `identifiers`, `inquiry-ranges` | Data unique to the drive that was captured (DRV-13) |

- DRV-12: A missing table or key means "not known" and leaves the
  emulation's default (DRV-2). An unknown key or table is a problem
  (SCF-10) and the rest of the file applies. A file of a higher `format`
  than the firmware's is refused with a problem message.
- DRV-13: Unit-specific data stays out of the emulation: the serial
  number of VPD page 80h, the identifiers of VPD page 83h, and the byte
  ranges of INQUIRY data that hold a serial number (`inquiry-ranges`,
  from the manual or found by DRV-34) are recorded in `[unit]` only. The
  emulated target answers with its own serial number (TGT-) and a
  locally assigned identifier in their place. Exporting a personality
  for the library (DRV-44) removes `[unit]`.

## 3. Capture

- DRV-30: Drive imaging (INI-031) shall capture the personality of every
  direct-access, optical, write-once and CD-ROM target after the probe and
  before the copy (INI-046). A capture-only run captures without imaging
  (INI-047).
- DRV-31: Capture shall send only commands that change nothing on the
  drive or its medium:
  - INQUIRY, standard data and every VPD page listed on page 00h;
  - MODE SENSE(6) and, when the drive implements it, MODE SENSE(10), for
    page 3Fh in all four page controls, with subpages (FFh) on drives
    that report SCSI-3 or later; page by page (01h to 3Eh) when 3Fh is
    refused;
  - READ CAPACITY(10), and READ CAPACITY(16) on drives with more than
    2^32 blocks;
  - REPORT SUPPORTED OPERATION CODES when the drive implements it;
    otherwise one probe of each opcode of this list, each with a transfer
    length of zero where the command has one: TEST UNIT READY, REZERO
    UNIT, REQUEST SENSE, READ(6) with LBA 0 (one block), READ(10) and
    VERIFY(10) with length 0, SEEK(6), SEEK(10), PRE-FETCH with length 0,
    READ DEFECT DATA, LOG SENSE page 00h, READ BUFFER mode 3, RECEIVE
    DIAGNOSTIC RESULTS page 00h, READ LONG with length 0, MODE SENSE(10),
    READ(12) with length 0, READ CAPACITY(16);
  - READ DEFECT DATA with a header-only allocation, per list format;
  - LOG SENSE of every page listed on page 00h;
  - READ BUFFER mode 3;
  - REQUEST SENSE after each CHECK CONDITION;
  - READ(10) of one block beyond the last LBA, and a READ(10) with a
    reserved bit set, for the sense of `[sense]`.
- DRV-32: Capture shall never send a command that writes or changes the
  drive: no WRITE of any kind, FORMAT UNIT, REASSIGN BLOCKS, MODE SELECT,
  WRITE BUFFER, SEND DIAGNOSTIC, START STOP UNIT with LoEj, LOG SELECT,
  PREVENT ALLOW MEDIUM REMOVAL, and no opcode from C0h to FFh (vendor
  specific). The list of opcodes sent is recorded in `[capture]
  commands`.
- DRV-33: A command the drive refuses (CHECK CONDITION with ILLEGAL
  REQUEST) is recorded as not supported with its sense data; a command
  that times out or ends the connection ends that part of the capture,
  marks the file `complete = false`, and the capture goes on with the
  next part.
- DRV-34: Capture shall read the standard INQUIRY data twice, at
  allocation lengths 36 and 255, and compare the vendor-specific area
  with VPD page 80h; bytes that equal the serial number go into
  `[unit] inquiry-ranges`.
- DRV-35: On removable media, capture runs once per ID and boot, for the
  drive. Values that depend on the medium (`[capacity]`, the block
  descriptor) are recorded from the first medium and marked as such in
  `notes`.
- DRV-36: Timing measurement (`[initiator] capture-timing`, default true,
  INI-048), after the identity capture and before the copy, at most 2 min:
  - the media rate from the copy's own sequential reads, recorded when the
    copy ends;
  - seek times from single-block reads at increasing distances (1
    cylinder, one third, full stroke, by the geometry of mode page 04
    when present, else by fractions of the capacity), with FUA set where
    the drive accepts it so its cache cannot answer;
  - the rotation period from repeated reads of one block with FUA;
  - the time from START STOP UNIT (Start = 1) to ready, when the drive
    was stopped at the probe.
  Values that the measurement cannot separate from the drive's cache are
  left out.
- DRV-37: Capture shall take at most 60 s without timing measurement and
  log `Captured drive personality <vendor> <product> <revision> to <file>`
  or the part that failed.

## 4. Library

- DRV-40: The library is the built-in personalities in the firmware plus
  the `.drive.toml` files in `/drives/` on the SD card. A card file with
  the same vendor, product and revision as a built-in one replaces it.
- DRV-41: Imaging shall write the captured personality next to the image
  as `<image base>.drive.toml` (`HD20_imaged.drive.toml`), and, when the
  library has no personality of that vendor, product and revision, also
  into `/drives/<vendor>_<product>_<revision>.drive.toml`, with
  characters outside letters, digits, `-` and `.` replaced by `_`.
- DRV-42: The built-in library is built from the files in the repository
  directory `drives/`. A host test parses every file there, checks it
  against DRV-11 and DRV-12, and checks that none holds `[unit]` data.
  Adding a drive to the built-in library is adding its exported file
  (DRV-44) to that directory; `CONTRIBUTING.md` says how.
- DRV-43: Personalities from manuals carry `source = "manual: <document
  id>"` and only what the manual states.
- DRV-44: The web interface lists the library (built-in and card) with
  vendor, product, revision, type, source and whether the file is
  complete, takes uploads of `.drive.toml` files into `/drives/`, and
  exports a personality for the library: the file without `[unit]`.

## 5. Selection

- DRV-50: A personality is selected per ID with `drive = "<vendor>
  <product>"` or `drive = "<vendor> <product> <revision>"` in
  `[device.<id>]` (SCF-11), matched case-insensitively against the
  library. Without a revision, the highest revision in the library
  applies. `drive-file = "<path>"` selects a file outside the library.
  An unknown drive is a problem and the ID runs without a personality.
- DRV-51: Precedence (CFG-010): a personality applies at step 5, in place
  of the device preset and the default drive identity; the keys of
  `[device.<id>]` (step 6) override what it sets (vendor strings, block
  size, mechanics). `drive` and `device` on the same ID are a problem;
  `drive` applies.
- DRV-52: A personality whose `type` differs from the ID's device type
  (from the image name or `type`) is a problem and the ID runs without
  it.
- DRV-53: Image creation (CFG-100) for an ID with a personality creates
  the image at the personality's capacity when the request names no size.

## 6. Emulation with a personality

- DRV-60: INQUIRY shall return the personality's data truncated to the
  allocation length, with these fields set by the emulation:
  - the peripheral qualifier and type of the ID's state (TGT-);
  - the serial number ranges of DRV-13;
  - capability bits the emulation does not provide cleared: Sync when
    synchronous transfer is off for the ID, WBus16 and WBus32 (narrow
    bus), CmdQue without tagged queuing, Linked and RelAdr without
    linked commands. Each cleared bit is logged once at load.
- DRV-61: VPD pages shall be the personality's, with pages 80h and 83h
  from the emulation (DRV-13). Page 00h lists exactly the pages served.
- DRV-62: MODE SENSE shall return the personality's pages in the
  requested page control. The emulation keeps current values and accepts
  MODE SELECT for the bits the `changeable` mask allows; other changes
  get the drive's invalid-field sense. Fields the emulation implements
  (block length, the geometry of pages 03h and 04h, WCE and RCD of page
  08h with PLT-187 and MEC-15, the control page) act as specified there;
  the others are reported and stored but have no effect.
- DRV-62a: MODE SELECT with SP = 1 saves the pages in `<image>.mode.toml`
  next to the image (OQ-DRV-1), in the format of `[mode.<page>]` with the
  `saved` key only. At load, the saved values of that file replace the
  personality's saved values and become the current values. The file is
  written while the bus is free, a new copy beside the old one and then
  renamed over it (SCF-85), so a power loss keeps the old or the new
  values. Deleting the file returns the ID to the personality's values.
- DRV-63: When the image's capacity differs from the personality's,
  READ CAPACITY reports the image's capacity, the cylinder count of mode
  page 04h is recomputed from it with the personality's heads and
  sectors, and a notice is logged.
- DRV-64: An opcode the personality records as not supported shall be
  answered with CHECK CONDITION and the drive's recorded sense data,
  including opcodes the emulation implements. An opcode the personality
  records as supported that the emulation does not implement keeps the
  emulation's answer and is logged once at load.
- DRV-65: Sense data shall use the drive's format and length from
  `[sense]`, with the sense key, codes and information fields of the
  condition at hand; vendor bytes keep the drive's values.
- DRV-66: READ DEFECT DATA shall answer in the drive's list formats with
  empty lists; LOG SENSE returns the recorded pages; READ BUFFER mode 3
  returns the recorded descriptor.
- DRV-67: With `mechanics = "auto"` (MEC-3) an ID with a personality uses
  its `[mechanics]` table.
- DRV-68: The quirks in `[quirks]` apply to the ID as if selected by a
  device personality (QRK-).
- DRV-69: The status page and the log show the personality of each ID
  (vendor, product, revision, source), and the parts that DRV-60 and
  DRV-64 could not reproduce.
