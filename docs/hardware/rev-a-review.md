# Rev A sample review

Reviewed both routed boards at 5c12571. These are baseline observations.

- Both boards sense live TERMPWR with an ADC whose supply can be off. Luxus also senses a charged cell through 1 kΩ.
- On Luxus the expander can sink TERM_OE even when Q22 is off. U31 limits only the backed load. HW-58 limits the entire input.
- Check USB inrush and available current before allowing a USB host to supply the board and external termination.
- The 1.137 V core divider has essentially no upper tolerance margin at 1.16 V. Fit the TPS61094 programming resistors specified by TI.
- On Luxus, bottom-layer SCSI traces cross In2 power boundaries. On the two-layer Basic they run over ground pours that the other layer's tracks break up. DB5 has 65.1 mm of branched copper on Basic and 73.5 mm on Luxus. The estimated 23 pF device load leaves 2 pF for copper and connectors under HW-17. Measure at J1.
- The Luxus SD clock has 25.8 mm of copper before R168. Move the resistor to the source.
- Resolve exposed-pad via filling with the assembler. Confirm drive connector polarity, mating clearance, screw clearance, battery holder polarity and Ethernet jack clearance on physical samples.

## Sample qualification

Start with current-limited supplies. Check each input alone, simultaneous inputs and removal in both orders. Check unpowered rail voltages with live TERMPWR and a charged cell. Test all termination jumper positions with ACSI asserted and firmware requesting termination. Measure USB attachment current and TERMPWR input and output under load and fault.

Measure cold start with an empty bank, repeated brownouts, SD write completion on power loss and regulator temperature. Test the drive output with a dummy load before attaching a drive. Scope REQ, ACK, data and parity at both cable ends. Verify low level at 48 mA, hysteresis, termination impedance and loading before Fast-20 qualification. Qualify 250 MHz separately from the RP2350 rated 150 MHz.

## Changes for the first samples

Luxus uses a [TPS2553](https://www.ti.com/lit/ds/symlink/tps2553.pdf) at U50 ahead of the USB bulk load. Equations 1 and 2 give about 353 mA nominal and 401 mA maximum with 75 kΩ ±1%. This fixed limit does not negotiate host current. Use a bench supply capable of at least 500 mA for USB tests and drive power for full load. Measure attachment current and startup before connecting to an ordinary host.

On Luxus the [TMUX1511](https://www.ti.com/lit/ds/symlink/tmux1511.pdf) at U52 disconnects the live voltage dividers when +3V3 is off. Its fourth channel blocks the expander's termination command when pin 25 is grounded. Pin 25 reaches that channel and the J3 interlock Q22 through the solder bridge JP3; cutting JP3 removes both blocks. Check startup and shutdown as well as steady state. Both core dividers now target 1.117 V.

- **Basic** — leave JP1 open. Only drive power sources TERMPWR at 1–2. At 2–3 only the fuse limits board draw from the bus, and the AMS1117-3.3 leaves +3V3 near 3 V at the 4.25 V TERMPWR minimum. USB has no current limiter; the host port limits it.
- **Luxus** — park JP1 at 2–3. U51 limits the entire optional input, including the loads that bypass U31. R211 uses the same 75 kΩ as U50, about 353 mA nominal and 401 mA maximum. Confirm that the board starts with an empty bank. Only drive power enables the TERMPWR source. R94 and R95 now use 22.1 kΩ and 4.75 kΩ.
- **Assembly** — specify filled and capped exposed-pad vias, sixteen on Luxus, and confirm the process on the fabrication order. Basic has nine plain, tented vias in the U1 pad. Fit only one of J10 and J11 on Luxus. Fit either M1 or the Ethernet population including J60.

## Routed copper

| Measurement | Basic | Luxus |
|---|---:|---:|
| Clock trace from U1 to R168 | n/a | 25.8 → 4.1 mm |
| Bottom-layer SCSI crossings of In2 zone outlines | n/a | 24 → 10 |
| Longest J1 to bus IC trace | 56.6 mm to U10.3 | 49.3 mm to U19.6 |
| Total DB5 trace including branches | 65.1 mm | 73.5 mm |

Lengths follow the shortest connected copper path from the connector pad center to each IC pad center, excluding vertical travel through vias. Crossings count strict intersections of B.Cu track centerlines with named In2 supply polygons on the 18 bus signals. This excludes via clearances and plane cutouts in the final fill. The count measures layout changes, not return impedance. A trial reroute shortened DB5 but lengthened the Luxus DB7 path to the transceiver to 54 mm. The sample layout retains the existing bus routes and changes the underlying supply areas. Total branched copper is relevant to capacitive loading and differs from the individual path length in HW-18.

The 25 pF budget remains unproven. Measure a populated board at J1 before qualifying bus speed. The electrical margins and mechanical checks above still apply.

## Verification limits

The board generators reproduced all approved positions. Independent pin checks against the design found no differences on 792 Basic and 1,598 Luxus pins. The filled boards have no open connections. The only error-level findings are the intended J10/J11 and J60/M1 footprint overlaps on Luxus.

KiCad still reports dangling track and via warnings, silkscreen warnings and differences in net naming, metadata and BOM flags. Use the generated assembly CSVs and check hand-fitted parts separately. Review the remaining copper stubs before release. The board files have only been checked in software.
