# Hardware for mixed initiator/target operation and bus tracing

Status: draft. The Ultra hardware is not open; this project builds its own
board. Sections marked **(inferred)** are deduced from published pin
maps without the Ultra schematic.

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
    The jumper is J11 (`ACK_En`, U16 gate 4 output `ACKDr` to the bus
    ACK). With J11 fitted, the driver drives bus ACK from GPIO 26 whenever
    the board releases BSY; on a bus with other targets that collides
    with the initiator's ACK, so a board used as a target has J11 open
    (initiator mode needs it). GPIO 26 has its pull-up on (PLT-023), so a
    fitted J11 on a bus without other targets holds ACK released. The ACK
    receiver (U16 gate 1) feeds GPIO 26 through 1 kΩ while the board
    asserts BSY. J10 selects the source of GPIO 18, the SEL receiver for
    target use.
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
receiver and a SEL driver on its own pin. The initiator-side drivers sit
behind a buffer enabled by bit 2 of the I²C I/O expander (active low), so
switching roles takes an I²C transaction of at least about 100 µs. CD out and
SEL in still share GPIO 23, and MSG out and BSY in share GPIO 25. The gating of
those shared receivers is not visible without the schematic.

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

## Bus interface for the new board

The new board (requirements in `new-board-requirements.md`) uses the
following bus interface.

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

See `new-board-requirements.md`.

## Capability matrix

| Capability | v2 (RP2040/RP2350 Pico) | Ultra | New board |
|---|---|---|---|
| Target emulation | yes | yes | yes |
| Initiator, single initiator on bus | yes, no messages | yes | yes |
| Initiator with arbitration | no | no | yes |
| Reselection (disconnect) as target | no | no **(inferred)** | yes |
| Mixed initiator/target with a host present | no | no | yes |
| Bus reset output | no | yes | yes |
| Passive trace of all lines | no | partial **(inferred)** | yes |
| Long trace buffer | no | no | 8 MB PSRAM |

## Bus reset sensing on the v2 2023 board

The first firmware target is the BlueSCSI v2 Desktop board (October 2023
design), where sensing RST asserts SEL (see the FAQ section above). The
firmware offers two modes per configuration:

- RST sensing on (default): GPIO 21 is an input while the board is idle, and
  bus resets are detected. Hosts that treat SEL during RST as a bus fault
  (VAXstation 2000, AS/400, CISC 9404-F10) fail in this mode.
- RST sensing off: GPIO 21 is an output holding SEL negated except during
  selection; the board does not see bus resets and recovers from them through
  timeouts and the next selection. For the hosts listed above.

Boards with the RST receiver moved to GPIO 17 by a bodge wire (I²C then
unavailable) are a third configuration, selected in the configuration file.
