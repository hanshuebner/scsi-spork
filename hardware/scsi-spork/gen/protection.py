"""Input current limits and powered-off isolation shared by both assemblies."""
from holdup import TPS2553
from parts import C, R
from sch import Part, box_symbol

# TI TMUX1511, PW package, table 4-1. S and D tolerate 3.6 V with VDD absent.
MUX = box_symbol('TMUX1511PW',
                 left=[('2', 'S1', 'passive'), ('5', 'S2', 'passive'), ('9', 'S3', 'passive'),
                       ('12', 'S4', 'passive'), None, ('1', 'SEL1', 'input'), ('4', 'SEL2', 'input'),
                       ('10', 'SEL3', 'input'), ('13', 'SEL4', 'input')],
                 right=[('3', 'D1', 'passive'), ('6', 'D2', 'passive'), ('8', 'D3', 'passive'),
                        ('11', 'D4', 'passive')],
                 top=[('14', 'VDD', 'power_in')], bottom=[('7', 'GND', 'power_in')],
                 description='Quad normally open analog switch with powered-off protection')


def build(pr, basic=False):
    s = pr.sheet('protection', 'Input protection')
    # Place the limit ahead of the common rail and bulk capacitance. U31 still
    # controls charging and the backed load independently on the larger board.
    inputs = [('USB_FUSED', 'USB_5V')]
    if not basic:
        inputs.append(('TPWR_FUSED', 'TPWR_IN'))
    for i, (src, dst) in enumerate(inputs):
        limit = src + '_ILIM'
        s.add(Part(f'U{50+i}', TPS2553, 'TPS2553DBVR',
                   {'IN': src, 'EN': src, 'GND': 'GND', 'OUT': dst, 'ILIM': limit, '~{FAULT}': None},
                   'Package_TO_SOT_SMD:SOT-23-6', 'C55266', 'TPS2553DBVR'),
              R('82k' if dst == 'TPWR_IN' else '75k', limit, 'GND', name=f'R{210+i}'), C('1u/25V', src))
        s.row()
    channels = [('TPWR_RAW', 'TPWR_SENSE', '+3V3')] if basic else [
        ('ADC_TERMPWR', 'AIN_BUS', '+3V3'), ('ADC_TERMV', 'AIN_TERM', '+3V3'),
        ('ADC_HOLDUP', 'AIN_BANK', '+3V3'), ('TERM_EN_N', 'TERM_CMD_N', 'PIN25_TERM')]
    pins = {'VDD': '+3V3', 'GND': 'GND'}
    for k in range(1, 5):
        a, b, en = channels[k-1] if k <= len(channels) else ('GND', None, 'GND')
        pins.update({f'S{k}': a, f'D{k}': b, f'SEL{k}': en})
    s.add(Part('U52', MUX, 'TMUX1511', pins, 'Package_SO:TSSOP-14_4.4x5mm_P0.65mm',
               'C2866750', 'TMUX1511PWR'), C('100n', '+3V3'))
    if not basic:
        # Keep the bank reading defined on Lite with no cell or converter.
        s.add(R('1M', 'ADC_HOLDUP', 'GND', name='R212'))
        # Pin 25 reaches U52 and the interlock Q22 through JP3. Cutting JP3 leaves R213 holding both on,
        # so the firmware command and jumper J3 switch the terminators whatever pin 25 carries.
        s.add(Part('JP3', 'Jumper:SolderJumper_2_Bridged', 'PIN25 TERM', {1: 'PIN25_TERM', 2: 'SCSI_PIN25'},
                   'scsi-spork:SolderJumper-2_P1.1mm_Bridged_Pad0.8x1.0mm', in_bom=False,
                   note='Closed: grounded pin 25 keeps the terminators off; cut to remove the block'),
              R('10k', 'PIN25_TERM', '+3V3', name='R213'))
