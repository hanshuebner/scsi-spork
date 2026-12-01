//! BlueSCSI v2 Desktop 50-pin board, October 2023 design
//! (`hardware/bluescsi-v2-desktop-50`), with a Pico-footprint module.
//!
//! Pin functions as wired in the KiCad netlist. Control lines go through
//! 74LVT125 buffers. A GPIO marked "driver input" feeds a buffer whose output
//! drives the bus line; a receiver output feeds a GPIO through 1 kΩ, so the
//! GPIO reads the receiver while it is an input and overrides it while it is
//! an output.
//!
//! `OBSY` is the role switch: low asserts BSY and enables the IO, REQ, CD and
//! MSG drivers and the ATN receiver; high enables the IO, REQ, CD and MSG
//! receivers and the ACK driver. See `docs/hardware/mixed-initiator-target.md`.
//!
//! Jumpers: the boards in use are set up for target mode, J10 connecting the
//! SEL receiver to GPIO 18 and J11 open (ACK driver disconnected). Initiator
//! mode needs J10 on the C/D receiver and J11 closed.

/// DB0–DB7 on GPIO 0–7, DBP on GPIO 8, through 1 kΩ to the data transceivers.
pub const DATA_BASE: u8 = 0;
pub const DATA_COUNT: u8 = 9;

/// Data transceiver direction: high drives the bus.
pub const DATA_DIR: u8 = 9;

/// SD card: SDIO clock, command and data 0–3 (D3 is chip select in SPI mode).
pub const SD_CLK: u8 = 10;
pub const SD_CMD: u8 = 11;
pub const SD_D0: u8 = 12;

/// I²C to the expansion connector, with 4.7 kΩ pull-ups.
pub const I2C_SDA: u8 = 16;
pub const I2C_SCL: u8 = 17;

/// CD driver input; also the receiver selected by jumper J10: C/D receiver
/// (pins 1–2) or SEL receiver (pins 2–3).
pub const OCD_ISEL: u8 = 18;
/// REQ driver input and REQ receiver.
pub const OREQ_IREQ: u8 = 19;
/// MSG driver input and BSY receiver.
pub const OMSG_IBSY: u8 = 20;
/// SEL driver, asserted by driving low (input and enable of the buffer), and
/// RST receiver, enabled by RST itself. Pulled up by 4.7 kΩ.
pub const OSEL_IRST: u8 = 21;
/// IO driver input and IO receiver.
pub const OIO_IIO: u8 = 22;
/// ACK driver input (reaches the bus through jumper J11) and ACK receiver.
pub const OACK_IACK: u8 = 26;
/// BSY driver and role switch, asserted low. Pulled up by 4.7 kΩ.
pub const OBSY: u8 = 27;
/// ATN receiver (enabled while BSY is asserted) and MSG receiver (enabled
/// while BSY is released).
pub const IATN_IMSG: u8 = 28;
