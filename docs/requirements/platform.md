# Platform (BRD-, PLT-, USB-)

Supported boards and builds, board detection, pin maps, clocks, SD card,
logging, status LED, buttons, USB and its generated drive, firmware
update, flash layout, watchdog, audio outputs and the use of cores, PIO
and DMA. Hardware
prerequisites for mixed initiator/target operation are in
`docs/hardware/mixed-initiator-target.md`; core allocation in
`docs/research/core-allocation.md`.

## 1. Supported boards and builds

- BRD-1: The first supported board is the BlueSCSI v2 Desktop 50-pin board
  (October 2023 design, `hardware/bluescsi-v2-desktop-50/`) with a Pico,
  Pico W, Pico 2 or Pico 2 W module. The scsi-spork board
  (`docs/hardware/new-board-requirements.md`) follows. Other BlueSCSI v2
  variants and the BlueSCSI Ultra boards are later additions.
- BRD-1a: On the BlueSCSI v2 Desktop board the firmware shall offer the bus reset
  sensing modes described in `docs/hardware/mixed-initiator-target.md`
  ("Bus reset sensing on the v2 2023 board").
- BRD-2: One firmware image per MCU family (RP2040, RP2350) shall detect the
  module (Pico or Pico W variant) and board at startup and refuse to drive the
  bus on an unknown board.
- BRD-3: Each feature shall declare the board capabilities it needs
  (arbitration, ATN output, RST output, passive receivers, PSRAM, WiFi). A
  feature the board cannot support shall be reported in the log and the web
  interface and shall stay disabled. On the RP2040 the RAM disk, WiFi and
  the USB network link share one RAM region and one of them runs (WEB-25,
  BCF-48); the log, the console and the web interface name the one that
  runs and why the others are off.

- **PLT-001a** Firmware version: a build made from a commit tagged
  `v<version>` (the crate version, e.g. `v0.2.0`) with no uncommitted
  changes is a release and names itself `<version>`. Every other build is
  a development build and names itself `dev-<commit>`, the commit's first
  10 hex digits, with `-dirty` appended when the work tree had
  uncommitted changes to tracked files. The first log line, the status
  (`firmware.version`, WEB-80), board exports and written configuration
  headers carry this name; the web page shows a development build as
  "development build <commit>", adding "with uncommitted changes" for a
  dirty one.
- **PLT-001** The firmware shall support the following builds. The
  firmware name prefix is the leading part of the update image file name
  (PLT-FW).

| Build | MCU / module | Board | Features | Name prefix | Platform name / USB PID string / revision |
|---|---|---|---|---|---|
| Pico | RP2040, Pico | v2 | base | `scsi-spork_Pico` | `scsi-spork` / `Pico1` / `1.0` |
| Pico_DaynaPORT | RP2040, Pico W (also runs on Pico) | v2 | Wi-Fi | `scsi-spork_Pico_DaynaPORT` | same |
| Pico_Audio_SPDIF | RP2040, Pico W | v2 | Wi-Fi, S/PDIF audio | `scsi-spork_Pico_Audio_SPDIF` | same |
| Pico_2 | RP2350A, Pico 2 | v2 | base | `scsi-spork_Pico_2` | `scsi-spork` / `Pico2` / `1.0` |
| Pico_2_DaynaPORT | RP2350A, Pico 2 W | v2 | Wi-Fi | `scsi-spork_Pico_2_DaynaPORT` | same |
| Pico_2_Audio_SPDIF | RP2350A, Pico 2 W | v2 | Wi-Fi, S/PDIF | `scsi-spork_Pico_2_Audio_SPDIF` | same |
| Ultra | RP2350B, 16 MB flash | Ultra | I2S audio, optional RM2 Wi-Fi module | `scsi-spork_Ultra` | `scsi-spork Ultra` / `Narrow` / `2.3B` |
| Ultra_Wide | RP2350B, 16 MB flash | Ultra Wide (incl. SCA) | 16-bit bus, I2S audio, no Wi-Fi | `scsi-spork_Ultra_Wide` | `scsi-spork Ultra` / `Wide` / `2.3W` |

- **PLT-002** All builds shall support target mode, initiator mode,
  USB serial console, USB mass storage, the ROM drive, firmware update from
  SD, and reclocking.
- **PLT-003** At boot the firmware shall log:
  - `Platform: <name> (<pid>[/W])`, with `/W` when a wireless Pico module
    is detected;
  - `FW Version: <version> <build date> <build time>`;
  - `Flash chip size: <n> kB`, from the flash JEDEC ID;
  - after initialization, `Clock set to: <MHz>MHz` and
    `Initialization complete!`.
  - `Start: <cause>`, from the watchdog's reason register: `restart by
    the firmware` (its own restarts trigger the watchdog), `watchdog
    timeout` (a restart that did not come within its 5 s or a hang), or
    `power-on, reset or debugger`; an unexplained restart in a test then
    shows which it was.

## 2. Board and revision detection

- **PLT-010** Wireless module detection (v2): the firmware shall read
  GPIO29 as an analog input (ADC channel 3) once at boot.
  - A raw 12-bit value below 200 means a wireless module (Pico W or
    Pico 2 W), because the CYW43 clock line holds the pin low. On a
    non-wireless Pico the pin carries VSYS/3.
  - The pin's previous function shall be restored afterwards.
  - This detection shall run in every build, including builds without
    Wi-Fi support.
- **PLT-011** v2 revision detection:
  - At boot the firmware shall configure GPIO16 and GPIO17 as inputs with
    internal pulls off, then read them.
  - A low GPIO16 is read again with its internal pull-up on: one that
    stays low is held by a closed image switch (DSK-120) and counts as
    high.
  - Both high means external I2C pull-ups are present: revision 2023_09a
    or later. These boards get I2C buses, initiator mode and the current
    pin map.
  - Otherwise the board is pre-09a and shall use the pre-09a pin map
    (PLT-021). On it the firmware shall:
    - log `I2C not supported on this rev of hardware` (debug);
    - turn initiator mode off;
    - read buttons from the option switch lines;
    - send the log to UART0 TX on GPIO16, except on S/PDIF builds
      (PLT-075a).
  - S/PDIF builds on 2023_09a and later log
    `SPDIF Mode Enabled - I2C Disabled`. Other builds log `I2C Supported`.
- **PLT-012** Ultra and Ultra Wide have no earlier revision. They always
  support initiator mode.
- **PLT-013** RM2 Wi-Fi module (Ultra):
  - The firmware shall set up the CYW43 driver on the RM2 pins (PLT-022).
  - At 155.25 MHz it shall probe the module, logging `RM2 found` or
    `RM2 not found, upclocking`.
  - Wi-Fi is available only when the probe succeeds.
  - Informative: a fitted module pulls GPIO43 high through 4.7 kΩ. This
    may be used as a presence test.
- **PLT-014** SCA model detection: CFG-122.

## 3. Pin maps

Signals are active low on the SCSI bus. Unless stated, a GPIO reads 0 when
the corresponding bus signal is asserted, and writing 0 asserts an output.

### 3.1 v2 boards (Pico, Pico W, Pico 2, Pico 2 W)

- **PLT-020** Pin map, revision 2023_09a and later:

| GPIO | Target mode | Initiator mode | Other use |
|---|---|---|---|
| 0–7 | DB0–DB7 | DB0–DB7 | — |
| 8 | DBP | DBP | — |
| 9 | DATA_DIR: high = the board drives the data bus through the transceiver | same | — |
| 10 | SD CLK | | SPI SCK |
| 11 | SD CMD | | SPI MOSI |
| 12 | SD D0 | | SPI MISO |
| 13 | SD D1 | | |
| 14 | SD D2 | | |
| 15 | SD D3 | | SPI CS |
| 16 | I2C0 SDA (front panel, PNL) | same | S/PDIF builds: eject button 1 input, active low. `DisableI2C`: button 2. Image switch (DSK-120) |
| 17 | I2C0 SCL | same | S/PDIF builds: S/PDIF output. `DisableI2C`: button 1 |
| 18 | SEL input; C/D output | C/D input | — |
| 19 | REQ output | REQ input | — |
| 20 | BSY input; MSG output | BSY input | — |
| 21 | RST input | SEL output | — |
| 22 | I/O output; RST output (shared) | I/O input | — |
| 23 | not used. Pico: regulator mode pin. W module: CYW43 power | | |
| 24 | USB VBUS sense input (non-W). W module: CYW43 data | | |
| 25 | status LED (non-W). W module: CYW43 chip select | | |
| 26 | ACK input | ACK output | — |
| 27 | BSY output | BSY output | — |
| 28 | ATN input | MSG input | — |
| 29 | non-W: VSYS/3 analog (W detection). W: CYW43 clock | nominal ATN output, not connected | — |

- **PLT-021** Pre-09a boards differ from PLT-020 as follows:

| GPIO | Pre-09a use |
|---|---|
| 16 | UART0 TX log at 115200 baud, or S/PDIF output on S/PDIF builds |
| 17 | REQ output |
| 19 | SEL output |
| 21 | RST input only |
| 26 | ACK input; also option switch / button 2 (SW2) |
| 28 | ATN input; also option switch / button 1 (SW1) |

  Pre-09a boards have no I2C and no initiator mode.
- **PLT-022** On wireless modules, the status LED is CYW43 GPIO 0 and USB
  VBUS is CYW43 GPIO 2.
- **PLT-023** Pull and drive settings at boot:
  - Data bus GPIOs: internal pull-ups, inputs, fast slew.
  - REQ output: pull-up, so a switch between the state machine and
    software control cannot glitch.
  - ACK, ATN and RST inputs: pull-ups.
  - SD pins: internal pull-ups.
  - DATA_DIR, RST output and BSY output: configured first, as outputs at
    the inactive level, before any other SCSI pin. The board has external
    pull-ups on these. The inactive level of DATA_DIR is the receive
    direction (low on boards where high means the board drives the bus), so
    the transceiver never drives the bus while the data GPIOs are still
    inputs. DATA_DIR shall be set to drive only immediately before the
    firmware drives data onto the bus.

### 3.2 Ultra (RP2350B, narrow)

- **PLT-025** Pin map:

| GPIO | Function |
|---|---|
| 0–7 | DB0–DB7 |
| 8 | DBP |
| 9 | DATA_DIR (high = board drives) |
| 10 | SD DAT_DIR (level-shifter direction for D0–D3) |
| 11 | SD CMD_DIR (level-shifter direction for CMD) |
| 12 | SD CLK |
| 13 | SD CMD |
| 14–17 | SD D0–D3 |
| 18 | I2C1 SDA (I/O expander 0x20) |
| 19 | I2C1 SCL |
| 20 | RST input |
| 21 | I/O output (target) / I/O input (initiator) |
| 22 | REQ output (target) / REQ input (initiator) |
| 23 | SEL input & C/D output (target) / C/D input (initiator) |
| 24 | SEL output |
| 25 | BSY input & MSG output (target) / MSG input (initiator) |
| 26 | ACK input (target) / ACK output (initiator) |
| 27 | BSY output |
| 28 | ATN input (target) / ATN output (initiator) |
| 29 | RST output; high asserts RST (inverted) |
| 30 | status LED |
| 31 | UART0 TX (debug) |
| 32–35 | front panel SPI0: 32 RX, 33 CS, 34 SCK, 35 TX (PNL-020) |
| 37 | I2S BCLK |
| 38 | I2S WS (S/PDIF builds: spare button input) |
| 39 | I2S DOUT (S/PDIF builds: S/PDIF output) |
| 40 | RM2 WL_ON |
| 41 | RM2 data in/out and host wake |
| 42 | RM2 CS |
| 43 | RM2 CLK; RM2 presence (pulled up by the module) |

- **PLT-026** On Ultra, the SD interface pins shall have no internal pulls.
  The board has external ones.

### 3.3 Ultra Wide (RP2350B, 16-bit)

- **PLT-030** Pin map:

| GPIO | Function |
|---|---|
| 0–15 | DB0–DB15 |
| 16 | DBP (low byte) |
| 17 | DBP1 (high byte) |
| 18 | DATA_DIR (active high) |
| 19 | SD DAT_DIR |
| 20 | SD CMD_DIR |
| 21 | SD CLK |
| 22 | SD CMD |
| 23–26 | SD D0–D3 |
| 27 | REQ output (target) / REQ input (initiator) |
| 28 | ACK input (target) / ACK output (initiator) |
| 29 | RST input |
| 30 | I/O output (target) / I/O input (initiator) |
| 31 | SEL input & C/D output (target) / C/D input (initiator) |
| 32 | SEL output |
| 33 | BSY input & MSG output (target) / MSG input (initiator) |
| 34 | BSY output |
| 35 | ATN input (target) / ATN output (initiator) |
| 36 | RST output (inverted) |
| 37 | I2S BCLK |
| 38 | I2S WS |
| 39 | I2S DOUT |
| 40 | status LED; also defined as the debug UART pin |
| 41, 44, 46, 47 | front panel SPI1: 41 CS, 44 RX, 46 SCK, 47 TX (open question OQ-PLT-3) |
| 42 | I2C1 SDA (I/O expander 0x20, SCA expander 0x22/0x21) |
| 43 | I2C1 SCL |
| 44 | reserved for a future eject button (also listed as panel SPI RX; open question OQ-PLT-3) |

- **PLT-031** Ultra Wide shall calculate SCSI parity in software: odd
  parity per byte, DBP for DB0–7 and DBP1 for DB8–15.
  - An 8-bit transfer uses only DB0–7 and DBP.
  - In a 16-bit transfer the low byte goes on DB0–7 and comes first in
    memory.

## 4. Clocks and speed grades (PLT-CLK)

- **PLT-040** The firmware shall start at the build's base clock and apply
  the speed grade of the board configuration (`[system] speed-grade`,
  BCF-21) right after reading it at start-up, before the PHY, the SD card,
  USB and WiFi start, which take the clock they find; it logs the clocks
  before and after. Rationale: the board configuration lives in the flash
  and is read before the card, so nothing has to be set up again.
- **PLT-040a** A `SpeedGrade` in the card's configuration file
  (`bluescsi.ini`, `spork.toml`) that differs from the board's grade shall
  be named in the log with the hint to set `[system] speed-grade` on the
  board; it does not reclock.
- **PLT-040b** On the RP2350 a grade above 156 MHz runs the SCSI state
  machines at half the system clock, and the bus is no longer offered
  Fast-20 (72 ns): measured on 2026-12-18 with the AHA-2940UW, 175, 200
  and 250 MHz agreed 108 ns, and 128 KiB transfers ran at 7.6 instead of
  12.0 MB/s. Such a grade applies with a log line that says so. On the
  RP2040, 250 MHz was faster than the 200 MHz base clock in every figure
  of the smoke suite (period 100 ns at every clock).

| Build | Base clock at boot |
|---|---|
| RP2040, all builds | 200 MHz |
| Pico 2, Pico 2 W (non-audio) | 150 MHz |
| Pico 2 S/PDIF | 203.2 MHz |
| Ultra, Ultra Wide | 155.25 MHz |

- **PLT-041** `SpeedGrade` names are case-insensitive. An unknown name
  logs that it doesn't match any speed grade and uses `Default`. Every
  clock profile the firmware supports shall be selectable by a name. Grades
  map to system clocks as follows ("–" means no reclock). Every clock
  shall be reachable within the PLL limits of the chip's datasheet (reference
  at least 5 MHz, VCO 750–1600 MHz on the RP2040); the 203.2 MHz and
  155.25 MHz entries need a 4 MHz reference and are open (OQ-PLT-14): those
  grades, and `Custom`, keep the base clock with a log line.

| Grade | RP2040 | RP2350 (Pico 2 builds) | Ultra / Ultra Wide |
|---|---|---|---|
| `Default` | – | – | – |
| `TurboMax`, `A` | 250 MHz | 250 MHz | 251.2 MHz |
| `B` | 150 MHz | 200.4 MHz | 200.4 MHz |
| `C` | 133 MHz | 175 MHz | 175 MHz |
| `AudioSPDIF` | 203.2 MHz | 203.2 MHz | 203.2 MHz |
| `AudioI2S` | 203.2 MHz | 203.2 MHz | 155.25 MHz |
| `WifiRM2` | 150 MHz | 150 MHz | 150 MHz |
| `Base203` | 203.2 MHz | 203.2 MHz | 203.2 MHz |
| `Base155` | 155.25 MHz | 155.25 MHz | 155.25 MHz |
| `Custom` | from `bluescsi_timings.ini` (CFG-140) | same | same |

- **PLT-042** On Ultra with a detected RM2 module, the firmware shall
  override any `SpeedGrade`, including `Default`, with `WifiRM2` (150 MHz).
  It logs `RM2 detected: overriding SpeedGrade "<x>" with "WifiRM2" - the
  RM2 does not respond at higher clocks`. Informative: the RM2's PIO-SPI
  link scales with the system clock and stops responding by 251 MHz.
- **PLT-043** The core voltage regulator shall be raised before a reclock
  and lowered after it: on the RP2040 1.15 V at 200 MHz and 1.20 V above;
  on the RP2350 1.20 V above 150 MHz (the voltages the clocks were
  measured at, 2026-12-18).
- **PLT-044** During a reclock, the system and peripheral clocks shall run
  from the reference clock while the system PLL changes; the reclock of
  PLT-040 happens before USB and the UART start.
- **PLT-045** PLL settings for the predefined clocks, as reference
  divider / VCO / post-divider 1 / post-divider 2:

| Clock | Settings |
|---|---|
| 125 MHz | 1 / 1500 MHz / 6 / 2 |
| 133 MHz | 1 / 1596 / 6 / 2 |
| 150 MHz | 1 / 1500 / 5 / 2 |
| 155.25 MHz | 3 / 1242 / 4 / 2 |
| 175 MHz | 2 / 1050 / 6 / 1 |
| 200.4 MHz | 2 / 1002 / 5 / 1 |
| 203.2 MHz | 3 / 1016 / 5 / 1 |
| 250 MHz | 1 / 1500 / 6 / 1 |
| 251.2 MHz | 3 / 1256 / 5 / 1 |

- **PLT-046** Audio compatibility:
  - I2S output shall use an integer divider from the system clock to the
    44.1 kHz frame rate. Clocks within 0.02 % count as audio-compatible:
    155.25, 175, 200.4, 203.2 and 251.2 MHz. 125, 133, 150 and 250 MHz
    don't.
  - When reclocking to a clock that isn't audio-compatible, the firmware
    shall log that audio playback may be too fast or slow.
- **PLT-047** On RP2350, the flash interface shall be set to quad-I/O
  XIP read mode with clock divider 3: 50 MHz flash clock at 150 MHz, 83 MHz
  at 250 MHz. The flash device maximum is 133 MHz.
- **PLT-048** Informative: SCSI bus timing figures the PHY must achieve
  (TGT- has the details):
  - Data setup before REQ assertion: at least 55 ns (deskew plus cable
    skew) in asynchronous transfers.
  - Synchronous minimums per mode:

| Mode | Assertion / negation | Data hold |
|---|---|---|
| Fast-20 | 15 ns | 11.5 ns |
| Fast-10 | 30 ns | 25 ns |
| Fast-5 | 80 ns | 25 ns |

  - At each clock, the device shall not offer a synchronous period shorter
    than it can sustain on DATA OUT. A PIO receive path of about 15 clock
    cycles per byte on RP2040 and 13 on RP2350 narrow gives ~16.7 MB/s
    (60 ns period) on RP2040 and ~19 MB/s (52 ns) on RP2350 at about
    250 MHz.
  - Base sync period limits per clock: Fast-20 12 (48 ns), or 14 (56 ns)
    at 155.25 MHz; Fast-10 25 (100 ns); Fast-5 50 (200 ns) at every clock,
    including TurboMax (TGT-38).

## 5. SD card (PLT-SD)

- **PLT-050** Interface:
  - v2 boards: SD in 4-bit SDIO mode on GPIO10–15, using a PIO state
    machine pair.
  - Ultra boards: SDIO through a level-shifting buffer with direction
    pins, with firmware-controlled card power and signalling voltage
    (CFG-120).
  - The SPI pin assignment of PLT-020 is a hardware fact and may be used
    as a fallback.
  - SDIO shall be used for normal operation, the crash handler and the
    bootloader.
  - On v2 boards CLK runs freely from a PWM slice, so a block's data
    must reach the PIO FIFO without a gap: the sending state machine's
    FIFO is joined to eight words, the SD card's DMA channels have high
    priority, and the DMA goes first in the bus fabric, so other DMA (the
    WiFi chip's) and the cores' accesses do not let the FIFO run dry. A
    written block that ran dry fails its CRC at the card; a read block
    that overran fails the CRC check of the firmware (PLT-059).
  - On v2 boards the state machines sample CMD and DAT at a fixed point
    of the CLK period: setting the clock restarts their clock dividers at
    a fixed count of the PWM slice, so at 400 kHz a bit is sampled 250 to
    350 ns after CLK's falling edge, past the card's output delay (up to
    50 ns in identification mode, SD Physical Layer Specification, bus
    timing of default speed).
- **PLT-051** Card initialization:
  - Begin at 400 kHz or less.
  - Try the identification (CMD0, CMD8, then ACMD41 with its CMD55
    prefix) up to 8 times. Each attempt starts after at least 1 ms of
    clock with CMD high, at least the 74 clocks of the power-up sequence
    of the SD Physical Layer Specification, so a card whose supply rises
    with the board's (powered from TERMPWR) gets them again before each
    attempt. An attempt ends at the first missing or wrong answer.
    ACMD41 is repeated 10 ms apart for 1 s; a card still busy after that
    is not tried again. Use HCS = 1, and on Ultra request S18R (1.8 V).
  - Every command starts at least 8 clocks after the end of the command
    or response before it (N_CC, N_RC).
  - Read the CID and CSD, get the RCA, select the card, set 4-bit bus
    width and read the SD Status register.
  - Then switch to the full data clock.
  - On Ultra, a failed attempt shall be retried once after switching back
    to 3.3 V and power-cycling the card.
- **PLT-052** Ultra SD autoconfiguration:
  - Before mounting, the firmware shall try each mode in turn, with a
    power-cycle between modes. A mode is accepted when the card
    initializes and three multi-sector reads succeed (8 sectors each, at
    sectors 0, 0x100 and 0x10000).
  - Modes tried: 3.3 V default speed; 3.3 V high speed; 3.3 V UHS
    waveform; 1.8 V; 1.8 V high speed; 1.8 V UHS; 1.8 V high speed with
    power limit D; 1.8 V UHS with power limit D.
  - The firmware shall log the result bitmask as `SD Config Result: <n>`,
    plus a list of working modes when debug is on.
  - It then picks a mode, preferring higher entries in this list:
    1. 1.8 V UHS + power mode D, only if the system clock is above
       240 MHz;
    2. 1.8 V UHS, only if the system clock is above 240 MHz;
    3. 1.8 V high speed + power mode D;
    4. 1.8 V high speed;
    5. 1.8 V;
    6. 3.3 V high speed;
    7. otherwise 3.3 V standard.
  - It logs the chosen mode, e.g. `SDIO 1.8v High Speed, Mode D`.
  - The speed switch uses CMD6 with access mode SDR25 or SDR50/104 and a
    power-limit field.
  - The voltage switch uses CMD11, then sets expander bit 1 low and checks
    that CMD and DAT0 return to the right state. On failure it logs
    `1.8v transition FAIL` and goes back to 3.3 V.
- **PLT-053** SD card power cycle (Ultra):
  1. Drive all SDIO lines low.
  2. Set expander bit 0 to 0 and bit 1 to 1 (3.3 V).
  3. Wait 50 ms.
  4. Set bit 0 to 1.
  5. Wait 30 ms.
  6. Hand the SDIO lines back to the PIO.
- **PLT-054** SD clock rates:
  - The SD data clock shall not exceed 25 MHz unless the card has been
    switched to High Speed (SDR25, up to 50 MHz) with CMD6, or to a UHS-I
    mode (SD Physical Layer Specification, bus speed modes). On v2 boards
    the firmware shall switch a card that supports High Speed to it before
    raising the clock above 25 MHz, and otherwise keep the clock at or
    below 25 MHz.
  - On v2 boards the firmware shall run the SD clock at no more than
    25 MHz in High Speed as well (OQ-PLT-25): at 33.3 MHz (200 MHz / 6)
    on the RP2040, some cards stopped answering CMD18 and CMD12 in
    multi-block reads and refused written blocks; at 25 MHz they read
    and write without errors.
  - Informative: on v2 a data clock of the system clock divided by 5 gives
    40.6 MHz at 203.2 MHz (about 20 MB/s) and 31 MHz at 155.25 MHz. On
    Ultra the default and high-speed waveforms divide by 5 and the UHS
    waveform by 3; UHS is only selected above 240 MHz, where it gives about
    84 MHz.
- **PLT-055** Mounting:
  1. Try the first partition (MBR/GPT) with FAT12/16/32 or exFAT.
  2. If that fails, try the whole card as a FAT volume with no partition
     table.
  3. If the card answers but has no usable file system, treat it as
     present. Log `SD card without filesystem!`. The card is then presented
     whole when SD card passthrough is on (BCF-47) and not presented
     otherwise.
- **PLT-056** After a successful mount the firmware shall log:
  - `=== SD Card Info ===`;
  - file system type and volume size in MB;
  - card name, manufacturer ID with a manufacturer name where known,
    OEM ID;
  - date and serial number (debug only);
  - if the SD Status speed class is below 10, a warning recommending Class
    10 or better.

  Manufacturer IDs to name: 0x01 Panasonic, 0x02 Kioxia/Toshiba,
  0x03 SanDisk, 0x09 ATP, 0x1B Samsung, 0x1D ADATA, 0x27 Phison,
  0x28 Lexar, 0x30 SanDisk, 0x31 Silicon Power, 0x33 Toshiba,
  0x41 Kingston, 0x6F STMicroelectronics, 0x74 Transcend, 0x76 Patriot,
  0x82 Sony, 0x9C Angelbird, 0xAD Lexar/Raspberry Pi.
- **PLT-057** No card at boot:
  - Before waiting for a card, the firmware shall decide between target
    mode, initiator mode and MSC initiator mode from the hardware switches
    (CFG-121); without a card the ini file is not available. MSC initiator
    mode then starts without a card (INI-086).
  - At start-up, while the card answers but its initialization fails,
    the firmware tries it again at once, until 2 s after reset; a card
    that gives no answer is taken as absent after one initialization
    (PLT-051). The card, the board and the host may power up together
    from TERMPWR, and the host scans the bus seconds later.
  - The first answer of the start-up that fails its checks is logged once
    with the command index, the 48 response bits in hex and the time from
    reset: `SD card: CMD<n> answered <bytes> at <t> ms`.
  - The firmware shall log `No SD card detected, please check SD card slot
    to make sure it is in correctly`. In initiator mode it logs `... imaging
    to SD card not possible` instead.
  - Then it logs the SD error code and data.
  - If a ROM drive is programmed or the board configuration has a RAM
    disk (BCF-40), it shall configure SCSI with those devices alone and
    continue (`Enabled ROM drive without SD card`, `Enabled RAM disk
    without SD card`), retrying the mount as on hot-plug (PLT-058).
  - Otherwise it shall repeat blink code 5 and retry the mount until a card
    appears, feeding the watchdog. It then logs `SD card init succeeded
    after retry`.
- **PLT-057a** Start-up order: the firmware brings up the card, loads its
  settings and images and serves the targets before it starts the
  network (WiFi or the USB network link), which comes up on its own while
  the targets are served. It then logs `<n> targets ready at <t> ms`, `t`
  counted from reset.
- **PLT-057b** Load phase: the firmware reads the card's configuration,
  runs discovery and opens the images only in its start-up, before it
  serves the bus. Whatever would load them again while serving restarts
  the board instead, logging `Restarting to load <what>`: a card
  inserted (PLT-058), a configuration applied or a board configuration
  saved or imported with apply (WEB-132, WEB-131), a rename or deletion
  that can change the devices (WEB-169, WEB-171: one that changed the
  configuration's references, or whose path names a card configuration
  file or has a part the image naming rules of CFG-070 to CFG-101
  recognize, such as an image name or a device folder; in initiator
  mode neither restarts, INI-008), a card
  conversion's plan or run (SCF-81, SCF-85), and the end of programming
  the ROM drive (PLT-122). The transfer agreements outlive the restart (TGT-42a); a
  host sees its targets go away for the restart and come back.
  - The restart comes between bus loop steps, with the bus free and the
    selection answer of PLT-161b off; a selection answered meanwhile
    ends in bus free, and the host tries it again after the restart.
    Rationale: a restart in the middle of a connection cuts it, which
    the host logs as an unexpected bus free.
  - On the RP2040 the load phase runs on the RAM region of BCF-48 as
    its stack, before the region goes to its use, so the main stack only
    holds the paths of serving the bus (PLT-154). Rationale: loading takes
    45 to 48 KiB of stack and serving at most 35 KiB; with the load out
    of the main stack, about 20 KiB of the RP2040's RAM serve other uses.
- **PLT-058** Hot-plug:
  - While the bus is free, the firmware shall check card presence every
    second (OQ-WEB-9). On SDIO it reads the card status; a failure must
    repeat twice in a row.
  - On removal it shall log `SD card removed, trying to reinit`, close all
    images, and retry the mount every 5 s, showing blink code 5. Exception:
    with a ROM drive or RAM disk active, it keeps serving them without
    blinking.
  - When the card is back, it logs `SD card reinit succeeded`, prints the
    card info, and restarts to load configuration and images (PLT-057b).
  - In MSC initiator mode, hot-plug handling is off.
- **PLT-059** SD read/write errors shall be logged with the sector, the
  sector count and an error code. Error handling toward the SCSI host is
  specified in DSK-. After a failed write the firmware ends it (CMD12),
  waits while the card is busy and asks its status (CMD13) until the
  card is ready for data, and starts the next write from reset state
  machines and empty FIFOs. A write whose block the card's CRC status
  token refuses is repeated once and logged; a second refusal is the
  write's error. Blocks go to the card from RAM: the clock runs on, so
  a pause of the feed lengthens the block, and a block of zeros then
  still passes the card's CRC check while its answer is misread.
- **PLT-060** Writes to the SD card should be issued in 32–64 KiB units,
  8 KiB for the last part, to keep SCSI and SD transfers overlapped.
- **PLT-060a** A multi-block read (CMD18) that ends at the card's last
  sector shall not fail on OUT_OF_RANGE (card status bit 31) in the
  response to its STOP_TRANSMISSION (CMD12): a card that read on past its
  last sector before CMD12 arrived reports it there, depending on timing,
  while the data read is complete. Any other error bit, and OUT_OF_RANGE
  for a read that ends before the last sector, still fails the read.
  Measured: the whole-card disk of the SD card passthrough (CFG-110)
  answered reads of its last 4 KiB now and then with MEDIUM ERROR.

## 6. Logging (PLT-LOG)

- **PLT-070** The firmware shall keep log messages in a RAM ring buffer:

| Build | Buffer size |
|---|---|
| Ultra | 64 KiB |
| Ultra Wide | 32 KiB |
| others | 16 KiB |

  Every line shall end in CRLF.
- **PLT-071** With debug off, normal lines are written as-is. With debug
  on, normal lines are prefixed `[<ms>ms] ` and debug lines `[<ms>ms] DBG `.
  `<ms>` is milliseconds since boot. With `[log] time-of-day = true`
  (BCF-21) every line, normal and debug, is prefixed
  `[<ms>ms <local time>] ` while the time of day is valid (PLT-190):
  `2026-12-09 14:35:12.345` in the time zone of PLT-197, followed by
  `~` while the time is only estimated (PLT-191b); without a valid time
  the prefix is `[<ms>ms] `. The milliseconds stay so that lines from
  before the time was set still line up. Numbers shall be formatted as follows:
  - signed integers: decimal;
  - unsigned 8- and 32-bit values: `0x`-prefixed upper-case hex with 2 or
    8 digits;
  - byte arrays: hex bytes separated by spaces, cut after 33 bytes with
    `... (total <n>)`.
- **PLT-072** Log file `log.txt` in the SD root:
  - Older logs are kept as `lastlog.txt` (the newest), `lastlog2.txt`,
    and so on up to `lastlog<n>.txt`, n = `[log] keep` (BCF-21,
    default 3).
  - A rotation removes `lastlog<n>.txt`, renames each `lastlog<i>.txt`
    to `lastlog<i+1>.txt` from the highest down, renames `log.txt` to
    `lastlog.txt` and starts a new `log.txt`. A missing file in the
    chain is skipped. Files numbered above n (after `keep` was lowered)
    stay until removed by hand.
  - The log rotates on the first open after power-up or reset, and when
    the next text would take `log.txt` past `[log] file-size` (BCF-21,
    default 16 MiB). Each file ends at a line end: it takes the whole
    lines that fit below the size, and a line it already began is
    finished in it, so a file passes the size by at most the rest of one
    line. After a rotation by size the log gets the line `Log continued
    from lastlog.txt, firmware <version>`, behind the lines that were
    waiting at the rotation.
  - Reopens after SD reinsertion shall append; a file already at its
    size rotates before the next text.
  - Rationale: with debug logging on, a busy bus fills about 1 MB of
    log per 5 minutes (measured by a user on 0.1.1: 4.06 MB to 4.48 MB in
    21 minutes); unlimited, the file grows until the card is full or
    FAT32's 4 GiB limit, and a download of it takes long.
  - The log shall not be written in RAW mode (CFG-111) or when no card is
    present.
- **PLT-073** Writing the log to `log.txt` in target mode:
  - Pending log lines shall be written while the bus is free, in the
    steps of PLT-073a. Writing starts once lines have been pending for
    1 s, once they fill a quarter of the ring buffer (PLT-070), or once
    no command has arrived for 2 s, with debug on and off alike, and
    goes on step by step until the file holds every line. Rationale: with
    debug on, back-to-back 4 KiB reads fill the 16 KiB ring in about a
    second, and waiting that second lost the oldest lines on the rig.
  - The size in the directory entry shall be updated when the file
    needs another cluster, after 2 s without a command, and 5 s after
    the first text past the recorded size was written. Rationale: a VAX
    polls its tape every second, so the 2 s never came and a card
    reader saw only the text up to the last whole cluster.
  - At start-up, before the targets answer, and before a board
    configuration reset restarts the board, all pending lines shall be
    written at once.
  - In initiator mode it shall flush at most once per second.
- **PLT-073b** A download of `log.txt` through the web interface
  (WEB-171) shall hold every line written to the card so far, also
  those past the size its directory entry records. Rationale: a host
  that polls a drive every 2 s (Linux with a CD-ROM attached) keeps the
  2 s without a command of PLT-073 from coming, and a download stopped
  at the recorded size, without the latest lines.
- **PLT-073a** Logging shall add no time to any phase of a command. One
  step of writing the log either writes one 512-byte sector of log text,
  records the file size in the directory entry, links the next
  cluster to the file (its FAT or allocation bitmap sectors and the
  directory entry), or performs one file operation of a rotation
  (PLT-072: record the size, remove a file, rename a file, or start the
  new `log.txt`). After each step the firmware looks for a selection
  and answers it before the next step, so a selection response waits for
  at most one step.
- **PLT-074** Debug can be turned on by:
  - `Debug = Yes`;
  - the DEBUG switch on Ultra;
  - the USB console `d` command, which toggles it.

  With `DebugLogMask` other than all ones, debug lines produced while a
  target is selected shall be suppressed unless that target's bit is set.
- **PLT-075** Every log line shall also go to the USB CDC serial port when
  a terminal is connected (PLT-USB), and to UART0 when it is in use
  (PLT-011).
  - USB output shall be sent in packets of up to 64 bytes, without
    blocking.
  - If the USB reader falls more than the buffer size behind, output shall
    skip ahead to the next line break about 512 bytes past the oldest
    retained byte.
- **PLT-075a** The UART log shall run at 115200 baud, 8N1, on every board
  that has a UART log pin, and shall keep that rate across reclocking
  (the UART divider is recomputed for each system clock).
- **PLT-076** Bootloader log hand-over:
  - The bootloader shall copy the last up to 2 KiB of its log into a RAM
    region that survives a software reset, marked with a magic value.
  - The main firmware shall replay that log at start between the lines
    `=== Bootloader Log ===` and `=== End Bootloader Log ===`, then clear
    the magic.
- **PLT-077** Supply voltage monitoring:
  - The firmware shall measure the 3.3 V rail continuously using the ADC
    temperature-sensor channel (channel 4 on RP2040, 8 on RP2350B) as a
    0.7 V reference: VDD = 0.7 V × 4096 / reading.
  - It shall log the first reading as `INFO: Pico Voltage: <v>V.`.
  - Each time a new minimum below 2.8 V is seen (at least 50 mV below the
    previous one), it shall log, after a 1 s delay, `WARNING: Detected
    supply voltage drop to <mV>mV. Verify power supply is adequate.`.
  - Monitoring shall pause while S/PDIF audio is playing. ADC reads glitch
    the S/PDIF DMA.

## 7. Status LED (PLT-LED)

- **PLT-080** LED location:

| Board | LED |
|---|---|
| v2, non-wireless module | GPIO25 |
| v2, wireless module | CYW43 GPIO 0 |
| Ultra | GPIO30 |
| Ultra Wide | GPIO40 |
| Ultra Wide SCA with `SCAModelLEDEnable` | SCA expander bit 4, active low |

  The status LED is the module's own LED on the v2 board. The v2
  Desktop board's LEDs are hardware: the power LED on +5 V, and the
  activity LED and the external activity LED header (J5), both lit by
  the BSY output through an inverter of the 74HC14 (U8), so they light
  whenever the board drives BSY.
- **PLT-081** On wireless modules, core 1 drives the status LED
  through the CYW43 driver, and core 0, which runs the bus, only
  records the LED's state; the bus never waits for the LED. Core 1
  changes the LED while its WiFi link waits (for the next join attempt,
  a scan request or the link's checks), at most once every 20 ms: a
  selection shorter than that lights the LED for 20 ms. While core 1
  joins a network or scans, the LED keeps its state; while the chip is
  off (WEB-39), the LED is dark.
- **PLT-082** The LED shall be on from the selection response until
  bus free (TGT-).
- **PLT-083** Blink code n shall be: 250 ms off, n pulses of 250 ms on
  and 250 ms off, then 1250 ms off, 500 × n + 1500 ms in all. A blink
  code or eject pattern shall override normal LED activity until it
  finishes; one that starts while another runs replaces it.

| Code | Meaning |
|---|---|
| 1 | Initialization finished OK; also initiator mode ready |
| 2 | Board configuration reset to defaults (BCF-70) |
| 3 | No images found on the card (CFG-110; card presented whole or not presented) |
| 4 | Reserved (direct/raw hardware-switch mode, unused) |
| 5 | No SD card, repeated while waiting |
| EjectBlinkTimes pulses of EjectBlinkPeriod/2 on and off | A device was ejected |

- **PLT-083a** When the blink codes show:
  - code 1 at the end of each load of a card's configuration and
    images (start-up, card insertion, reload), code 3 in its place when
    the load found no images (CFG-110);
  - code 2 before the restart of BCF-71, played to its end;
  - code 5 from the moment no card answers (PLT-057, PLT-058), started
    again each time it ends, until a card is mounted; not while a ROM
    drive or a RAM disk is served;
  - the eject pattern with the `EjectBlinkTimes` and
    `EjectBlinkPeriod` of the ejected device's ID (DSK-80, CDR-61).
- **PLT-083b** Polarity and off:
  - The effective `InvertStatusLED` and `DisableStatusLED` (BCF-31)
    take effect at each load of the card's configuration (start-up,
    card insertion, reload; without a card the board's values apply).
  - Normal: the LED is lit while selected and during a pattern's
    pulses, dark otherwise.
  - Inverted: the output is inverted, so the LED is lit while idle and
    dark while selected and during a pattern's pulses.
  - Off (`DisableStatusLED`, which wins over `InvertStatusLED`): the
    LED stays dark and shows no pattern. GPIO25 is an input; on a
    wireless module CYW43 GPIO 0 is low.
- **PLT-084** Crash indication: PLT-WDG.
- **PLT-085** Other LED patterns are specified where they occur: image
  creation (CFG-101), kiosk restore (CFG-105), firmware flashing
  (PLT-FW), USB mass storage (PLT-USB) and initiator progress (INI-060).

## 8. Buttons and eject (PLT-BTN)

- **PLT-090** Button inputs, all active low with pull-ups:

| Board / build | Button inputs |
|---|---|
| Pre-09a v2 | button 1 = GPIO28 (SW1), button 2 = GPIO26 (SW2) |
| 2023_09a+ v2 with `DisableI2C` | button 1 = GPIO17, button 2 = GPIO16 |
| v2 S/PDIF builds on 2023_09a+ | button 1 = GPIO16 |
| Ultra, Ultra Wide | no physical buttons; the front panel takes their place |

  On the BlueSCSI v2 Desktop board with bus reset sensing on GPIO17
  (BRD-1a), GPIO17 is the RST input: button 1 is unavailable and button 2
  stays on GPIO16.
- **PLT-090a** On pre-09a boards, where buttons share the ATN and ACK input
  pins, button inputs shall be sampled only while the bus is free (BSY and
  SEL negated) and the board is not selected. ATN and ACK are negated
  during bus free, so bus activity cannot look like a button press.
- **PLT-090b** On 2023_09a and later v2 boards, GPIO16/17 belong to the I2C
  bus unless `DisableI2C` is set; without `DisableI2C` (and on non-S/PDIF
  builds) the board has no physical eject buttons, and the front panel
  (PNL-, `front-panel.md`) is the eject control.
- **PLT-091** Button states shall be debounced for 50 ms. A press of
  button b shall eject every removable device (optical, removable, MO,
  floppy, ZIP, tape) whose `EjectButton` mask contains b. A short press
  (released within 2 s) acts on release and leaves a medium in whose
  removal a host prevents; a long press acts after 2 s held and ejects
  it too (DSK-84, DSK-73a, quirk QRK-501).
  - Optical devices toggle the tray (CDR-).
  - Others toggle ejected/loaded and move to the next image (DSK-).
  - With no matching device, the firmware shall log `Eject button <b>
    pressed, but no drives with EjectButton=<b> setting found!`.
- **PLT-092** Automatic assignment: on boards with physical buttons where
  no device has `EjectButton` set, the firmware shall assign button 1 to
  the lowest-ID removable device and button 2 to the next. It logs
  `ID: <n>, Eject button: #<b>`.
- **PLT-093** After discovery, the firmware shall log which IDs have eject
  buttons. If removable devices exist with no button, it shall log a hint
  pointing to the `EjectButton` setting.

## 9. USB (PLT-USB)

- **PLT-100** The USB device shall be a full-speed composite device:
  - VID 0x1209, PID 0xA711 (OQ-PLT-13), bcdDevice 0x0100, USB 2.0, device
    class Miscellaneous with IAD.
  - Interface numbers per chip: USB-1.
  - CDC ACM, interface string `scsi-spork console`; notification EP 0x81,
    data EP 0x02 OUT / 0x82 IN, 64-byte packets.
  - MSC bulk-only, string `scsi-spork drive`; EP 0x03 OUT / 0x83 IN,
    64 bytes: the generated drive (USB-1 to USB-51), or the card's LUNs
    in card-reader mode (PLT-103).
  - The CDC-NCM network interface of WEB-20 (RP2350 boards; RP2040
    boards while the USB network link holds the region, WEB-25):
    interface string `scsi-spork network`.
  - Manufacturer and product strings `scsi-spork`; the serial string is
    the chip's 64-bit unique ID as 16 upper-case hex digits.
  - Bus-powered, 100 mA.
- **PLT-101** USB shall be serviced from the start of boot. On RP2040 a
  1 ms periodic interrupt at the lowest priority does this, so enumeration
  completes during long initialization steps.
- **PLT-102** USB serial console: a character received over CDC shall act
  as follows. Case-insensitive; LF is ignored.

| Key | Action |
|---|---|
| `h` | Print the command list |
| `d` | Toggle debug logging |
| `r` | Arm a normal reboot; `y` confirms; a pending board configuration change is saved first (BCF-7a), the watchdog restarts the board after 5 s if that does not finish |
| `m` | Arm a reboot into USB mass storage; `y` confirms |
| `b` | Arm a reboot into the ROM USB (UF2) bootloader; `y` confirms; a pending board configuration change is saved first (BCF-7a) |
| `c` | Convert `bluescsi.ini` to `spork.toml` (SCF-4) |
| `i` | Print the network status and URLs (WEB-43) |
| `:` | Start a line command for the board configuration (BCF-80 to BCF-83) |
| any other | Clear an armed reboot, logging `Cleared reboot setting` |

  The reboot into mass storage shall, when `y` confirms, write 0x005EEDED
  to watchdog scratch register 0, wait 200 ms while still serving USB, then
  do a system reset request, which keeps the scratch register. Pressing `m`
  alone shall not write the magic. Informative: a watchdog reset
  can power-cycle some boards (Ultra Wide) and lose the scratch value.
- **PLT-102a** A console session runs from DTR set until DTR drops. When
  the host does not take console output for 1 s (a program closed the port
  while the board was sending), the session ends; the next one starts when
  DTR is set again or a character arrives. The board's log is kept for the
  next session.
- **PLT-103** Entering USB mass-storage (card reader) mode:
  - Card-reader mode shall be entered at most once per power-up, during
    the first boot initialization, when at least one of these holds.
    Initiator mode (from the ini file or a switch) is decided first, and
    card-reader mode shall not be entered when initiator mode is enabled.
    - the scratch magic is set (it is cleared on reading);
    - `EnableUSBMassStorage` is true;
    - `USBMassStoragePresentImages` is true.
  - It also needs USB to be present:
    - On v2, VBUS must be present: GPIO24 on non-wireless modules, CYW43
      GPIO 2 on wireless ones. Without VBUS, card-reader mode is skipped
      silently.
    - Then the host must enumerate the device within
      `USBMassStorageWaitPeriod` ms. On timeout, debug logs suggest
      raising the setting.
- **PLT-104** In card-reader mode:
  - The firmware shall log `Entering USB Mass storage mode. Eject the USB
    disk(s) to exit.` and turn the LED on steadily.
  - The LED goes off briefly (5 ms) for each read and longer (20 ms) for
    writes.
  - The card shall be flushed about 500 ms after the last write.
  - Card presence shall be checked every 5 s. A missing card logs an error
    and leaves the mode.
- **PLT-105** LUNs:
  - With `USBMassStoragePresentImages` false, the whole SD card shall be
    one LUN of 512-byte sectors.
  - Otherwise each open fixed, removable, MO or ZIP image shall be a LUN.
    Its block size is the image's block size and its capacity is file
    size / block size. It is read-only if the image file is read-only.
    Each mapping shall be logged as `USB LUN <k> => <image>`.
  - Block sizes other than 512 and 4096 shall log a compatibility warning.
  - With no eligible image, the firmware shall fall back to the SD card
    with a log line.
  - If the LUN count changes after the host has already read it, the
    device shall detach for 250 ms and re-attach.
- **PLT-106** MSC command handling:
  - INQUIRY shall return vendor `SPORK`, the product PID string and the
    revision from PLT-001.
  - PREVENT/ALLOW MEDIUM REMOVAL shall be accepted.
  - Any command not handled by the MSC class shall fail with ILLEGAL
    REQUEST, ASC 0x20 (invalid command operation code).
  - START STOP UNIT with LoEj and Start = 0 marks that LUN not ready.
  - When every LUN is not ready, the firmware shall leave card-reader
    mode, log `USB Mass Storage mode exited: resuming standard
    functionality.`, flush the card, leave the LED off for 1 s, and run
    the full SD/config/image initialization again (`Re-processing
    filenames and bluescsi.ini config parameters`).
- **PLT-107** While in card-reader mode the watchdog shall be fed and the
  USB console stays active. SCSI is not serviced.

### 9.1 Generated drive (USB-)

Every build shows a small read-only USB drive labelled `SPORK` whose FAT
volume the firmware generates. It carries the board's status and
configuration as files, so a board without a web interface (RP2040) shows
them on any computer, and it opens the web interface on boards that have
one (WEB-45).

#### Device and volume

- USB-1: The composite device of PLT-100 carries the drive on every build:
  - RP2040: interfaces 0/1 CDC-NCM network while the USB network link
    holds the region (WEB-25), then the CDC ACM console (interfaces 2/3,
    or 0/1 without the network), then the drive (MSC bulk-only, string
    `scsi-spork drive`).
  - RP2350: interfaces 0/1 CDC-NCM network (WEB-20), interfaces 2/3 CDC
    ACM console, interface 4 the drive.
  In card-reader mode (PLT-103) the MSC interface serves the card's LUNs
  (PLT-105) and the generated drive is absent (WEB-21).
- USB-2: The drive is one LUN, a removable direct-access device: INQUIRY
  returns peripheral type 0, RMB set, vendor `SPORK`, product
  `scsi-spork drive` and the revision of PLT-001. It answers TEST UNIT
  READY, REQUEST SENSE, INQUIRY, READ CAPACITY(10), READ FORMAT
  CAPACITIES, READ(10), MODE SENSE(6) and (10), PREVENT ALLOW MEDIUM
  REMOVAL, START STOP UNIT and SYNCHRONIZE CACHE; other commands fail with
  ILLEGAL REQUEST, ASC 20h.
- USB-3: The drive is read-only. MODE SENSE sets the write-protect bit
  (bit 7 of the device-specific parameter), so hosts mount it read-only.
  WRITE(6), WRITE(10), WRITE(12), WRITE AND VERIFY and FORMAT UNIT fail
  with DATA PROTECT, ASC 27h/00 WRITE PROTECTED, and change nothing.
- USB-4: Volume: 2048 sectors of 512 bytes (1 MiB), FAT12 without a
  partition table, one sector per cluster, two FATs, a root directory of
  32 entries and no subdirectories. The boot sector and a volume-label
  entry in the root directory both carry the label `SPORK`. The volume
  serial number holds the last four hex digits of the board's unique ID
  (WEB-41) in its low 16 bits and the snapshot count of USB-31 in its
  high 16 bits, so a host that compares serial numbers on a medium change
  sees each snapshot as a new volume.
- USB-5: The firmware generates every sector when the host reads it: boot
  sector, FATs and directory from the layout of the current snapshot
  (USB-30), file data from the file's source (USB-10 to USB-16). Nothing
  of the volume is stored beyond the snapshot layout.
- USB-6: File names: a name that fits 8.3 in upper case (`README.TXT`,
  `STATUS.TXT`, `LOG-TAIL.TXT`) has a short entry only. Every other name
  has VFAT long-name entries with the name as given and a short name with
  a numeric tail: `OPEN-S~1.HTM` for `OPEN-SPORK.html`, `SPORK-~1.TOM`
  for `spork-board.toml`, `SPORK~1.TOM` for `spork.toml`, `BLUESC~1.INI`
  for `bluescsi.ini`. Every file has the read-only attribute.
- USB-7: Timestamps: while the board has no valid time (PLT-190),
  creation, modification and access dates of every file are the date of
  the firmware build (the commit date of its source); the modification
  time of day is 2 s times the snapshot count (USB-31), modulo one day,
  so tools that watch modification times see a new snapshot. With a
  valid time, each file carries the time of the snapshot that last
  changed it (PLT-198).
- USB-8: Text files use CRLF line endings and ASCII or UTF-8. Padding
  (USB-30) is spaces followed by CRLF as the last two bytes.

#### Files

The root directory lists the files in this order; a file whose source is
absent is left out of the snapshot.

- USB-10: `README.TXT` states:
  - what the board is: scsi-spork, a SCSI device emulator, with the
    firmware version (PLT-001) and the board's unique name (WEB-41);
  - how to reach it: on boards with the USB network link, and on a
    board that has joined its WiFi network, the URLs of WEB-42 (the WiFi
    URLs as soon as the link has its address)
    (`http://`) and `OPEN-SPORK.html`; on every board the serial
    console (the port name per operating system: `/dev/cu.usbmodem…` on
    macOS, `COMn` on Windows, `/dev/ttyACMn` on Linux), its key `h` and
    its line commands `:help`, `:board`, `:set` (PLT-102, BCF-80 to
    BCF-83);
  - the files on the drive, one line each;
  - that the files are a snapshot that the board refreshes after changes
    (USB-31);
  - in these words: "This drive is read-only. Change the configuration
    through the web interface, the console `:` commands, or by putting
    `spork-board-import.toml` or `spork.toml` on the SD card."
- USB-11: `OPEN-SPORK.html` on boards with the USB network link turned on
  (`[web] enabled` and `[web] usb`, BCF-21) opens the web interface as
  WEB-45 says; on an RP2040 that has joined its WiFi network (WEB-34) it
  opens the WiFi address. Otherwise it is the offline page of USB-12.
- USB-12: The offline page is one self-contained HTML file with no
  external references, at most 16 KiB. It:
  - explains the serial console: how to open it on macOS, Windows and
    Linux, the keys of PLT-102 and the line commands of BCF-80 to BCF-83;
  - shows a form with the board keys of BCF-21 that the build uses,
    filled from the board configuration (the firmware embeds the export
    of USB-14 when it generates the page), with the type and range of
    each key checked in the page; password fields start empty, and a key
    left empty is left out of the file, which keeps the board's value
    (BCF-64);
  - saves the result as `spork-board-import.toml` through the browser's
    download, and says to copy that file to the root of the SD card,
    where the board imports it at the next card insertion or restart
    (BCF-63) and writes its report to `spork-board-import.txt` (BCF-65).
- USB-13: `STATUS.TXT` holds the facts of the web status view (WEB-80 to
  WEB-86) in plain text, in this order:
  - a header with the board's unique name, firmware version, chip and the
    uptime at the snapshot;
  - "This board" (WEB-80): role, the SCSI IDs answered, hosts seen, bus
    resets, the card configuration source (`spork.toml`, `bluescsi.ini`
    converted in RAM, built-in defaults) and the board configuration
    (RAM disk, SD card passthrough);
  - the SD card: name, size and file system, or "No SD card";
  - "Devices on the SCSI bus" (WEB-81 to WEB-84), one block per SCSI ID
    the board answers in ascending ID order: device in words, INQUIRY
    identity, medium in the words of WEB-82 with its origin, capacity,
    transfer per initiator, and the activity counters;
  - the IDs not used and the notice of WEB-85;
  - the number of messages of the last card and board configuration
    load (SCF-10, BCF-91), and where to read them: the web interface's
    SD card and Board tabs, and the log of the load;
  - the details of WEB-86, and on boards with a network link the URLs
    (WEB-42).
  Values that change without a snapshot (the activity counters, the
  last command) are printed in fixed-width fields: counters right-aligned
  in 10 digits, the command name padded to 16 characters; the age of the
  last command is left out. While a device is copied in initiator mode,
  the file holds the SCSI ID, the image's name and the progress of the
  copy; in a snapshot taken during the copy its size is 1024 bytes.
- USB-14: `spork-board.toml` is the board configuration in the export
  format of BCF-60, with secrets written as BCF-62 writes them for an
  automatic export (never their values). The file is present on every
  board, with or without a card.
- USB-15: The card configuration source, copied byte for byte from the
  card: `spork.toml` when the card has it, else `bluescsi.ini` when that
  is the source (WEB-140, WEB-141); neither without a card or with
  built-in defaults. A file larger than 64 KiB is cut at a line start
  before 64 KiB and ends with the line `# (cut: the file on the card is
  <n> bytes)`.
- USB-16: `LOG-TAIL.TXT` holds the newest lines of the RAM log (PLT-070)
  at the snapshot, starting at a line start: at most 4 KiB on the RP2040
  and 16 KiB on the RP2350.

#### Snapshots and freshness

- USB-30: A snapshot fixes the volume layout: which files exist, their
  sizes and clusters, and for `LOG-TAIL.TXT` the range of the log ring it
  shows. Directory, FATs and sizes stay unchanged until the next
  snapshot, so what the host has cached stays true. A file's size is its
  length when the snapshot is taken; `STATUS.TXT` gets 256 bytes of
  headroom. File data is rendered when the host reads it, from the
  current source, and cut at or padded up to the snapshot size (USB-8).
  Log bytes the ring has overwritten since the snapshot read as spaces;
  a card file that has become unreadable reads as padding.
- USB-31: The firmware takes a snapshot at USB start and in each change
  cycle (USB-32), and counts the snapshots since power-up. A change cycle
  is due after any of:
  - SD card inserted or removed (PLT-058);
  - card configuration loaded or applied (CFG- reload rules, WEB-14);
  - `spork.toml` saved or written by conversion (WEB-130, SCF-4);
  - board configuration saved (BCF-4: `:set`, import, reset, web
    interface);
  - image set changed: a target set up anew, a removable medium ejected
    or changed, an image created (WEB-163);
  - on boards with a network link, an address assigned or changed
    (WEB-42).
  Log output and activity counters alone do not make a cycle due.
- USB-32: A change cycle starts at a TEST UNIT READY when the host has
  sent no READ command for 1 s, so a copy in progress finishes
  on the snapshot it started on; at most one cycle starts per 10 s, and
  the events of that time are covered by the next cycle. A cycle:
  1. reports the medium absent (NOT READY, ASC 3Ah/00 MEDIUM NOT PRESENT)
     to TEST UNIT READY and to media-access commands for 2 s and for at
     least two TEST UNIT READY commands, and at most until the first
     media-access command after 5 s;
  2. takes the snapshot;
  3. answers the next command with UNIT ATTENTION, ASC 28h/00 NOT READY
     TO READY CHANGE, MEDIUM MAY HAVE CHANGED;
  4. reports ready.
  INQUIRY and REQUEST SENSE are answered throughout. Rationale: macOS 27
  sends no TEST UNIT READY while the drive is mounted and repeats a READ
  that fails with MEDIUM NOT PRESENT without end, so there the drive
  keeps its snapshot until it is connected again. The behavior of
  macOS, Windows and Linux is OQ-USB-1.
- USB-33: START STOP UNIT with LoEj set and Start clear (eject) reports
  the medium absent until the USB device is reset or reconnected;
  change cycles do not bring it back.

#### Configuration changes

- USB-40: The drive changes no configuration. Configuration changes go
  through the web interface (WEB-), the console line commands (BCF-80 to
  BCF-83), or the files `spork-board-import.toml` (BCF-63) and
  `spork.toml` on the SD card (OQ-USB-2).

#### Resources

- USB-50: Core 1 runs the drive with the USB device (PLT-101): the
  bulk-only transport, the command set of USB-2 and the sectors that come
  from the snapshot layout (boot sector, FATs, directory, `README.TXT`,
  `OPEN-SPORK.html`), and `LOG-TAIL.TXT`, whose bytes it copies from the
  log ring under a critical section, as the console does (PLT-102).
  Core 0 renders the sectors whose source is the card, the status or
  the board configuration into the drive's sector buffer between SCSI
  commands, as it serves the web interface (WEB-3). A sector
  core 0 has not delivered within 5 s fails with NOT READY, ASC 04h/01
  LOGICAL UNIT IS IN PROCESS OF BECOMING READY, which hosts retry.
  While core 0 copies a device in initiator mode, core 1 renders
  `STATUS.TXT` (USB-13), and a sector of another file of core 0 fails at
  once with MEDIUM ERROR, ASC 11h/00 UNRECOVERED READ ERROR, which hosts
  report to the reader. No change cycle starts during the copy; its end
  makes one due.
- USB-51: RP2040 budget: the drive's code at most 15 KiB of flash,
  `STATUS.TXT` at most 16 KiB more (measured 2026-12-17: 14 KiB and
  15 KiB, built for size), plus the offline page (USB-12, at most
  16 KiB with the board export); RAM at most 1.5 KiB: one 512-byte
  sector buffer, which also takes the command packet and the short
  replies, the snapshot layout, the log range, the time stamps and the
  sense data (measured: 832 bytes of task state, 512 of buffer, 136 of
  queues). Rendering on core 0 runs between commands on its idle stack
  and writes the status JSON into the disks' transfer buffer, idle then.
  The RP2350 uses the same design.

## 10. Firmware update (PLT-FW)

- **PLT-110** Update package:
  - At every boot with an SD card present, before configuration is read,
    the firmware shall look in the SD root for a file named
    `scsi-spork_update.zip`, or for a file whose name starts with
    `scsi-spork_v` and ends in `.zip` (both case-insensitive). The first
    match in directory order is used.
  - It logs `Found firmware package <name>`.
- **PLT-111** Inside the package, the firmware shall find a **stored
  (uncompressed)** zip entry for its own build. An entry whose compression
  method (local header offset 8) is not 0 (stored) shall be skipped with a
  log line naming it. The entry name must:
  - start with the build's name prefix (PLT-001); and
  - be exactly as long as the prefix plus 23 characters, e.g.
    `scsi-spork_Ultra_Wide_2026-08-18_1a2b3c4.bin`.

  The length rule stops one build's prefix from matching another build
  that has a longer name. Entries that don't match shall be skipped.
- **PLT-112** If a matching entry is found:
  1. Extract it to `<prefix>.bin` in the SD root.
  2. Re-open the file and check that its size and CRC-32 (PKZIP
     polynomial, initial 0xFFFFFFFF, final XOR) match the zip header.
  3. On success, delete the package, log `Update extracted from package,
     rebooting MCU`, and reboot.
  4. On any failure (write error, truncation, size or CRC mismatch), delete
     the extracted `.bin`, keep the package, and log `Firmware update
     failed, keeping the package - power cycle to retry`, with the failure
     detail.
  - If no matching entry exists, the firmware logs `A firmware file for
    this board model was not found in <name>` and continues booting.
- **PLT-113** Firmware image on the card: at start-up, before the
  configuration is read, the firmware looks in the SD root for the first
  file whose name is `<prefix>.bin` or `<prefix>` followed by exactly 23
  characters ending in `.bin` (the naming rule of PLT-111),
  case-insensitively, and installs it (PLT-115) after the checks of
  PLT-114. It logs `Looking for firmware: <prefix>*.bin` and, for a
  match, `Found firmware file <name>`. The web interface's update
  (WEB-172 to WEB-172h) writes its image as `spork-update.bin` in the
  SD root and installs it the same way.
- **PLT-113a** At start-up the firmware logs every `.bin` and `.zip`
  file in the SD root whose name starts with `scsi-spork` and that this
  board does not take as its firmware (PLT-111, PLT-113): `<name> is not
  a firmware file for this board; it takes <prefix>_<date>_<commit>.bin
  or <prefix>.bin`, with the board's own prefix (PLT-001). The web
  interface's log shows the line, so a renamed or wrong file is found
  without a debugger.
- **PLT-114** Firmware image layout and checks:
  - The `.bin` is a raw image of the main firmware region (PLT-120): the
    bytes from its start address, which the image's identification
    record names (PLT-114a). The final short sector is padded with 0xFF.
  - An image is rejected, with a log line and in the web interface's
    words, when it is empty or larger than the build's main firmware
    region; when its first words are not the start of a firmware for the
    chip (the RP2040's boot2 block followed by a vector table whose
    initial stack pointer lies in SRAM and whose reset vector lies in
    flash; the RP2350's image definition block); when its
    identification record is missing or names another chip or board
    family; or when a SHA-256 was given with it (WEB-172f) and does not
    match. `Invalid firmware file <name>: <reason>`.
  - An image whose version equals the running firmware's is installed
    only on an explicit request (WEB-172e), not from the card at
    start-up: the file is deleted with `Firmware <version> is already
    installed`.
- **PLT-114a** Identification record: every firmware image carries a
  record in its first 4 KiB, aligned to 16 bytes, starting with the
  8-byte magic `SPORKFW1`, followed by the chip (`rp2040`, `rp2350`),
  the board family (PLT-001), the version of PLT-001a, the image's start
  address in flash and its length. The web interface shows the version
  of an uploaded image from this record before the installation is
  confirmed.
- **PLT-114b** Release signature: a release image ends in a signature
  block: the 8-byte magic `SPORKSIG`, a key number and an Ed25519
  signature over the SHA-256 of the image up to the block (which covers
  the identification record, PLT-114a). The firmware holds the public
  keys of the release key and of its successor, so a key can be
  replaced by a release signed with the old one. The `.bin` and the
  `.uf2` of a release carry the same block, so either file installs the
  same way.
  - An image that arrives over the web interface (WEB-172f) is installed
    only with a valid signature, or with `[web] allow-unsigned-firmware`
    on (BCF-21). That key cannot be set over the WiFi link: only over
    the USB link, the USB console (BCF-81) or the card's
    `spork-board-import.toml` (BCF-63), which need access to the board.
    The web interface shows it read-only over WiFi.
  - The update package on the card (PLT-110, PLT-113), the UF2 drive
    (PLT-117) and a debug probe need access to the board as well and
    install any image; the log names whether it was signed
    (`Firmware <version>, signed release` or `…, not signed`).
  - The firmware checks the SHA-256 piece by piece as the image arrives
    and the signature once at the end; neither needs the image in RAM.

  Rationale: the board's password travels as HTTP basic authentication
  on the WiFi link and can be read on the network, and the update
  server can be broken into; with signatures neither is enough to put
  other firmware on a board. Development builds and the owner's own
  builds stay installable by every path that needs access to the
  board, and over the web after the owner allows it there.
- **PLT-115** Installation, run from RAM:
  1. The firmware waits until no command is in progress on the bus and
     the web interface's answer to the installation request has left
     (about 0.3 s), then stops answering selection on every ID, writes
     the log line
     `Installing firmware <version>, the board restarts`, flushes the
     log and closes the open images.
  2. It turns off WiFi, the USB link and the SCSI PIO programs, stops
     core 1 and resolves the image file into its card sector ranges (at
     most 32; the web interface's upload writes the file contiguous where
     the card allows, WEB-172f). A file with more ranges is rejected
     before the bus is stopped.
  3. It copies the installer and the sector list into RAM that the
     stopped WiFi driver and SCSI buffers have freed, turns interrupts
     off and runs it. The installer reads the card sectors with its own
     minimal SD read routine (no file system) and uses the boot ROM's
     flash functions. It needs no RAM while the board runs normally.
  4. It erases the first 4 KiB sector of the main firmware region
     first, then writes every other sector (erase, program, read back
     and compare, up to 3 tries), and the first sector last. The status
     LED flashes fast while it writes.
  5. It restarts the chip with a watchdog reset.

  Rationale: the 2 MiB flash of a Pico W holds one firmware image of
  about 1.5 MiB beside the ROM drive and the board configuration, so
  there is no room for a second image; the SD card holds it instead.
  Writing the first sector last means an interrupted installation
  leaves no valid start block, and the boot ROM then starts its USB
  bootloader (PLT-116).
- **PLT-116** Outcome:
  - The new firmware, finding `spork-update.bin` or the card's image
    file with its own version, deletes it and logs `Firmware <version>
    installed`; the web interface shows it (WEB-172d).
  - A sector that does not compare after 3 tries ends the installation
    with the first sector left erased. A power failure during the
    installation leaves the same state. The boot ROM then presents the
    USB drive of PLT-117 at the next power-up, and the board is restored
    by copying the release's `.uf2` onto it; the ROM drive and the board
    configuration stay, as the installer writes only the main firmware
    region (PLT-120).
  - An image file that fails the checks of PLT-114 is renamed to
    `<name>.bad` (deleted when the rename fails), so it is not tried
    again, and the firmware starts normally.
- **PLT-117** Updates can also be done over USB: the `b` console command or
  the BOOTSEL button starts the ROM UF2 bootloader, and the user drags the
  build's `.uf2` file onto it.
- **PLT-118** On builds with front panel support the update package may
  also carry the panel firmware (PNL-089).
- **PLT-119** Release publication: the release build publishes, beside
  the `.uf2` and `.elf` files of each chip, the main firmware region's
  image `scsi-spork-<version>-<chip>.bin` (PLT-114) and an update feed,
  `releases.json`: per release its version (PLT-001a), date, whether it
  is a prerelease, its notes and, per chip, the image's URL, size,
  SHA-256 and start address. The notes are the user-facing changes of
  that version, from the version's section in `CHANGELOG.md`: a summary
  and the notes in the groups Action needed, New, Changed and Fixed
  (`docs/release-notes.md`); the release build fails without that
  section and its summary. The release build signs each image (PLT-114b) with the
  release key, which the web server does not hold (OQ-PLT-21). The feed
  and the images are served with
  `Access-Control-Allow-Origin: *`, so the web page can read them from
  the browser (WEB-172a). They are hosted on the project's own server
  (OQ-PLT-19), which logs each feed request with its query (WEB-172j)
  for counting boards and versions.
  - The feed is JSON, the releases newest first:

    ```json
    {"releases": [
      {"version": "0.1.5", "date": "2026-12-10", "prerelease": false,
       "summary": "What the release is about.",
       "sections": [{"title": "New", "notes": ["One user-facing change."]},
                    {"title": "Fixed", "notes": ["Another."]}],
       "notes": ["One user-facing change.", "Another."],
       "page": "https://github.com/hanshuebner/scsi-spork/releases/tag/v0.1.5",
       "images": {"rp2040": {"url": "scsi-spork-0.1.5-rp2040.bin",
                             "size": 1654316, "sha256": "<64 hex digits>",
                             "start": 268435456}}}]}
    ```

    `page` is the release's page with its `.uf2` files (WEB-172k);
    `url` is relative to the feed's own URL; `start` is the image's
    flash address (0x10000000). A version with a `-` suffix
    (`0.2.0-rc1`) is a prerelease. The release build publishes it on
    the release pages only, so the feed offers owners releases. `notes` holds the notes of all
    sections in order, for pages that show no sections. The summary and
    the notes are plain text with `code` spans in backticks.
  - Each release adds its entry to the published feed and keeps the
    earlier ones and their images, so every published version stays
    installable (WEB-172c); the summary and notes of each earlier
    release are taken afresh from `CHANGELOG.md`. A feed that cannot be read stops the
    release build; a missing one starts a new feed.
  - The images go up before the feed, so the feed never names an image
    that is not there yet.
  - `CHANGELOG.md` has one section `## <version> (<date>)` per release
    and `## Unreleased` for the changes not released yet. A section
    starts with its summary paragraph; each `### <group>` heading starts
    a group, and each line starting with `- ` in it is one note.

## 11. Flash layout

- **PLT-120** Flash layout:

| Region | Range |
|---|---|
| Main firmware | from offset 0: 1,664 KiB on RP2040 builds, 3 MiB on RP2350 builds (Pico, Pico W, Pico 2, Pico 2 W); up to 4 MiB on Ultra builds |
| ROM drive (DSK-44) | from the end of the main firmware region to the start of the board configuration region |
| Board configuration (BCF-1) | the last 8 KiB (two 4 KiB sectors) of the flash chip |

  The flash size comes from the JEDEC ID and is assumed 2 MiB if that
  can't be read.

  The main firmware region has a fixed size per build, and the link of
  the firmware fails when the image outgrows it, so a firmware update
  leaves the ROM drive in place. On a 2 MiB flash (Pico, Pico W) the ROM
  drive region holds 376 KiB, on the 4 MiB flash of a Pico 2 1,016 KiB
  (OQ-PLT-16).

- **PLT-121** ROM drive storage format:
  - A 4 KiB header page followed by the image data.
  - The header starts with the 8-byte magic `ROMDRIVE`, then:
    - SCSI ID (int32, valid 0 to N−1 of the board; another value makes
    the ROM drive use ID from `ROMDriveSCSIID` or, without it, fail to
    activate with a log line); −1 when the drive was programmed without
    an ID;
    - image size in bytes (uint32);
    - block size (uint32);
    - device type (uint32, CFG-030 numbering);
    - 128 reserved bytes, zero.
  - All values are little-endian. The rest of the header page stays
    erased (FFh).
  - Maximum image size is region size minus 4 KiB.
  - A header is valid when the magic matches, the image size lies from
    1 byte to the maximum, the block size lies in the supported range
    (OQ-DSK-1) and the device type is one served by the direct-access
    personality (fixed, removable, floppy, magneto-optical, Zip). An
    invalid header leaves the ROM drive empty; an erased header page is
    an empty ROM drive without a log line, any other invalid header is
    logged once at start-up.
  - After programming, the source file shall be renamed to
    `<name>_loaded` in compatible card mode (SCF-63, OQ-CFG-7).
- **PLT-122** ROM drive programming (DSK-44):
  - Programming checks the image size against the maximum of PLT-121
    before it touches the flash, and refuses a larger file with a log
    line naming both sizes.
  - It runs in steps of one 4 KiB sector, each while the bus is free
    between SCSI commands (PLT-161): read the sector's data from the
    file, compare it with the flash, and only where they differ erase
    the sector, program it and read it back. The last sector is padded
    with FFh.
  - Before the first sector changes, the header page is erased, so an
    interrupted programming leaves an empty ROM drive; the header is
    programmed after the last data sector. A file whose data and header
    equal the drive's content writes nothing.
  - While it runs, the ROM drive is not presented. The log names the
    file, its size, ID, device type and block size at the start, the
    progress every 64 KiB, and the outcome; a read, erase or verify
    failure ends the programming with a log line and an empty ROM
    drive.
  - Afterwards the board restarts to set the targets up (CFG-060,
    PLT-057b), which activates
    the ROM drive (DSK-45).
  - Card file operations of the web interface (WEB-167) wait while it
    runs.

## 12. Watchdog and crash handling (PLT-WDG)

- **PLT-130** Software watchdog:
  - The main loop, and any long-running operation, shall feed the
    watchdog.
  - The watchdog shall check once per second.
  - After more than 1 s without feeding, it starts pushing pending log
    data to USB from the timer context.
- **PLT-131** After 15 s without feeding:
  - The firmware shall log `WATCHDOG TIMEOUT, attempting bus reset`, along
    with the platform, firmware version, GPIO output, output-enable and
    input registers, the current CDB and bus phase, PHY state and 8 lines
    of stack.
  - It shall then request a SCSI bus reset of its own state: target state
    reset in target mode; host PHY reset (INI-018) in initiator mode.
- **PLT-132** After 30 s without feeding:
  - The firmware shall log `WATCHDOG TIMEOUT, already attempted bus reset,
    rebooting` with the same diagnostics.
  - It writes the log to `err.txt` (PLT-134) and restarts.
- **PLT-133** A command with a declared long duration shall keep the
  watchdog fed for that duration. Examples: initiator START STOP UNIT
  60 s, rewind 120 s.
- **PLT-134** Crash log `err.txt`:
  - On a hard fault or watchdog reboot, the firmware shall re-initialize
    the SD card (up to 10 tries).
  - It then writes the whole retained log buffer, oldest first, to
    `err.txt` in the SD root, truncating any previous file.
  - Skipped in RAW mode.
- **PLT-135** On a hard fault the firmware shall log:
  - `CRASH!`, platform, firmware version, CDB, phase, SP, PC, LR, R0–R3;
  - on RP2350, CFSR, HFSR, MMFAR/BFAR when valid, and decoded causes:
    stack overflow, invalid state, undefined instruction, imprecise or
    precise bus fault, data or instruction access violation;
  - 8 lines of stack.

  Then it writes `err.txt` and flashes the faulting PC on the LED forever:
  32 bits MSB first, each bit as 500 ms off then on for 500 ms (0) or
  1500 ms (1), then 5 s off. USB log output continues.
- **PLT-136** On RP2350, both cores shall have hardware stack-limit
  protection, so a stack overflow causes a fault instead of silent
  corruption. The fault handler shall run on a fresh stack.

## 13. Audio outputs (PLT-AUD)

- **PLT-140** Audio output hardware:

| Build | Output |
|---|---|
| scsi-spork board | I2S to the on-board DAC (HW-42) on GPIO 34 (data), 35 (BCLK) and 36 (WS), which feeds the CD audio header and the speaker amplifier (HW-42a). 16-bit stereo at 44.1 kHz, 32 bit clocks per frame. Carries CD audio and drive sounds (SND-20, SND-21). |
| Ultra, Ultra Wide | I2S to an external DAC on GPIO37 (BCLK), 38 (WS) and 39 (DOUT). 16-bit stereo at 44.1 kHz, generated by a PIO (block 2 on RP2350). |
| Pico 2 loopback build (`SPORK_AUDIO_LOOPBACK`) | The I2S output of the scsi-spork board on GPIO 16 (data) and 17 (BCLK), WS inside PIO 2 only, read back by a second state machine for the CD audio suite (TST-10). It takes GPIO 16 and 17 from I2C and the buttons, and needs reset sensing off GPIO17. |
| other builds | none |

  Not planned (decided 2026-12-19): S/PDIF on the v2 Desktop boards
  (GPIO17). It needs a 203.2 MHz system clock that the PLL reaches only
  with a reference below the datasheet minimum (OQ-PLT-14), costs the
  RP2350's Fast-20 (PLT-040b) and the I2C bus, and a DAC or receiver on
  the I2C header; the scsi-spork board plays CD audio through its own DAC.
  The S/PDIF clauses elsewhere in these documents describe the existing
  firmware and do not apply.
  CD audio playback behavior is specified in CDR-.
- **PLT-141** At audio setup the firmware logs the output: `CD audio: I2S
  on GPIO <data> to <ws>, <rate> Hz`, with `(loopback check, WS inside PIO
  2)` in the loopback build. If `EnableCDAudio` is false, the CD-ROM
  drives report no audio (CDR-42).
- **PLT-142** Output sample = input sample × channel volume (0–255) ×
  `MaxVolume` (0–100) / 25500. A muted channel outputs zero.
- **PLT-143** The output plays a ring of 2048 frames (46 ms) over and
  over: a DMA channel feeds the I2S state machine from the ring and chains
  to a second channel that starts it at the ring's start again, so no CPU
  runs per sample. Between SCSI commands core 0 reads the playing drive's
  next sector from the card, routes it (PLT-142, CDR-55) and writes it
  ahead of the read position; with nothing to play the ring holds silence.
  While audio plays or the ring is not yet silent the main loop runs this
  step at least every 10 ms. Playback starts behind 256 frames of
  silence; a stop (CDR-48) drops what the ring holds, a completed play
  operation plays it out, and a pause (CDR-47) drops it 32 frames after
  the play position and moves the drive back to the first frame not
  played, where the resume continues without a gap or a repeated frame. When the card
  does not keep up, the output plays the ring's old frames, and the end of
  the play operation logs `CD audio: <n> underruns: the card did not keep
  up`. READ SUB-CHANNEL reports the sector the output plays, not the one
  read last (CDR-53).
- **PLT-144** Informative: the loopback check logs `CD audio loopback: <n>
  frames, CRC-32 <crc>` over the frames it read back, silence left out,
  once the output has been silent for a second after audio; the CD audio
  suite compares them with the image.

## 14. Core, PIO and DMA usage

- **PLT-150** Core 1 shall run a dispatcher that runs work items posted
  from core 0. Users:
  - audio encoding (PLT-143);
  - drive sound mixing (SND-23);
  - on Ultra Wide, the SCSI DMA buffer-swap and parity interrupt handler,
    which is set up on core 1 and falls back to core 0 with `ERROR: Failed
    to setup core1 SCSI DMA IRQ, falling back to core 0!` if core 1 doesn't
    take it within 1 ms.
- **PLT-151** Flash programming (ROM drive, firmware update, board
  configuration) shall block
  core 1 work and interrupts while XIP is off.
- **PLT-152** PIO and DMA resource facts:

| User | Resource |
|---|---|
| SCSI target accelerator | PIO block 0 |
| Initiator read accelerator | PIO 0, state machine 0 |
| SDIO | PIO 1, state machines 0 and 1. On Ultra Wide the PIO GPIO base is set to 16 to reach pins above 31. |
| I2S | PIO 2, state machine 0; DMA channels 6 and 7 (PLT-143). The loopback build's capture: state machine 1, DMA channels 8 and 9 |
| CYW43 Wi-Fi | PIO 0, state machine 3, in the instructions the SCSI programs leave; one DMA channel for transmit and receive (WEB-38) |
| Ethernet (scsi-spork board, HW-44) | the hardware SPI block on its pins; two DMA channels (transmit and receive); no PIO |
| USB background service on RP2040 | lowest interrupt priority, so SCSI DMA and selection interrupts always preempt it |

  The CYW43 driver must not hold PIO 0 state machine 0 when initiator mode
  is active.
- **PLT-153** RAM placement: SCSI fast-path code and lookup tables shall
  run from SRAM, not flash. On RP2040 the 8-bit parity tables live in a
  separate SRAM bank to avoid bus contention.
- **PLT-154** Main stack: the RAM the static data, the code in SRAM
  (PLT-153) and the buffers leave for core 0's main stack shall hold the
  deepest path the firmware takes on it plus at least 25 %, and on the
  RP2350 at least 32 KiB. Work that runs on a borrowed stack (the PHY's
  chunk buffers between commands, the idle region after the
  configuration texts while a load decides its targets) counts against
  that stack, with the same 25 %. The deepest path is measured over the
  firmware's direct calls from the frame each function's prologue sets
  up (`tools/stack-depth.py`, whose frames equal those of a build with
  `-Zemit-stack-sizes`); CI checks the start-up, the bus loop, the slot
  check, card reloads, opening a CD and the eject paths of both builds
  against these budgets and fails the build on one over its budget.
  Values of several KiB that a load or a medium change builds (the
  settings and the discovery's result, the cue sheet parser and the disc
  being opened, the plan of the targets) live in work areas of the idle
  buffers (SCF-91) or in their final place and move by reference, so no
  frame holds them. Code that runs at start-up, between
  commands or on error paths runs from flash where SRAM is short: the
  start-up, the slot check, card reloads, conversions, ROM drive
  programming, the flash driver's erase and write wrappers, the web
  interface, the console, configuration parsing, the SASI personalities,
  the CD-ROM and tape adapters and log formatting. The selection, command,
  data transfer and SD card paths stay in SRAM. Each figure is recorded
  in OQ-PLT-17.
- **PLT-155** Media slots: the firmware shall serve two tapes or CD-ROMs
  at a time on the RP2040 and one on the RP2350; each has a slot of
  RAM set aside when the firmware is built (6,664 bytes). A tape or
  CD-ROM image beyond them, in the order of the IDs, logs "Not served:
  not enough system RAM for another tape or CD-ROM; this board serves N
  at a time" and its ID stays off the bus (WEB-81a, WEB-104e). Rationale: on the RP2040 the main stack keeps its 25 %
  (PLT-154) with a second slot; on the RP2350 the code in SRAM and the
  larger buffers leave no room for one. A VAX with a tape at ID 3 and a
  CD-ROM at ID 4 needs two.
  A tape or CD-ROM that a reload removes frees its own slot before the
  plan's next image takes one, also while other tapes or CD-ROMs stay
  (a CD-ROM whose disc alone changes stays). Rationale: a card
  conversion renamed the tape's image while the CD-ROM stayed; its slot
  stayed taken and the renamed tape found none until a restart.

- **PLT-156** I²C on the scsi-spork board: core 1 owns the I²C bus with
  the expanders (HW-62), the ADC (HW-67), the RTC, the power monitor and
  a front panel (PNL-004b), and serves the shared interrupt line
  (HW-62a): it asks the Ethernet controller first over SPI and reads the
  expanders (card detect, button) only when the controller has nothing
  pending.
  Core 0 posts its requests (arbitration decoder address, termination,
  TERMPWR, drive power, SD card power and voltage) to core 1; a request
  of core 0 runs ahead of all other I²C work. Core 0 sets the
  arbitration address when it decides to reselect, before it waits for
  bus free.
- **PLT-157** LEDs on the expander (scsi-spork board): core 0 records the
  LED state as on wireless modules (PLT-081); core 1 writes it to the
  expander at most every 10 ms and within 10 ms of a change. An activity
  shorter than that (PLT-082) shows for at least 10 ms. Blink codes and
  patterns (PLT-083) keep their timing.
- **PLT-158** Device detection on the scsi-spork board: at start-up the
  firmware reads the board revision strap (HW-72), probes the RM2 module
  (HW-41) and reads the Ethernet controller's version register (HW-44) on
  the shared network GPIOs (HW-46), and logs which one it found. A board
  without either has no network link and logs no problem. It also reads
  the hold-up capacitor voltage (HW-56) and logs whether a hold-up is
  fitted.

## 15. Performance

- **PLT-160** Throughput targets, measured with sequential `dd` reads from
  Linux:

| Board / clock | Target |
|---|---|
| RP2040 v2 at 125 MHz, Fast-20 negotiated | at least 10.2 MB/s |
| RP2350 at 150–155 MHz | at least 10.8 MB/s |
| RP2350 narrow at ~250 MHz | ~19 MB/s sync |
| RP2040 at ~250 MHz | ~16.7 MB/s sync |
| Initiator imaging | limited by the target; log per-batch kB/s (INI-050) |

- **PLT-161** Between two connections the firmware returns to watching
  for a selection after each piece of work it does on its own or for the
  web interface and the console: a slot check, a log write, a board
  configuration save, the export after it in two pieces (writing
  `spork-board.new`, then renaming it to `spork-board.toml`), a web job, a line command with the reload
  of the targets it causes, read-ahead, a sector of ROM drive
  programming (PLT-122). No piece takes longer than 100 ms
  on a card whose directories hold a few hundred entries, so a selection
  waits well inside the initiator's 250 ms selection timeout. The work
  scales with the card's contents, not with the number of SCSI IDs:
  - image discovery passes over the root directory once for the image
    directories of all IDs and once per scan pass, and reads a
    subdirectory only when its name makes it an image candidate;
  - files the firmware replaces again and again (`log.txt`,
    `lastlog.txt`, `spork-board.toml`) take free directory slots, and
    deleted entries at the end of a directory become end-of-directory
    entries, so the directory keeps its size;
  - a cluster allocation reads the allocation bitmap or FAT up to the
    first free run that fits.

  The longest time away from selection since the first connection is
  reported in `/api/status` (`selection_gap_us`) and over the debug
  probe.
- **PLT-161a** Work between connections stops while SEL or RST is
  asserted on the free bus, for a selection, arbitration or bus reset.
  A line that stays asserted longer than 1 s, four times the 250 ms
  selection time-out SCSI-2 recommends, with no release in between (the
  GPIO block's edge latch shows a release between two looks, so selections
  of absent targets one after the other do not count as one), is stuck (no terminator power,
  an unconnected bus, a jumper that ties the receiver low): the work
  goes on, and the firmware logs once per episode `SCSI: SEL held
  asserted for over 1 s; work between connections goes on` (RST
  likewise). When the line is released, the rule applies again.
- **PLT-161b** While core 0 runs a step of work between connections, a
  selection of one of its targets shall get BSY from an interrupt: the
  selection state machine and PIO0 interrupt line 1 are armed for the
  step, and the interrupt checks the selection as the main loop does
  (TGT-12, TGT-13, TGT-16a), waits the selection delay, drives REQ, MSG
  and I/O released and asserts BSY, and samples ATN. The main loop takes
  the connection on after the step (TGT-14 onwards). A step may wait on
  the SD card, which stays busy up to 250 ms after a write (500 ms for
  SDXC), so a short step alone cannot keep a selection inside the host's
  250 ms time-out. Selections the interrupt does not take (two of the
  board's IDs, more than two ID bits) wait for the main loop as before.
  When the step removed the ID the interrupt answered (a changed
  configuration), the target goes to bus free once SEL is released, and
  the host selects again. The interrupt changes the PIO block's shared
  registers through their atomic set and clear aliases only, since core 1
  drives the WiFi chip from the same block.
  Rationale: a board configuration export after start-up kept the card
  busy 240 ms, and an AHA-2940 timed out a selection (`DID_NO_CONNECT`).
- **PLT-161c** The debug log over the debug probe (defmt over RTT) never
  holds up the firmware: when its buffer is full, log frames are dropped,
  whatever mode the attached probe sets for the channel (`probe-rs
  attach` sets "block if full"). A probe capturing the log changes no
  timing on the bus.
  Rationale: measured on the RP2350 on 2026-12-10: 512-byte reads took
  320 µs per command without a capture and 3,955 µs with one, stretches
  away from selection reached 111 ms, and when the capture stalled the
  board held BSY until the host offlined IDs 3 and 4.
- **PLT-162** SCSI readiness comes first at start-up: the targets
  answer selections as soon after power-up as the card's start-up
  allows. Start-up work of the network links and the web interface,
  such as the start-up WiFi scan of WEB-155a, runs on core 1 beside
  the card's start-up, takes no PIO state machine, DMA channel or
  interrupt priority of the SCSI path, and core 0 never waits for it;
  the web interface and the USB network link may come up later.

- **PLT-163** Every time measurement shall use a monotonic microsecond
  count of at least 64 bits. Timeouts and elapsed times stay correct for
  any uptime. Uptime values in the log, the console and the web
  interface count from boot without wrapping.

## 16. Test mode

- **PLT-170** Self-test and manufacturing test features are specified in
  TST- and DIA- (`tracing-and-testing.md`).

## 17. Power failure (PLT-PWR)

Applies to boards with the power-fail signal (HW-54), the scsi-spork
board. Today a WRITE returns GOOD only once its data is on the card, and
board configuration saves are power-fail safe (BCF-4); what a power
failure can still lose is the SD card write in flight, the file system
data the firmware holds in RAM, and the log lines not yet written.

- **PLT-180** Detection: the power-fail signal (HW-54) and the reserve
  signal (HW-54a) shall interrupt core 0 at the highest interrupt
  priority. With the hold-up ready (PLT-186a), an asserted power-fail
  signal starts a ride-through: the board keeps serving from the bank,
  completes no flash erase or program it has not started, and takes no
  new data into the write cache (PLT-187). The power-failure sequence
  starts when
  - the reserve signal asserts, or
  - the power-fail signal stays asserted for 50 ms.
  When the power-fail signal releases before that, the ride-through
  ends and the log gets `Power dip of <n> ms ridden through`. Without a
  ready hold-up, a power-fail signal that stays asserted for 100 µs
  starts the sequence. Once started, the sequence ends in a restart or
  in the loss of power, never in a return to service without a
  restart. The RP2350's brownout reset stays the last resort below
  both signals.
- **PLT-181** Within 1 ms of the start:
  - the targets stop answering selections (the host sees a selection
    time-out);
  - core 1 stops the network, USB and web work, and the I²S pins, which
    lead to the unbacked rail (HW-55), become inputs;
  - core 1 sets the expander outputs to their safe states (HW-62), ahead
    of all other I²C work: RM2 off, Ethernet in reset, amplifier shut
    down, TERMPWR off, drive power off, LEDs off.
- **PLT-182** The command in progress continues while its remaining bus
  and card time fits in 200 ms and ends normally. Otherwise the target
  stops at the next piece boundary, writes the whole blocks it received,
  and releases the bus (an unexpected bus free for the host, as from a
  drive that loses power). A bus reset or a lost bus also ends the
  command, with the whole blocks received written.
- **PLT-183** The SD card write in flight shall complete: a multi-block
  write ends with its stop command and the card's busy time is waited
  out. The firmware never cuts the card's power or clock while it is
  busy.
- **PLT-184** Then, in this order, as long as the hold-up lasts (PLT-185):
  1. the file system data held in RAM: directory entry sizes of files
     written since their last update (PLT-073), the FAT and directory of
     an image being created (CFG-101), the journal of a rename (SCF-86);
  2. the data of the write cache (PLT-187), if one is on;
  3. the log: the line `Power failure: <what was flushed> in <n> ms`,
     then the log ring up to its end (PLT-073).
- **PLT-185** Before each step of PLT-184 the firmware shall read the
  hold-up voltage (HW-56) and start the step only when the energy left
  covers the step at the card's worst-case write time; a step it skips is
  named in the log line when the log is still written.
- **PLT-186** After the flush the SD card is left idle with its clock
  stopped. When the input returns (the power-fail signal released for
  500 ms), the firmware restarts through the watchdog; otherwise it
  waits for the rail to collapse. No flash erase or program starts after
  the sequence has started; one in progress completes.
- **PLT-186a** Hold-up state: the firmware reads the hold-up voltage at
  start-up and every second. The web status and the console command `i`
  show the hold-up as absent, charging (with percent) or ready. Ready
  means charged enough for the full hold-up time of HW-53.
- **PLT-187** Write cache (later): with the hold-up ready, a WRITE to an
  ID with `write-cache = true` may return GOOD once its data is in the
  PSRAM. The cache holds at most what the hold-up can write out: half the
  hold-up time at the slowest write rate the card showed in the last
  minute. Mode page 8 reports WCE = 1 for such an ID. SYNCHRONIZE CACHE
  (DSK-73) returns GOOD when the cached data of the ID is on the card.
  When the hold-up is absent, charging or the card slows down, the cache
  is written out and new WRITEs complete on the card as without a cache;
  WCE reads 0 then.
- **PLT-188** The next start shall log whether the last run ended in a
  power failure and whether its flush completed, from the power-failure
  line in the previous log (`lastlog.txt`), and show it on the status
  page.
- **PLT-189** Power profile: the firmware reads the power sources
  (HW-57) at start-up and when one changes, logs the profile and shows
  it on the status page and with `i`. With TERMPWR as the only source
  (HW-58):
  - the input limit is the TERMPWR value (HW-53a);
  - the board's TERMPWR supply (HW-21) stays off;
  - the speaker amplifier stays shut down and sound is off, logged once
    (SND-1);
  - WiFi or Ethernet starts only once the hold-up is ready (PLT-186a),
    so its transmit peaks come from the bank;
  - the targets answer selections from the start, before the bank is
    charged (PLT-162).
  When drive power or USB appears, the firmware selects the full limit
  and lifts these limits without a restart; when they go and TERMPWR
  remains, it returns to this profile.

## 18. Time of day (PLT-TIM)

The board keeps the time of day so that the files it creates and changes
on the SD card carry correct timestamps. The time comes from NTP over the
network links, and on the scsi-spork board also from its battery-backed
RTC (HW-63). Without a time source, timestamps stay as before: the FAT
epoch for SD card files (1980-01-01 00:00) and USB-7 for the launch
drive.

- **PLT-190** The firmware shall keep the time of day as UTC: an offset
  added to the monotonic microsecond count (PLT-163). Setting the time
  changes only the offset; timeouts and elapsed times never see a step.
  The time is valid from the first successful source (PLT-191) until the
  board restarts without one.
- **PLT-191** Time sources, in order of preference:
  1. NTP (PLT-192), when a network link (WiFi, Ethernet) reaches a
     server;
  2. the browser showing the web page (PLT-191a), until NTP has
     succeeded;
  3. the battery-backed RTC on the scsi-spork board (HW-63), read at
     start-up when the RTC reports that its oscillator ran without
     stopping;
  4. on the RP2350, the time kept across a restart without power loss
     in a counter that runs through the restart, where the chip has one;
  5. the estimate from the SD card (PLT-191b).
  A source of lower preference never overwrites the time a source of
  higher preference set since start-up.
- **PLT-191a** Browser time: the page sends the computer's clock
  (`POST /api/time`, milliseconds since 1970-01-01 UTC, sent just after
  a reply to `GET /api/ping` so the request goes out on an open
  connection) when it loads and then every hour while it stays open.
  The firmware takes it while no NTP time was accepted since start-up.
  It is logged by PLT-195 as `browser`; a later browser time is applied
  when it differs by more than 2 s. On the scsi-spork board it is also
  written to the RTC (HW-63), which then holds a usable time across a
  power-off on a board without network access to an NTP server.
- **PLT-191b** Start-up estimate, used when no other source applies: the
  later of the time of the commit the firmware was built from and the
  newest modification time
  among the entries of the SD card's root directory. The board updates
  `log.txt`'s directory entry while it logs (PLT-073) and stamps it with
  the time while the time is valid (PLT-198), so after a restart the
  estimate trails the real time by about the time the board was
  switched off. The estimate is valid for timestamps and log lines but
  is shown and logged as estimated (`Time estimated from the SD card:
  <ISO 8601 UTC time>`); any other source replaces it. A board with no
  card and no other source has no time. The current board has no
  EEPROM and no RTC that runs without power, and writing the flash for
  the time alone is avoided: each erase stalls code running from flash.
- **PLT-192** NTP client: SNTP version 4 (RFC 4330) over UDP port 123 on
  every network link that has an address from DHCP or a static
  configuration, not on the USB network link, whose computer offers no
  NTP server. Servers, tried in this order:
  - the `[time] ntp-servers` list (BCF-55), when it is not empty;
  - otherwise the NTP servers of DHCP option 42 (the first two), then
    `pool.ntp.org`.
  The server of the last accepted time is asked first in the next round
  while its address is valid.
  A server given by name is resolved through the DNS servers of DHCP
  option 6 or of the static configuration (PLT-196).
- **PLT-193** A reply is accepted when its mode is 4 (server), its
  stratum is 1 to 15, its leap indicator is not 3 (unsynchronized), its
  originate timestamp equals the transmit timestamp of the request, and
  the round trip took at most 1 s. The clock offset is ((t2 − t1) +
  (t3 − t4)) / 2 of RFC 4330. NTP era 1 (after 2036) is handled: a
  timestamp below 2^31 seconds counts in era 1.
- **PLT-194** Schedule: a request when a link gets its address, then
  every hour. A failed attempt (no reply within 2 s, or a reply refused
  by PLT-193) tries the next server; when all fail, the next round
  starts after 1 min, doubling up to 1 h. NTP traffic runs on core 1 and
  never delays a SCSI command.
- **PLT-195** The first accepted time after start-up shall be logged as
  `Time set from <source>: <ISO 8601 UTC time>`; later NTP corrections
  are applied at once and logged when they exceed 1 s. On the scsi-spork
  board each accepted NTP time is written to the RTC (HW-63).
- **PLT-196** DNS resolver: queries of type A to the configured DNS
  servers over UDP, one outstanding query, 2 s per try, three tries per
  server, answers cached for their TTL up to 1 h. It serves PLT-192 only.
- **PLT-197** Time zone: `[time] timezone` (BCF-55) is a POSIX TZ string
  (`CET-1CEST,M3.5.0,M10.5.0/3`) of at most 64 bytes, default `UTC0`:
  a standard time name and offset, optionally a daylight saving time
  name, its offset (one hour more than standard time when left out)
  and the two changes as `Jn`, `n` or `Mm.w.d` with an optional
  `/time` (02:00 when left out). A name is three or more letters or
  any text in `<…>` (`<+0530>-5:30`). Daylight saving time without
  rules follows the US rules of 2007. The board holds no time zone
  database, so IANA names such as `Europe/Berlin` are not values of
  the key; the web interface turns the browser's zone into a POSIX TZ
  string (WEB-158a, OQ-PLT-24).
- **PLT-197a** A value that is not a POSIX TZ string of PLT-197 is
  refused when it is set through the web interface, with the message
  `timezone must be a POSIX time zone in quotes, at most 64 characters,
  like "CET-1CEST,M3.5.0,M10.5.0/3"` at its field (WEB-127). In a stored or
  imported board configuration it is reported as `invalid value for
  time.timezone, ignored` and the default `UTC0` applies.
- **PLT-197b** The time zone applies, from the save that changes it
  (BCF-55), to every local time the board shows or writes: the time of
  day in log lines (PLT-071), the file timestamps (PLT-198; FAT and
  FAT32 store local time, exFAT stores local time with its UTC offset
  field set), the reading of the card's timestamps for the start-up
  estimate (PLT-191b), and the time on the web status page and in the
  console command `i` (PLT-199). The clock itself keeps UTC (PLT-190),
  so a new zone never steps it; NTP and the browser time stay UTC.
- **PLT-198** Timestamps written while the time is valid:
  - a file or directory the board creates (image creation CFG-101, the
    log, uploads and saves through the web interface, the board
    configuration export) gets the current time as its creation,
    modification and access time;
  - a file whose data the board changes gets the current modification
    time and access date with the directory entry update it writes
    anyway (the size record of PLT-073, a save, an upload). An image
    the host writes gets its modification time at most once a minute
    while the writes go on and once when they stop (2 s without a
    write, as PLT-073), and only while the bus is free;
  - a rename keeps the timestamps.
  The FAT layer (`crates/spork-fs`) takes the time as a parameter, so
  host tests set it.
- **PLT-199** The web status page and the console command `i` show the
  time of day with the time zone, the source (NTP with the time of the
  last exchange and its server, browser, RTC, kept across a restart,
  estimated from the SD card), or that the time is not set.

