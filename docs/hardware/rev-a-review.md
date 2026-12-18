# Rev A sample review

Reviewed both routed boards at 5c12571. These are baseline observations.

- Both boards sense live TERMPWR with an ADC whose supply can be off. Luxus also senses a charged cell through 1 kΩ.
- On Luxus the expander can sink TERM_OE even when Q22 is off. U31 limits only the backed load. HW-58 limits the entire input.
- Check USB inrush and available current before allowing a USB host to supply the board and external termination.
- The 1.137 V core divider has essentially no upper tolerance margin at 1.16 V. Fit the TPS61094 programming resistors specified by TI.
- Bottom-layer SCSI traces cross In2 power boundaries. DB5 has 59.3 mm of branched copper on Basic and 73.5 mm on Luxus. The estimated 23 pF device load leaves 2 pF for copper and connectors under HW-17. Measure at J1.
- The Luxus SD clock has 25.8 mm of copper before R168. Move the resistor to the source.
- Resolve exposed-pad via filling with the assembler. Confirm drive connector polarity, mating clearance, screw clearance, battery holder polarity and Ethernet jack clearance on physical samples.

## Sample qualification

Start with current-limited supplies. Check each input alone, simultaneous inputs and removal in both orders. Check unpowered rail voltages with live TERMPWR and a charged cell. Test all termination jumper positions with ACSI asserted and firmware requesting termination. Measure USB attachment current and TERMPWR input and output under load and fault.

Measure cold start with an empty bank, repeated brownouts, SD write completion on power loss and regulator temperature. Test the drive output with a dummy load before attaching a drive. Scope REQ, ACK, data and parity at both cable ends. Verify low level at 48 mA, hysteresis, termination impedance and loading before Fast-20 qualification. Qualify 250 MHz separately from the RP2350 rated 150 MHz.
