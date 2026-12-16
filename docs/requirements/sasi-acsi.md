# SASI and Atari ACSI (SAS-, ACS-)

## 1. SASI (SAS-)

SASI hosts and controllers use the 50-pin single-ended bus of SCSI, so every
board that does SCSI target emulation does SASI with firmware support alone.

- SAS-1: SASI target mode: selection without arbitration and without ATN,
  6-byte commands, the status byte followed by the COMMAND COMPLETE
  message (00h) in MESSAGE IN after every command, and non-extended
  (4-byte) sense with class/code error numbers. MESSAGE OUT happens only
  when the host asserts ATN. Sources: SASI Design Specification Rev F 5.1
  ("All SASI bus devices shall implement the COMMAND COMPLETE message"),
  Xebec S1420 manual 4.3.4 (two bytes at the end of every command, the
  second a zero byte).
  - The target runs in SCSI-1 host mode (TGT-20) for every selection,
    with or without ATN.
  - REQUEST SENSE returns exactly 4 bytes in the non-extended format
    (SASI Rev F 6.8, X3.131-1986 7.1.2.1): byte 0 bit 7 address valid,
    bits 6-4 error class and bits 3-0 error code, with the class/code
    numbers of the table in TGT-84 (the SASI numbering the Xebec
    controllers follow); byte 1 the LUN of the failing command (its CDB
    byte 1 bits 7-5) in bits 7-5 and address bits 20-16; bytes 2-3
    address bits 15-0. The address and the address-valid bit follow
    TGT-84a. A quirk sense format (TGT-84, TGT-85) takes precedence.
- SAS-1a: SASI target mode and the controller personalities (SAS-2) are
  selected only by configuration: the device preset of a personality
  (SAS-8) or a system preset such as `X68000-SASI` (SAS-6). The bus
  behaviour of a host (a selection without ATN or without an initiator
  ID) never selects them; such a host is a SCSI-1 host and gets the
  extended sense of X3.131-1986 7.1.2.
- SAS-2: A controller personality makes a disk target answer as LUN 0
  of the named SASI controller: its command set, its completion status
  byte and its REQUEST SENSE layout, as the controller's manual describes
  them. Every personality runs in SASI target mode (SAS-1). A command
  outside the personality's command set (SAS-9 to SAS-17) ends with CHECK
  CONDITION and the invalid-command code 20h (ILLEGAL REQUEST `20/00`,
  TGT-84); this rule comes before every rule of TGT-73 except rules 1
  and 2. The personalities:

  | Name | Controller | Status byte | REQUEST SENSE | Source |
  |---|---|---|---|---|
  | `sasi` | SASI (generic) | status codes of TGT-71 | 4 bytes, SAS-1 | SASI Design Specification Rev F |
  | `xebec-s1410` | Xebec S1410 | Xebec, TGT-121 | Xebec, TGT-84 | S1410 manual 104524C |
  | `xebec-s1420` | Xebec S1420 | Xebec, TGT-121 | Xebec, TGT-84 | S1420 manual 104688C |
  | `omti-5000` | OMTI 5000 series | OMTI, TGT-117; links TGT-118 | OMTI, TGT-85 | OMTI 5000 Series Reference 3001206 |
  | `dtc-510` | DTC 510 | LUN and error bit, TGT-121 | 4 bytes, SAS-1 | DTC 510 specification |
  | `sa1400` | Shugart SA1400 | LUN and error bit, TGT-121 | 4 bytes, SAS-1 | SA1400 OEM manual 39016-0 |
  | `wd1002-shd` | Western Digital WD1002-SHD | LUN and error bit, TGT-121 | 4 bytes, SAS-1 | WD1002-SHD OEM manual 79-000004 |
  | `acb-4000` | Adaptec ACB-4000 | status codes of TGT-71 | 4 bytes, SAS-1 | ACB-4000 OEM manual 500504-00 |

  The status and sense formats are those of the quirks the table names;
  a personality applies them to its ID as its manual requires, without
  making them quirks of the target (QRK-1). The SA1400, DTC 510 and
  WD1002-SHD status bytes carry the error bit in bit 1 and the drive in
  the bits above it, as the Xebec one does; none of these controllers
  links commands. The Xebec personalities ignore ATN as `xebec-no-atn`
  does (TGT-122a): the S1410 host connector has no ATN. The DTC 520, the Emulex MD21 and the Emulex MT02 (tape)
  are open question OQ-SAS-3.
- SAS-8: The device preset `device = "<name>"` in `[device.<id>]` or
  `[defaults]` of `spork.toml`, with a name of SAS-2, selects the
  personality for that ID: device type fixed, SASI target mode for that
  ID (SAS-1). `bluescsi.ini` has no SASI device preset. (OQ-SAS-1.)
- SAS-9: Commands of every personality, 6-byte CDBs with the 21-bit
  logical address in CDB byte 1 bits 4-0 and bytes 2-3, the block count in
  byte 4 (0 means 256 blocks, as SASI Rev F defines for 6-byte commands):

  | Opcode | Command | Behaviour |
  |---|---|---|
  | 00h | TEST DRIVE READY | readiness (TGT-75) |
  | 01h | RECALIBRATE | readiness, GOOD |
  | 03h | REQUEST SENSE | the layout of SAS-2 |
  | 04h | FORMAT DRIVE | readiness, write protection (DSK-71), GOOD; the image stays unchanged; no data phase |
  | 08h | READ | blocks from the logical address |
  | 0Ah | WRITE | blocks to the logical address |
  | 0Bh | SEEK | address check, GOOD |

  An address, or an address plus block count, beyond the capacity of
  SAS-3 ends with the illegal-address code 21h (`21/00`).
- SAS-10: `sasi` adds the commands of SASI Rev F Tables 9 and 32 a
  direct-access device implements: 07h RE-ASSIGN BLOCK (address check,
  GOOD, no data), 12h INQUIRY (TGT-95), 15h MODE SELECT and 1Ah MODE
  SENSE (Section 14 of target-core), 16h RESERVE and 17h RELEASE
  (target-core Section 11), 1Bh START/STOP UNIT, 1Ch RECEIVE DIAGNOSTIC
  RESULTS and 1Dh SEND DIAGNOSTIC (TGT-105, TGT-106), 25h READ CAPACITY,
  28h READ(10), 2Ah WRITE(10), 2Eh WRITE AND VERIFY and 2Fh VERIFY, with
  the behaviour of the disk document. FORMAT UNIT takes its parameter
  list as DSK-71 says.
- SAS-11: `xebec-s1410` adds (S1410 manual section 4 and addenda):
  05h CHECK TRACK FORMAT, 06h FORMAT TRACK and 07h FORMAT BAD TRACK
  (readiness, address check, GOOD); 0Ch INITIALIZE DRIVE CHARACTERISTICS
  (8 bytes DATA OUT, SAS-3); 0Dh READ ECC BURST ERROR LENGTH (1 byte DATA
  IN, 00h); 0Eh FORMAT ALTERNATE TRACK (3 bytes DATA OUT, received and
  discarded, GOOD); 0Fh WRITE SECTOR BUFFER and 10h READ SECTOR BUFFER
  (one block DATA OUT into, or DATA IN from, the transfer buffer of
  TGT-107); E0h RAM DIAGNOSTIC, E3h DRIVE DIAGNOSTIC and E4h CONTROLLER
  INTERNAL DIAGNOSTICS (GOOD, no data).
- SAS-12: `xebec-s1420` adds (S1420 manual 4.5.3): 05h, 06h and 07h as
  SAS-11, except that 06h FORMAT TRACKS receives a 2-byte track count;
  09h READ VERIFY (readiness and address check, GOOD, no data); 0Dh, 0Eh,
  0Fh and 10h as SAS-11; 11h INITIALIZE FORMAT (10 bytes DATA OUT, SAS-3);
  12h READ INITIALIZE DATA (10 bytes DATA IN, SAS-3); E0h, E3h and E4h as
  SAS-11. Opcode 12h is READ INITIALIZE DATA on this personality.
- SAS-13: `omti-5000` adds (OMTI 5000 Series Reference 7.5 to 7.7): 05h,
  06h and 07h as SAS-11; 0Eh ASSIGN ALTERNATE TRACK (4 bytes DATA OUT,
  received and discarded, GOOD); C0h DEFINE FLEXIBLE DISK FORMAT (GOOD, no
  data); C2h ASSIGN DISK PARAMETERS (10 bytes DATA OUT, SAS-3); E0h RAM
  DIAGNOSTIC (GOOD); ECh READ DATA BUFFER and EFh WRITE DATA BUFFER (one
  block, the transfer buffer of TGT-107).
- SAS-14: `dtc-510` adds (DTC 510 specification, class 0 and 7
  commands): 05h, 06h and 07h as SAS-11; E0h RAM DIAGNOSTIC and E3h DRIVE
  DIAGNOSTIC (GOOD, no data).
- SAS-15: `sa1400` adds (SA1400 OEM manual, command descriptions): 05h,
  06h and 07h as SAS-11; E0h RAM DIAGNOSTIC and E3h DRIVE DIAGNOSTIC
  (GOOD, no data).
- SAS-16: `wd1002-shd` adds (WD1002-SHD OEM manual Table 4-1): 05h, 06h
  and 07h as SAS-11; 0Ch SET PARAMETERS (8 bytes DATA OUT, SAS-3); 0Dh,
  0Eh, 0Fh and 10h as SAS-11; E0h, E3h and E4h as SAS-11.
- SAS-17: `acb-4000` adds (ACB-4000 OEM manual Table 6-1 and 6-3): 13h
  WRITE DATA BUFFER and 14h READ DATA BUFFER (1024 bytes, the transfer
  buffer of TGT-107); 15h MODE SELECT and 1Ah MODE SENSE in the ACB-4000
  layout (SAS-3); 1Bh START/STOP UNIT; 25h READ CAPACITY, 28h READ(10),
  2Ah WRITE(10), 2Eh WRITE AND VERIFY and 2Fh VERIFY as SAS-10. FORMAT
  UNIT takes its defect list as DSK-71 says.
- SAS-3: Host-set geometry. A personality with a parameter command takes
  the drive's cylinders and heads from it:

  | Personality | Command | Layout |
  |---|---|---|
  | `xebec-s1410`, `wd1002-shd` | 0Ch, 8 bytes | bytes 0-1 cylinders, byte 2 bits 3-0 heads, bytes 3-4 reduced write current cylinder, bytes 5-6 write precompensation cylinder, byte 7 bits 3-0 ECC burst length |
  | `xebec-s1420` | 11h, 10 bytes | bytes 0-1 cylinders, byte 2 bits 2-0 heads, byte 3 step option, byte 4 bits 1-0 sector size code (01b 256 bytes, 10b 512 bytes), bytes 5-6 reduced write current cylinder, bytes 7-8 write precompensation cylinder, byte 9 bits 3-0 ECC burst length |
  | `omti-5000` | C2h, 10 bytes | byte 0 step pulse width, byte 1 step period, byte 2 step mode, byte 3 heads − 1, bytes 4-5 cylinders − 1, byte 6 precompensation cylinder, byte 7 drive type, byte 8 sectors per track − 1 (0: by block size) |
  | `acb-4000` | 15h with 22 bytes | bytes 0-3 header (byte 3 = 08h), bytes 4-11 extent descriptor (bytes 9-11 block size), byte 12 list format 01h, bytes 13-14 cylinders, byte 15 heads, bytes 16-17 reduced write current cylinder, bytes 18-19 precompensation cylinder, byte 20 landing zone, byte 21 step code |

  Cylinder and head counts are 1-relative except where the table says
  − 1. Sectors per track follow the block size as the manuals give them:
  32 for 256 bytes, 17 for 512 bytes, 9 for 1024 bytes; on `xebec-s1420`
  from the sector size code, on `omti-5000` from byte 8 when it is not 0.
  Logical address n is image block n. The capacity is cylinders × heads ×
  sectors per track, on `xebec-s1420` one cylinder fewer (its cylinder 0
  holds the parameters, S1420 manual on logical addressing), and at most the image's
  block count. Until the host sets a geometry and while none is stored
  with the image (SAS-3a), the capacity is the image's block count:
  the image defines the drive the controller is attached to.
  - Values outside the manual's ranges end with CHECK CONDITION and the
    illegal-parameter code 22h (ILLEGAL REQUEST `26/00`, TGT-84); on
    `xebec-s1410` and `wd1002-shd`, whose code tables have no parameter
    code, with the invalid-command code 20h (WD1002-SHD manual 4.3.11).
    The geometry in effect stays. Ranges: cylinders 1 to 1024 and heads 1
    to 8 on `xebec-s1410` and `wd1002-shd`; at least 2 cylinders, heads 1
    to 7 and sector size code 01b or 10b on `xebec-s1420`; heads 1 to 16
    on `omti-5000`; cylinders 1 to 2048, heads 1 to 16, block size 256,
    512 or 1024 on `acb-4000`.
  - READ INITIALIZE DATA (`xebec-s1420`) returns the 10 bytes of the
    geometry in effect, zeros while none is set. MODE SENSE (`acb-4000`)
    returns 12 bytes, or 22 with an allocation length of 22 or more, in
    the MODE SELECT layout, with the block count of the extent descriptor
    (bytes 5-7) the capacity and the drive parameters of the geometry in
    effect.
  - An `acb-4000` MODE SELECT of 12 bytes sets the block size only; a
    block size other than the image's becomes the live block size as
    MODE SELECT does on a disk (TGT-139).
- SAS-3a: The geometry the host sets is stored with the image in a text
  file next to it, named as the image with `.geometry.txt` appended, and
  read again when the image is mounted. The file holds one `key = value`
  line per field: `cylinders`, `heads`, `sectors` (per track),
  `reduced-write`, `precomp`, `ecc-burst`, `step`; integers in decimal.
  Discovery ignores the file (CFG-076, `.txt`). (OQ-SAS-2.)
- SAS-4: Several drives per controller as LUNs (two hard disks, optionally
  floppies as LUN 2/3), each LUN with its own image.
- SAS-5: Sector sizes 256 and 512 bytes, chosen per image, and FORMAT with
  interleave accepted and ignored.
- SAS-6: Sharp X68000 SASI preset: SASI personality with parity disabled.
- SAS-7: SASI as initiator: imaging SASI drives and controllers with
  6-byte commands and no messages, using the personality's READ command and
  sense format.

## 2. Atari ACSI (ACS-)

ACSI is the Atari ST/TT DMA port: a 19-pin bus with D0–D7, A1, CS, R/W,
ACK, DRQ, IRQ and RST, carrying SASI-style commands whose first byte holds
the device number (bits 7–5) and the opcode (bits 4–0).

- ACS-1: Through an ACSI-to-SCSI bridge (ICD Link, Link97 and compatibles),
  the firmware shall work as a SCSI target with the ICD extended-command
  prefix (1Fh, the quirk `icd-prefix`, QRK-801, TGT-63) and LUN-to-ID
  mapping (`MapLunsToIDs`). The `MegaSTE` preset selects both. This works
  on every board.
- ACS-2: Native ACSI on the scsi-spork board: an ACSI bus mode in which the firmware
  receives command bytes (A1 low for the first byte, IRQ after each byte),
  transfers data with DRQ/ACK handshakes, returns the status byte with IRQ,
  and supports the ICD extended commands. Up to eight emulated devices, each
  with LUNs as on ACSI hard disk adapters.
- ACS-3: ACSI personalities: Atari SH204/SH205/Megafile hard disk, and the
  SLM804/SLM605 laser printer (page data written to an image file).
- ACS-4: Native ACSI uses a mode selected in the configuration file; the
  firmware refuses ACSI mode unless the board revision supports it and the
  ACSI adapter is detected.
- ACS-5: Native ACSI is not offered on the BlueSCSI v2 Desktop board: its
  control lines change direction together with BSY, and IRQ and DRQ need
  open-drain drivers it does not have for those lines.
