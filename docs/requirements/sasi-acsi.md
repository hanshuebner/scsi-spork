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
  selected only by configuration: a per-device personality or a system
  preset such as `X68000-SASI` (SAS-6). The bus behaviour of a host (a
  selection without ATN or without an initiator ID) never selects them;
  such a host is a SCSI-1 host and gets the extended sense of X3.131-1986
  7.1.2.
- SAS-2: Controller personalities, each with its command set, sense codes and
  INQUIRY behavior (or its absence): Xebec S1410/S1420, OMTI 5000 series,
  DTC 510/520, Shugart SA1400, WD1002-SHD, Adaptec ACB-4000, Emulex MD21 and
  MT02 (tape). Sources: the controller manuals in `manuals/`.
- SAS-3: Host-set geometry: INITIALIZE DRIVE CHARACTERISTICS (and the
  equivalents of the other personalities) sets cylinders, heads and
  precompensation; addresses are mapped from the host's geometry to image
  blocks; the geometry is stored with the image so it survives power cycles.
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
