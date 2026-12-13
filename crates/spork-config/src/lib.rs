//! Configuration of the emulator: `spork.toml` (SCF-) and `bluescsi.ini`
//! (CFG-), the settings they produce after presets and precedence rules,
//! image file naming and image discovery
//! (`docs/requirements/configuration-files.md`, CFG- and SCF-).

#![cfg_attr(not(test), no_std)]

pub mod board;
pub mod board_flash;
pub mod card_files;
pub mod card_form;
pub mod convert;
pub mod convert_request;
pub mod discovery;
pub mod form;
pub mod identity;
pub mod image_name;
pub mod ini;
pub mod mode_convert;
pub mod overlay_request;
pub mod quirks;
pub mod rom_drive;
pub mod scf;
pub mod schema;
pub mod settings;
pub mod toml;
pub mod toml_edit;

pub use image_name::{DeviceType, ImageName, NameKind};
pub use ini::Ini;
pub use settings::{Board, Diagnostic, Settings};
