//! Configuration of the emulator: the `bluescsi.ini` file, the settings it
//! produces after presets and precedence rules, image file naming and image
//! discovery (`docs/requirements/platform-config-initiator.md`, section 1).

#![cfg_attr(not(test), no_std)]

pub mod discovery;
pub mod identity;
pub mod image_name;
pub mod ini;
pub mod settings;

pub use image_name::{DeviceType, ImageName, NameKind};
pub use ini::Ini;
pub use settings::{Board, Diagnostic, Settings};
