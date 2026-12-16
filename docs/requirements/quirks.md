# Quirks

Every behaviour of the firmware that departs from the SCSI standards
(X3.131-1986, X3.131-1994), the SASI specifications or the manual of an
emulated device is a quirk (README, Conventions). In native card mode
each quirk is off by default, except the quirks on by default in both
card modes (QRK-1b); in compatible card mode the quirks of
`original-defaults` (QRK-1a) are on as well (SCF-54). A configuration key, a
system preset or a device personality selects a quirk, and the
requirement that describes the behaviour names it.

Each entry gives:

- **Name** and **selected by**: the `spork.toml` key or preset, and the
  `bluescsi.ini` key that converts to it (SCF-30).
- **Changes**: what the target does differently, with the requirement IDs.
- **Standard**: the section the behaviour departs from.
- **Needed by**: the hosts or software that rely on it, as far as known.
- **Original defaults**: whether the quirk is a member of
  `original-defaults` (QRK-1a), or on by default in both card modes
  (QRK-1b).

- QRK-1: In native card mode (SCF-50) a quirk is off unless a
  configuration key, a preset or a device personality selects it; the
  quirks on by default (QRK-1b) are the one exception. In compatible card
  mode the set `original-defaults` (QRK-1a) and the quirks on by default
  are in effect, and configuration adds quirks to them and removes them
  (SCF-54). A board without a card configuration reads its card in
  compatible mode (SCF-51).
- QRK-1a: `original-defaults` is the set of quirks that reproduce the
  default behaviour of `bluescsi.ini` cards. Its members:
  - the Apple quirk mode (QRK-101), when neither a `quirks` key nor a
    system preset selects a quirk mode (SCF-24, TGT-113);
  - `late-selection` (QRK-201) and `scsi1-selection-delay` (QRK-202);
  - `inquiry-scsi2-features` (QRK-203);
  - `no-unit-attention` (QRK-301) and `reset-ascq` (QRK-302);
  - `lenient-mode-select` (QRK-401) and `mode-saved-current` (QRK-402);
  - `icd-prefix` (QRK-801) and `omti-commands` (QRK-802);
  - the members other sections of this document mark as such.

  `original-defaults` is a name in `quirks` (SCF-21): `"original-defaults"`
  adds the whole set in native mode, `"-original-defaults"` removes it in
  compatible mode, and `"-<quirk>"` removes one member. A member that has
  its own configuration key is also switched by that key (the entries
  below name it).
- QRK-1b: A quirk on by default is in effect in both card modes until
  `quirks` removes it by name (`"-<quirk>"` in `[system]`, a device table
  or, in compatible mode, `[defaults]`; SCF-21, SCF-22). Such a quirk keeps a host driver fault
  from corrupting data without a trace, and it changes nothing for a host
  that follows the standard. It is not a member of `original-defaults`:
  `"-original-defaults"` leaves it on, and `"original-defaults"` does not
  name it. The quirks on by default: `wdtr-keeps-sync` (QRK-204).
- QRK-2: The web interface and the console list the quirks in effect per
  ID, with the name used here.
- QRK-3: A test per quirk shows the standard behaviour with the quirk off
  and the quirk's behaviour with it on; test names start with the QRK- ID
  and the requirement ID of the behaviour.

## 1. Host quirk modes

The quirk modes of target-core section 13 (Apple, OMTI, Xebec, VMS, X68000,
EWSD, PC-9801-55, AS/400) and the named quirks they consist of.

Each quirk mode is a profile in `quirks` (SCF-20) and a value of the
`bluescsi.ini` key `Quirks` (CFG-130); a system preset selects one too
(CFG-040). The profile's member quirks can be selected and removed one
by one (SCF-21).

- QRK-101: **apple** (`quirks = ["apple"]`; `Quirks = 1`; presets `mac`,
  `mac-plus`, `mpc3000`).
  - Changes: `apple-identity`: the Apple INQUIRY identities (TGT-114,
    CFG-050); `apple-mode-page`: vendor page 30h, and medium type and
    density 00h on optical devices (TGT-115); `apple-cd-audio`: D8h/D9h as
    12-byte CD audio commands (TGT-116, TGT-64); `apple-image-check`: the
    Macintosh image check (DSK-47); the ID 7 warning (TGT-6).
  - Standard: SCSI-2 8.3.3 (page 30h is a vendor page, allowed by the
    standard; the departure is the reserved CDB lengths of D8h/D9h,
    SCSI-2 7.1) and Table 264 (optical medium type).
  - Needed by: classic Macintosh hosts (Apple HD SC Setup, Drive Setup and
    the CD-ROM driver check the identity and page 30h).
  - Original defaults: yes, when no quirk mode is selected (QRK-1a).
- QRK-102: **omti** (`quirks = ["omti"]`; `Quirks = 2`).
  - Changes: `omti-status-id`: the target ID in the status byte
    (TGT-117); `omti-link`: LINK returns to COMMAND without status
    (TGT-118); `omti-sense`: the OMTI 5000 sense format (TGT-85, TGT-119);
    `omti-commands` (QRK-802).
  - Standard: SCSI-2 7.3 (status byte bits 5-6 reserved; X3.131-1986
    Table 14-1 leaves them vendor unique), X3.131-1986 6.2.6 (a
    successful linked command returns INTERMEDIATE status and LINKED
    COMMAND COMPLETE), 7.1.2 (sense data); the OMTI 5000 Series Reference
    (7.2.5, 7.3) defines the replacements.
  - Needed by: hosts built for OMTI 5000-series controllers.
  - Original defaults: no (`omti-commands` is, QRK-802).
- QRK-103: **xebec** (`quirks = ["xebec"]`; `Quirks = 4`).
  - Changes: `xebec-selection`: a 1 ms selection delay and SEL held up to
    10 ms (TGT-13, TGT-14, TGT-120), and completion of a selection after
    SEL is released (TGT-12); `xebec-status`: the Xebec completion
    status byte with the LUN bits, COMMAND COMPLETE 10 µs after it, no
    linked commands, FLAG and LINK as head-step options (TGT-69,
    TGT-121);
    `xebec-sense`: the S1410/S1420 sense format (TGT-84, TGT-122);
    `xebec-no-atn`: ATN is ignored, at selection and during the
    connection (TGT-122a);
    `xebec-commands`: 0Ch, 0Fh, E0h, E4h, with E0h/E4h always on LUN 0
    (TGT-67, TGT-111).
  - Standard: X3.131-1986 5.1.3 (selection abort time), 6.2.6 (link and
    flag bits), Table 14-1 (status byte codes), 7.1.2 (sense data), the
    ATN signal and the attention condition; the Xebec
    S1410/S1420 manuals define the replacements, and the S1410 host
    connector has no ATN (pin 32 spare).
  - Needed by: Philips P2000C and other hosts built for Xebec S1410
    controllers.
  - Original defaults: no.
- QRK-104: **vms** (`quirks = ["vms"]` or `["inquiry-254"]`; `Quirks = 8`).
  - Changes: `inquiry-254`: INQUIRY allocation length 255 is served as 254
    (TGT-99, TGT-123).
  - Standard: SCSI-2 8.2.5 (the allocation length bounds the transfer).
  - Needed by: VAX/VMS.
  - Original defaults: no.
- QRK-105: **x68000** (`quirks = ["x68000"]`; `Quirks = 16`; presets
  `x68000`, `x68000-sasi`).
  - Changes: `x68000-tur`: TEST UNIT READY with CDB byte 1 = 28h or 03h
    (TGT-124).
  - Standard: SCSI-2 8.2.16 (reserved CDB bits).
  - Needed by: Sharp X68000.
  - Original defaults: no.
- QRK-106: **ewsd** (`quirks = ["ewsd"]`; `Quirks = 32`).
  - Changes: `ewsd-status-delay`: 1 ms before the status byte (TGT-125);
    `ewsd-unit-attention`: one unit attention per target and power cycle,
    reported also under `no-unit-attention` (TGT-88, TGT-126); `sense-22`:
    22 bytes of sense regardless of the allocation length (TGT-82,
    TGT-127).
  - Standard: SCSI-2 7.9 (unit attention per initiator until cleared),
    8.2.14 (the allocation length bounds the transfer).
  - Needed by: Siemens EWSD switching systems.
  - Original defaults: no.
- QRK-107: **pc-9801-55** (`quirks = ["pc-9801-55"]`; `Quirks = 64`;
  preset `pc-9801-55`).
  - Changes: `pc98-mode-pages`: reduced page set (TGT-128);
    `pc98-block-count`: block count in the block descriptor (TGT-129);
    `pc98-format-page`: page 03h variations (TGT-130).
  - Standard: SCSI-2 8.3.3 (block descriptor, page 03h fields).
  - Needed by: NEC PC-9801-55 SCSI controllers and derivatives.
  - Original defaults: no.
- QRK-108: **as400** (`quirks = ["as400"]`; `Quirks = 128`; preset
  `as400`).
  - Changes: target-core section 16: start not started, `29/01` after
    power-on and bus reset (TGT-154, TGT-155), queue tags accepted and
    discarded (TGT-55), the captured INQUIRY, VPD and MODE SENSE data,
    REQUEST SENSE layout, skip commands (TGT-157 to TGT-170).
  - Standard: SCSI-2 7.9 and Annex (29/01 is reserved in SCSI-2), 6.6.17
    (queue tags), 8.2.14.
  - Needed by: IBM AS/400 (9406-class IOAs).
  - Original defaults: no.

## 2. Bus protocol, messages and selection

- QRK-201: **late-selection** (`quirks = ["late-selection"]` in
  `[system]`, or `enable-sel-latch = true`; `EnableSelLatch = Yes`; preset
  `mac-plus`; part of `xebec-selection`).
  - Changes: a selection latched while SEL was asserted is completed even
    when the initiator has released SEL, or its ID bit is gone, before the
    target asserts BSY (TGT-12).
  - Standard: SCSI-2 5.7.16, 6.1.3.1 (BSY within a selection abort time,
    200 µs, of the most recent detection of being selected);
    X3.131-1986 5.1.3.
  - Needed by: the Philips P2000C (Xebec S1410 adapter, releases SEL after
    about 600 ns), early Mac Plus ROMs.
  - Original defaults: yes.
- QRK-202: **scsi1-selection-delay** (`quirks =
  ["scsi1-selection-delay"]` in `[system]`; the automatic value of
  `SelectionDelay`, 255, in `bluescsi.ini`).
  - Changes: with `selection-delay = "auto"` the target waits 1 ms before
    BSY when the host mode last determined is SCSI-1 or unknown (TGT-13).
    Without `late-selection` a selection that is aborted during the delay
    is not answered (TGT-12).
  - Standard: SCSI-2 6.1.3.1, 5.7.16 (see QRK-201).
  - Needed by: SCSI-1 samplers with an NCR 5380.
  - Original defaults: yes.
- QRK-203: **inquiry-scsi2-features** (`quirks =
  ["inquiry-scsi2-features"]`).
  - Changes: in SCSI-1 mode the standard INQUIRY data report ANSI version
    2 (with `EnableSCSI2` = Yes) and the Sync and Linked bits (TGT-97).
  - Standard: SCSI-2 8.2.5.1, note 62 d) (a target answering in SCSI-1 or
    CCS format reports that version and response data format, and the
    feature bits zero).
  - Needed by: no host known; it keeps the INQUIRY data of `bluescsi.ini`
    cards for hosts that select without ATN (classic Macintosh).
  - Original defaults: yes.
- QRK-204: **wdtr-keeps-sync** (on by default; removed by `quirks =
  ["-wdtr-keeps-sync"]` in `[system]` or a device table (QRK-1b); no
  `bluescsi.ini` key, since the behaviour of `bluescsi.ini` cards here is
  not known).
  - Changes: a WDTR keeps the synchronous agreement with that initiator
    that the last SDTR exchange left (TGT-40; asynchronous after a
    MESSAGE REJECT) instead of resetting it (TGT-44) when both hold:
    - the SDTR exchange took place earlier in the same connection (from
      the selection to the next bus free);
    - the WDTR reply leaves the transfer width at 8 bits: the target
      answers width 0 and transfers 8 bits wide with that initiator
      already.

    Every other WDTR resets the agreement to asynchronous as TGT-44 says:
    one without an SDTR earlier in the connection (a WDTR before the
    SDTR, the standard order, included; the SDTR then sets the
    agreement), one after an SDTR of an earlier connection, and one that
    changes the width.
  - Standard: SCSI-2 6.6.23 (a WDTR exchange resets the synchronous
    agreement to asynchronous).
  - Needed by: the Linux driver dc395x (Tekram DC-395U, DC-395UW,
    DC-395F, DC-315U), which negotiates SDTR before WDTR, in a second
    MESSAGE OUT phase of the same connection, and keeps its synchronous
    agreement after the WDTR exchange. Observed on the rig on 2026-12-10
    with kernel 6.12 and a DC-395UW: the host sent synchronously, the
    target received asynchronously, and every synchronous DATA OUT was
    stored shifted by one byte. Narrow drives that reject WDTR with
    MESSAGE REJECT hide the fault. Other initiators with the same order
    are not known; OQ-TGT-9 asks about them.
  - Original defaults: no; on by default in both card modes (QRK-1b).

## 3. Sense data, unit attention and reservations

- QRK-301: **no-unit-attention** (`quirks = ["no-unit-attention"]`, or
  `enable-unit-attention = false`; `EnableUnitAttention = No`; preset
  `mac-plus`).
  - Changes: pending unit attentions are kept and never reported, and a
    selection without ATN discards the pending unit attention of the
    selected target (TGT-18, TGT-87); medium changes post none
    (DSK-81, CDR-62); mode page 00h reports it (TGT-136). EWSD keeps its
    single report (QRK-106).
  - Standard: SCSI-2 7.9 (a unit attention for each initiator after a
    reset and a medium change, persisting until that initiator clears
    it); X3.131-1986 7.1.3.
  - Needed by: the Mac Plus, which resets the bus on a unit attention at
    boot and so creates a new one, endlessly; SCSI-1 and SASI hosts that
    do not handle unit attention.
  - Original defaults: yes.
- QRK-302: **reset-ascq** (`quirks = ["reset-ascq"]`).
  - Changes: the reset unit attentions carry the qualifiers of later
    standards: `29/01` after power-on, `29/02` after bus reset, `29/03`
    after BUS DEVICE RESET (TGT-86, TGT-32, TGT-52).
  - Standard: SCSI-2 Annex B (only `29/00` POWER ON, RESET, OR BUS DEVICE
    RESET OCCURRED; the other qualifiers are reserved).
  - Needed by: no host known; it keeps the sense data of `bluescsi.ini`
    cards.
  - Original defaults: yes.

## 4. Mode parameters

- QRK-401: **lenient-mode-select** (`quirks = ["lenient-mode-select"]`).
  - Changes: MODE SELECT accepts pages the target does not report, page
    lengths other than the reported ones and changes to fields reported
    as not changeable, and ignores them; it ignores SP (TGT-143,
    TGT-144). Page 03h and the block descriptor are still checked.
  - Standard: SCSI-2 8.2.8 (CHECK CONDITION, ILLEGAL REQUEST, INVALID
    FIELD IN PARAMETER LIST for a field not changeable or a wrong page
    length; INVALID FIELD IN CDB for SP without saved pages).
  - Needed by: no host known; hosts that send pages of other drives
    unchanged (formatters, driver installers) work with `bluescsi.ini`
    cards.
  - Original defaults: yes.
- QRK-402: **mode-saved-current** (`quirks = ["mode-saved-current"]`).
  - Changes: MODE SENSE with PC = 2 (default values) and PC = 3 (saved
    values) returns the current values (TGT-135, DSK-90). Page 03h with
    PS = 1 is the quirk `original-mode-pages` (QRK-503).
  - Standard: SCSI-2 8.2.10 (PC = 2 returns the default values; PC = 3
    without saved pages ends in CHECK CONDITION, SAVING PARAMETERS NOT
    SUPPORTED).
  - Needed by: no host known; it keeps the MODE SENSE data of
    `bluescsi.ini` cards.
  - Original defaults: yes.

## 5. Disks, removable media and MO

A medium change that posts no unit attention is `no-unit-attention`
(QRK-301, DSK-81).

- QRK-501: **eject-overrides-lock** (`quirks = ["eject-overrides-lock"]`;
  no `bluescsi.ini` key).
  - Changes: a short press of an eject button and a front-panel eject
    eject a medium while PREVENT MEDIUM REMOVAL is in effect, as a long
    press does (DSK-73a, DSK-84, CDR-67, PLT-091, PNL-067).
  - Standard: SCSI-2 9.2.4 ("the target shall inhibit mechanisms that
    normally allow removal of the medium by an operator").
  - Needed by: no host known; it keeps the button behaviour of
    `bluescsi.ini` cards.
  - Original defaults: yes.
- QRK-502: **stopped-unit-serves-media** (`quirks =
  ["stopped-unit-serves-media"]`; no `bluescsi.ini` key).
  - Changes: after START STOP UNIT with Start = 0 the medium-access
    commands of DSK-86 run as on a started unit; TEST UNIT READY still
    reports `02/0402` on a disk (DSK-75, DSK-79). On CD-ROM, START STOP
    UNIT without LoEj leaves the unit started (CDR-60).
  - Standard: SCSI-2 9.2.17 ("A start bit of zero requests that the
    logical unit be stopped (media cannot be accessed by the
    initiator)").
  - Needed by: hosts that stop a unit for power saving and access it
    without starting it again; none identified.
  - Original defaults: yes.
- QRK-503: **original-mode-pages** (`quirks = ["original-mode-pages"]`;
  no `bluescsi.ini` key).
  - Changes: page 03h carries PS = 1 (byte 0 = 83h) although no page is
    savable, and byte 20 = C0h (SSEC and HSEC, without RMB on removable
    types); on CD-ROM, pages 01h and 07h have the disk length 0Ah
    (DSK-92, DSK-95a, TGT-136).
  - Standard: SCSI-2 8.2.8 ("If the PS bit is set … the page shall be
    savable"), 8.3.3.3 (RMB "shall be reflected in the INQUIRY command
    RMB bit"; SSEC and HSEC "are mutually exclusive in MODE SELECT"),
    Tables 273 and 276 (CD-ROM pages 01h and 07h "Parameter length
    (06h)").
  - Needed by: hosts that send the pages back unchanged with these
    values in MODE SELECT; none identified.
  - Original defaults: yes.

## 6. CD-ROM and CD audio

The CD-ROM behaviour follows SCSI-2 clause 14 without quirks of its own.
The Apple quirk mode (QRK-101) selects the Apple vendor behaviour of
CDR-29, CDR-56, CDR-57 and the medium type and density 00h of CDR-68,
which SCSI-2 Table 264 permits as "Default". READ CD (CDR-16 to CDR-18)
reports a sector type mismatch as `05/6400` as MMC specifies; SCSI-2 has
no READ CD. QRK-501 and QRK-502 of section 5 also act on CD-ROM.

## 7. Tape

A tape that loads the next volume after an unload posts its unit
attention as every medium change does; `no-unit-attention` (QRK-301)
keeps it from the host (TAP-11, TAP-98). The Tandberg TDC 3820
personality (TAP-100 to TAP-107) follows the drive's manual and is a
device personality.

- QRK-701: **tape-raw-filemarks** (`quirks = ["tape-raw-filemarks"]`; no
  `bluescsi.ini` key).
  - Changes: on a raw tape, filemarks the image cannot hold end GOOD
    without being stored, and are logged: a filemark behind the one
    filemark of a single-file tape, and filemarks at beginning of a
    blank tape (one on a folder tape, any on a single-file tape). Data
    written behind the filemark of a single-file tape extends the file,
    which moves the filemark to the new end (TAP-32, TAP-34, TAP-52,
    TAP-90).
  - Standard: SCSI-2 10.2.15 ("The WRITE FILEMARKS command requests that
    the target write the specified number of filemarks"); 10.2.14 for
    the write behind the filemark.
  - Needed by: Unix tape drivers that write two filemarks when a tape
    device opened for writing is closed (SunOS 4.1.4 `st`, TAP-91), and
    TAMOS, which writes its backup behind the filemark of the tape label
    (TAP-90), on single-file raw images.
  - Original defaults: yes.

## 8. SASI and ACSI

The SASI controller personalities (SAS-2) follow their controllers'
manuals and are device personalities. They use the status and sense
formats of `xebec-status`, `xebec-sense`, `omti-status-id`, `omti-link`
and `omti-sense` for their IDs as those manuals require, so these are
not quirks of such an ID.

- QRK-801: **icd-prefix** (`quirks = ["icd-prefix"]`; preset
  `mega-ste`).
  - Changes: a first CDB byte `1Fh` is the Atari ICD extended-command
    prefix: it is discarded and the CDB follows (TGT-63, ACS-1).
  - Standard: SCSI-2 7.1, X3.131-1986 7.1 (1Fh is a reserved operation
    code of group 0: CHECK CONDITION, ILLEGAL REQUEST).
  - Needed by: Atari ST/TT hosts through ICD-compatible ACSI-to-SCSI
    adapters (ICD Link, Link97).
  - Original defaults: yes.
- QRK-802: **omti-commands** (`quirks = ["omti-commands"]`; member of
  `omti`, QRK-102).
  - Changes: C0h (Define Flexible Disk Format) ends GOOD and C2h (Assign
    Disk Parameters) receives and discards 10 bytes, on every device type
    (TGT-111, DSK-98).
  - Standard: SCSI-2 7.1 (C0h–FFh are vendor-specific; a target ends an
    operation code it does not implement with INVALID COMMAND OPERATION
    CODE, 8.2).
  - Needed by: hosts built for OMTI-5204 controllers.
  - Original defaults: yes.

## 9. Initiator mode

Initiator mode follows the standards and has no quirks. The v2 board
selects without arbitration and without ATN (INI-010, INI-100), the
SCSI-1 single-initiator and selection-without-ATN options that SCSI-2
6.1.3 note 21 leaves to SCSI-1 initiators; that is a limit of its
hardware, the same on every configuration, and INI-021 states how the
initiator handles messages without ATN.
