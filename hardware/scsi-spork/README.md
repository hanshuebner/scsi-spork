# scsi-spork board, rev A: schematic

KiCad 10 schematic of the scsi-spork board specified in
`docs/hardware/new-board-requirements.md` (HW-n below, as of commit 46ecaf0
of 2026-12-09). Licence: CERN-OHL-S v2 (`../LICENSE.adoc`).

Sources:

- SCSI bus interface: the v2 Desktop 50-pin board (`../bluescsi-v2-desktop-50`),
  changed as described in `docs/hardware/mixed-initiator-target.md`.
- Ethernet: WIZnet's W5500 reference schematic for jacks with magnetics.
- MCU circuit: the Raspberry Pi Pico 2 W schematic and the RP2350 minimal
  design (crystal, core regulator, flash, USB, boot button). The radio is
  the Raspberry Pi RM2 module, wired like the Pico 2 W's on-board CYW43439.

## Files

| File | Content |
|---|---|
| `scsi-spork.kicad_pro`, `scsi-spork.kicad_sch` | Project and root sheet |
| `protection.kicad_sch` | USB and TERMPWR input current limits, ADC isolation and firmware termination interlock |
| `power.kicad_sch` | Power inputs and OR-ing, 3.3 V buck, 2.85 V terminator supply, TERMPWR source, I²C ADC |
| `holdup.kicad_sch` | Input current limiter, supercapacitor converter, power-fail and reserve comparators |
| `mcu.kicad_sch` | RP2350B, flash, PSRAM, crystal, USB-C, buttons, SWD, UART, LEDs, case LED header |
| `scsi_data.kicad_sch` | SCSI connectors, ESD, data transceiver, arbitration ID drivers |
| `scsi_ctrl.kicad_sch` | Drivers and receivers of the nine control lines |
| `scsi_term.kicad_sch` | Switched terminators and termination control |
| `sd.kicad_sch` | SD card socket with card power switch and 1.8/3.3 V level shifting |
| `io.kicad_sch` | I/O expanders, revision straps, direct mode jumper, RTC, RM2, expansion and Qwiic headers |
| `audio.kicad_sch` | I²S DAC with CD audio output, speaker amplifier |
| `ethernet.kicad_sch` | W5500 controller and RJ45 jack |
| `dut_power.kicad_sch` | Switched drive power for the device under test, power monitor |
| `scsi-spork.kicad_sym`, `scsi-spork.pretty/`, `3dmodels/` | Project symbols, footprints and 3D models |
| `scsi-spork.kicad_pcb` | Routed board; `gen/board.sh` writes the placement, `gen/route.sh` routes it |
| `gen/` | Generator: `gen/regen.sh` writes all of the above from `gen/design.py` |

The schematic is written by `gen/design.py`, which holds the whole netlist
as code. `gen/regen.sh` regenerates the files, converts them to the
installed KiCad's format, compares KiCad's netlist with `gen/design.py` pin
by pin and runs ERC. The sheets are drawn block by block with wires
(`gen/layout_power.py`, `gen/mcu.py`, `gen/scsi.py`, `gen/peripherals.py`,
`gen/ethernet.py`, `gen/holdup.py`, `gen/audio.py`).
Edits
made in KiCad are overwritten by the next `gen/regen.sh`. The project turns
off ERC's warning about local and global labels of the same name: the wires
at J1 carry plain labels that join the global nets.

## GPIO map (RP2350B)

| GPIO | Signal | GPIO | Signal |
|---|---|---|---|
| 0–7 | DB0–DB7 | 25 | SD_CLK |
| 8 | DBP | 26 | SD_CMD |
| 9 | DB_DIR (high: drive the bus) | 27–30 | SD_D0–SD_D3 |
| 10 | IO | 31 | SD_CMD_DIR |
| 11 | CD | 32 | UART0 TX (console) |
| 12 | MSG | 33 | SD_DAT_DIR |
| 13 | REQ | 34 | I²S DATA |
| 14 | ACK | 35 | I²S BCLK |
| 15 | ATN | 36 | I²S LRCLK |
| 16 | BSY_IN | 37 | IRQ_N, shared interrupt (HW-62a) |
| 17 | SEL_IN | 38 | I²C1 SDA |
| 18 | RST_IN | 39 | I²C1 SCL |
| 19 | BSY_OUT (low asserts) | 40 | NET_MISO: SPI1 RX, or RM2 data |
| 20 | SEL_OUT (low asserts) | 41 | NET_CS: SPI1 CSn, or RM2 chip select |
| 21 | RST_OUT (low asserts) | 42 | NET_SCK: SPI1 SCK, or RM2 clock |
| 22 | TGT_EN (low enables IO, CD, MSG, REQ) | 43 | NET_MOSI: SPI1 TX |
| 23 | INI_EN (low enables ACK, ATN) | 44 | EXP_RST_N, expander reset (HW-62b) |
| 24 | ARB_EN (high enables the ID driver) | 45 | PFAIL_N, power-fail (HW-54) |
| | | 46 | RESERVE_N, hold-up reserve (HW-54a) |
| | | 47 | PSRAM chip select (QMI CS1) |

All 25 bus signals are in GPIO 0–24, one PIO window (HW-11, HW-15a). The
bus lines are active low on the wire and at the GPIO. Pull resistors hold
every driver off at reset: TGT_EN, INI_EN, BSY_OUT, SEL_OUT and RST_OUT
high, DB_DIR and ARB_EN low.

IO, CD, MSG, REQ, ACK and ATN use one GPIO each: the GPIO drives the driver
input, and the always-enabled receiver feeds the same GPIO through 330 Ω.

All 48 GPIOs are used, as in the pin budget of the requirements.

## I²C devices

| Address | Device | Function |
|---|---|---|
| 0x74 | PCA9539 (U38) | Port 0: TERM_EN_N, TPWR_EN, ARB_A0–A2, SD_PWR_EN, SD_VSEL_3V3, LED_STATUS_N. Port 1: LED_ACT_N, WL_ON, ETH_RST_N, AMP_SD_N, ILIM_FULL, DUT12_EN, DUT5_EN, spare SP0 |
| 0x75 | PCA9539 (U39) | Port 0: SD_CD_N, SD_WP, DRV_PRESENT, USB_PRESENT, ACSI_ID_N, DUT_PG, DIRECT_N. Port 1: REV0–2, spares SP1–3. P0.7, P1.0 and P1.1 are unconnected; the firmware drives them low |
| 0x48 | ADS1015 | AIN0 TERMPWR / 3, AIN1 terminator supply × 2/3, AIN2 hold-up bank voltage |
| 0x40 | INA3221 | Channel 1 DUT 12 V, channel 2 DUT 5 V, channel 3 board VSYS (20 mΩ shunts) |
| 0x51 | PCF8563 | RTC (assembly-optional) |

EXP_RST_N holds both expanders in reset whenever the MCU is in reset. Their
pins are then inputs, and a resistor on every output sets its safe state.
DUT_PG joins the power-good outputs of both DUT supplies: high when both are
good. The four spares go to the expansion header.

## Builds

`gen/bom.py` writes `bom/scsi-spork-full.csv` and `bom/scsi-spork-lite.csv`.
The `Builds` field of each part names the builds it belongs to; the DNP
marks in the schematic are those of the full build.

| Build | Left out |
|---|---|
| full | Ethernet (or the RM2, for the Ethernet version) |
| lite | also hold-up converter, cell and reserve comparator; switched drive power and power monitor; audio; RTC |

The lite build fits a 0 Ω link (R93) from the input limiter to the 3.3 V
converter. Never fit the link together with the hold-up converter U32. The
limiter and the power-fail comparator stay, so running from TERMPWR
(HW-58) and power-failure detection (PLT-180) work in both builds. The
firmware finds the missing parts by probing I²C (power monitor, RTC) and by
a hold-up voltage of 0 V; RESERVE_N stays high in the lite build.

## Design notes

- **Supply rails.** VSYS is the OR of the inputs, about 5 V. It feeds the
  2.85 V terminator supply, the TERMPWR source and audio, which all fail
  with the input. +3V3 is the backed rail (HW-55): VSYS, limiter, hold-up
  converter (VBK, 3.7–5 V), buck. It feeds the MCU, memories, SD card,
  expanders, ADC, RTC, network and the SCSI drivers and receivers.
- **Core supply.** A TLV75801 sets DVDD to 1.117 V nominal
  (R34 = 330 kΩ). Check both ends of the 1.05–1.16 V range under load.
  The RP2350's internal regulator is disabled. Qualify overclocking separately.
- **Safe bus at power-up.** The pull-up that holds a bus gate off uses the
  rail of that gate, so no bus line is asserted while the supplies start,
  in whichever order they come up.
- **Hold-up (HW-53 to HW-56):** a TPS2553 limits the input current of the
  backed rail to 0.31–0.40 A, or 1.2–1.4 A with ILIM_FULL high. A TPS61094
  passes the input through, charges one 10 F cell to 2.2 V with 250 mA, and
  adds the cell's power when the load exceeds the limit or the input fails.
  By calculation the cell lasts about 4 s at 2.5 W with 70 % of its rated
  capacitance, and takes about 90 s to charge. PFAIL_N falls when the input
  drops below 3.98 V, RESERVE_N when the cell drops below 1.56 V. The cell
  (C62) is optional.
- **TERMPWR interlock (HW-58):** the board's TERMPWR source needs TPWR_EN
  and drive power. USB alone cannot enable it. U51 limits the entire
  TERMPWR input ahead of U3, including loads outside U31. R211 (82 kΩ)
  sets roughly 323 mA nominal and 369 mA maximum including resistor tolerance.
  Keep JP1 parked for initial tests. U52 isolates all three sense inputs
  when +3V3 is absent. R212 pulls the unused bank sense low on Lite.
- **Audio (HW-42, HW-42a):** a PCM5102A drives the CD audio header J40
  (Molex 70543-0003, pins L, G, G, R, for the CD input of a sound card,
  at the rear between the drive power input and the SCSI connector);
  a PAM8302A drives a 4 or 8 Ω speaker with both channels mixed. Both run
  from the unbacked rail. The amplifier is off by default.
- **Data bus:** 74LVTH16245 (U17), eight channels for DB0–7 and one for DBP,
  one direction GPIO, outputs always enabled. 330 Ω series resistors to the
  GPIOs limit the current while the transceiver and a GPIO both drive the
  A side, with an RC delay of about 3 ns.
- **Control lines:** 74LVTH125 gates. Target drivers (IO, CD, MSG, REQ) on
  TGT_EN; initiator drivers (ACK, ATN) on INI_EN; BSY, SEL and RST as
  open-drain drivers (input low, enable from the GPIO); receivers on all
  nine lines always enabled (HW-11–13).
- **Arbitration ID (HW-15):** eight open-drain 74LVTH125 gates on DB0–7,
  enabled by a 74LVC138A. The address comes from the expander, the enable
  from ARB_EN. DBP has no ID driver.
- **Termination (HW-20):** every line has a 74LVTH125 gate that sources
  2.85 V through 100 Ω. The gate adds about 20 Ω, so the terminator is
  about 120 Ω, inside the 100–132 Ω of SCSI-2 5.4.1. A disabled or
  unpowered gate is high-impedance. Pin 25 gates the expander command
  through U52 ahead of the 1 kΩ resistor. With ACSI asserted, the
  expander cannot pull TERM_OE low. In SCSI mode, jumper J3 1-2 forces
  termination on, 2-3 forces it off. The ON position returns to ground
  through Q22, which SCSI pin 25 switches, so the ACSI adapter keeps
  termination off (HW-43). Termination is off by default. Pin 25 reaches
  U52 and Q22 through the solder bridge JP3, which is closed as
  delivered. With JP3 cut, R213 keeps both conducting, and the firmware
  and J3 switch termination whatever pin 25 carries; the firmware still
  reads pin 25 as ACSI_ID_N.
- **SCSI connectors:** contacts per SCSI-2 table 2. The RESERVED contacts
  are grounded, which 5.4.4 allows and requires at the ends of the cable.
- **Network (HW-41, HW-44 to HW-46):** the W5500 and the RM2 share four
  GPIOs, and a board carries one of them. The default build has WiFi: the
  RM2 (M1) is fitted and every part of the Ethernet sheet is DNP. For the
  Ethernet version, fit the parts whose `Populate` field says
  `Ethernet option` and leave out M1. The two footprints overlap: the left
  pads of the RM2 lie between the pins of the jack, whose pads below the module
  have solder mask on the top side. A
  BAT54C makes the W5500's interrupt output open-drain for the shared line.
- **TERMPWR (HW-21/22):** a TPS2553 switch (1.20–1.38 A limit), an SS34 and a
  1 A slow-blow fuse (Littelfuse Nano2 452) supply the bus. The fuse carries
  the 900 mA of SCSI-2 5.4.3 and protects the single 0.08 mm² TERMPWR
  conductor of the ribbon cable; the TERMPWR input has one of its own. TERMPWR also powers the board through an
  LM66100 ideal diode when jumper JP1 is at 1-2. Its default position is 2-3,
  parked. The ADC measures
  TERMPWR and the terminator supply. TP2 shows when the board runs
  from TERMPWR. SCSI-2 5.4.3 limits what a device draws from TERMPWR to
  1 mA plus its terminator; the board exceeds this with JP1 at 1-2. With
  JP1 parked, the terminators need drive or USB power. JP1, JP2 and J3
  take standard 2.54 mm jumpers (LCSC C5305), fitted by hand.
- **Test points:** each carries its signal name on the silkscreen. TP50, a
  black Keystone 5001 loop, takes the ground clip of a probe or logic
  analyzer; it sits among the test points.
- **Case LED (HW-60a):** J23 at the front left takes the drive activity LED
  of a PC case, pin 1 anode. Two 2N7002 switch it with LED_ACT_N; 470 Ω from
  VSYS give it 4–7 mA.
- **Direct mode (HW-68):** jumper JP2 at 1-2 (ON) makes the firmware serve the
  whole SD card as one disk. Its default position is 2-3 (OFF), parked.
- **Power input (HW-50–52):** drive power enters through J10 (Molex, fitted)
  or J11 (3.5" floppy style, DNP); fit one. It has priority over
  USB-C in a TPS2121, which also switches off either input at 5.63 V
  (5.3–5.9 V over tolerance), below the 6 V absolute maximum of the parts
  on VSYS.
  Drive power and USB have a polyfuse, every input an SMAJ5.0A. A TLV62569 buck makes 3.3 V
  at up to 2 A for the RP2350B, RM2, SD card and logic.
- **SD card (HW-30/31/32):** a push-push socket for full-size cards; microSD
  cards fit with an adapter. The Hanbo SD-111 (C410353) is fitted; the
  Amphenol 10067847-001RLF (C569097) has the same contacts and pegs and fits the
  footprint. SD_CD_N is low with a card in the socket. SD_WP is low while the
  card's slider allows writing, and high with the slider at lock or without a
  card. Card power through a P-MOSFET, off by default,
  with a 1 ms turn-on to limit the inrush. A TLV75801 makes the card-side
  I/O supply: 3.3 V by default, 1.8 V when SD_VSEL_3V3 is low. 1 kΩ loads
  discharge the card for a power cycle and pull the I/O supply down to
  1.8 V in about 1 ms. One SN74AVC4T245 translates CLK and CMD,
  a second one DAT0–3, with one direction GPIO each for CMD and DAT.
- **ACSI (HW-43):** the adapter grounds pin 25 of the SCSI header. Pin 25
  is open in SCSI-2 single-ended cabling. The firmware reads it as
  ACSI_ID_N, and with JP3 closed U52 and Q22 keep the terminators off. The adapter maps ACSI D0–D7 to DB0–DB7, A1 to CD, CS to MSG,
  R/W to IO, ACK to ACK and RST to RST (receivers), and IRQ to BSY and DRQ
  to SEL (open-drain drivers).
- **Exerciser (HW-81):** Two
  TPS259474L eFuses switch the drive power from J10 to J51 with latch-off
  current limits of 3.3 A at 12 V and 2.2 A at 5 V. They are enabled from
  the expander and off by default, and their power-good outputs go to the
  expander. The outputs ramp up in about 20 ms (12 V) and 8 ms (5 V). TVS
  diodes at the inputs and Schottky diodes at the outputs clamp the spikes
  when an eFuse cuts off.

## Parts and LCSC

Every part except RM2 and the hold-up cell has an LCSC number in the `LCSC` field; the MPN is in
`MPN`. The numbers were checked against LCSC and JLCPCB stock on 2026-12-14
and 2026-12-15.
JLCPCB charges a setup fee for an extended part unless it is marked
preferred. The full build has 38 part types with a fee. Eight of them are
through-hole and can be fitted by hand: the two kinds of Molex power
connector, the SCSI connector, three kinds of pin header, the speaker
connector and the CD audio header. The battery holder takes the cell from the top. Resistors and diodes use basic or preferred parts, and one type
does several jobs where it can. The debug headers (SWD, UART) are 2.54 mm
pin headers in the pin order of the Raspberry Pi debug connector; the Qwiic
connector (J42) is plugged from the top. Exceptions:

- **RM2 radio (M1):** not stocked by LCSC or JLCPCB. The MPN is RMC20452T
  (Raspberry Pi SC1169, from DigiKey and Pimoroni). It is
  assembly-optional; with JLCPCB, order it through global sourcing or
  hand-solder it.
- **Hold-up cell (C62):** LCSC stocks no 10 F, 2.7 V cell. The MPN is Eaton
  HV1030-2R7106-R (DigiKey), fitted by hand. Any radial 10 mm, 5 mm pitch
  EDLC with at most 0.1 Ω ESR fits.
- **Low stock:** ADS1015 (C701606, the 250-piece reel ADS1015IDGST, about 350), AMS1117-2.85 (C14791, about
  1000), the TE power headers 350211-1 (C305826, about 900) and 641737-1
  (C589534, about 1500) and the Hanbo SD-111 (C410353, about 500).
- Assembly-optional parts carry `Populate = optional`: RTC, its crystal,
  diode and battery holder, and RM2. The revision-strap 0 Ω resistors are
  marked DNP.

## Open items

- Footprints: every part has one. `scsi-spork.pretty` holds those drawn from
  manufacturer drawings (eFuse, TE 350211-1 and 641737-1, SD card socket) and the v2 Berg
  connector. The USB-C footprint agrees with the LCSC part's drawing.
- Board: 101.6 x 146 mm, parts on the
  top side only. Bottom screw holes at 41.28, 85.73 and 117.48 mm; notches
  for the side screws at 28.5 and 130.1 mm, whose threads are in the printed
  frame. The frame holds the board at drive height.
- Placement: `gen/placement.py` holds the positions of the connectors and chips and puts
  each part in its `RULES` list next to the pin it serves; the remaining small
  parts go near the parts they connect to. No layout engineer has reviewed it.
- Routing: four layers, signals on the outer ones, ground and +3V3 inside. `gen/route.py` lays the
  supplies, the SD bus, the Ethernet pairs and the ways out of crowded pins; the autorouter
  freerouting 2.6.0 adds the rest and `gen/gaps.cpp` closes what it leaves open. `gen/routing/`
  holds the result, so `gen/route.sh` rebuilds the board without them. All connections are made
  and the nets match the schematic. KiCad's rule check reports the intended overlaps of J10 and
  J11 and of J60 and M1. Check HW-18 against the routed paths in the [sample review](../../docs/hardware/rev-a-review.md). Tracks, spacing, vias and copper to edge (0.1, 0.13, 0.5/0.3 and 0.25 mm at the
  least) are within JLCPCB's limits for four layers.
- The Ethernet pairs are 0.2 mm wide and apart over the ground plane, calculated for about 100 ohm;
  order the stackup the calculation assumes (0.21 mm between the outer layer and ground).
- RM2 and RJ45 share their place: check with a real jack that its shell clears the module's pads.
- U50 limits USB input current to about 353 mA nominal. Use drive power
  for full load. Check USB inrush and host current before relying on bus power.
- Order filled and capped vias under U1, U32 and U43. Confirm the process
  with the fabricator before submitting Gerbers.
- Battery holder BT1: the drawing does not mark the polarity. The footprint takes the
  side contact as plus; check with a sample.
- Rear connectors: J1 and J10 are right-angle through-hole parts on the top
  side, their mating faces at the rear edge and their contacts about 4.6 mm above
  the board. SFF-8302 leaves the position of the connectors at the rear open and
  shows the bevelled corners of the power connector at the top. Those of J10
  point to the board, so the power plug goes in turned by 180 degrees. The key of J1 is at the
  top and its pin 1 is next to J10.
- J11 sits behind the holes of J10, its face 4.3 mm inside the rear edge. Check
  with a real cable that its plug clears the board.
- Drive power polarity: with the bevelled corners up, a drive's power header has
  5 V (red) on the left and 12 V (yellow) on the right, seen from outside. J10
  sits the other way round, J51 has its corners towards the rear edge. The holes of
  J51 fit both ways round: fit it as its outline on the silkscreen shows. Check on the first 641737-1 that its
  corners point to the board.
- J51 (switched drive power) is a male Mate-N-Lok header like the drive's own, so
  the cable to the drive needs female housings at both ends.
- Bus capacitance per line (HW-17, at most 25 pF), typical datasheet values
  before connectors and traces: data lines 23 pF (transceiver 9, ID driver
  6.5, terminator 6.5, ESD 1), control lines 18 pF. Data lines leave 2 pF
  for the connector and the traces; measure them on the first boards.
- Hold-up: measure the transitions between input, limiter and bank on the
  first boards, including a start with an empty cell and from TERMPWR.
- The TPS61094 takes its settings from resistors with 1 % tolerance at
  22.1 kΩ and 4.75 kΩ; the board has 22 kΩ and 4.7 kΩ. Check VBK (3.7 V
  without input) and the charge voltage (2.2 V) on the first boards.
- Driver low level: SCSI-2 allows 0.5 V at 48 mA; the SN74LVTH125 is
  specified for 0.55 V maximum.
- Receiver hysteresis: the 74LVTH inputs have about 100 mV, below the
  200 mV target of HW-17.
