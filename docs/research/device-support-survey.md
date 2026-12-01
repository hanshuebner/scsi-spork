# Device support survey

Device classes and concrete device personalities worth emulating, with the
commands and features each needs beyond the generic target core, and the host
systems that use them. Sources are the standards and manuals catalogued in
`manuals/catalog.md` (paths below are relative to `manuals/pdf/`) plus general
knowledge of the host systems. This document is research input; a class
becomes a requirement once chosen.

"Basics" below means the generic target command set every personality gets
from `docs/requirements/target-core.md`: TEST UNIT READY, REQUEST SENSE,
INQUIRY (with EVPD 00/80/83), MODE SENSE/SELECT (6 and 10), RESERVE/RELEASE,
SEND DIAGNOSTIC, RECEIVE DIAGNOSTIC RESULTS, unit attention handling.

Existing BlueSCSI coverage (from the requirement documents): fixed disk,
removable disk, Zip, floppy (as removable disk with floppy identity),
magneto-optical (as removable direct-access), CD-ROM with audio, tape (raw
and SIMH TAP/TPC images, QIC/DDS density codes, COPY to and from an emulated
disk), printer (type 02, Mac-oriented), DaynaPORT network, Amiga network,
Toolbox vendor commands.

## 1. Direct-access devices (peripheral device type 00h)

### 1.1 Fixed disks

Key commands beyond basics: READ/WRITE (6, 10, 12, 16), READ CAPACITY (10, 16
for > 2 TB), VERIFY, WRITE AND VERIFY, FORMAT UNIT with defect lists, READ
DEFECT DATA, REASSIGN BLOCKS, SEEK, START STOP UNIT, PREFETCH, SYNCHRONIZE
CACHE, READ/WRITE LONG, READ/WRITE BUFFER, LOG SENSE, MODE pages 01 (error
recovery), 02 (disconnect/reconnect), 03 (format device), 04 (rigid disk
geometry), 07, 08 (caching), 0A (control), 0C (notch), vendor page 00 or 30h.

Special features:

- **Non-512 sector sizes.** 256 (early SASI/CCS hosts, CP/M and early Unix
  controllers), 1024 and 2048 (hosts that format optical-sized blocks onto
  disks, some HP and Sony NEWS configurations), 520/524/528 bytes (IBM
  AS/400 and RS/6000 RAID, HP NonStop, NetApp-style checksummed arrays).
  MODE SELECT block
  descriptor plus FORMAT UNIT must change the logical block length and the
  image must store the extra bytes. Sources: `hp/disc/scsi/5959-1412_9753XS...`
  (HP 9753 variants), `seagate/scsi/77738479J_...` (block descriptor rules),
  `fujitsu/disk/M262XS/43FH5057E-02_...` (format parameter page).
- **Geometry pages that match a real drive.** Sun `format`, SGI `fx`, HP-UX
  `mediainit`, DEC `rzdisk`, NeXT `disk`, A/UX and Apple HD SC Setup read
  pages 03/04 and sometimes refuse a drive whose geometry looks invented. Each
  personality carries the page 03/04 values of the drive it impersonates
  (Wren, ProDrive, Hawk, HP 975xx, IBM DORS, Fujitsu M26xx).
- **Vendor-unique identity checks.** Apple HD SC Setup only formats drives with
  known vendor/product strings and Apple's vendor page; SGI `fx` matches
  inquiry strings against a table; NeXT and A/UX accept any drive. Sources:
  `seagate/scsi/ST-157N_Apple/...`, `seagate/scsi/ST-225N_Apple20/...`.
- **Tagged command queuing** (SIMPLE/ORDERED/HEAD OF QUEUE tags, QUEUE FULL
  status, control mode page QErr/DQue): required to look like a SCSI-2 disk to
  Solaris, HP-UX 10+, AIX, Linux and Windows NT, which enable queuing when the
  inquiry CmdQue bit is set. Sources: `quantum/Empire/...`,
  `seagate/scsi/77738479J_...`.
- **Multiple LUNs per ID.** SASI controllers (Xebec S1410, OMTI 5x00, DTC 520)
  and bridge boards (Emulex MD21/MT02, Adaptec ACB-4000) expose two drives as
  LUN 0 and LUN 1. Hosts that expect this: Sun-2/Sun-3 (MD21 with two disks,
  MT02 with LUN 0 tape), early Unix workstations, CP/M and MP/M SASI systems.
- **Write protection, cache control**: WP bit in mode header, WCE/RCD in page
  08.

Host systems: all of them. Specific personalities:

| Personality | Vendor/product | Why |
|---|---|---|
| Quantum ProDrive 40S/80S | `QUANTUM` `P40S 940-40-94xx` | Classic Mac, Amiga, Atari, NeXT OEM disk |
| Seagate ST225N/ST157N | `SEAGATE` `ST225N` | Apple HD20SC/HD40SC; Apple-specific firmware |
| CDC Wren III/IV/V | `CDC` `94171-9` etc. | Sun-3/4, Apollo, SGI IRIS 4D, NeXT |
| Seagate ST41200N | `SEAGATE` `ST41200N` | SGI, Sun, NeXT, DEC |
| HP 97556/C2247/C3010 | `HP` `97556`, `C2247` | HP 9000/300/700, HP 1000 with HP-UX checks |
| IBM DORS/DPES | `IBM` `DORS-32160` | RS/6000 AIX (ODM matches inquiry strings) |
| DEC RZ23/RZ24/RZ25/RZ26 | `DEC` `RZ24 (C) DEC` | VMS and Ultrix accept unknown disks but tune by RZ model |
| Fujitsu M2266S/M2624 | `FUJITSU` `M2266S` | Sun, DEC, PC Unix |
| Generic SCSI-2 disk | configurable | everything else |

### 1.2 Removable disks

Key commands beyond basics: START STOP UNIT with LoEj, PREVENT ALLOW MEDIUM
REMOVAL, media-change unit attention (28h), NOT READY / MEDIUM NOT PRESENT
(3Ah), READ FORMAT CAPACITIES (for later hosts), vendor eject and
protection commands.

Personalities:

| Personality | Notes | Hosts |
|---|---|---|
| SyQuest SQ555/SQ5110C (44 MB), SQ5200C (88 MB), EZ135, SyJet | Removable bit, eject on START STOP; SyJet vendor commands | Mac, Atari ST (very common), Amiga, PC |
| Iomega Zip 100/250 | Zip-specific inquiry, vendor mode page 2Fh, password protect commands (06h/0Ch vendor), eject | Mac, Amiga, PC |
| Iomega Jaz 1 GB / 2 GB | vendor page 2Fh, eject | Mac, PC, SGI |
| Iomega Bernoulli Box II / MultiDisk 150 | removable; Bernoulli cartridge sizes (20/44/90/150 MB) | Mac, PC, Atari |
| Castlewood ORB | removable | Mac, PC |

Sources: `syquest/58082-001revC_SQ555_OEM_Ref_Jun90.pdf`,
`syquest/syjet/112857-001A_...`. Zip/Jaz vendor pages are not on bitsavers;
they can be measured from real drives.

### 1.3 SCSI floppy drives

Key commands: FORMAT UNIT with format descriptor (cylinders, heads, sectors,
sector size 128/256/512/1024), MODE page 05 (flexible disk page: transfer
rate, heads, sectors per track, bytes per sector, cylinders, step rate,
motor delays), READ FORMAT CAPACITIES (23h), medium type code in the mode
header (1Eh 720 KB, 1Fh 1.44 MB, etc.), write protect, media change.

Special features: sector sizes 128–1024; FM vs MFM; 300/360 rpm; per-track
formatting of non-uniform disks (CP/M and Japanese 1.25 MB 1024-byte
formats); medium type code determines what the host thinks is loaded.

Personalities: TEAC FC-1 (FD-235HS behind a SCSI bridge, used in Sharp
X68000 SCSI floppy units, Sun, HP 9000/700, SGI Indigo floptical), DaynaFile
(PC floppy for Mac), Sun SCSI floppy, Insite I325 floptical (21 MB, used by
SGI), Iomega Io20S (existing identity), NEC FD1231H SCSI (PC-98).

Hosts: SGI (floptical), HP 9000/700 (`/dev/floppy`), Sun (SCSI floppy on
SPARCstation via bridge), X68000, PC-98, Mac (DaynaFile).

The existing firmware presents floppy as a removable disk with an Iomega
identity; it does not implement page 05, the medium type code or variable
format geometry. Sources: `daynaCommunications/DaynaFILE/...`,
`teac/FC-1/FD-235HS-1100_Specification.pdf`, X3.131-1994 §9.3.3.

### 1.4 RAM disk / solid-state

Plain direct-access device without image file, backed by PSRAM on boards that
have it. Useful as scratch and for benchmarking hosts. DEC EZ51/EZ54 solid
state disks are the real precedent (`dec/brochures/DEC-StorageWorksEz5x...`).

## 2. Write-once (type 04h) and optical memory (type 07h)

Key commands (X3.131-1994 §15, §16): READ/WRITE (10, 12), WRITE AND VERIFY,
MEDIUM SCAN (38h, finds blank or written areas), SEARCH DATA, READ UPDATED
BLOCK (2Dh), UPDATE BLOCK (3Dh), ERASE (10) (2Ch) and ERASE (12) (ACh),
READ GENERATION (29h), mode page 06 (optical memory page). For WORM: blank
check sense on reading unwritten blocks and on writing written ones
(sense key 08 BLANK CHECK / 07 DATA PROTECT).

Special features:

- **Erase-before-write** on magneto-optical: a WRITE to an unerased block takes
  two passes on real drives; ERASE pre-erases. The emulation tracks an
  "erased" bitmap so that hosts using ERASE + WRITE WITHOUT ERASE (vendor or
  SCSI-3 EBP bit in WRITE(10) byte 1 bit 2) behave correctly.
- **Sector sizes 512, 1024 (3.5in 640 MB / 5.25in 650 MB 1024-byte media),
  2048 (3.5in 1.3 GB GigaMO)**. NeXT uses 1024-byte MO; Sony NEWS uses 1024;
  Mac MO drivers support both.
- **WORM semantics**: write-once per block, media scanning to find the next
  writable block, generation numbers on rewritable optical with update.
- **Defect management** via spare-sector pools reported in page 06 and READ
  DEFECT DATA.
- **Optical library** behaviour (see section 6).

Personalities:

| Personality | Type | Hosts |
|---|---|---|
| Canon OMD-1 (NeXT built-in MO) | 07h, 1024-byte sectors | NeXT Computer/Cube (boot device) |
| Sony SMO-E501/D501 5.25in MO | 07h, 512/1024 | Sony NEWS, NeXT external, DEC RWZ01, HP C1716 |
| Fujitsu M2512/M2513 3.5in MO | 07h or 00h | Mac, PC, Atari, Amiga |
| Maxoptix Tahiti, MOST RMD-5200 | 07h | Mac, PC, Sun |
| OSI LD1200 / Optimem 1000 12in WORM | 04h | Archival systems, early Sun/VAX imaging |
| DEC RWZ01/RWZ5x | 07h | VMS and Ultrix optical |
| HP C1716 MO | 07h | HP-UX, HP optical jukeboxes |

The existing firmware presents MO as direct-access type 07 with removable bit
but no erase/WORM semantics. Sources:
`sony/mo/SMO-D501_...`, `sony/mo/SMO-E501_...`,
`cdc/opticalStorageIntl/75114906A_OSI_SCSI_LD_1200_Maint_1984.pdf`,
`optimem/080129_03_SCSI_IntfMan_Oct85.pdf`,
`components/cirrusLogic/_dataSheets/CL-SM331_...`.

## 3. CD-ROM and CD writers (type 05h)

Key commands beyond basics: READ (10/12), READ TOC/PMA/ATIP (formats 0, 1, 2
raw, 4 ATIP), READ SUB-CHANNEL, READ HEADER, PLAY AUDIO (10/12/MSF/TRACK
INDEX), PAUSE/RESUME, STOP PLAY/SCAN, READ CD and READ CD MSF (raw 2352,
subchannel), GET CONFIGURATION, GET EVENT STATUS NOTIFICATION, MECHANISM
STATUS, READ DISC INFORMATION, READ TRACK INFORMATION, SET CD SPEED, mode
pages 0D (CD device parameters), 0E (audio control), 2A (capabilities).

Special features:

- **2048 and 512-byte block mode.** Sun, SGI, HP and DEC boot from CD only if
  the drive switches to 512-byte blocks via MODE SELECT block descriptor
  (density code 0 / block length 512). Apple CD-ROM drivers expect 2048 but
  query vendor pages. Sources: `toshiba/cdrom/XM-3301B_2X/...`,
  `toshiba/cdrom/Toshiba_CD-ROM_SCSI-2_Interface_Specifications_...`.
- **Vendor-unique audio commands.** Toshiba (C0h–C7h), NEC (D8h–DFh), Sony
  (C0h–C9h), Pioneer (C0h–CAh), Hitachi. Pre-SCSI-2 hosts and old players use
  them: Sun `cdplayer` (Toshiba), SGI `cdplayer`, NEC CD-ROM on PC-98/FM
  Towns, Apple CD-ROM Driver (Sony CDU-8001/CDU-541 vendor set). Sources:
  `nec/cdrom/NEC_CDR-75_CDR-77_...`, `sony/cdrom/CDU541-25_AppleCD_150/...`,
  `pioneer/cdrom/OB-U0077C_...`, `texel/Texel_DMxx28_...`.
- **Mode 2 / XA / CD-i / multi-session / mixed-mode** (Photo CD needs
  multi-session READ TOC format 1; Video CD and CD-i need mode 2 form 2 raw
  sectors; 2336/2340/2352 block sizes via block descriptor density codes 81h,
  82h).
- **CD-R/RW writer personality** (SEND CUE SHEET, WRITE (10) in TAO/DAO/SAO,
  RESERVE TRACK, SYNCHRONIZE CACHE, CLOSE TRACK/SESSION, BLANK, mode page 05
  write parameters). Lets vintage Mac/PC burning software "burn" into an
  image file. Sources: `sony/cdrom/user_man/cdu924s_...`,
  `panasonic/cdrom/CW-7503_20X_SCSI/CW-7503_UM.pdf`.
- **DVD-ROM / BD-ROM profiles** via GET CONFIGURATION feature descriptors for
  hosts that use MMC-3+ (later Macs, Linux); 2048-byte only, large capacity.
  Sources: `pioneer/dvd/DVD_Command_Set.pdf`, `pioneer/dvd/BDR-203_...`.
- **CD changers** (Pioneer DRM-604X, NEC Multispin 4x4, Nakamichi MJ-4.4/5.16)
  expose discs as LUNs or slots; see section 6.

Personalities: Apple CD SC (Sony CDU-8001), AppleCD 150/300 (Sony CDU-541,
CDU-8003), Toshiba XM-3201B/XM-3301B/XM-4101B (Sun/SGI/DEC boot), DEC RRD40/
RRD42/RRD43 (Toshiba/Sony OEM), NEC CDR-74/77/84 (PC-98, FM Towns), Plextor
PX-43CH/PX-63CS, Pioneer DRM-604X changer.

Hosts: Mac (all), Sun (needs Toshiba/Sony with 512-byte mode for OS install),
SGI (Toshiba with 512-byte blocks), HP 9000/700, DEC (RRD4x), NeXT, Amiga,
Atari, Acorn, X68000, FM Towns (CD boot, NEC/Sony vendor audio).

## 4. Sequential-access devices (type 01h)

Key commands: REWIND, READ, WRITE, WRITE FILEMARKS (with WSmk setmarks), SPACE
(blocks, filemarks, sequential filemarks, setmarks, end of data), READ BLOCK
LIMITS, ERASE (short/long), LOAD UNLOAD (retension, EOT), LOCATE, READ
POSITION, VERIFY, RECOVER BUFFERED DATA, READ REVERSE, TRACK SELECT (QIC
pre-SCSI-2), PREVENT ALLOW, LOG SENSE (error counters, compression ratio),
mode pages 0F (data compression), 10 (device configuration), 11 (medium
partition), 1D (DDS/DLT vendor).

Special features:

- **Fixed vs variable block mode**, block size in the mode block descriptor,
  ILI and residues for short records.
- **Density codes** (05 QIC-24, 0F QIC-120, 10 QIC-150, 11 QIC-320/525, 12
  QIC-1350, 13 DDS, 24 DDS-2, 25 DDS-3, 26 DDS-4, 14/15/8C 8mm, 02/03 9-track
  1600/6250, 1A/1B/41 DLT). Hosts pick the density from the device name
  (`/dev/rst8`, `rmt0h`) and reject mismatches.
- **Setmarks** (DDS, 8mm, some QIC): SPACE code 4 and WSmk.
- **Partitions** (DDS MODE page 11: FDP/SDP/IDP; LOCATE with CP bit). Used by
  HP-UX `fbackup` index partitions and DEC MDMS.
- **Early warning / end of medium** reporting with configurable capacity.
- **Record-structured images** for 9-track (variable records up to 64 KB,
  odd lengths), already partly supported via SIMH TAP/TPC.
- **Compression page** with fake compression statistics so backup software
  that checks the DCE bit is satisfied.
- **QIC-02-era quirks**: SASI tape controllers (Emulex MT02, Adaptec ACB-3530,
  NCR ADP-55) implement 6-byte commands only, vendor mode data, and Sun-2/3
  expect MT02 vendor sense formats. Sources: `emulex/MT0251001-F_...`,
  `emulex/MD2352501-E_SCSIpgRef_Mar88.pdf`, `sun/sun2/diag/Sun_SCSI_Tape_...`.
- **COPY (18h)** as copy manager between tape and disk (Tandberg TDC 3820 on
  Nixdorf TAMOS; Exabyte and some QIC drives also implemented it).

Personalities:

| Personality | Density/format | Hosts |
|---|---|---|
| Tandberg TDC 3820 / 3800 | QIC-525 native, QIC-120/150, COPY | Nixdorf Targon/TAMOS, Siemens, Unix SysV |
| Tandberg TDC 4100/4200/4222 | QIC-525/1000/2GB | same plus Sun, SGI |
| Archive Viper 2060S/2150S | QIC-150 | Sun-3/4, SGI 4D, NeXT |
| Wangtek 5150ES/5525ES | QIC-150/525 | Sun, SGI, HP, PC |
| Emulex MT02 + Archive Sidewinder | QIC-24, SASI-style | Sun-2/Sun-3 SCSI tape (boot and install tapes) |
| Cipher 540S | QIC-24/120 | Masscomp, Convergent, PC |
| Apple Tape Backup 40SC | DC2000 (QIC-40 like) | Mac with Apple Backup software |
| Exabyte EXB-8200/8500/8505 | 8mm | Sun, DEC, SGI, IBM, HP |
| HP 35470A/C1533A, Sony SDT-5000/9000, Archive Python | DDS-1/2/3 | everything 1990s; Sun/SGI/HP-UX/AIX/DEC |
| DEC TK50Z/TZ30, TZ85/TZ87 (DLT) | CompacTape, DLT | VAXstation, DECstation, Alpha (VMS needs DEC strings) |
| DEC TSZ07, Kennedy 9612, HP 88780, M4 9914, Qualstar 34xx, CDC 92181 | 9-track 800/1600/6250 | Sun, VAX, PDP-11 via MSCP-SCSI, HP 9000/1000 |
| IBM 7208 (Exabyte), IBM 4 mm | 8mm/DDS | AIX (ODM matches inquiry) |

Sources: Tandberg TDC 4000/4100 SCSI-2 functional specs and reference
manuals, Archive Viper manual, Wangtek 5525ES OEM manual, Exabyte SCSI
references, HP DDS OEM manuals and integration guide, Sony DDS product
descriptions, Quantum DLT manuals, DEC TSZ07 technical manual, Kennedy 96x2,
HP 88780, M4 Data 9914, CDC 92181 (all in the catalog).

**TDC 3820.** No manual titled for the TDC 3800 series is on bitsavers, but
two catalogued Tandberg documents cover it:

- The SLR (TDC 4000) series SCSI-2 functional specification
  (`tandbergData/qic_tape/4000/423042_...`) explicitly includes the
  "SLR2 525MB (TDC 3820 MK2)", states that the MK2 is compatible with the
  standard TDC 3800 plus additions, and marks every 3820-specific difference
  in the text. Its INQUIRY table gives vendor `TANDBERG` and product
  ` TDC 3820` (leading space), followed by a PROM ID character (`=` for
  Tandberg standard SCSI-2), a two-digit PROM revision and a PROM type
  (`:` released). It also specifies COPY (chapter 8, appendix A: backup and
  restore copy functions and sense handling during copy), which is the
  command TAMOS uses.
- The TDC 36x0 reference manual (`tandbergData/qic_tape/3620_3640_3660/...`)
  documents the SCSI-1 variant of the previous generation; its INQUIRY table
  shows product ` TDC 3800` for the SCSI models.

The TDC Quick Sheet (`tandbergData/qic_tape/71T0251_...`) lists the
TDC 3810/3820 class as 525 MB native QIC-525 (density 11h, DC6525 media,
26 tracks, 512/1024-byte and variable blocks), writing QIC-525/150/120 and
reading QIC-24 as well. The TDC 4100 reference manual refers to separate
"TDC 3800 SCSI-1" and "TDC 3800 SCSI-2" interface functional specifications
(publication 5871 is the TDC 3800 reference manual); those are not on
bitsavers. Consequences for the existing requirements: the TDC 3820's native
density is QIC-525 (11h), with QIC-150 (10h) used when the host or the
cartridge selects it, and the inquiry strings in open question Q-T12 are
answered by the 4000-series specification for the MK2 drive.

## 5. Printers (type 02h)

Key commands: PRINT (0Ah), SLEW AND PRINT (0Bh), FLUSH BUFFER (10h), FORMAT
(04h, forms/fonts download), RECOVER BUFFERED DATA, SYNCHRONIZE BUFFER, STOP
PRINT (1Bh), mode pages 02 (disconnect), 03 (parallel printer interface), 04
(serial printer interface), 05 (printer options).

Personalities: Apple LaserWriter II SC/Personal LaserWriter SC (QuickDraw
printers over SCSI, vendor protocol with page bitmaps), GCC PLP II/Personal
LaserPrinter, Apple StyleWriter-class SCSI variants, generic type 02 printer
that saves the byte stream (PostScript/PCL) to SD.

Hosts: Mac (LaserWriter SC driver), Sun (SCSI printers rare), Atari (Atari
SLM804/605 laser on ACSI; ACSI is SASI-like and a candidate via an adapter
mode).

The existing firmware has a Mac-oriented printer; the LaserWriter SC protocol
and generic type-02 printing to a file are not covered.

## 6. Medium changers and autoloaders (type 08h)

Key commands (X3.131-1994 §17, SMC): MOVE MEDIUM (A5h), EXCHANGE MEDIUM
(A6h), POSITION TO ELEMENT (2Bh), READ ELEMENT STATUS (B8h, element types
medium transport, storage, import/export, data transfer, with volume tags),
INITIALIZE ELEMENT STATUS (07h), REQUEST VOLUME ELEMENT ADDRESS / SEND VOLUME
TAG, mode pages 1D (element address assignment), 1E (transport geometry), 1F
(device capabilities), PREVENT ALLOW for the mailslot.

Special features:

- **Element addressing**: transport, slots, mail slots and drives each have
  an address range given by page 1D; hosts read it before anything else.
- **Barcodes / volume tags** (PVolTag) mapped from image file names.
- **Drive element ↔ SCSI ID mapping**: the data-transfer element points to a
  tape, CD or MO target on another ID (or a LUN of the changer ID). Moving a
  medium means swapping the image behind the drive target and raising a
  unit attention there.
- **Sequential/stacker mode** for autoloaders without SMC (DEC TZ857/TZ877,
  HP DDS autoloader in stacker mode): unload advances to the next cartridge.
- **CD changer LUN mode** (NEC 4x4, Pioneer DRM-604X): each disc is a LUN of
  one ID, plus Pioneer's vendor changer commands.

Personalities: Exabyte EXB-10i/10h/210/690D, HP C1553A/C1557A DDS autoloader,
Seagate/Archive DAT autoloaders (Scorpion/Python 4586NP), DEC TZ877/TL810,
Quantum/ATL DLT libraries, Pioneer DRM-604X/DRM-624X CD changers, NEC
Multispin 4x4, HP/DEC optical jukeboxes (RW500, HP C1700).

Hosts: Sun (Solaris `sst`, Legato/Networker, Amanda `chg-scsi`), SGI (Networker,
`mtx`), HP-UX (`schgr`), AIX, DEC Unix (`mc`), VMS (MRU, MDMS/SLS),
Windows NT RSM, Linux `mtx`/`chio`, Mac Retrospect.

Sources: `exabyte/690D_Library/329621-001_...`,
`seagate/tape/10002663-003_...`, `quantum/DLT/ACL2640/...`,
`dec/magtape/tz8x/EK-TF857-SM-004_...`, `pioneer/cdrom/OB-U0077C_...`,
SMC drafts (catalog T10 list). Not supported by the existing firmware.

## 7. Scanners (type 06h)

Key commands (X3.131-1994 §14): SET WINDOW (24h), GET WINDOW (25h), SCAN
(1Bh), READ (28h, data type codes: image, halftone, gamma, ...), SEND (2Ah,
gamma tables, halftone masks), OBJECT POSITION (31h, ADF feed), GET DATA
BUFFER STATUS (34h), vendor commands for calibration.

Personalities: HP ScanJet IIc/IIcx/3c/4c (type 03 processor device with HP
SCL escape sequences over SEND/RECEIVE, not type 06), Apple Scanner/OneScanner
(vendor), Ricoh IS50/IS410/IS510 (type 06, SCSI-2 scanner command set), UMAX
Vista/Mirage (type 06 with vendor windows), Microtek ScanMaker (type 06,
vendor), Epson ES-xxxx (type 03 with ESC/I), Nikon Coolscan.

Emulation idea: serve a stored image file (or a generated test chart) as the
scanned page in the requested window and resolution, so vintage scanning
software and TWAIN drivers can be exercised and used as an image importer.

Hosts: Mac (Photoshop plugins, OFOTO), PC (ASPI/TWAIN), Sun/SGI (rare), Atari,
Amiga. Sources: `ricoh/IS510_IS520_refMan_1995.pdf`,
`apple/service/Apple_Service_Technical_Procedures_Apple_Scanner-Oct_1991.pdf`.
Not supported by the existing firmware.

## 8. Processor devices (type 03h)

Key commands: SEND (0Ah), RECEIVE (08h), with optional AEN (asynchronous
event notification). The device is a mailbox: the host sends arbitrary
buffers and receives arbitrary buffers.

Uses:

- **HP ScanJet** and **Epson** scanners speak type 03 with a command language
  inside SEND/RECEIVE; a ScanJet personality falls into this class.
- **Host-to-host link**: two hosts on one bus (or a host and the firmware)
  exchange data; Atari "SCSI Link", Mac "SCSI networking" products, and the
  firmware's own control channel (file transfer to SD, configuration,
  logging) as a cleaner alternative to Toolbox vendor opcodes on hosts whose
  drivers forbid unknown opcodes but allow type 03 devices (Linux `sg`, ASPI,
  Mac SCSI Manager, Amiga `scsi.device`).
- **Target-mode bridge** to the web interface or USB: SEND data appears as a
  file or socket on the other side.
- **Dongles and test equipment** (vendor-defined).

Not supported by the existing firmware; cheap to add.

## 9. Communications devices (type 09h) and network adapters

SCSI-2 defines type 09h with GET MESSAGE (08h/28h/A8h) and SEND MESSAGE
(0Ah/2Ah/AAh). Real SCSI Ethernet adapters mostly use vendor protocols on
type 03 or 09:

| Personality | Protocol | Hosts |
|---|---|---|
| DaynaPORT SCSI/Link (existing) | type 03, vendor 08h/0Ah/09h/0Ch/0Eh | Mac, Atari (CosmosEx-compatible drivers), Amiga |
| Asante EN/SC | type 03, vendor | Mac |
| Nuvotech Nuvolink SC | vendor | Mac |
| Cabletron EA412/EA419 | type 03/09, vendor | Mac, PC (NetWare) |
| Farallon EtherMac / Focus EtherLAN SC | vendor | Mac PowerBook |
| Generic type 09 SEND/GET MESSAGE | standard | Linux and research hosts |
| Serial/terminal server over SCSI (Central Data, Equinox) | vendor | Sun, SGI multi-port serial expanders |

Additional value: the Cabletron EA412 is the one Ethernet option for some
Unix boxes without on-board Ethernet; Nuvolink and Asante widen Mac driver
compatibility (older System 6 drivers). Sources:
`daynaCommunications/DaynaPORT/pocket_scsiLINK/...`,
`asante/06-00075-00A_Asante_EN_SC_Installation_Guide_Apr93.pdf`; protocol
details have to be traced from real adapters or drivers (bus tracer).

## 10. SASI and pre-SCSI controller personalities

SASI targets (Shugart SA1400, Xebec S1410/S1420, DTC 510/520/5150, OMTI
5000, WD1002-SHD, Adaptec ACB-4000) differ from SCSI-1 in ways hosts depend
on:

- No arbitration, no IDENTIFY message, often no message phases at all;
  selection without ATN; host may never assert ATN.
- 6-byte commands only, controller-specific opcodes (Xebec 0Ch INITIALIZE
  DRIVE CHARACTERISTICS, 0Eh/0Fh read/write ECC burst, E0h–E4h diagnostics;
  OMTI C0h–C2h; DTC vendor format commands), four-byte non-extended sense
  with class/code error numbers.
- Drive geometry is set by the host (INITIALIZE DRIVE CHARACTERISTICS with
  cylinders/heads/precompensation), so the controller emulation must accept
  geometry and map CHS-derived LBAs.
- Two drives as LUN 0/1, sometimes floppy as LUN 2/3 (Xebec S1420, DTC 520,
  OMTI 5200).
- Interleave and sector size (256 on many CP/M and early Unix hosts) set in
  FORMAT.

The existing firmware has Xebec and OMTI sense quirks (target-core §10) but
not the full controller personalities. Hosts: IBM PC/XT (Xebec S1410 hard
disk adapter), Tandy 2000/6000, Kaypro 10 (WD1002-SHD), AT&T 3B1/UNIX PC
(WD), Sage/Stride, Fortune 32:16, Altos, Convergent NGEN, Wicat, Luxor ABC
1600/9000, CP/M-80 SASI host adapters (Ampro, Morrow, Xebec S100). Sources: all SASI specs and controller manuals in the
catalog's standards and controllers sections.

Related: **Atari ACSI** (SASI-derived, Atari ST/TT built-in DMA port) and
**Sharp X68000 SASI** need only an adapter-level difference; they are SASI
targets in practice.

## 11. Bridge-board personalities (SCSI-to-ESDI/ST506/SMD/QIC)

Bridge controllers (Emulex MD21/MD23/MT02, Adaptec ACB-4000/4520/5500/5580,
NCR ADP-47/55, OMTI 7x00) present the attached real drive's geometry through
vendor mode pages and implement vendor format and diagnostic commands. Sun-2
and Sun-3 shoeboxes, early Apollo, Masscomp and NCR Tower systems need them
because their format utilities speak to the bridge. The emulation is a disk
(or tape) personality with the bridge's inquiry (often absent: these
controllers return a 4-byte or zero-length INQUIRY or none at all), vendor
mode page layout and vendor command set.

## 12. Enclosure services (type 0Dh), SAF-TE

SES (type 0Dh, SEND/RECEIVE DIAGNOSTIC pages 01/02/07) and SAF-TE (type 03
with READ/WRITE BUFFER pages) report fans, power supplies, temperatures and
slot status. Workstations from about 1996 (Sun StorEdge, SGI Origin vault,
HP, Dell PowerEdge PERC) look for them; RAID controllers use them to light
slot LEDs. Emulation can report the board's own temperature and TERMPWR
voltage as real sensors and the configured targets as slots. Low priority for
vintage use, useful for 1990s servers that log errors when the enclosure
processor is missing. Source: SES draft (catalog T10 list).

## 13. Storage array controllers (type 0Ch) and RAID

SCC (SCSI-3 Controller Commands) defines type 0Ch with MAINTENANCE IN/OUT for
configuring redundancy groups and volume sets. Real 1990s RAID boxes (CMD
CRD-5000, DEC HSZ, Sun SSA) present logical units as plain disks plus a
controller LUN. Emulation value is limited to hosts whose management tools
need the controller LUN (DEC HSZ with StorageWorks Command Console, CMD
CRD-5000 utilities). The useful part is **multiple LUNs per ID** and
**mirroring an image to two SD files**, which can be done without SCC.
Sources: `cmd/CMD_CRD-5000_SCSI_RAID_Controller_Jun93.pdf`, SCC draft.

## 14. Multiple LUNs per ID

SCSI-1 and SCSI-2 hosts address LUNs through IDENTIFY or CDB byte 1 bits
5–7. Needed for:

- SASI controllers with two drives (section 10), MD21/MT02 bridges.
- CD changers exposing discs as LUNs (NEC 4x4, Nakamichi).
- Medium changer as LUN 1 of a tape ID (HP C1553A, Exabyte EXB-210).
- Saving IDs on hosts that use a fixed ID for something else (Mac: ID 7 host,
  internal disk 0; Sun: tape at 4/5, CD at 6, disks at 0/1/2/3).

Hosts that probe LUNs: Sun (SunOS probes 0–7 per target if the device
qualifier allows), Linux, NetBSD, AIX, VMS (DKA100, DKA101). Hosts that do
not: classic Mac OS (LUN 0 only in SCSI Manager 4.3 unless driver asks),
Atari TOS (ACSI LUN in command). The emulation must answer unsupported LUNs
with peripheral qualifier 3 / type 1Fh and `ILLEGAL REQUEST` / 25h for other
commands.

## 15. Target-mode copy manager

SCSI-2 COPY (18h), COMPARE (39h), COPY AND VERIFY (3Ah); SPC-2 EXTENDED COPY
(83h) and RECEIVE COPY RESULTS (84h). The existing firmware implements COPY
between an emulated tape and an emulated disk on the same board. Extensions:

- Copy between any emulated device and real devices on the bus (MIX-4).
- EXTENDED COPY segment descriptors for block→stream, stream→block,
  block→block (used by Solaris and NetBackup server-free backup, and by later
  VMware/Windows for offload; on vintage hosts mainly Nixdorf/TAMOS-style
  COPY).
- COMPARE for verification.
- Disconnect during long copies (Q-T13, MIX-3).

## 16. Tagged queuing and SCSI-2/3 protocol features

Not a device class but a capability every SCSI-2 personality benefits from:

- Tagged queuing (queue tag messages 20h/21h/22h), QUEUE FULL, per-LUN queue
  depth, ORDERED semantics, CLEAR QUEUE, ABORT TAG.
- Disconnect/reselect with SAVE DATA POINTER and RESTORE POINTERS for long
  operations (tape, MO erase, copy).
- Linked commands (some SASI-era hosts and VMS use them).
- Asynchronous event notification (AEN) for processor devices and media
  change on type 03.
- Wide (16-bit) negotiation on Ultra Wide boards and PPR / Ultra160 DT
  clocking where hardware permits.
- Persistent reservations (SPC-2 PERSISTENT RESERVE IN/OUT) for clustered
  hosts (VMS clusters on shared SCSI, Sun Cluster, TruCluster).

## 17. Other device types

| Type | Name | Notes |
|---|---|---|
| 0Ah/0Bh | Graphic arts pre-press (ASC IT8) | Obsolete; no known host software. Skip. |
| 0Eh | Simplified direct access (RBC) | Same data path as disk; only for odd embedded hosts. Skip. |
| 0Fh | Optical card reader/writer | Very rare. Skip. |
| 11h | Object storage (OSD) | Not used by vintage hosts. Skip. |
| 12h | Automation/drive interface (ADC) | Library-to-drive bridge; only relevant with a library personality. |
| 1Eh | Well-known LUN (REPORT LUNS W-LUN) | Answer REPORT LUNS for modern Linux scans. |
| — | Bus/ID responders | Answer selection on unused IDs with "no device" for bus testers. |

## 18. Host-specific requirements summary

| Host | Needs |
|---|---|
| Classic Mac | Apple-blessed disk strings/vendor page, Apple CD vendor audio, LaserWriter SC, DaynaPORT/Asante/Nuvolink, Apple Tape Backup 40SC, SyQuest/Zip/Jaz/Bernoulli, MO 512/1024, scanners |
| NeXT | Canon OMD-1 MO (1024-byte), disk with geometry pages, CD 2048, Exabyte 8mm, QIC (Archive Viper/Wangtek) |
| Sun-2/3 | MD21/MT02 bridge personalities (LUN 0/1), Archive/Wangtek QIC, 9-track, Wren disks, Exabyte |
| Sun-4/SPARC | Toshiba/Sony CD with 512-byte mode, Wren/Seagate disks, DDS/8mm/QIC, changers, SCSI floppy |
| SGI IRIS 4D/Indigo/Indy | Toshiba CD 512-byte, disks matched by `fx`, floptical, DDS/8mm/QIC, changers |
| DEC VAX/Alpha/DECstation | RZ/RRD/TZ/TLZ/TSZ strings, TK50Z/TZ30, MO (RWZ), 9-track (TSZ07), DSSI/MSCP bridges, persistent reservations for clusters |
| HP 9000/300/700, HP 1000 | HP disk strings and vendor pages, HP DDS/88780 tape, MO (C1716), SCSI floppy, HP-UX autochangers |
| IBM RS/6000 | IBM inquiry strings (ODM), 520/524-byte formatted disks for RAID, IBM tape (7208, 4 mm) |
| Nixdorf Targon / TAMOS (8870) | Tandberg TDC 3820 with COPY, SASI/SCSI disks |
| Atari ST/TT/Falcon | ACSI (SASI-like), SyQuest, SCSI disks, Atari laser printer (SLM via ACSI), DaynaPORT |
| Amiga | Disks (A590/A2091 WD33C93, A3000, A4000T 53C710), CD-ROM, SyQuest/Zip, Amiga network device |
| Sharp X68000 / FM Towns / PC-98 | SASI (X68000), SCSI floppy, NEC/Sony vendor CD audio, MB87030 timing quirks |
| PC (DOS/Win/NetWare/OS/2) | ASPI-visible disks, CD-ROM/CD-R, DDS/QIC/Travan, scanners (HP SCL), processor devices, changers (NetWare) |
| CP/M, early micros, PC/XT | SASI controller personalities (Xebec, DTC, OMTI, WD, Shugart) |

## 19. Prioritized recommendation

Ordered by value to users (host coverage, uniqueness among SD-card emulators)
against implementation effort.

1. **Medium changer (type 08h) with tape, CD and MO drives.** High value: lets
   1990s backup software (Retrospect, Networker, Amanda, BRU, VMS MDMS) run
   multi-tape jobs against image files; nothing comparable exists in SD
   emulators. Moderate effort: element status, MOVE MEDIUM, image swap behind
   an existing tape/CD target. Start with Exabyte EXB-10i and HP C1553A
   personalities.
2. **Multiple LUNs per ID plus SASI controller personalities (Xebec S1410,
   OMTI 5x00, DTC 520, Emulex MD21/MT02).** Opens PC/XT, CP/M, early Unix, Sun-2/3
   and Nixdorf hosts. Effort is mostly vendor command tables and non-extended
   sense; the target core already has Xebec/OMTI sense quirks.
3. **Tape completion: Tandberg TDC 3820/4100 personality with full COPY,
   disconnect during long operations, partitions and setmarks for DDS, and
   DEC/HP/Exabyte identity sets.** Builds on existing tape code; directly serves
   the TAMOS use case and VMS/HP-UX backup.
4. **MO and WORM semantics (types 07h/04h): erase-before-write, 1024/2048-byte
   sectors, blank check, MEDIUM SCAN.** NeXT boot from MO, Sony NEWS, HP and
   DEC optical archives. Small effort on top of the disk path.
5. **Processor device (type 03h) control channel.** Cheap; gives every host
   with a generic SCSI pass-through a supported way to transfer files and
   configure the board, and is the base for HP ScanJet/Epson scanner
   personalities.
6. **CD-ROM additions: 512-byte block mode for Sun/SGI/HP boot, vendor audio
   sets (Toshiba, NEC, Sony), mode 2/XA and multi-session, CD-R writing into
   an image.** Medium effort, many hosts.
7. **Tagged command queuing and disconnect/reselect across all
   personalities.** Required for modern-ish hosts to treat the board as a
   real SCSI-2 device and a prerequisite for 1, 3 and 9.
8. **SCSI floppy with page 05 and medium type codes.** HP 9000/700, SGI
   floptical, X68000, PC-98, DaynaFile. Small effort.
9. **Scanner (type 06h) serving stored images.** Niche but unique; enables
   vintage imaging software. Start with Ricoh IS-series (standard SCSI-2
   scanner commands).
10. **Additional Ethernet personalities (Cabletron EA412, Asante, Nuvolink)
    and generic type 09h.** Needs protocol traces from real devices; the bus
    tracer makes that feasible.
11. **Copy manager generalization (EXTENDED COPY, COPY to real devices).**
    Depends on mixed initiator/target (MIX-4).
12. **Enclosure services and SCC/RAID controller LUN.** Low priority; only for
    late-1990s servers.

Graphic arts, optical card, OSD and RBC device types are not worth
implementing.
