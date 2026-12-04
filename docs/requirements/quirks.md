# Quirks

Every behaviour of the firmware that departs from the SCSI standards
(X3.131-1986, X3.131-1994), the SASI specifications or the manual of an
emulated device is a quirk (README, Conventions). Each quirk is off by
default. A configuration key, a system preset or a device personality
selects it, and the requirement that describes the behaviour names it.

Each entry gives:

- **Name** and **selected by**: the `spork.toml` key or preset, and the
  `bluescsi.ini` key that converts to it (SCF-30).
- **Changes**: what the target does differently, with the requirement IDs.
- **Standard**: the section the behaviour departs from.
- **Needed by**: the hosts or software that rely on it, as far as known.

- QRK-1: A quirk is off unless a configuration key, a preset or a device
  personality selects it. No quirk is active on a card or board without
  configuration.
- QRK-2: The web interface and the console list the quirks in effect per
  ID, with the name used here.
- QRK-3: A test per quirk shows the standard behaviour with the quirk off
  and the quirk's behaviour with it on; test names start with the QRK- ID
  and the requirement ID of the behaviour.

## 1. Host quirk modes

The quirk modes of target-core section 13 (Apple, OMTI, Xebec, VMS, X68000,
EWSD, PC-9801-55, AS/400) and the named quirks they consist of.

## 2. Bus protocol, messages and selection

## 3. Sense data, unit attention and reservations

## 4. Mode parameters

## 5. Disks, removable media and MO

Quirk IDs of this section are numbered from 50. A medium change that
posts no unit attention is the unit attention quirk of section 3 (DSK-81).

- QRK-50: `eject-overrides-lock`.
  - Selected by: `quirks = ["eject-overrides-lock"]`; member of
    `original-defaults` (SCF-54), so in effect in compatible card mode.
    No `bluescsi.ini` key; a converted card lists it with the other
    quirks of `original-defaults` (SCF-82).
  - Changes: a short press of an eject button ejects a medium while
    PREVENT MEDIUM REMOVAL is in effect, as a long press does (DSK-73a,
    DSK-84, CDR-67, PLT-091).
  - Standard: SCSI-2 9.2.4, "the target shall inhibit mechanisms that
    normally allow removal of the medium by an operator".
  - Needed by: no host known; it keeps the button behaviour of
    `bluescsi.ini` cards.
- QRK-51: `stopped-unit-serves-media`.
  - Selected by: `quirks = ["stopped-unit-serves-media"]`; member of
    `original-defaults`. No `bluescsi.ini` key.
  - Changes: after START STOP UNIT with Start = 0 the medium-access
    commands of DSK-86 run as on a started unit; TEST UNIT READY still
    reports `02/0402` on a disk (DSK-75, DSK-79). On CD-ROM, START STOP
    UNIT without LoEj leaves the unit started (CDR-60).
  - Standard: SCSI-2 9.2.17, "A start bit of zero requests that the
    logical unit be stopped (media cannot be accessed by the initiator)".
  - Needed by: hosts that stop a unit for power saving and access it
    without starting it again; none identified.
- QRK-52: `original-mode-pages`.
  - Selected by: `quirks = ["original-mode-pages"]`; member of
    `original-defaults`. No `bluescsi.ini` key.
  - Changes: page 03 carries PS = 1 (byte 0 = 83) although no page is
    savable, and byte 20 = C0 (SSEC and HSEC, without RMB on removable
    types); on CD-ROM, pages 01 and 07 have the disk length 0A (DSK-92,
    DSK-95a, TGT-136).
  - Standard: SCSI-2 8.2.8 ("If the PS bit is set … the page shall be
    savable"), 8.3.3.3 (RMB "shall be reflected in the INQUIRY command
    RMB bit"; SSEC and HSEC "are mutually exclusive in MODE SELECT"),
    Tables 273 and 276 (CD-ROM pages 01 and 07 "Parameter length
    (06h)").
  - Needed by: hosts that send the pages back unchanged with these
    values in MODE SELECT; none identified.

## 6. CD-ROM and CD audio

The CD-ROM behaviour follows SCSI-2 clause 14 without quirks of its own.
The Apple quirk mode (section 1) selects the Apple vendor behaviour of
CDR-29, CDR-56, CDR-57 and the medium type and density 00 of CDR-68,
which SCSI-2 Table 264 permits as "Default". READ CD (CDR-16 to CDR-18)
reports a sector type mismatch as `05/6400` as MMC specifies; SCSI-2 has
no READ CD. Quirks QRK-50 and QRK-51 of section 5 also act on CD-ROM.

## 7. Tape

Quirk IDs of this section are QRK-70 to QRK-79. The unit attention a tape
posts when the next volume is loaded after an unload (TAP-11, TAP-98) is
reported or kept back by the unit attention quirk of section 3. The
Tandberg TDC 3820 personality (TAP-100 to TAP-107) follows the drive's
manual and is a device personality, not a quirk.

- QRK-70: `tape-raw-filemarks`.
  - Selected by: `quirks = ["tape-raw-filemarks"]`; member of
    `original-defaults` (SCF-54), so in effect in compatible card mode.
    No `bluescsi.ini` key; a converted card lists it with the other
    quirks of `original-defaults` (SCF-82).
  - Changes: on a raw tape, filemarks the image cannot hold end GOOD
    without being stored, and are logged: a filemark behind the one
    filemark of a single-file tape, and filemarks at beginning of a
    blank tape (one on a folder tape, any on a single-file tape). Data
    written behind the filemark of a single-file tape extends the file,
    which moves the filemark to the new end (TAP-32, TAP-34, TAP-52).
  - Standard: SCSI-2 10.2.15, "The WRITE FILEMARKS command requests that
    the target write the specified number of filemarks"; 10.2.14 for the
    write behind the filemark.
  - Needed by: Unix tape drivers that write two filemarks when a tape
    device opened for writing is closed (SunOS 4.1.4 `st`, TAP-91), on
    single-file raw images.

## 8. SASI and ACSI

## 9. Initiator mode

Initiator mode follows the standards and has no quirks. The v2 board
selects without arbitration and without ATN (INI-010, INI-100), the
SCSI-1 single-initiator and selection-without-ATN options that SCSI-2
6.1.3 note 21 leaves to SCSI-1 initiators; that is a limit of its
hardware, the same on every configuration, and INI-021 states how the
initiator handles messages without ATN.
