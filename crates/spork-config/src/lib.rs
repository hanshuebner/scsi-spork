//! Configuration of the emulator: `spork.toml` (SCF-) and `bluescsi.ini`
//! (CFG-), the settings they produce after presets and precedence rules,
//! image file naming and image discovery
//! (`docs/requirements/platform-config-initiator.md`, section 1;
//! `docs/requirements/new-capabilities.md`, SCF-).

#![cfg_attr(not(test), no_std)]

pub mod convert;
pub mod discovery;
pub mod identity;
pub mod image_name;
pub mod ini;
pub mod quirks;
pub mod scf;
pub mod settings;
pub mod toml;

pub use image_name::{DeviceType, ImageName, NameKind};
pub use ini::Ini;
pub use settings::{Board, Diagnostic, Settings};
