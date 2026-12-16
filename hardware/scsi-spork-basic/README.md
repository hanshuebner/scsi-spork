# scsi-spork Basic, rev A

KiCad 10 schematic and board of the low-cost board specified in
`docs/hardware/basic-board-requirements.md` (HWB-n). Licence: CERN-OHL-S v2
(`../LICENSE.adoc`). The sources are those of the Luxus board
(`../scsi-spork/README.md`).

`gen/design.py` holds the netlist and the sheets for power, termination, SD
card and headers. It uses the MCU, SCSI and WiFi drawings, the part list and
the footprints of `../scsi-spork/gen`, so a change there reaches both boards:
run both `regen.sh`. `gen/regen.sh` writes the KiCad files and
`bom/scsi-spork-basic.csv`, compares KiCad's netlist with `gen/design.py`
pin by pin and runs ERC.

`gen/place.py` holds the placement, `gen/copper.py` the tracks and areas laid on
purpose; the engines are those of Luxus. `gen/board.sh` writes the unrouted board,
`gen/route.sh` routes it from the result stored in `gen/routing/`, or anew with
freerouting 2.6.0 as its argument. `3dmodels` links to the models of Luxus.

## GPIO map

GPIO 0-24 (SCSI bus), 25-30 (SD card), 32 (UART TX), 38 and 39 (I²C), 40-42
(radio) and 47 (PSRAM) are those of Luxus. The others:

| GPIO | Signal | GPIO | Signal |
|---|---|---|---|
| 31 | SD_CD_N, low with a card | 37 | LED_STATUS_N |
| 33 | SD_WP, low while writing is allowed | 43 | WL_ON |
| 34-36 | ARB_A0-ARB_A2 | 44 | LED_ACT_N |
| | | 45 | TPWR_SENSE, ADC: TERMPWR / 3 |
| | | 46 | ACSI_ID_N, ADC |

All 48 GPIOs are used. ACSI_ID_N carries two things: 3.3 V with a SCSI cable,
1.6 V with the direct mode jumper closed, 0 V with the ACSI adapter (HW-43).

## Design notes

- **Power:** drive power and USB each pass a fuse, a clamp diode and a
  Schottky diode to VSYS. Both also feed TERMPWR through diodes of their own.
- **JP1 (TERMPWR):** 1-2, the default: the board supplies TERMPWR to the
  bus. 2-3: TERMPWR supplies the board. Open: neither. One fuse serves both
  directions.
- **Termination:** the circuit of Luxus. J3 at 1-2 switches it on, at 2-3 or
  open it is off.
- **SD card:** its supply is always on. Pulling the card is the way to
  switch it off.
- **Not fitted:** PSRAM, radio, Qwiic, direct mode jumper, SWD and UART
  headers.

## Board

100 x 100 mm, four layers, parts on the top side: signals on the outer
layers, ground on In1, +3V3 on In2 with areas for TERMPWR, USB 5 V and the
terminator supply. All connections are made and the nets match the schematic; the SCSI
lines measure at most 47 mm from J1 to the farthest chip (HW-18: 50 mm).
Tracks, spacing, vias and copper to edge are at least 0.11, 0.13, 0.5/0.3 and
0.25 mm.

## Cost

Parts and JLCPCB part fees per board, prices of 2026-12-16, without the bare
board and the assembly: $17.32 for 10 boards, $11.65 for 50. 17 part types
carry a fee; three of them are through-hole and can be fitted by hand.

## Open items

- The four screw holes leave 0.5 mm of board at the edge, because the board is
  1.6 mm narrower than a drive. Check with the manufacturer and with a drive bay.
- With the radio fitted, its supply capacitors are about 4 mm from its pins.
- The draw from TERMPWR with JP1 at 2-3: nothing limits it but the fuse.
- The voltage of TERMPWR at the connector under load: 5 V less one diode and
  one fuse; SCSI-2 asks for 4.25 V.
