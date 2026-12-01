# Hardware for mixed initiator/target operation and bus tracing

Status: draft. Sections marked **(inferred)** are deduced from published pin
maps without the Ultra schematic; they need confirmation against the Ultra
netlist before a board change is made.

## What the firmware needs from the bus interface

Mixed operation means one board acts as target for some IDs and as initiator
toward other devices on the same bus, with a host adapter present. Tracing
means observing the bus without influencing it. Together they require:

| Capability | Needed for |
|---|---|
| Read every control and data line at any time, independent of role | Tracing; detecting selection while idle; arbitration; monitoring RST and ATN |
| Assert BSY without enabling the target-phase drivers | Arbitration as initiator |
| Assert one data bit (own ID) while reading the others | Arbitration as initiator and for reselection as target |
| Wire-OR (open-drain) drivers for BSY, SEL, RST and data during arbitration | Several devices drive these simultaneously |
| Drive ATN and ACK as initiator; IO, CD, MSG, REQ as target | Both roles |
| Drive RST | Initiator recovering a hung bus |
| Supply TERMPWR | Initiators supply terminator power |
| All bus receivers inside one 32-GPIO window | One PIO `in` instruction samples the whole bus (RP2350 PIO GPIOBASE is 0 or 16) |
| Large capture memory | Trace buffering |

## Existing interface: BlueSCSI v2 (RP2040, Pico module)

From the Desktop 50-pin KiCad netlist:

- **Data bus**: two 74LVT245 transceivers, one DIR line (GPIO 9) for all nine
  bits including parity. The B side drives both levels when DIR selects
  output.
- **Control drivers**: 74LVT125 buffers.
  - BSY: open-drain, asserted by GPIO 27 (`oBSY`).
  - SEL: open-drain, asserted by GPIO 21.
  - IO, REQ, CD, MSG: buffer input from a GPIO, output enable from `oBSY`.
    Asserting BSY turns on these four drivers; they drive both levels.
  - ACK: buffer input from GPIO 26, output enable from inverted `oBSY`
    (through a jumper). ACK can be driven only while BSY is released.
  - ATN and RST: no driver.
- **Control receivers**: 74LVT125 buffers into the GPIOs through 1 kΩ.
  - IO, REQ, CD, MSG receivers are enabled by inverted `oBSY`, so they work
    only while the board does not assert BSY (initiator role).
  - ATN receiver is enabled by `oBSY`: ATN is visible only while the board
    asserts BSY (target role).
  - RST receiver is enabled by RST itself and shares GPIO 21 with the SEL
    driver.
  - SEL receiver shares GPIO 18 with the CD driver input; BSY receiver
    shares GPIO 20 with the MSG driver input; MSG receiver shares GPIO 28 with
    the ATN receiver.

Consequences: `oBSY` is a role switch. The board is a target while it asserts
BSY and an initiator otherwise. It cannot arbitrate (asserting BSY flips the
role, and the data transceiver cannot drive one bit while reading the rest),
cannot assert ATN (initiator messages are impossible), cannot reset the bus,
cannot see ATN when not selected, and cannot observe all lines passively.

v2 boards remain supported targets. Their initiator mode works on a bus with
no other initiator, without arbitration and without initiator messages.
Tracing on v2 is limited to the lines readable in the idle role.

## Existing interface: BlueSCSI Ultra (RP2350B) **(inferred)**

Pin map, Ultra narrow (Ultra Wide uses the same scheme with other numbers):

| GPIO | Function |
|---|---|
| 0–8 | DB0–DB7, DBP |
| 9 | data direction |
| 20 | RST in |
| 21 | IO out / IO in |
| 22 | REQ out / REQ in |
| 23 | CD out / CD in / SEL in |
| 24 | SEL out |
| 25 | MSG out / MSG in / BSY in |
| 26 | ACK out / ACK in |
| 27 | BSY out |
| 28 | ATN out / ATN in |
| 29 | RST out |
| 10–17 | SD (with direction pins for the SD transceiver) |
| 18, 19 | I²C (I/O expander, DIP switches) |
| 30 | LED |
| 31 | UART |
| 37–39 | I²S audio |
| 40–43 | RM2 WiFi (expansion board) |
| 32–46 | 15 expansion-header GPIOs (EXP0–EXP14), shared with the above |

Compared with v2, the Ultra adds an ATN driver, an RST driver, a dedicated RST
receiver and a SEL driver on its own pin. The remaining sharing (CD/SEL on 23,
MSG/BSY on 25) and the IO/REQ/CD/MSG direction scheme match v2, which suggests
the same BSY-gated role switch. The gating of the shared receivers on 23 and 25
cannot be determined without the schematic.

### The "GPIO constraints" FAQ entry

On v2 boards from revision 2023.09a, GPIO 21 is both the SEL driver input
(74LVT125 with input and output enable tied to the GPIO) and, through 1 kΩ,
the RST receiver output. The RST receiver is enabled by RST itself. When the
firmware leaves GPIO 21 as an input to sense RST and a host asserts RST, the
receiver pulls the node low, which enables the SEL driver: the board asserts
SEL for as long as RST is asserted. The BlueSCSI v2 wiki ("Hardware", section
"GPIO constraints") lists the AS/400, the CISC 9404-F10 and the VAXstation 2000
as affected; GitHub discussion BlueSCSI/BlueSCSI-v2#253 has logic-analyzer
captures from a VAXstation 2000 (NCR 5380), which marks every ID dead after
seeing SEL with RST, and a bodge that moves the RST receiver to GPIO 17.

The Ultra gives the SEL driver (GPIO 24) and the RST receiver (GPIO 20) pins
of their own, which is what the FAQ entry means by "additional GPIO pins on
the RP2350B".

## Proposed changes: "Ultra MT" (mixed/trace) revision

### 1. Role-independent receivers

Every bus line gets a receiver that is always enabled and feeds a GPIO:
DB0–7, DBP (DB8–15, DBP1 on Wide), BSY, SEL, RST, ATN, ACK, REQ, MSG, CD, IO.
All receiver GPIOs lie inside one 32-pin window.

For the data bus, the existing 74LVT245 in receive direction already is that
receiver; direction defaults to receive.

### 2. Separate driver enables per role

Replace the BSY-derived enables with two GPIOs:

- `TGT_EN` enables the IO, CD, MSG, REQ drivers.
- `INI_EN` enables the ACK and ATN drivers.

BSY, SEL and RST get open-drain drivers (buffer input tied low, output enable
from the GPIO) that are independent of both enables. Asserting BSY no longer
changes the role.

Signals with exactly one driver at a time (IO, CD, MSG, REQ, ACK, ATN) can
keep the v2 arrangement of one GPIO per line: the GPIO feeds the driver input
and the always-on receiver feeds the same GPIO through 1 kΩ. With the driver
enabled the GPIO is an output and the board reads its own value, which is the
bus value; with the driver disabled the GPIO reads the bus. BSY, SEL and RST
need a separate receiver GPIO, because several devices drive them at once and
the board must see the wired-OR result while driving.

### 3. Arbitration ID driver

Arbitration requires asserting one ID bit while reading the data bus. Add an
open-drain driver bank on DB0–7 (DB0–15 on Wide), e.g. two 74LVT125 per eight
bits with inputs tied low, whose output enables come from a 3-to-8 (4-to-16)
decoder:

- Decoder address from the I/O expander (set before arbitration; the ID changes
  only when a different emulated target reselects).
- Decoder enable from one GPIO, `ARB_EN`.

The 74LVT245 stays in receive direction during arbitration. After winning,
the board switches the 245 to output for selection/reselection.

### 4. TERMPWR

The board supplies TERMPWR when it acts as initiator. Confirm the Ultra
back-feed path is diode-isolated and fused for at least 1 A (SCSI-2 single
ended), and make it switchable from firmware (expander pin) so a tracer can
stay passive.

### 5. Firmware-controlled termination

Put termination enable on an expander pin, with the DIP switch as override.
A tracer in the middle of a bus must not terminate.

### 6. Trace memory

Add an 8 MB QSPI PSRAM (APS6404L-3SQR) on the QMI bus shared with the flash,
chip select on **GPIO 47** (the RP2350 XIP CS1 options are GPIO 0, 8, 19 and
47; 0, 8 and 19 are taken). This is the same placement as Pimoroni's Pico Plus 2.

Capture design target: one 32-bit record per REQ/ACK handshake byte or per
control-line change (signal state plus a timestamp delta). Asynchronous narrow
transfers (≤ 5 MB/s) stream to PSRAM continuously. Fast transfers are captured
into on-chip SRAM in bursts around a trigger; streaming at Fast-Wide rates
exceeds the PSRAM write bandwidth.

### Pin budget

Narrow (RP2350B, 48 GPIO):

| Group | Pins |
|---|---|
| DB0–7, DBP, DIR | 10 |
| IO, CD, MSG, REQ, ACK, ATN (shared driver input / receiver) | 6 |
| BSY, SEL, RST: driver + receiver | 6 |
| TGT_EN, INI_EN, ARB_EN | 3 |
| SD (6 + 2 direction) | 8 |
| I²C | 2 |
| PSRAM CS1 (GPIO 47) | 1 |
| UART | 1 |
| Subtotal | 37 |
| Left for LED, audio (3), RM2 WiFi (4), front panel | 11 |

Wide: the same groups need 46 pins (18 data + DIR, 12 control, 3 enables,
8 SD, 2 I²C, PSRAM, UART), which leaves one pin. The LED moves to the
expander; audio and WiFi share the remaining pin budget with the expansion
header and need a second expander or an expansion-board MCU. This has to be
checked against the Ultra Wide netlist.

## Capability matrix

| Capability | v2 (RP2040/RP2350 Pico) | Ultra (current) | Ultra MT |
|---|---|---|---|
| Target emulation | yes | yes | yes |
| Initiator, single initiator on bus | yes, no messages | yes | yes |
| Initiator with arbitration | no | no **(inferred)** | yes |
| Reselection (disconnect) as target | no | no **(inferred)** | yes |
| Mixed initiator/target with a host present | no | no | yes |
| Bus reset output | no | yes | yes |
| Passive trace of all lines | no | partial **(inferred)** | yes |
| Long trace buffer | no | no | 8 MB PSRAM |

## Open questions

- Ultra narrow and Wide schematics: needed to confirm the receiver gating on
  GPIO 23 and 25, the TERMPWR path, the EXP0–14 GPIO mapping and free pins.
- Whether the Ultra's arbitration-free selection is in practice tolerated by
  the hosts we target for mixed mode, which would let the current Ultra do a
  restricted mixed mode (time-shared roles, no other initiator active).
