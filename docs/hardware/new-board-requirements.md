# New board: requirements

Requirements for the scsi-spork board, an open-hardware (CERN-OHL-S v2)
single-ended SCSI board that emulates targets, acts as initiator on a bus with
other initiators, traces the bus, and runs the SCSI exerciser
(`docs/requirements/exerciser.md`). The analysis behind the bus interface is
in `mixed-initiator-target.md`.

## MCU and memory

- HW-1: RP2350B (48 GPIO, 520 KB SRAM) with 16 MB QSPI flash.
- HW-2: 8 MB QSPI PSRAM (APS6404L-3SQR class) on the QMI bus, chip select
  on GPIO 47, for trace buffering and large transfer buffers.
- HW-3: Crystal and clock tree that allow a system clock of at least 250 MHz
  (Fast-20 timing needs ≥ 200 MHz; see Fast-20 section).

## SCSI bus interface

- HW-10: Single-ended SCSI, Fast-20 (Ultra) capable. Narrow (8 bit) is the
  first variant; a wide (16 bit, 68-pin) variant follows if the pin budget
  allows (see Open questions).
- HW-11: Every bus line has a receiver that is always enabled, independent of
  the role the board plays. All receiver outputs are on GPIOs inside one
  32-pin window (GPIO 0–31 or 16–47), so one PIO instruction samples the whole
  bus.
- HW-12: BSY, SEL and RST have open-drain drivers with their own enable GPIOs
  and their own receiver GPIOs.
- HW-13: IO, CD, MSG and REQ drivers are enabled by a target-role enable
  (`TGT_EN`); ACK and ATN drivers by an initiator-role enable (`INI_EN`).
  Asserting BSY does not change either enable.
- HW-14: Data bus (DB0–7, DBP) through a bidirectional transceiver with one
  direction GPIO, defaulting to receive.
- HW-15: Arbitration ID driver: an open-drain driver per data bit, enabled
  through a decoder so exactly one bit (the arbitrating ID) can be asserted
  while the data transceiver receives. Decoder address from the I/O expander,
  decoder enable from one GPIO (`ARB_EN`). The firmware sets the address
  before each arbitration: the board serves several target IDs, and a
  reselection arbitrates with the ID of the target that disconnected
  (TGT-7). The ID driver never drives DBP; during arbitration DBP is not
  actively driven false (SCSI-2 6.1.2, note 20).
- HW-15a: Arbitration and reselection run from one PIO block, so the
  board meets the SCSI-2 timing (5.1.3, 6.1.2, 6.1.4, 5.7) without the CPU
  in the loop:
  - detect BUS FREE (BSY and SEL false for a bus settle delay, 400 ns),
    wait the bus free delay (800 ns) and assert BSY and the ID bit within
    the bus set delay (1.8 µs) of BUS FREE;
  - examine the data bus after the arbitration delay (2.4 µs); on a
    higher ID, or on SEL from another device, release BSY and the ID bit
    within the bus clear delay (800 ns);
  - on winning: assert SEL, wait a bus clear plus a bus settle delay,
    assert I/O (target-role drivers), drive the data bus with the target's
    and the initiator's ID bits and parity through the transceiver,
    release BSY, wait for the initiator's BSY (selection time-out 250 ms,
    then release within the selection abort time, 200 µs), assert BSY and
    release SEL.

  BSY and SEL drivers and receivers, `ARB_EN`, `DIR`, `TGT_EN` and all
  phase-line drivers and receivers are therefore GPIOs in the same 32-pin
  PIO window as the data bus (25 signals on the narrow board), none of them
  on the I/O expander. After a disconnect the target waits the
  disconnection delay (200 µs) before arbitrating again.
- HW-16: All drivers sink at least 48 mA at 0.5 V. REQ, ACK, data and parity
  drivers use active negation and come from the same driver family with
  matched trace lengths, to keep skew within Fast-20 limits.
- HW-17: Receivers have hysteresis (≥ 200 mV target). Input capacitance per
  signal including connector, ESD protection and traces stays at or below
  25 pF.
- HW-18: Bus-side stubs from connector to transceiver stay short (target
  under 5 cm of trace).
- HW-19: ESD protection on all bus lines with low-capacitance TVS arrays that
  fit the 25 pF budget.

## Termination, TERMPWR and bus sensing

- HW-20: Active termination (regulated 2.85 V, 110 Ω per line), enabled by
  firmware through the I/O expander, with a manual switch that forces it off
  or on. Disabled terminators add minimal capacitance.
- HW-21: TERMPWR supply to the bus through a reverse-current blocking diode
  and a resettable fuse rated for at least 1 A, switchable by firmware.
- HW-22: ADC measurement of TERMPWR and of the terminator regulator output,
  for diagnostics and for detecting whether the host supplies TERMPWR.
- HW-23: On connectors that carry DIFFSENS (68-pin), an ADC or comparator
  input on DIFFSENS. The firmware refuses to drive the bus when DIFFSENS
  indicates an HVD bus.
- HW-24: Loopback self-test: with termination enabled and no other device on
  the bus, every driver can be verified through its receiver.

## Storage

- HW-30: microSD with SDIO 4-bit and UHS-I 1.8 V signaling: level-shifting
  transceiver with direction control, 1.8 V/3.3 V switchable I/O supply, and a
  firmware-controlled card power switch so the card can be power-cycled.
- HW-31: Card-detect switch on a GPIO or expander pin.

## Connectivity

- HW-40: USB-C device port (USB 1.1 full speed from the RP2350) with ESD
  protection, for mass storage, console and firmware update.
- HW-41: WiFi through an RM2 module (CYW43439), wired like the Pico W
  (gSPI on four GPIOs), assembly-optional.
- HW-42: I²S audio header for CD audio output.
- HW-43: Atari ACSI through an adapter on the SCSI header: ACSI D0–D7 on the
  data transceiver, A1, CS, R/W, ACK and RST on control receivers, IRQ and DRQ
  on open-drain drivers, all at TTL levels with termination and TERMPWR off.
  The adapter identifies itself to the firmware (strap read through the
  expander) and is keyed or labeled so it is not mistaken for a SCSI cable.
  The signal mapping is part of the board design.

## Power

- HW-50: Power from the internal drive power connector (Molex and Berg
  footprints), from TERMPWR where the host supplies enough current, and from
  USB-C, combined through ideal-diode OR-ing.
- HW-51: Input over-voltage and reverse-polarity protection; polyfuses on the
  inputs.
- HW-52: Supply sized for WiFi transmit peaks with SD writes and termination
  active.

## User interface and debugging

- HW-60: Status LED and activity LED on GPIOs; termination-on and TERMPWR
  LEDs driven by hardware.
- HW-61: Two buttons: user/eject and BOOTSEL; a reset button.
- HW-62: I²C I/O expander for slow signals (termination enable, TERMPWR
  enable, arbitration decoder address, card power, DIP switch or jumper
  inputs).
- HW-63: Battery-backed RTC on I²C (optional population) for file timestamps
  and trace time.
- HW-64: SWD header and UART console header.
- HW-65: Expansion header with the spare GPIOs, 3.3 V, 5 V and I²C, for a
  front panel and add-ons.
- HW-66: Test points on all bus-side receiver outputs and driver enables.

## Exerciser

What the SCSI exerciser (EXR-10) needs beyond target, initiator and trace
operation.

- HW-80: Two SCSI connectors wired straight through, so the board sits at
  the end of the bus with termination on, or in the middle of a bus with
  termination off to monitor a host and a device (EXR-121). The stub
  limit of HW-18 holds for both connectors.
- HW-81: Switched drive power for the device under test: a 4-pin drive
  power output (5 V and 12 V) fed from a separate power input, through
  firmware-controlled high-side switches with current limiting, rated for
  the spin-up current of a 3.5" drive (12 V 2.5 A, 5 V 1.5 A). Switch
  enables on the I/O expander; voltage and current of both rails measured
  by an I²C power monitor. The output stays off at power-up and when the
  firmware resets.

## Board and production

- HW-70: Four-layer PCB with a solid ground plane, KiCad design files in
  `hardware/`, CERN-OHL-S v2.
- HW-71: Parts available from LCSC/JLCPCB stock where possible, with LCSC
  part numbers in the BOM; assembly-optional parts marked.
- HW-72: Board revision readable by firmware (resistor-strap on an ADC pin or
  expander inputs).

## Pin budget (narrow)

| Group | GPIOs |
|---|---|
| DB0–7, DBP, DIR | 10 |
| IO, CD, MSG, REQ, ACK, ATN (driver input and receiver on one GPIO) | 6 |
| BSY, SEL, RST: driver and receiver | 6 |
| TGT_EN, INI_EN, ARB_EN | 3 |
| SD (6 + 2 direction) | 8 |
| I²C | 2 |
| PSRAM CS1 (GPIO 47) | 1 |
| UART | 1 |
| RM2 WiFi | 4 |
| I²S | 3 |
| LEDs | 2 |
| ADC (TERMPWR, terminator supply, revision strap) | 3 |
| **Total** | **49** |

One pin over: the revision strap moves to the expander, or the activity LED
shares a pin. The firmware keeps a per-revision pin table either way.

## Open questions

- Wide variant: the wide groups need about 12 more GPIOs than narrow. Options
  are a second I/O expander for LEDs and slow signals, dropping I²S, or a
  separate wide board.
- Connectors: 50-pin IDC only, or variants with DB-25 (Mac) and 50-pin
  Centronics, as for BlueSCSI v2.
- Form factor and mounting: 3.5" drive-bay footprint, or the v2 Desktop
  outline so existing brackets fit.
- Whether bus power from TERMPWR is a goal, given WiFi current.
- Choice of terminator implementation (dedicated SE terminator IC, or
  regulator plus resistors as on v2) after checking parts availability.
