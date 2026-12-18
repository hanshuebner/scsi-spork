# New board: requirements

This is the full board, called **Luxus**. The low-cost board **Basic** is
described in `basic-board-requirements.md` by its differences from this one.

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

- HW-10: Single-ended SCSI, Fast-20 (Ultra) capable, narrow (8 bit). The
  board has no wide (16 bit) variant (see "Decisions").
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
  and a 1 A slow-blow fuse, switchable by firmware. The source delivers the
  900 mA of SCSI-2 5.4.3; the fuse opens on a fault before the single
  0.08 mm² TERMPWR conductor of a ribbon cable overheats.
- HW-22: Measurement of TERMPWR and of the terminator regulator output
  through the I²C ADC (HW-67), for diagnostics and for detecting whether
  the host supplies TERMPWR.
- HW-23: On connectors that carry DIFFSENS (68-pin), a channel of the I²C
  ADC (HW-67) on DIFFSENS. The firmware refuses to drive the bus when
  DIFFSENS indicates an HVD bus.
- HW-24: Loopback self-test: with termination enabled and no other device on
  the bus, every driver can be verified through its receiver.

## Storage

- HW-30: Full-size SD card socket with SDIO 4-bit and UHS-I 1.8 V signaling: level-shifting
  transceiver with direction control, 1.8 V/3.3 V switchable I/O supply, and a
  firmware-controlled card power switch so the card can be power-cycled.
  Card power and the I/O voltage select are expander outputs (HW-62).
- HW-31: Card-detect switch on an expander input (HW-62).
- HW-32: Write-protect switch of the socket on an expander input (HW-62).

## Connectivity

- HW-40: USB-C device port (USB 1.1 full speed from the RP2350) with ESD
  protection, for mass storage, console and firmware update.
- HW-41: WiFi through an RM2 module (CYW43439): gSPI clock, data (which
  also carries the module's interrupt, as on the Pico W) and chip select
  on three of the four network GPIOs (HW-46), driven by a PIO state
  machine; the module's power enable (`WL_ON`) on an expander output
  (HW-62). Assembly-optional.
- HW-42: I²S stereo DAC on the board for CD audio (CDR-41) and drive
  sounds (SND-1). Its line-level output goes to an upright 4-pin CD audio
  header (2.54 mm, keyed, pins left, ground, ground, right), the connector
  of a CD-ROM drive, so the cable to the CD input of a PC sound card fits.
  The DAC derives its clock from BCLK (PCM5102A class), so I²S takes three
  GPIOs and no master clock.
- HW-42a: Speaker amplifier (class D) on the DAC output with an upright
  connector inside the board area for an internal speaker; its shutdown input on an expander output (HW-62, SND-24).
- HW-43: Atari ACSI through an adapter on the SCSI header: ACSI D0–D7 on the
  data transceiver, A1, CS, R/W, ACK and RST on control receivers, IRQ and DRQ
  on open-drain drivers, all at TTL levels with termination and TERMPWR off.
  The adapter identifies itself to the firmware (strap read through the
  expander) and is keyed or labeled so it is not mistaken for a SCSI cable.
  The same strap keeps the terminators off in hardware, whatever the
  termination jumper says. The signal mapping is part of the board design.
- HW-44: 10/100 Ethernet through a WIZnet W5500-class controller (MAC and
  PHY in one chip, SPI interface, a raw-frame mode with the MAC filter
  off), assembly-optional:
  - SPI clock, MOSI, MISO and chip select on the four network GPIOs
    (HW-46), which carry one hardware SPI block of the RP2350 (RX, CSn,
    SCK and TX of SPI0 or SPI1), so no PIO state machine is needed;
  - the controller's interrupt output on the shared interrupt line
    (HW-62a), through an open-drain buffer if the output is push-pull;
  - its reset input on the expander (HW-62);
  - SPI clock at least 33 MHz, within the controller's rating.
- HW-45: An RJ45 jack with integrated magnetics and the link and activity
  LEDs, driven by the Ethernet controller. ESD protection on the jack
  side as the magnetics vendor recommends.
- HW-46: WiFi (HW-41) and Ethernet (HW-44) share four GPIOs, the network
  GPIOs, and a board carries at most one of them: both footprints route
  to the same pins, and assembly fits one or neither. Fitting both is not
  supported: an unpowered RM2 on lines the W5500 drives would be powered
  through its protection diodes. The firmware detects which one is
  fitted (PLT-158).

## Power

- HW-50: Power from the internal drive power connector (Molex and Berg
  footprints), from USB-C, and optionally from TERMPWR (HW-58), combined
  through ideal-diode OR-ing. Nothing on the board feeds current back into
  an input: not the hold-up, and not one input into another.
- HW-51: Input over-voltage and reverse-polarity protection; polyfuses on the
  drive power and USB inputs, the fuse of HW-21 on the TERMPWR input.
- HW-52: From drive power or USB, the supply is sized for WiFi transmit
  peaks with SD writes, termination, Ethernet at 100 Mbit/s, the speaker
  amplifier and the hold-up charger (HW-53) active. From TERMPWR alone,
  HW-58 applies.
- HW-53: Hold-up: a supercapacitor bank keeps the backed rail (HW-55)
  running after all inputs fail, for at least 1 s at the backed rail's
  maximum load (MCU at its highest clock, SD card writing at its rated
  maximum current, PSRAM and flash active, the network chip shed within
  1 ms by PLT-181), with the capacitors at 70 % of their rated
  capacitance. Cell balancing when cells are in series, a voltage rating
  of at least 1.2 times the charge voltage. Assembly-optional: without it
  the firmware still detects power failure (PLT-180) and has only the
  time the input capacitors give.
- HW-53a: Power path: the input feeds the backed rail through a current
  limiter, and the bank sits on the load side of the limiter and supplies
  whatever the load draws above the limit (a supercapacitor backup
  manager or bidirectional buck-boost). The input never sees more than
  the limit, during load peaks and while the bank charges, so a
  discharged bank causes no inrush. The firmware selects the limit
  through an expander output: the full value for drive power and USB,
  the TERMPWR value of HW-58 otherwise. The limiter is at the TERMPWR
  value while the expanders are in reset (HW-62b).
- HW-53b: The cells are low-ESR types (cylindrical EDLC, ESR at most
  0.5 Ω for the bank), so a 300 mA load step drops the bank by at most
  150 mV. Coin-type supercapacitors (ESR of tens of ohms) are not
  suitable. Ceramic and bulk capacitors on each rail cover the time until
  the converter responds.
- HW-54: Power-fail signal: a comparator or supervisor on the input rail
  (after the OR-ing of HW-50, before the limiter of HW-53a) asserts an
  open-drain power-fail output on a GPIO when the input falls below its
  threshold, and releases it with hysteresis. The threshold is the input
  level below which the terminator regulator (HW-20) can no longer hold
  2.85 V, about 4.0 V: below it the bus degrades even while the board
  runs. It is asserted while the input is below the threshold at
  power-up. Power-fail needs a GPIO: the firmware must hear of it within
  microseconds, without the I²C bus.
- HW-54a: Reserve signal: a second comparator on the bank voltage asserts
  an open-drain output on a GPIO when the bank holds only the energy for
  the flush of PLT-184 at the backed rail's maximum load (HW-53), with
  the capacitors at 70 % of their rating. It is asserted while the bank
  charges up to that level.
- HW-55: Two rails: the backed rail (MCU, flash, PSRAM, SD card and its
  level shifters, expanders, ADC, RTC, the logic side of the SCSI
  transceivers, WiFi or Ethernet) runs from the hold-up and is 3.3 V
  only, so it runs from TERMPWR, which arrives at 4.2–4.7 V and allows
  no regulated 5 V. The unbacked rail (DAC and amplifier) and the drive
  power output (HW-81) do not run from the hold-up. The network chip on
  the backed rail takes its transmit peaks from the bank (HW-53a); the
  firmware sheds it at a power failure (PLT-181). The SCSI drivers
  release the bus when their enables fall.
- HW-56: The hold-up capacitor voltage is measured by the I²C ADC
  (HW-67), so the firmware knows when the hold-up is charged (PLT-186a).
- HW-57: Power source sensing: drive power present and USB VBUS present
  on expander inputs (HW-62); TERMPWR on the I²C ADC (HW-22). The
  firmware chooses the power profile from them (PLT-189).
- HW-58: Running from TERMPWR is an option, enabled by a jumper or
  solder bridge in the TERMPWR input path. From TERMPWR alone:
  - the limiter of HW-53a holds the board's draw at 400 mA, so the
    host's TERMPWR, which also feeds the terminators at both ends of the
    bus, does not sag;
  - the bank charges within that limit, after the load;
  - the board's own TERMPWR supply (HW-21) is fed from drive power or
    USB only, never from TERMPWR or the bank;
  - the speaker amplifier stays shut down (PLT-189).

## User interface and debugging

- HW-60: Status LED and activity LED on expander outputs (HW-62);
  termination-on and TERMPWR LEDs driven by hardware.
- HW-60a: A two-pin header for the drive activity LED of a PC case. It
  lights together with the activity LED, from 5 V through a resistor, so
  red to blue LEDs work without a resistor of their own.
- HW-61: Two buttons, reset at the front and BOOTSEL on the board. Media are
  ejected from the web page, the console, the host or a front panel on the
  expansion header (HW-65); an external eject button connects to one of its
  spare pins.
- HW-62: Every signal that changes slower than about once per millisecond
  and need not follow the MCU's reset by itself is on I²C I/O expanders,
  so the GPIOs carry only the bus, the SD card, the memory, the serial
  links and the signals of HW-62a, HW-62b, HW-54 and HW-54a. The expanders hold at least these
  signals and 4 spare pins, which go to the expansion header (HW-65):

| Signal | Direction | Requirement |
|---|---|---|
| Termination enable | out | HW-20 |
| TERMPWR enable | out | HW-21 |
| Arbitration decoder address (3) | out | HW-15 |
| SD card power, SD I/O voltage select | out | HW-30 |
| Status LED, activity LED | out | HW-60 |
| RM2 power enable `WL_ON` | out | HW-41 |
| Ethernet reset | out | HW-44 |
| Amplifier shutdown | out | HW-42a |
| Drive power enables, 5 V and 12 V | out | HW-81 |
| SD card detect | in | HW-31 |
| SD card write protect | in | HW-32 |
| Drive power present, USB VBUS present | in | HW-57 |
| Input current limit select | out | HW-53a |
| Direct mode jumper | in | HW-68 |
| Board revision strap (3) | in | HW-72 |

  That is 23 signals: two 16-bit expanders with interrupt outputs and a
  reset input (for example two TCA6416A or PCAL6416A). Expander outputs
  are inputs while the expanders are in reset, so every output has a
  pull resistor to its safe state: termination off, TERMPWR off, drive
  power off, amplifier shut down, SD card power off, RM2 off, Ethernet
  in reset.
- HW-62a: One GPIO carries the shared interrupt line: the expanders'
  open-drain interrupt outputs (card detect, button) and the Ethernet
  controller's interrupt (HW-44), wired together with one pull-up. Core 1
  asks the Ethernet controller first over SPI and reads the expanders
  only when the controller has no interrupt pending, so an Ethernet
  interrupt never waits for I²C (PLT-156).
- HW-62b: One GPIO drives the expanders' reset input, with a pull-down
  that holds them in reset while the GPIO is an input. The RP2350's
  GPIOs are inputs after every reset (power-on, watchdog, crash,
  BOOTSEL), so the expander outputs fall to their safe states before any
  firmware runs (HW-81: drive power off when the firmware resets; an SD
  card in 1.8 V signalling is power-cycled).
- HW-63: Battery-backed RTC on I²C (optional population) for file timestamps
  and trace time, with an oscillator-stop flag so the firmware knows
  whether its time survived. NTP sets it (PLT-195); the firmware reads it
  at start-up (PLT-191).
- HW-67: A 4-channel I²C ADC (ADS1015 class) for TERMPWR, the terminator
  supply, the hold-up capacitor voltage (HW-56), and DIFFSENS on 68-pin
  variants (HW-22, HW-23).
- HW-68: Direct mode jumper on an expander input (HW-62) with a pull-up;
  the jumper ties the input to ground. At ON, the board serves the whole
  SD card as one disk and ignores the mode settings in software (DSK-41).
  The default position is OFF.
- HW-64: SWD header and UART console header.
- HW-65: Expansion header with I²C, the shared interrupt line, the spare
  expander pins (HW-62), the UART TX,
  3.3 V and 5 V, for a front panel and add-ons. A front panel on this
  header is an I²C device of the board, which is the bus master
  (PNL-004b).
- HW-66: Test points on all bus-side receiver outputs and driver enables.

## Exerciser

What the SCSI exerciser (EXR-10) needs beyond target, initiator and trace
operation.

- HW-80: One 50-pin SCSI connector. The board sits at the end of the bus
  with termination on, or in the middle with termination off. To monitor a
  host and a device (EXR-121), a ribbon cable with three connectors joins
  them and the board.
- HW-81: Switched drive power for the device under test: a 4-pin drive
  power output (5 V and 12 V) behind the drive power connector, fed
  from the board's drive power connector (HW-50), through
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
- HW-72: Board revision readable by firmware from three strapped expander
  inputs (HW-62).

## Pin budget (narrow)

| Group | GPIOs |
|---|---|
| DB0–7, DBP, DIR | 10 |
| IO, CD, MSG, REQ, ACK, ATN (driver input and receiver on one GPIO) | 6 |
| BSY, SEL, RST: driver and receiver | 6 |
| TGT_EN, INI_EN, ARB_EN | 3 |
| SD (6 + 2 direction) | 8 |
| Network: WiFi or Ethernet, one fitted (HW-46) | 4 |
| I²S (HW-42) | 3 |
| I²C | 2 |
| Shared interrupt (HW-62a) | 1 |
| Expander reset (HW-62b) | 1 |
| Power-fail (HW-54) | 1 |
| Hold-up reserve (HW-54a) | 1 |
| PSRAM CS1 (GPIO 47) | 1 |
| UART TX, log output for early boot debugging without SWD | 1 |
| **Total** | **48** |

All 48 GPIOs are used. LEDs,
buttons, card detect, the revision strap, power enables and the module
resets are on the expanders (HW-62); the analog measurements are on the
I²C ADC (HW-67). The arbitration decoder address stays on the expanders:
it changes only when another ID reselects, and the firmware sets it while
the target is disconnected (PLT-156). The firmware keeps a per-revision
pin table.

## Decisions

- Narrow only, no wide variant (decided 2026-12-09). Wide would not make
  the board faster: the SD card and the per-byte work of the CPU limit
  throughput, and the RP2350 reaches about 12.6 MB/s on a narrow bus whose
  Fast-20 ceiling is 20 MB/s. Wide also does not fit one RP2350B: the bus
  grows from 25 to 34 signals, beyond the free GPIOs and beyond the 32-pin
  PIO window that tracing (HW-11) and arbitration (HW-15a) need, so it
  would take a second MCU or most of the board's other features.
  - Wide hosts take the board through a 68-pin to 50-pin adapter with
    termination for the upper byte, or an SCA to 50-pin adapter; wide
    transfers are negotiated per device (WDTR), and a device that does
    not negotiate runs narrow.
  - Given up: SCSI IDs 8–15, and any host that refuses narrow drives. No
    such host is known; one that turns up is measured before this
    decision is revisited.
  - HW-23 (DIFFSENS) stays for a 68-pin connector variant of the narrow
    board.
- Form factor (decided 2026-12-15): the size of a 3.5" drive, 101.6 mm wide
  and 146 mm long. The 50-pin SCSI connector and the drive power connector
  are right-angle through-hole parts on the top side with their faces at the
  rear edge; the power plug goes in turned by 180 degrees against the figure
  in SFF-8302 (decided 2026-12-16). The switched drive power output (HW-81) is
  upright behind them, the CD audio header upright between the power input and the
  SCSI connector; the LEDs, the reset button, the SD card, USB and the network
  are at the front edge, the LEDs in a row next to the reset button. The bottom and side screw holes are those of SFF-8301, with a
  printed frame under the board. Parts are on the top side only.
- Connectors (decided 2026-12-15): 50-pin IDC only in the first batch.
- Two builds of one board (decided 2026-12-15): full, and lite without the
  hold-up (HW-53), the switched drive power (HW-81), audio (HW-42,
  HW-42a) and the RTC (HW-63).
- Running from TERMPWR is an option (decided 2026-12-09, HW-58): the
  core (MCU, PSRAM, SD card, bus) runs within a 400 mA input limit, the
  supercapacitor bank supplies load peaks above it and rides through
  dips, WiFi or Ethernet waits for the bank, and the speaker amplifier
  stays off.

## Open questions

- Choice of terminator implementation (dedicated SE terminator IC, or
  regulator plus resistors as on v2) after checking parts availability.
