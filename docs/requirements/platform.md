# Platform (BRD-, PLT-)

Supported boards and builds, board detection, pin maps, clocks, SD card,
logging, status LED, buttons, USB, firmware update, flash layout,
watchdog, audio outputs and the use of cores, PIO and DMA. Hardware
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
  interface and shall stay disabled. Features not built for the RP2040 yet
  (the web interface, WEB-1) are absent from RP2040 builds.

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
| 16 | I2C0 SDA (front panel, PNL) | same | S/PDIF builds: eject button 1 input, active low. `DisableI2C`: button 2 |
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

- **PLT-040** After SD mount, the firmware shall reclock to the build's base
  clock. It shall apply `SpeedGrade` after reading the configuration, then
  remount the SD card and log the clocks before and after.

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
  at least 5 MHz, VCO 750–1600 MHz on the RP2040); the 203.2 MHz entries are
  open (OQ-PLT-14).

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
- **PLT-043** For clocks of 200 MHz and above, the core voltage regulator
  shall be set to 1.15 V before reclocking.
- **PLT-044** During a reclock, the system and peripheral clocks shall be
  moved temporarily to the 48 MHz USB PLL, so USB and UART keep running.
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
  - S/PDIF output shall work only at 203.2 MHz.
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
- **PLT-051** Card initialization:
  - Begin at 400 kHz or less.
  - Retry the CMD8/ACMD41 sequence up to 5 times. Use HCS = 1, and on
    Ultra request S18R (1.8 V).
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
- **PLT-058** Hot-plug:
  - While the bus is free, the firmware shall check card presence every
    second (OQ-WEB-9). On SDIO it reads the card status; a failure must
    repeat twice in a row.
  - On removal it shall log `SD card removed, trying to reinit`, close all
    images, and retry the mount every 5 s, showing blink code 5. Exception:
    with a ROM drive or RAM disk active, it keeps serving them without
    blinking.
  - When the card is back, it logs `SD card reinit succeeded`, prints the
    card info, and reloads configuration and images. It does not reclock
    again.
  - In MSC initiator mode, hot-plug handling is off.
- **PLT-059** SD read/write errors shall be logged with the sector, the
  sector count and an error code. Error handling toward the SCSI host is
  specified in DSK-.
- **PLT-060** Writes to the SD card should be issued in 32–64 KiB units,
  8 KiB for the last part, to keep SCSI and SD transfers overlapped.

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
  `<ms>` is milliseconds since boot. Numbers shall be formatted as follows:
  - signed integers: decimal;
  - unsigned 8- and 32-bit values: `0x`-prefixed upper-case hex with 2 or
    8 digits;
  - byte arrays: hex bytes separated by spaces, cut after 33 bytes with
    `... (total <n>)`.
- **PLT-072** Log file `log.txt` in the SD root:
  - On the first open after power-up or reset, an existing `log.txt` shall
    be renamed to `lastlog.txt`, replacing any older `lastlog.txt`. A new
    `log.txt` is then started.
  - Reopens after SD reinsertion shall append.
  - The log shall not be written in RAW mode (CFG-111) or when no card is
    present.
- **PLT-073** Log flushing in target mode:
  - New log data shall be written to `log.txt` only during the STATUS
    phase, so SD latency doesn't stall data transfers. At most once per
    second with debug off; on every STATUS phase with debug on.
  - With debug on, the firmware shall also flush every 2 s while no SCSI
    command arrives.
  - In initiator mode it shall flush at most once per second.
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

  `InvertStatusLED` inverts the output. `DisableStatusLED` turns the LED
  off and sets its pin to input.
- **PLT-081** On builds with Wi-Fi support and a wireless module, the
  firmware shall turn the status LED off after initialization. Driving the
  CYW43 LED during SCSI activity interferes with it.
- **PLT-082** The LED shall be on while the device is selected and off at
  bus free (TGT-).
- **PLT-083** Blink code n shall be: n pulses of 250 ms on and 250 ms off,
  with the first pulse starting 250 ms after the code begins, then 1250 ms
  off. A blink code shall override normal LED activity until it finishes.

| Code | Meaning |
|---|---|
| 1 | Initialization finished OK; also initiator mode ready |
| 2 | Board configuration reset to defaults (BCF-70) |
| 3 | No images found on the card (CFG-110; card presented whole or not presented) |
| 4 | Reserved (direct/raw hardware-switch mode, unused) |
| 5 | No SD card, repeated while waiting |
| EjectBlinkTimes pulses of EjectBlinkPeriod/2 on and off | A device was ejected |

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

- **PLT-090a** On pre-09a boards, where buttons share the ATN and ACK input
  pins, button inputs shall be sampled only while the bus is free (BSY and
  SEL negated) and the board is not selected. ATN and ACK are negated
  during bus free, so bus activity cannot look like a button press.
- **PLT-090b** On 2023_09a and later v2 boards, GPIO16/17 belong to the I2C
  bus unless `DisableI2C` is set; without `DisableI2C` (and on non-S/PDIF
  builds) the board has no physical eject buttons, and the front panel
  (PNL-, `front-panel.md`) is the eject control.
- **PLT-091** Button states shall be debounced for 50 ms. A press (released
  to pressed) of button b shall eject every removable device (optical,
  removable, MO, floppy, ZIP, tape) whose `EjectButton` mask contains b.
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
  - Interface 0/1: CDC ACM, interface string `scsi-spork console`;
    notification EP 0x81, data EP 0x02 OUT / 0x82 IN, 64-byte packets.
  - Interface 2: MSC bulk-only, string `scsi-spork drive`; EP 0x03 OUT /
    0x83 IN, 64 bytes.
  - The CDC-NCM network interface of WEB-20 (RP2350 boards): interface
    string `scsi-spork network`.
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
| `r` | Arm a normal reboot; `y` confirms (watchdog reboot after 2 s) |
| `m` | Arm a reboot into USB mass storage; `y` confirms |
| `b` | Arm a reboot into the ROM USB (UF2) bootloader; `y` confirms |
| `c` | Convert `bluescsi.ini` to `spork.toml` (SCF-4) |
| `i` | Print the network status and URLs (WEB-43) |
| `:` | Start a line command for the board configuration (BCF-80 to BCF-83) |
| any other | Clear an armed reboot, logging `Cleared reboot setting` |

  The reboot into mass storage shall, when `y` confirms, write 0x005EEDED
  to watchdog scratch register 0, wait 200 ms while still serving USB, then
  do a system reset request, which keeps the scratch register. Pressing `m`
  alone shall not write the magic. Informative: a watchdog reset
  can power-cycle some boards (Ultra Wide) and lose the scratch value.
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
- **PLT-113** Bootloader:
  - The first 128 KiB of flash holds a bootloader that runs at every
    reset.
  - It mounts the SD card over SDIO, with one retry and the no-partition
    fallback.
  - It looks in the SD root for the first file whose name is either
    `<prefix>.bin` or `<prefix>` followed by exactly 23 characters ending
    in `.bin` (the naming rule of PLT-111), case-insensitively. Names of
    any other length are not candidates, so another build's image with a
    longer prefix never matches. It logs `Bootloader version: <date> <time>
    <platform>` and `Looking for firmware: <prefix>*.bin`.
- **PLT-114** Firmware image layout:
  - The `.bin` is a raw image of flash starting at flash offset 0, with
    the bootloader in the first 128 KiB.
  - The bootloader shall program only the part from offset 128 KiB on, in
    4 KiB sectors (erase, program, read back and verify). The final short
    page is padded with 0xFF.
  - The LED toggles on every page.
  - It shall reject a file that is not larger than 128 KiB, or larger
    than the build's main firmware region (PLT-120).
  - It shall reject an image whose first word at offset 128 KiB is not an
    initial stack pointer in SRAM (byte 3 = 0x20) or whose second word is
    not a reset vector in flash (byte 7 = 0x10). It logs `Invalid firmware
    file, starts with: ...`.
  - USB shall be turned off while flashing.
- **PLT-115** After a successful flash the bootloader shall delete the
  `.bin` file. After a failure it shall rename it to `<name>.bad`, or delete
  it if the rename fails, so it is not retried. It also logs `Copy the
  firmware .zip to the SD card again to retry the update` and writes
  `err.txt`. In both cases it then starts the main firmware.
- **PLT-116** The bootloader shall start the main firmware with a system
  reset request, plus a flag in RAM that sends the reset vector straight to
  the application at flash offset 128 KiB. This guarantees clean
  peripheral state.
- **PLT-117** Updates can also be done over USB: the `b` console command or
  the BOOTSEL button starts the ROM UF2 bootloader, and the user drags the
  build's `.uf2` file onto it.
- **PLT-118** On builds with front panel support the update package may
  also carry the panel firmware (PNL-089).

## 11. Flash layout

- **PLT-120** Flash layout:

| Region | Range |
|---|---|
| Bootloader | 0 – 128 KiB |
| Main firmware | up to 1,273,856 bytes from offset 0 on Pico / Pico 2 builds; up to 4 MiB on Ultra builds |
| ROM drive (DSK-) | from the end of the main firmware region to the start of the board configuration region |
| Board configuration (BCF-1) | the last 8 KiB (two 4 KiB sectors) of the flash chip |

  The flash size comes from the JEDEC ID and is assumed 2 MiB if that
  can't be read.

- **PLT-121** ROM drive storage format:
  - A 4 KiB header page followed by the image data.
  - The header starts with the 8-byte magic `ROMDRIVE`, then:
    - SCSI ID (int32, valid 0 to N−1 of the board; another value makes
    the ROM drive use ID from `ROMDriveSCSIID` or, without it, fail to
    activate with a log line);
    - image size in bytes (uint32);
    - block size (uint32);
    - device type (uint32, CFG-030 numbering);
    - 128 reserved bytes.
  - All values are little-endian.
  - Maximum image size is region size minus 4 KiB.
  - After programming, the source file shall be renamed to
    `<name>_loaded`.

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
| v2 S/PDIF builds (Pico W, Pico 2 W) | Consumer S/PDIF, biphase-mark coded, 44.1 kHz 16-bit stereo, on GPIO17 (2023_09a+) or GPIO16 (pre-09a). Generated by a PIO state machine at 128 × 44.1 kHz = 5.6448 MHz bit-cell rate from the 203.2 MHz system clock. |
| Ultra, Ultra Wide | I2S to an external DAC on GPIO37 (BCLK), 38 (WS) and 39 (DOUT). 16-bit stereo at 44.1 kHz, generated by a PIO (block 2 on RP2350). |
| other builds | none |

  Ultra Wide has no S/PDIF output: its GPIO30/31 carry SCSI I/O and C/D.
  CD audio playback behavior is specified in CDR-.
- **PLT-141** At audio setup:
  - S/PDIF builds log `CD Audio Enabled - Use SPDIF on I2C SCL pin`; the
    RP2350 variant also mentions a DAC.
  - I2S builds log `CD Audio enabled - requires DAC`.
  - If S/PDIF is not at 203.2 MHz, the firmware shall log `!!! SPDIF
    CONFIGURATION MISMATCH !!!` with advice to remove `SpeedGrade`, and
    disable audio.
  - If `EnableCDAudio` is false, the firmware shall skip audio setup with
    a log line.
- **PLT-142** Output sample = input sample × channel volume (0–255) ×
  `MaxVolume` (0–100) / 25500. A muted channel outputs zero.
- **PLT-143** Sample encoding (S/PDIF biphase coding or I2S volume scaling)
  shall run on core 1, double-buffered, fed by DMA. Audio buffers are
  refilled from the SD card in the main loop.
- **PLT-144** When initiator mode is enabled on an S/PDIF
  build, the S/PDIF state machine and pin shall be released and audio shall
  stay off, because the initiator read accelerator needs that PIO.

## 14. Core, PIO and DMA usage

- **PLT-150** Core 1 shall run a dispatcher that runs work items posted
  from core 0. Users:
  - audio encoding (PLT-143);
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
| S/PDIF | a free state machine on PIO 1 |
| I2S | PIO 2, state machine 1 |
| CYW43 Wi-Fi | its own PIO state machine |
| USB background service on RP2040 | lowest interrupt priority, so SCSI DMA and selection interrupts always preempt it |

  The CYW43 driver must not hold PIO 0 state machine 0 when initiator mode
  is active.
- **PLT-153** RAM placement: SCSI fast-path code and lookup tables shall
  run from SRAM, not flash. On RP2040 the 8-bit parity tables live in a
  separate SRAM bank to avoid bus contention.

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

## 16. Test mode

- **PLT-170** Self-test and manufacturing test features are specified in
  TST- and DIA- (`tracing-and-testing.md`).
