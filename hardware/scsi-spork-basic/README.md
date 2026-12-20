# scsi-spork Basic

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
`gen/panel.py board panel` writes the assembly panel, 114 x 100 mm: a 5 mm rail on the
left and right edges, each held by three tabs with mouse bites, with three fiducials and
four 2 mm tooling holes. The connectors reach beyond the front and rear edges, so those
stay free. The board keeps its coordinates, so its placement file also serves the panel.

## Revisions and production files

`REV` in `gen/design.py` is the board revision: it is in the title blocks and in the
label `scsi-spork-basic rev <REV>` on the bottom silkscreen. `gen/production.sh [dir]`
writes `scsi-spork-basic-rev<REV>-<commit>.zip` for JLCPCB: the panel's gerbers
(`gerbers.zip`), `bom.csv` and `cpl.csv`. In those files the label also names the commit,
so the working tree of the board must be committed. The script needs the JLCPCB
Fabrication Toolkit plugin for KiCad (`JLC_PLUGIN`).

Each ordered revision is tagged `basic-rev-<REV>` at the commit its files came from; then
`REV` is raised, and `gen/production.sh` refuses a revision tagged at another commit.

| Tag | Ordered | Notes |
|---|---|---|
| `basic-rev-A` | 2026-12-20, 2 boards | first samples, two layers |

## GPIO map

The bus GPIOs follow the order of the bus chips' pins above the processor:
the control lines from GPIO 0 on its right towards the role transceiver,
the data lines up to GPIO 24 on its left towards the data transceiver.
GPIO 25-30 (SD card), 32 (UART TX), 38 and 39 (I²C), 40-42 (radio) and 47
(PSRAM) are those of Luxus.

| GPIO | Signal | GPIO | Signal |
|---|---|---|---|
| 0 | TGT_DIR, high: the board drives IO, CD, MSG, REQ | 15 | DB_DIR |
| 1-4 | IO, CD, MSG, REQ | 16-23 | DB0-DB7 |
| 5, 6 | ACK, ATN | 24 | DBP |
| 7 | INI_DIR, high: the board drives ACK, ATN | 31 | SD_CD_N, low with a card |
| 8-10 | RST_IN, SEL_IN, BSY_IN | 33 | SD_WP, low while writing is allowed |
| 11-13 | RST_OUT, SEL_OUT, BSY_OUT | 34-36 | ARB_A0-ARB_A2 |
| 14 | ARB_EN | 37 | LED_STATUS_N |
| 43 | WL_ON | 44 | LED_ACT_N |
| 45 | free, ADC | 46 | ACSI_ID_N, ADC |

47 of 48 GPIOs are used. ACSI_ID_N carries two things: 3.3 V with a SCSI cable,
2.3 V with the direct mode jumper closed, 0 V with the ACSI adapter (HW-43).

## Design notes

- **Power:** drive power, USB and, with JP1 at 2-3, TERMPWR each pass a
  Schottky diode to VSYS (HWB-40). An AMS1117-3.3 makes +3V3 and needs 4.4 V
  on VSYS for the full 3.3 V; from TERMPWR at its 4.25 V minimum the rail
  sits near 3 V, which the processor, the flash, the card and the 74LVTH
  parts accept. J10 takes a Berg header (3.5" floppy style) or a
  Molex header (TE 641737-1, 5.25" style); the Berg row lies 2.6 mm nearer
  the edge, so its face stands 1.5 mm beyond the board. Only drive power
  sources TERMPWR. R9 sets the core supply to 1.117 V nominal with the other
  divider resistors.
- **Control lines (HWB-3):** U11, a 74LVTH16245, carries IO, CD, MSG and REQ
  in one half and ACK and ATN in the other. TGT_DIR and INI_DIR set the
  direction of each half; pulled low, both receive, so a board in neither
  role sees every line. The 330 Ω resistors between the GPIOs and the
  transceiver limit the current while a direction changes. BSY, SEL and RST
  have open-drain drivers in U12 and receivers in U13. With the ACSI adapter
  the target half receives A1, CS and R/W on CD, MSG and IO.
- **JP1 (TERMPWR):** Leave open for samples. Select 1-2 to supply TERMPWR from drive power. 2-3: TERMPWR supplies the board. Open: neither. One 1 A slow-blow fuse
  (Littelfuse Nano2 452) serves both directions. TERMPWR sources deliver
  900 mA (SCSI-2 5.4.3); the fuse protects the single 0.08 mm² TERMPWR
  conductor of the ribbon cable.
- **Termination:** the circuit of Luxus. J3 at 1-2 switches it on, at 2-3 or
  open it is off. The ON position returns to ground through Q22, which SCSI
  pin 25 switches, so the ACSI adapter keeps termination off (HW-43). The
  direct mode jumper leaves pin 25 at 2.4 V, enough to keep Q22 on.
- **SD card:** its supply is always on. Pulling the card is the way to
  switch it off.
- **Case LED (J23):** the drive activity LED of a PC case, pin 1 anode. It
  lights with the activity LED; 470 Ω from VSYS give it 4–7 mA.
- **Test points:** each carries its signal name on the silkscreen. TP50, a
  black Keystone 5001 loop, takes the ground clip of a probe or logic
  analyzer; it sits among the test points.
- **Fitted by hand:** JLCPCB fits the SMD parts. J1, J10, JP1, J3, J23 and TP50
  are through-hole and are soldered by hand; they are in neither the parts
  list nor the placement file, and the 3D view shows them with the Berg
  header in J10.
- **Not fitted:** PSRAM, radio, Qwiic, direct mode jumper, SWD and UART
  headers.

## Board

100 x 100 mm, two layers, parts on the top side (HWB-60). Ground pours on both
layers, joined by stitching vias; the supplies run as tracks: VSYS, TERMPWR, USB
5 V and drive power 0.5 mm, +3V3, +1V1 and the terminator supply 0.2 mm. Every
ground pad reaches the processor's exposed pad through copper, and the bus GPIO
order (HWB-5) lets the bus lines leave the processor without crossing. All
connections are made and the nets match the schematic; see the [sample
review](../../docs/hardware/rev-a-review.md) for SCSI measurements. The nine
vias in the U1 pad are plain and tented; they need no extra process. Tracks,
spacing, vias and copper to edge are at least 0.10, 0.13, 0.5/0.3 and 0.25 mm;
825 vias, 579 of them ground. `gen/route.sh` rebuilds the copper from
`gen/routing/`: the ground vias at the pads, the fast nets, and the remaining
tracks.

## Cost

Parts and JLCPCB part fees per board, prices of 2026-12-19, without the bare
board and the assembly: $13.32 for 10 boards, $9.66 for 50. Nine part types
carry a JLCPCB fee; the assembly has no through-hole parts and so no
hand-soldering charge.

## Open items

- The four screw holes leave 0.5 mm of board at the edge, because the board is
  1.6 mm narrower than a drive. Check with the manufacturer and with a drive bay.
- With the radio fitted, its supply capacitors are about 4 mm from its pins.
- The draw from TERMPWR with JP1 at 2-3: nothing limits it but the fuse.
- The voltage of TERMPWR at the connector under load: 5 V less one diode and
  one fuse; SCSI-2 asks for 4.25 V.
- No ESD arrays: the bus and USB lines rely on the ESD protection inside the
  74LVTH parts and the processor (HWB-4).
