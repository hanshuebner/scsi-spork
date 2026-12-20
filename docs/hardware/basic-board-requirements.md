# Basic board: requirements

The project has two boards. **Luxus** is the full board of
`new-board-requirements.md` (HW-n). **Basic** is the low-cost board described
here: smaller, with fewer functions. The HW requirements named in
the table apply to it, with the changes given by HWB-n. Decided 2026-12-16.

| Area | Applies from Luxus | Basic |
|---|---|---|
| SCSI roles and bus interface | HW-10, HW-12, HW-14 to HW-18, HW-24, HW-43 | role transceiver (HWB-3), no ESD arrays (HWB-4), bus GPIO order (HWB-5) |
| MCU, flash, clock | HW-1, HW-3 | unchanged |
| PSRAM | HW-2 | footprint, not fitted (HWB-2) |
| Termination, TERMPWR | HW-21, HW-22 | HWB-10, HWB-11 |
| SD card | HW-31, HW-32 | full-size socket, 3.3 V only (HWB-20) |
| USB | HW-40 | unchanged |
| Network | HW-41 | WiFi footprint, not fitted (HWB-30) |
| Power inputs | | HWB-40, HWB-41 |
| Headers | HW-64, HW-68 | HWB-50 |
| Left out | HW-11, HW-13, HW-19, control of HW-20 by firmware, HW-42, HW-42a, HW-44 to HW-46, HW-50 to HW-56, HW-62, HW-63, HW-65, HW-67, HW-81 | |

## Requirements

- HWB-1: RP2350B with all signals on its GPIOs; the board has no I/O
  expander. The arbitration ID address (HW-15) comes from three GPIOs.
- HWB-2: The footprint of the PSRAM (HW-2) is on the board and not
  fitted. The firmware works without it, with shorter traces and smaller
  buffers.
- HWB-3: IO, CD, MSG and REQ pass through one half of a 16-bit
  bidirectional transceiver, ACK and ATN through the other. The direction
  of each half is its role enable: `TGT_DIR` for the target-role half,
  `INI_DIR` for the initiator-role half, both defaulting to receive. A line
  the board does not drive in its role is received, so a board in neither
  role receives every line. Asserting BSY changes neither direction.
  Receiver outputs and the BSY, SEL and RST receivers (HW-12) are on GPIOs
  inside GPIO 0–31.
- HWB-5: The bus GPIOs follow the order of the bus chips' pins: the control
  lines and role enables on GPIO 0–15 towards the control-line chips, DB0–DB7
  and DBP on GPIO 16–24 towards the data transceiver, so that no bus line
  crosses another between the processor and the bus chips on the two-layer
  board (HWB-60).
- HWB-4: No ESD arrays on the bus and USB lines; the protection inside the
  bus transceivers, drivers and the MCU serves.
- HWB-10: Termination as on Luxus, a switched driver and a resistor per
  line from the 2.85 V regulator (HW-20). A jumper switches it on or off.
- HWB-11: One jumper selects what TERMPWR does: the board supplies it from
  drive power or USB through diodes and the 1 A slow-blow fuse of HW-21
  (default), it supplies the board (HWB-40), or neither.
- HWB-20: Full-size SD card socket, four data lines, 3.3 V signalling, high
  speed (50 MHz). Card supply always on. Card detect and write protect on
  GPIOs.
- HWB-30: The footprint of the WiFi module (HW-41) with its antenna area is
  on the board and not fitted. No Ethernet.
- HWB-40: Power from a drive power header, from USB-C, and from TERMPWR when
  the jumper of HWB-11 selects it, combined through Schottky diodes. The
  inputs have no fuses, current limiters or clamp diodes; the TERMPWR output
  has the fuse of HW-21. A linear regulator makes 3.3 V. One footprint takes
  either a Berg header (3.5" floppy style) or a Molex header (5.25" style).
  The current the board draws from TERMPWR is stated in its documentation.
- HWB-41: No hold-up. Writes that are in progress when the power fails can
  be lost; the manual says so.
- HWB-50: Footprints, not fitted: Qwiic connector, direct mode jumper
  (HW-68), SWD and UART headers. The direct mode jumper and the ACSI
  adapter's identification (HW-43) share one ADC input with a level for each.
- HWB-51: A power LED, a status LED and an activity LED, a reset button and a BOOTSEL
  button. The header for a case activity LED of HW-60a.
- HWB-52: JLCPCB fits the SMD parts. The through-hole connectors and
  headers are soldered by hand; the 3D view shows them.
- HWB-60: Two layers (decided 2026-12-19), ground on the bottom layer, at
  most 100 x 100 mm, parts on the top side. Four
  screw holes at the positions of a 3.5" drive's bottom holes (SFF-8301,
  41.28 and 85.73 mm from the connector end).

## Pin budget

| Group | GPIOs |
|---|---|
| SCSI bus (HW-11 to HW-15a) | 25 |
| Arbitration ID address | 3 |
| SD card | 6 |
| Card detect, write protect | 2 |
| PSRAM chip select | 1 |
| WiFi: clock, data, chip select, enable | 4 |
| I²C (Qwiic) | 2 |
| UART TX | 1 |
| LEDs: status, activity | 2 |
| Direct mode jumper, ACSI adapter | 1 |
| **Total** | **47 of 48** |

## Cost per board

Parts and JLCPCB part fees, without the bare board and the assembly, at the
prices of the date given:

| | 10 boards | 50 boards |
|---|---|---|
| Luxus, full (2026-12-16) | $55.32 | $40.96 |
| Basic (2026-12-19) | $13.32 | $9.66 |

## Open questions

- The draw from TERMPWR without the current limiter of HW-53a, and whether
  WiFi may run from it.
