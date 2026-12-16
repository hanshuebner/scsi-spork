# scsi-spork Basic, rev A: schematic

KiCad 10 schematic of the low-cost board specified in
`docs/hardware/basic-board-requirements.md` (HWB-n). Licence: CERN-OHL-S v2
(`../LICENSE.adoc`). The sources are those of the Luxus board
(`../scsi-spork/README.md`).

`gen/design.py` holds the netlist and the sheets for power, termination, SD
card and headers. It uses the MCU, SCSI and WiFi drawings, the part list and
the footprints of `../scsi-spork/gen`, so a change there reaches both boards:
run both `regen.sh`. `gen/regen.sh` writes the KiCad files and
`bom/scsi-spork-basic.csv`, compares KiCad's netlist with `gen/design.py`
pin by pin and runs ERC. There is no board layout yet.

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
- **Termination:** RN1 and RN2 are sockets for two SIP-10 networks of nine
  110 ohm resistors to the common pin 1. Plug in both or none.
- **SD card:** its supply is always on. Pulling the card is the way to
  switch it off.
- **Not fitted:** PSRAM, radio, Qwiic, direct mode jumper, SWD and UART
  headers.

## Cost

Parts and JLCPCB part fees per board, prices of 2026-12-16, without the bare
board, the assembly and the resistor networks: $16.85 for 10 boards, $10.98
for 50. 18 part types carry a fee; four of them are through-hole and can be
fitted by hand.

## Open items

- A source for the resistor networks.
- The draw from TERMPWR with JP1 at 2-3: nothing limits it but the fuse.
- The voltage of TERMPWR at the connector under load: 5 V less one diode and
  one fuse; SCSI-2 asks for 4.25 V.
