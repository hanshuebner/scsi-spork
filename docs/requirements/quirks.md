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

## 6. CD-ROM and CD audio

## 7. Tape

## 8. SASI and ACSI

## 9. Initiator mode

Initiator mode follows the standards and has no quirks. The v2 board
selects without arbitration and without ATN (INI-010, INI-100), the
SCSI-1 single-initiator and selection-without-ATN options that SCSI-2
6.1.3 note 21 leaves to SCSI-1 initiators; that is a limit of its
hardware, the same on every configuration, and INI-021 states how the
initiator handles messages without ATN.
