#!/usr/bin/env python3
"""scsi-spork board schematic, rev A.

Run `./regen.sh` to regenerate the KiCad schematic in the parent directory.
Requirements: docs/hardware/new-board-requirements.md (HW-n).
The SCSI bus interface follows the v2 Desktop board (hardware/bluescsi-v2-desktop-50)
with the changes of docs/hardware/mixed-initiator-target.md; the MCU support
circuit follows the Raspberry Pi Pico 2 W and the RP2350 minimal design.
"""
import json
import os
import shutil
import sys

import audio
import ethernet
import footprints
import holdup
import layout_power
import mcu
import parts
import peripherals
import sch
import scsi
from parts import LED, C, R, ref
from sch import Part, box_symbol

parts._counters['U'] = 1  # U1 is the RP2350B
sch.POWER_NETS.update({'GND': 'gnd', '+3V3': 'up', '+1V1': 'up', 'VSYS': 'up', '+2V85': 'up', 'TERMPWR': 'up', '+3V3A': 'up', 'VBK': 'up',
                        'AUD_3V3': 'up'})

# ---------------------------------------------------------------------------
# Project-library symbols

PI, PO, IN, OD, PAS = 'power_in', 'power_out', 'input', 'open_collector', 'passive'

_g = [None]
TPS2121 = box_symbol('TPS2121RUX', left=[('7', 'IN1', PI)] + _g * 2 + [('6', 'PR1', IN)] + _g * 5 + [('5', 'OV1', IN)] +
                     _g * 8 + [('2', 'IN2', PI)] + _g * 2 + [('4', 'OV2', IN), None, ('3', 'CP2', IN)],
                     right=[('1', 'OUT', PAS), ('8', 'OUT', PAS)] + _g * 5 + [('9', 'ST', OD), None, ('11', 'SS', PAS)] +
                     _g * 2 + [('10', 'ILIM', PAS)],
                     bottom=[None, None, ('12', 'GND', PI)], description='2-input power mux with priority and overvoltage protection')
SY6280 = box_symbol('SY6280AAC', left=[('5', 'IN', PI), ('4', 'EN', IN)], right=[('1', 'OUT', PO), ('3', 'ISET', PAS)],
                    bottom=[None, None, ('2', 'GND', PI)], description='Current-limited power distribution switch')

def flag(net):
    return Part(ref('#FLG'), 'power:PWR_FLAG', 'PWR_FLAG', {1: net}, in_bom=False)


pr = sch.Project('scsi-spork', 'A', '2026-12-15', 'scsi-spork project, CERN-OHL-S v2',
                 comments=['Bus interface after BlueSCSI v2 Desktop, Tech by Androda',
                           'MCU circuit after the Raspberry Pi Pico 2 W and the RP2350 minimal design (Raspberry Pi Ltd).',
                           'Requirements: docs/hardware/new-board-requirements.md. Notes: hardware/scsi-spork/README.md.'])

# ===========================================================================
# Sheet 1: power input, OR-ing, regulators, TERMPWR
# ===========================================================================
s = pr.sheet('power', 'Power', 'A3')

# HW-50/51: drive power (Molex or Berg connector, one fitted), USB-C VBUS, bus TERMPWR.
s.add(Part('J10', 'Connector_Generic:Conn_01x04', 'Drive power (Molex)', {1: None, 2: 'GND', 3: 'GND', 4: 'DRV_5V_IN'},
           'scsi-spork:TE_641737-1_1x04_P5.08mm_Horizontal', 'C589534', '641737-1',
           note='Fitted by default, alternative to J11: 5.25" style; pin 1 (+12 V) unused',
           extra={'Populate': 'J10 or J11'}))
s.add(Part('J11', 'Connector_Generic:Conn_01x04', 'Drive power (Berg)', {1: 'DRV_5V_IN', 2: 'GND', 3: 'GND', 4: None},
           'scsi-spork:BergFloppy_RightAngle', 'C590635', '171826-4',
           note='Alternative to J10: 3.5" floppy style; pin 4 (+12 V) unused', dnp=True,
           extra={'Populate': 'J10 or J11'}))
s.add(Part(ref('F'), 'Device:Polyfuse', '2A', {1: 'DRV_5V_IN', 2: 'DRV_5V'}, 'Fuse:Fuse_1812_4532Metric', 'C18198340',
           '1812L200/16GR'))
s.add(Part(ref('D'), 'Diode:SMAJ5.0A', 'SMAJ5.0A', {1: 'DRV_5V', 2: 'GND'}, 'Diode_SMD:D_SMA', 'C19077523',
           'SMAJ5.0A'))
s.add(C('10u/25V', 'DRV_5V'), flag('DRV_5V'))
s.add(Part(ref('F'), 'Device:Polyfuse', '1.1A', {1: 'USB_VBUS', 2: 'USB_5V'}, 'Fuse:Fuse_1206_3216Metric', 'C143975',
           'SMD1206P110TFT'))
s.add(Part(ref('D'), 'Diode:SMAJ5.0A', 'SMAJ5.0A', {1: 'USB_5V', 2: 'GND'}, 'Diode_SMD:D_SMA', 'C19077523',
           'SMAJ5.0A'))
s.add(C('10u/25V', 'USB_5V'), flag('USB_5V'))
s.row()

# TPS2121: IN1 (drive power) has priority above 4.56 V; both inputs switch off at 5.62 V (5.3-5.9 V over tolerance),
# below the 6 V absolute maximum of the parts on VSYS.
s.add(Part(ref('U'), TPS2121, 'TPS2121RUXR',
           {'IN1': 'DRV_5V', 'IN2': 'USB_5V', 'PR1': 'PMUX_PR1', 'OV1': 'PMUX_OV1', 'OV2': 'PMUX_OV2', 'CP2': 'GND',
            '1': 'VSYS_IN', '8': 'VSYS_IN', 'ST': 'PWR_SRC', 'ILIM': 'PMUX_ILIM', 'SS': 'PMUX_SS', 'GND': 'GND'},
           'Package_DFN_QFN:Texas_VQFN-HR-12_2x2.5mm_P0.5mm', 'C485916', 'TPS2121RUXR',
           note='Drive power over USB; current limit 2-3 A'))
s.add(R('33k', 'DRV_5V', 'PMUX_PR1'), R('10k', 'PMUX_PR1', 'GND'))
s.add(R('43k', 'DRV_5V', 'PMUX_OV1'), R('10k', 'PMUX_OV1', 'GND'))
s.add(R('43k', 'USB_5V', 'PMUX_OV2'), R('10k', 'PMUX_OV2', 'GND'))
s.add(R('44.2k', 'PMUX_ILIM', 'GND'), C('10n', 'PMUX_SS'), R('10k', '+3V3', 'PWR_SRC'))
s.row()

# Bus TERMPWR as a power input (HW-50), through an ideal diode. JP1 is a header, open by default:
# SCSI-2 5.4.3 limits what a device draws from TERMPWR.
s.add(Part('JP1', 'Jumper:Jumper_2_Open', 'TERMPWR in', {'A': 'TERMPWR', 'B': 'TPWR_J'},
           'Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical', 'C492401', 'PZ254V-11-02P',
           note='Open by default; fit a 2.54 mm jumper to power the board from bus TERMPWR'))
s.add(Part(ref('F'), 'Device:Polyfuse', '1.1A', {1: 'TPWR_J', 2: 'TPWR_IN'}, 'Fuse:Fuse_1206_3216Metric', 'C143975',
           'SMD1206P110TFT'))
s.add(Part(ref('D'), 'Diode:SMAJ5.0A', 'SMAJ5.0A', {1: 'TPWR_IN', 2: 'GND'}, 'Diode_SMD:D_SMA', 'C19077523',
           'SMAJ5.0A'))
s.add(Part(ref('U'), 'Power_Management:LM66100DCK', 'LM66100DCKR',
           {'VIN': 'TPWR_IN', 'VOUT': 'VSYS_IN', '~{CE}': 'VSYS_IN', 'ST': 'TPWR_ACT', 'GND': 'GND', 'NC': None},
           'Package_TO_SOT_SMD:SOT-363_SC-70-6', 'C2869734', 'LM66100DCKR', note='Ideal diode, CE to VOUT; ST high while the board draws from TERMPWR'))
s.add(R('10k', '+3V3', 'TPWR_ACT'))
s.add(C('1u/25V', 'TPWR_IN'), flag('TPWR_IN'))
# VSYS current sense for INA3221 channel 3.
s.add(R('0.02', 'VSYS_IN', 'VSYS', size='1206', note='VSYS current shunt, INA3221 channel 3'))
s.add(C('22u', 'VSYS'), C('22u', 'VSYS'), flag('VSYS'))
s.row()

# HW-21: TERMPWR to the bus: switch (1.21 A limit), Schottky, polyfuse.
s.add(Part(ref('U'), SY6280, 'SY6280AAC', {'IN': 'VSYS', 'EN': 'TPWR_ON', 'OUT': 'TPWR_SW', 'ISET': 'TPWR_ISET', 'GND': 'GND'},
           'Package_TO_SOT_SMD:SOT-23-5', 'C55136', 'SY6280AAC', note='TERMPWR source switch'))
s.add(R('5.6k', 'TPWR_ISET', 'GND', note='I_lim = 6800 / R = 1.21 A'), R('100k', 'TPWR_ON', 'GND'), C('1u', 'TPWR_SW'))
s.add(Part(ref('D'), 'Device:D_Schottky', 'SS34', {'A': 'TPWR_SW', 'K': 'TPWR_D'}, 'Diode_SMD:D_SMA', 'C2836396',
           'SS34-MS'))
s.add(Part(ref('F'), 'Device:Polyfuse', '1.1A', {1: 'TPWR_D', 2: 'TERMPWR'}, 'Fuse:Fuse_1206_3216Metric', 'C143975',
           'SMD1206P110TFT'))
s.add(C('10u/25V', 'TERMPWR', note='SCSI-2 5.4.3: at least 2.2 uF'), flag('TERMPWR'))
# HW-60: TERMPWR LED, lit whenever TERMPWR is present on the bus.
s.add(R('4.7k', 'TERMPWR', 'LED_TPWR_A'), LED('red', 'LED_TPWR_A'))
# HW-22: ADC on TERMPWR and on the terminator supply.
s.add(R('20k', 'TERMPWR', 'ADC_TERMPWR'), R('10k', 'ADC_TERMPWR', 'GND'), C('100n', 'ADC_TERMPWR'))
s.add(R('10k', '+2V85', 'ADC_TERMV'), R('20k', 'ADC_TERMV', 'GND'), C('100n', 'ADC_TERMV'))
s.row()

# 3.3 V buck, 2 A, from the hold-up output VBK: the backed rail of HW-55.
s.add(Part(ref('U'), 'Regulator_Switching:TLV62569DBV', 'TLV62569DBVR',
           {'VIN': 'VBK', 'EN': 'VBK', 'SW': 'BUCK_SW', 'FB': 'BUCK_FB', 'GND': 'GND'},
           'Package_TO_SOT_SMD:SOT-23-5', 'C141836', 'TLV62569DBVR'))
s.add(C('10u/25V', 'VBK'))
s.add(Part(ref('L'), 'Device:L', '2.2u', {1: 'BUCK_SW', 2: '+3V3'}, 'Inductor_SMD:L_Changjiang_FNR4030S', 'C167869',
           'FNR4030S2R2MT'))
s.add(R('100k', '+3V3', 'BUCK_FB'), R('22k', 'BUCK_FB', 'GND', note='Vout = 0.6 V x (1 + 100k/22k) = 3.33 V'),
      C('22p', '+3V3', 'BUCK_FB'))
s.add(C('22u', '+3V3'), C('22u', '+3V3'), flag('+3V3'))
s.add(R('1k', '+3V3', 'LED_PWR_A'), LED('green', 'LED_PWR_A'))
s.row()

# 2.85 V for the bus logic and the terminators (HW-20), as on v2.
s.add(Part(ref('U'), 'Regulator_Linear:AMS1117-2.85', 'AMS1117-2.85', {'VI': 'VSYS', 'VO': '+2V85', 'GND': 'GND'},
           'Package_TO_SOT_SMD:SOT-223-3_TabPin2', 'C14791', 'AMS1117-2.85', note='Terminator and bus logic supply'))
s.add(C('22u', 'VSYS'), C('22u', '+2V85'), C('22u', '+2V85'), C('100n', '+2V85'))
s.add(flag('GND'))

# HW-57: drive power and USB presence for the expander inputs, 5 V x 20k / 30k = 3.3 V.
s.add(R('10k', 'DRV_5V', 'DRV_PRESENT'), R('20k', 'DRV_PRESENT', 'GND'))
s.add(R('10k', 'USB_5V', 'USB_PRESENT'), R('20k', 'USB_PRESENT', 'GND'))
# HW-58: the TERMPWR source works only while drive power or USB is present.
s.add(Part(ref('D'), 'Diode:BAT54C', 'BAT54C', {1: 'USB_PRESENT', 2: 'DRV_PRESENT', 3: 'MAIN_PRESENT'},
           'Package_TO_SOT_SMD:SOT-23', 'C181200', 'BAT54C'))
s.add(R('100k', 'MAIN_PRESENT', 'GND'))
s.add(Part(ref('U'), '74xGxx:74LVC1G08', '74LVC1G08', {1: 'TPWR_EN', 2: 'MAIN_PRESENT', 3: 'GND', 4: 'TPWR_ON', 5: '+3V3'},
           'Package_TO_SOT_SMD:SOT-23-5', 'C19829591', '74LVC1G08GV'))
s.add(C('100n', '+3V3'))
# HW-67: I2C ADC.
s.add(Part(ref('U'), 'Analog_ADC:ADS1015IDGS', 'ADS1015IDGSR',
           {'AIN0': 'ADC_TERMPWR', 'AIN1': 'ADC_TERMV', 'AIN2': 'ADC_HOLDUP', 'AIN3': 'GND', 'VDD': '+3V3', 'GND': 'GND',
            'ADDR': 'GND', 'SCL': 'I2C_SCL', 'SDA': 'I2C_SDA', 'ALERT/RDY': None},
           'Package_SO:MSOP-10_3x3mm_P0.5mm', 'C193969', 'ADS1015IDGSR', note='I2C address 0x48'))
s.add(C('100n', '+3V3'))
# The source status outputs are brought out for bring-up.
s.add(parts.TP('PWR_SRC'), parts.TP('TPWR_ACT'))

layout_power.layout(s)

# ===========================================================================
# Sheet 2: RP2350B, flash, PSRAM, USB, clocks, debug (mcu.py)
# ===========================================================================
mcu.build(pr)

# ===========================================================================
# Sheets 3-5: SCSI bus interface (scsi.py)
# ===========================================================================
scsi.build(pr)

# ===========================================================================
# Sheets 6-10: hold-up (holdup.py), microSD, I/O, DUT power (peripherals.py), Ethernet (ethernet.py),
# audio (audio.py)
# ===========================================================================
holdup.build(pr)
peripherals.build(pr)
ethernet.build(pr)
audio.build(pr)


def write_project(outdir):
    """Write the schematic, the project symbol and footprint tables and the project file."""
    pr.write(outdir)
    with open(os.path.join(outdir, 'sym-lib-table'), 'w') as f:
        f.write('(sym_lib_table\n  (version 7)\n  (lib (name "scsi-spork")(type "KiCad")'
                '(uri "${KIPRJMOD}/scsi-spork.kicad_sym")(options "")(descr "scsi-spork project symbols"))\n)\n')
    with open(os.path.join(outdir, 'fp-lib-table'), 'w') as f:
        f.write('(fp_lib_table\n  (version 7)\n  (lib (name "scsi-spork")(type "KiCad")'
                '(uri "${KIPRJMOD}/scsi-spork.pretty")(options "")(descr "scsi-spork project footprints"))\n)\n')
    pretty = os.path.join(outdir, 'scsi-spork.pretty')
    os.makedirs(pretty, exist_ok=True)
    here = os.path.dirname(os.path.abspath(__file__))
    v2 = os.path.join(here, '..', '..', 'bluescsi-v2-desktop-50', 'Library.pretty', 'BergFloppy_RightAngle.kicad_mod')
    shutil.copy(v2, pretty)
    footprints.write(pretty)
    pro = os.path.join(outdir, 'scsi-spork.kicad_pro')
    project = {'meta': {'filename': 'scsi-spork.kicad_pro', 'version': 3}, 'sheets': [], 'text_variables': {}}
    if os.path.exists(pro):
        with open(pro) as f:
            project = json.load(f)
    # The data sheet names the wires between J1 and J2 with plain labels that join the global nets.
    project.setdefault('erc', {}).setdefault('rule_severities', {})['same_local_global_label'] = 'ignore'
    with open(pro, 'w') as f:
        json.dump(project, f, indent=2)
        f.write('\n')


if __name__ == '__main__':
    write_project(sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
