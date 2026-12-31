//! Web simulator: a host program that serves the firmware's web page
//! (`firmware/src/web/index.html`, read from disk on every request) and
//! the JSON API of `firmware/src/web/http.rs` from a simulated board, so
//! the page can be worked on in a desktop browser without a board.
//!
//! The answers are built with the crates the firmware uses: the status
//! JSON with `spork-web`, the configuration schema, parser, format-
//! preserving editor, validation messages and models with `spork-config`,
//! and the RAM log with `spork-log`. The board around them (SD card,
//! targets, activity, WiFi, restarts, the link) is simulated and driven
//! from the control page `/sim` and its `POST /sim/...` endpoints
//! (`docs/testing/web-simulator.md`).

pub mod card;
pub mod files;
pub mod http;
pub mod initiator;
pub mod jobs;
pub mod json;
pub mod rom;
pub mod sim;
pub mod update;

use std::path::PathBuf;

/// The chip whose resources the simulator reproduces (WEB-1, WEB-16,
/// BCF-48, WEB-56).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    Rp2040,
    Rp2350,
}

impl Chip {
    pub fn name(self) -> &'static str {
        match self {
            Chip::Rp2040 => "RP2040",
            Chip::Rp2350 => "RP2350",
        }
    }

    pub fn clock_khz(self) -> u32 {
        match self {
            Chip::Rp2040 => 200_000,
            Chip::Rp2350 => 150_000,
        }
    }

    /// The RAM disk buffer, the region of BCF-48 (BCF-41).
    pub fn ramdisk_max(self) -> u32 {
        match self {
            Chip::Rp2040 => 64 * 1024,
            Chip::Rp2350 => 128 * 1024,
        }
    }

    /// The core-0 mailbox (WEB-56): request bodies and answers.
    pub fn mailbox(self) -> usize {
        match self {
            Chip::Rp2040 => 8 * 1024,
            Chip::Rp2350 => 16 * 1024,
        }
    }

    /// The disks' transfer buffer, whose halves hold the texts of the
    /// SD card tab's jobs.
    pub fn transfer(self) -> usize {
        match self {
            Chip::Rp2040 => 8 * 1024,
            Chip::Rp2350 => 32 * 1024,
        }
    }

    /// HTTP workers of the USB link (WEB-16).
    pub fn usb_workers(self) -> usize {
        match self {
            Chip::Rp2040 => 2,
            Chip::Rp2350 => 4,
        }
    }

    /// The size of the region in words, as the firmware's messages say it.
    pub fn region_words(self) -> &'static str {
        match self {
            Chip::Rp2040 => "64 KiB",
            Chip::Rp2350 => "128 KiB",
        }
    }
}

/// The link the page is served over (WEB-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// The USB network link: no password (WEB-24).
    Usb,
    /// WiFi: two workers, and every request needs the board's
    /// `[web] password` (WEB-16, WEB-32).
    Wifi,
}

/// How the simulator starts.
#[derive(Clone, Debug)]
pub struct Options {
    pub chip: Chip,
    /// The module has a WiFi chip (Pico W, Pico 2 W).
    pub wifi_chip: bool,
    /// The board has an SCA connector (WEB-108b).
    pub sca: bool,
    /// The image switch: closed or open; `None` without its input
    /// (DSK-120).
    pub switch: Option<bool>,
    pub link: Link,
    pub scenario: String,
    /// Serves CD-ROM images too, which the firmware lists as not served
    /// yet.
    pub all_devices: bool,
    /// Writes the card and the board configuration here, and reads them
    /// back at start when present.
    pub state: Option<PathBuf>,
    /// The page served at `/`.
    pub page: PathBuf,
    /// Workers; 0 takes the chip's count for the link.
    pub workers: usize,
    /// The board configuration text the board starts with.
    pub board: Option<Vec<u8>>,
    /// The address the status reports as `network.ip`; the page falls
    /// back to it when its host name stops answering (WEB-62). Empty
    /// takes the address and port the simulator listens on.
    pub device_ip: String,
    /// Seed of the simulator's random numbers; 0 takes the clock.
    pub seed: u64,
    /// Initiator mode (WEB-176): `Some(auto)` runs it instead of targets.
    pub initiator: Option<bool>,
    /// The answer to the update question (WEB-172i) the board starts
    /// with; `None` leaves it to the stored configuration.
    pub update_check: Option<bool>,
    /// The firmware version the board reports; `None` is a development
    /// build. For pictures that show a release.
    pub version: Option<String>,
    /// Initiator mode's clock stands still at this many milliseconds, for
    /// a picture of a copy that runs.
    pub initiator_at: Option<u64>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            chip: Chip::Rp2350,
            wifi_chip: true,
            sca: false,
            switch: Some(false),
            link: Link::Usb,
            scenario: "disks".into(),
            all_devices: false,
            state: None,
            page: default_page(),
            workers: 0,
            board: None,
            device_ip: String::new(),
            seed: 0,
            update_check: None,
            version: None,
            initiator_at: None,
            initiator: None,
        }
    }
}

/// `firmware/src/web/index.html` of the checkout the simulator was built
/// from.
pub fn default_page() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../firmware/src/web/index.html")
}
