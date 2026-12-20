"""RP2350B with flash, PSRAM, USB, clock, core regulator and debug: parts and drawing.

Support circuit per the RP2350 minimal design and the Pico 2 W.
"""
import sch
from draw import Drawing
from parts import LED, TP, C, R, ref
from peripherals import TLV758
from sch import Part

GPIO = {
    0: 'DB0', 1: 'DB1', 2: 'DB2', 3: 'DB3', 4: 'DB4', 5: 'DB5', 6: 'DB6', 7: 'DB7', 8: 'DBP', 9: 'DB_DIR',
    10: 'IO', 11: 'CD', 12: 'MSG', 13: 'REQ', 14: 'ACK', 15: 'ATN',
    16: 'BSY_IN', 17: 'SEL_IN', 18: 'RST_IN', 19: 'BSY_OUT', 20: 'SEL_OUT', 21: 'RST_OUT',
    22: 'TGT_EN', 23: 'INI_EN', 24: 'ARB_EN',
    25: 'SD_CLK', 26: 'SD_CMD', 27: 'SD_D0', 28: 'SD_D1', 29: 'SD_D2', 30: 'SD_D3', 31: 'SD_CMD_DIR',
    32: 'UART_TX', 33: 'SD_DAT_DIR', 34: 'I2S_DATA', 35: 'I2S_BCLK', 36: 'I2S_LRCLK', 37: 'IRQ_N',
    38: 'I2C_SDA', 39: 'I2C_SCL',
    40: 'NET_MISO', 41: 'NET_CS', 42: 'NET_SCK', 43: 'NET_MOSI',  # SPI1: RX, CSn, SCK, TX
    44: 'EXP_RST_N', 45: 'PFAIL_N', 46: 'RESERVE_N', 47: 'PSRAM_CS',
}
INPUTS = {'BSY_IN', 'SEL_IN', 'RST_IN', 'IRQ_N', 'PFAIL_N', 'RESERVE_N', 'SD_CD_N', 'SD_WP', 'ACSI_ID_N', 'TPWR_SENSE'}
BIDIR = {'DB0', 'DB1', 'DB2', 'DB3', 'DB4', 'DB5', 'DB6', 'DB7', 'DBP', 'IO', 'CD', 'MSG', 'REQ', 'ACK', 'ATN',
         'SD_CMD', 'SD_D0', 'SD_D1', 'SD_D2', 'SD_D3', 'NET_MISO', 'I2C_SDA'}
QSPI = ('QSPI_SS', 'QSPI_SCLK', 'QSPI_SD0', 'QSPI_SD1', 'QSPI_SD2', 'QSPI_SD3')


def flag(net):
    return Part(ref('#FLG'), 'power:PWR_FLAG', 'PWR_FLAG', {1: net}, in_bom=False)


def front_button(value, net):
    """Pressed from the front edge of the board."""
    return Part(ref('SW'), 'Switch:SW_Push', value, {1: net, 2: 'GND'},
                'scsi-spork:SW_Push_1P1T-MP_NO_Horizontal_Alps_SKRTLAE010', 'C110293', 'SKRTLAE010')


def button(value, net):
    return Part(ref('SW'), 'Switch:SW_Push', value, {1: net, 2: 'GND'}, 'scsi-spork:SW_Push_1P1T_XKB_TS-1187A',
                'C318884', 'TS-1187A-B-A-B')


def build(pr, gpio=GPIO, basic=False):
    """basic: the low-cost board, with PSRAM and headers as footprints, without I/O expanders and ESD arrays."""
    s = pr.sheet('mcu', 'MCU', 'A3')
    d = Drawing(s)
    pr.boxed |= {'PSRAM_CS'}
    d.block('RP2350B with USB, flash and crystal (HW-1, HW-3, HW-40)', 7, 8, 100, 66)

    # --- MCU -------------------------------------------------------------------
    pins = {}
    for p in sch.libsym('MCU_RaspberryPi:RP2350B').pins:
        if p['name'].startswith('GPIO'):
            pins[p['number']] = gpio[int(p['name'][4:].split('/')[0])]
    pins.update({n: '+3V3' for n in ('IOVDD', 'VREG_VIN', 'ADC_AVDD', 'USB_OTP_VDD', 'QSPI_IOVDD')})
    pins.update({n: n for n in ('VREG_AVDD', 'XIN', 'XOUT', 'SWCLK', 'SWDIO', 'RUN', 'USB_DM', 'USB_DP',
                                'QSPI_SCLK', 'QSPI_SD0', 'QSPI_SD1', 'QSPI_SD2', 'QSPI_SD3')})
    pins.update({'DVDD': '+1V1', 'VREG_FB': 'GND', 'VREG_LX': None, 'VREG_PGND': 'GND', 'GND': 'GND', '~{QSPI_SS}': 'QSPI_SS'})
    u = d.add(Part('U1', 'MCU_RaspberryPi:RP2350B', 'RP2350B', pins,
                   'scsi-spork:QFN-80-1EP_10x10mm_P0.4mm_EP3.4x3.4mm', 'C42415655', 'RP2350B'))
    d.put(u, 78, 38, fields=(-9, 23.2))
    for p in u.sym.pins:
        if p['name'].startswith('GPIO') and u.nets[p['number']]:
            net = u.nets[p['number']]
            d.label(net, f"U1.{p['number']}", sch.pin_dir(p['angle'], 0),
                    'input' if net in INPUTS else 'bidirectional' if net in BIDIR else 'output')
    for pin in ('USB_OTP_VDD', 'ADC_AVDD', 'QSPI_IOVDD', '5', 'VREG_VIN'):
        d.wire(f'U1.{pin}', (None, 14.5))
    d.wire((73, 14.5), (79, 14.5))
    d.power('+3V3', (76, 14.5))
    d.power('GND', 'U1.VREG_FB', 'U')
    d.wire('U1.10', (None, 14.5))
    d.power('+1V1', (83, 14.5))
    d.label('VREG_AVDD', 'U1.VREG_AVDD', 'U')
    d.wire('U1.VREG_PGND', 'U1.81')
    d.gnd('U1.81')
    d.label('RUN', 'U1.RUN', 'L', 'input')

    # --- USB-C -------------------------------------------------------------------
    j = d.add(Part('J22', 'Connector:USB_C_Receptacle_USB2.0_16P', 'USB-C',
                   {'GND': 'GND', 'VBUS': 'USB_VBUS', 'CC1': 'USB_CC1', 'CC2': 'USB_CC2', 'D+': 'USB_C_DP',
                    'D-': 'USB_C_DM', 'SBU1': None, 'SBU2': None, 'SHIELD': 'GND'},
                   'scsi-spork:USB_C_Receptacle_HRO_TYPE-C-31-M-12', 'C2765186', 'TYPE-C 16PIN 2MD(073)'))
    d.put(j, 14, 28, fields='above')
    d.wire('J22.A4', (48, None))
    d.label('USB_VBUS', (48, 22), 'R', 'output')
    d.wire('J22.SHIELD', 'J22.A1')
    d.gnd('J22.A1')
    for pin, net, x in (('A5', 'USB_CC1', 28), ('B5', 'USB_CC2', 36)):
        r = d.add(R('5.1k', net, 'GND'))
        d.put(r, x, d.pin('J22.' + pin)[1], 90, fields='inline')
        d.wire('J22.' + pin, r.ref + '.1')
        d.label(net, (20.5, d.pin('J22.' + pin)[1]))
        d.power('GND', r.ref + '.2', 'R')
    d.wire('J22.A7', (22, None), (None, 28), 'J22.B7')
    d.wire('J22.A6', (22, None), (None, 30), 'J22.B6')
    if not basic:  # the Basic board has no ESD arrays (HWB-4)
        esd = d.add(Part(ref('U'), 'Power_Protection:SRV05-4', 'SRV05-4A',
                         {'IO1': 'USB_C_DM', 'IO2': 'USB_C_DP', 'IO3': 'USB_CC1', 'IO4': 'USB_CC2', 'VN': 'GND',
                          'VP': 'USB_VBUS'},
                         'Package_TO_SOT_SMD:SOT-23-6', 'C20615829', 'SRV05-4A', note='Next to the USB connector'))
        d.put(esd, 25, 55, fields=(3.6, 3.0))
        for pin, side in (('IO1', 'L'), ('IO2', 'L'), ('IO3', 'R'), ('IO4', 'R')):
            d.label(esd.nets[next(p['number'] for p in esd.sym.pins if p['name'] == pin)], f'{esd.ref}.{pin}', side)
        d.wire(esd.ref + '.VP', (21, None))
        d.label('USB_VBUS', (21, 50), 'L', 'input')
        d.gnd(esd.ref + '.VN')
    for a, b, x, y in (('USB_C_DM', 'USB_DM', 50, 28), ('USB_C_DP', 'USB_DP', 58, 29)):
        r = d.add(R('27', a, b, size='0603'))
        d.put(r, x, y, 90, fields='inline')
        d.wire((22, y), r.ref + '.1')
        d.label(a, (30, y))
        d.wire(r.ref + '.2', 'U1.' + b)
        d.label(b, (64, y))

    # --- flash ---------------------------------------------------------------------
    flash = d.add(Part(ref('U'), 'Memory_Flash:W25Q128JVS', 'W25Q128JVSIQ',
                       {'~{CS}': 'QSPI_SS', 'DO/IO_{1}': 'QSPI_SD1', '~{WP}/IO_{2}': 'QSPI_SD2', 'GND': 'GND',
                        'DI/IO_{0}': 'QSPI_SD0', 'CLK': 'QSPI_SCLK', '~{HOLD}/~{RESET}/IO_{3}': 'QSPI_SD3',
                        'VCC': '+3V3'},
                       'Package_SO:SOIC-8_5.3x5.3mm_P1.27mm', 'C97521', 'W25Q128JVSIQ'))
    d.put(flash, 30, 35, mirror=True, fields=(1.0, 4.6))
    d.wire(flash.ref + '.VCC', (27, None))
    d.power('+3V3', (27, 30), 'L')
    d.gnd(flash.ref + '.GND')
    for num, upin, net in zip(('1', '6', '5', '2', '3', '7'), ('75', '71', '72', '74', '73', '70'), QSPI):
        d.wire(f'{flash.ref}.{num}', f'U1.{upin}')
        d.label(net, (50, d.pin(f'U1.{upin}')[1]))

    # --- 12 MHz crystal ------------------------------------------------------------
    y = d.add(Part(ref('Y'), 'Device:Crystal_GND24', '12MHz', {'1': 'XIN', '3': 'XTAL_O', '2': 'GND', '4': 'GND'},
                   'Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm', 'C9002', 'X322512MSB4SI',
                   note='20 pF load'))
    d.put(y, 54, 42, 270, fields=(1.9, -0.4))
    rx, ci, co = d.add(R('1k', 'XOUT', 'XTAL_O'), C('33p', 'XIN'), C('33p', 'XTAL_O'))
    d.wire('U1.XIN', (42, None))
    d.wire((54, 40), y.ref + '.1')
    d.put(ci, 42, 41.5)
    d.gnd((42, 43))
    d.put(rx, 62, 44, 270, fields='inline')
    d.wire('U1.XOUT', rx.ref + '.1')
    d.wire(rx.ref + '.2', (48, None))
    d.wire((54, 44), y.ref + '.3')
    d.put(co, 48, 45.5)
    d.gnd((48, 47))
    d.power('GND', y.ref + '.2', 'L')
    d.label('XIN', (63, 40))
    d.label('XOUT', (64.5, 44))
    d.label('XTAL_O', (56, 44))

    # --- SWD (HW-64), pin order of the Raspberry Pi debug connector -----------------------------
    d.add(Part('J20', 'Connector_Generic:Conn_01x03', 'SWD', {1: 'SWCLK', 2: 'GND', 3: 'SWDIO'},
               'Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical', 'C2937625', 'PZ254V-11-03P', dnp=basic))
    d.put('J20', 48, 54, mirror=True, fields=(-1, -3.0))
    d.wire('U1.SWCLK', (56, None), (None, 53), 'J20.1')
    d.wire('U1.SWDIO', (58, None), (None, 55), 'J20.3')
    d.power('GND', 'J20.2', 'R')
    d.label('SWCLK', (61, 47))
    d.label('SWDIO', (61, 48))

    # --- core supply ---------------------------------------------------------------------
    # External DVDD with the on-chip regulator disabled (RP2350 datasheet 6.3.7, figure 24):
    # VREG_FB at ground, VREG_LX open, VREG_VIN and VREG_AVDD powered.
    d.block('Core supply, 1.117 V', 102, 8, 158, 28)
    reg = d.add(Part(ref('U'), TLV758, 'TLV75801PDBVR', {'IN': '+3V3', 'EN': '+3V3', 'OUT': '+1V1', 'FB': 'CORE_FB',
                                                           'GND': 'GND'},
                     'Package_TO_SOT_SMD:SOT-23-5', 'C2877852', 'TLV75801PDBVR', note='Core supply'))
    d.put(reg, 114, 15, fields='above')
    d.power('+3V3', (106, 14))
    d.wire((106, 14), reg.ref + '.IN')
    d.wire(reg.ref + '.EN', (109, None), (None, 14))
    ci = d.add(C('1u', '+3V3'))
    d.put(ci, 106, 15.5)
    d.gnd((106, 17), reg.ref + '.GND')
    d.wire(reg.ref + '.OUT', (154, 14))
    rt, rb, rp = d.add(R('10k', '+1V1', 'CORE_FB'), R('10k', 'CORE_FB', 'GND'), R('330k', 'CORE_FB', 'GND'))
    d.put(rt, 122, 15.5)
    d.put(rb, 122, 18.5)
    d.put(rp, 127, 18.5)
    d.gnd((122, 20), (127, 20))
    d.wire(reg.ref + '.FB', (119, None), (None, 17), (127, 17))
    d.label('CORE_FB', (123, 17))
    for x, v in ((133, '4.7u'), (138, '100n'), (143, '100n'), (148, '100n')):
        c = d.add(C(v, '+1V1', note='One 100 nF per DVDD pin' if v == '100n' else 'Bulk'))
        d.put(c, x, 15.5)
        d.gnd((x, 17))
    d.power('+1V1', (154, 14))
    cv = d.add(C('4.7u', '+3V3', note='VREG_VIN, next to pin 64'))
    d.put(cv, 106, 22.5)
    d.gnd((106, 24))
    d.power('+3V3', (106, 21))
    rv, ca = d.add(R('33', '+3V3', 'VREG_AVDD'), C('4.7u', 'VREG_AVDD'))
    d.put(rv, 112, 21.0, 90)
    d.wire((106, 21), rv.ref + '.1')
    d.wire(rv.ref + '.2', (126, 21))
    d.put(ca, 119, 22.5)
    d.gnd((119, 24))
    d.put(d.add(flag('VREG_AVDD')), 124, 21)
    d.label('VREG_AVDD', (126, 21))
    d.text('0.55 V x (1 + 10k / (10k || 330k)) = 1.117 V; DVDD range 1.05-1.16 V.', 121, 25.5)
    d.text('The regulator in U1 is off, so it needs no inductor.', 121, 26.7)

    # --- decoupling ------------------------------------------------------------------------
    d.block('3.3 V decoupling', 102, 30, 158, 42)
    xs = [106 + 4 * k for k in range(13)]
    d.wire((xs[0], 36), (xs[-1], 36))
    d.power('+3V3', (xs[0], 36))
    d.wire((xs[0], 39), (xs[-1], 39))
    d.gnd((xs[0], 39))
    for k, x in enumerate(xs):
        note = {0: 'Bulk', 11: 'Flash', 12: 'PSRAM'}.get(k, 'RP2350B supply pin')
        c = d.add(C('10u' if k == 0 else '100n', '+3V3', note=note))
        d.put(c, x, 37.5)
    d.text(f'{d.sheet.parts[-13].ref} bulk; last two at flash and PSRAM; the others one per supply pin of U1.', 110, 34)

    # --- PSRAM (HW-2) ------------------------------------------------------------------------
    d.block('PSRAM on QMI CS1 (HW-2)', 102, 44, 129, 62)
    ps = d.add(Part(ref('U'), 'Memory_RAM:APS6404L-3SQRx-SN', 'APS6404L-3SQR-SN',
                    {'~{CE}': 'PSRAM_CS', 'SO/SIO1': 'QSPI_SD1', 'SIO2': 'QSPI_SD2', 'VSS': 'GND',
                     'SI/SIO0': 'QSPI_SD0', 'SCLK': 'QSPI_SCLK', 'SIO3': 'QSPI_SD3', 'VDD': '+3V3'},
                    'Package_SO:SOIC-8_3.9x4.9mm_P1.27mm', 'C5333729', 'APS6404L-3SQR-SN', dnp=basic))
    d.put(ps, 122, 54, fields=(1.0, 4.6))
    d.power('+3V3', ps.ref + '.VDD')
    d.gnd(ps.ref + '.VSS')
    d.wire(ps.ref + '.1', (110, None))
    d.label('PSRAM_CS', (110, 51), 'L', 'input')
    pu = d.add(R('10k', '+3V3', 'PSRAM_CS'))
    d.put(pu, 112, 49.5)
    d.power('+3V3', (112, 48))
    for num, net in zip(('6', '5', '2', '3', '7'), QSPI[1:]):
        d.label(net, f'{ps.ref}.{num}', 'L')

    # --- LEDs (HW-60) -------------------------------------------------------------------------
    d.block('LEDs (HW-60)', 131, 44, 158, 62)
    for net, color, yy in (('LED_STATUS', 'yellow', 50), ('LED_ACT', 'red', 56)):
        r, led = d.add(R('1k', '+3V3', net + '_A'), LED(color, net + '_A', net + '_N'))
        d.power('+3V3', (134, yy))
        d.wire((134, yy), (135, yy))
        d.put(r, 136.5, yy, 90, fields='inline')
        d.put(led, 146, yy, 180)
        d.wire(r.ref + '.2', led.ref + '.A')
        d.label(net + '_A', (138.5, yy))
        d.label(net + '_N', led.ref + '.K', 'R', 'input')
    d.text('Low lights the LED.', 134, 60)

    # --- external activity LED (HW-60a) ---------------------------------------------------------
    # Fixed references: the parts of the later sheets keep their numbers.
    d.block('External activity LED (HW-60a)', 7, 86, 62, 100)
    inv, sw = d.add(Part('Q20', 'Transistor_FET:2N7002', '2N7002', {'G': 'LED_ACT_N', 'S': 'GND', 'D': 'XLED_G'},
                         'Package_TO_SOT_SMD:SOT-23', 'C8545', '2N7002'),
                    Part('Q21', 'Transistor_FET:2N7002', '2N7002', {'G': 'XLED_G', 'S': 'GND', 'D': 'XLED_K'},
                         'Package_TO_SOT_SMD:SOT-23', 'C8545', '2N7002'))
    pu, rs = d.add(R('10k', '+3V3', 'XLED_G', name='R200'), R('470', 'VSYS', 'XLED_A', name='R201'))
    hdr = d.add(Part('J23', 'Connector_Generic:Conn_01x02', 'ACT LED', {1: 'XLED_A', 2: 'XLED_K'},
                     'Connector_PinHeader_2.54mm:PinHeader_1x02_P2.54mm_Vertical', 'C492401', 'PZ254V-11-02P',
                     note='Pin 1 anode: the LED lead of a PC case for the drive activity'))
    d.label('LED_ACT_N', (12, 94), 'L', 'input')
    d.put(inv, 20, 94)
    d.wire((12, 94), inv.ref + '.G')
    d.gnd(inv.ref + '.S')
    d.put(pu, 21, 89.5)
    d.power('+3V3', pu.ref + '.1')
    d.wire(pu.ref + '.2', inv.ref + '.D', (25, None), (None, 94), (28, 94))
    d.label('XLED_G', (25, 92), local=True)
    d.put(sw, 30, 94)
    d.gnd(sw.ref + '.S')
    d.put(rs, 39, 90, 90, fields='inline')
    d.wire((35, 90), rs.ref + '.1')
    d.power('VSYS', (35, 90))
    d.put(hdr, 48, 90, fields=(-1, -3.4))
    d.wire(rs.ref + '.2', hdr.ref + '.1')
    d.label('XLED_A', (43, 90), local=True)
    d.wire(sw.ref + '.D', (44, None), (None, 91), hdr.ref + '.2')
    d.label('XLED_K', (37, 92), local=True)
    d.text('Lights together with the activity LED; 470 ohm from VSYS', 9, 98.2)
    d.text('give 4-7 mA for red to blue case LEDs.', 9, 99.4)

    # --- buttons (HW-61) ------------------------------------------------------------------------
    d.block('Boot and reset (HW-61)', 102, 64, 138, 84)
    pu, ser, sw = d.add(R('10k', '+3V3', 'QSPI_SS'), R('1k', 'QSPI_SS', 'BOOTSEL_SW'), button('BOOTSEL', 'BOOTSEL_SW'))
    d.label('QSPI_SS', (109, 71), 'L')
    d.put(pu, 111, 69.5)
    d.power('+3V3', (111, 68))
    d.put(ser, 117, 71, 90, fields='inline')
    d.wire((109, 71), ser.ref + '.1')
    d.put(sw, 129, 71)
    d.wire(ser.ref + '.2', sw.ref + '.1')
    d.label('BOOTSEL_SW', (119.5, 71))
    d.wire(sw.ref + '.2', (133, None))
    d.gnd((133, 71))
    pu, cr, sw = d.add(R('10k', '+3V3', 'RUN'), C('100n', 'RUN'), (button if basic else front_button)('RESET', 'RUN'))
    d.label('RUN', (109, 79), 'L', 'output')
    d.put(pu, 111, 77.5)
    d.power('+3V3', (111, 76))
    d.put(cr, 118, 80.5)
    d.gnd((118, 82))
    d.put(sw, 129, 79)
    d.wire((109, 79), sw.ref + '.1')
    d.wire(sw.ref + '.2', (133, None))
    d.gnd((133, 79))

    d.block('Console (HW-64)', 140, 64, 158, 84)
    d.add(Part('J21', 'Connector_Generic:Conn_01x03', 'UART', {1: 'UART_TX', 2: 'GND', 3: None},
               'Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical', 'C2937625', 'PZ254V-11-03P', dnp=basic))
    d.put('J21', 154, 72, fields=(-1, -3.6))
    d.label('UART_TX', 'J21.1', 'L', 'input')
    d.power('GND', 'J21.2', 'L')
    if basic:
        return

    # --- expander reset and power-fail inputs ------------------------------------------------------
    d.block('Expander reset and power-fail inputs (HW-62b, HW-54)', 7, 68, 100, 84)
    pd, tp = d.add(R('4.7k', 'EXP_RST_N', 'GND'), TP('EXP_RST_N'))
    d.label('EXP_RST_N', (18, 76), 'L', 'input')
    d.wire((18, 76), (24, 76))
    d.put(pd, 20, 77.5)
    d.gnd((20, 79))
    d.put(tp, 24, 76, fields='tp')
    for x, net in ((46, 'PFAIL_N'), (72, 'RESERVE_N')):
        pu, tp = d.add(R('10k', '+3V3', net), TP(net))
        d.put(pu, x, 74.5)
        d.power('+3V3', (x, 73))
        d.wire((x - 2, 76), (x + 4, 76))
        d.label(net, (x - 2, 76), 'L', 'output')
        d.put(tp, x + 4, 76, fields='tp')
    d.text('Low holds the expanders in reset', 9, 81.8)
    d.text('whenever the MCU is in reset.', 9, 83)
    d.text('Driven by the comparators on the hold-up sheet.', 36, 81.8)
