//! The SD card protocol: CRCs, command frames and responses, card
//! registers, and card initialization and block access over the
//! [`card::SdBus`] trait, which the firmware implements with PIO and DMA.

#![no_std]

pub mod card;
pub mod cmd;
pub mod crc;
pub mod reg;

#[cfg(test)]
mod sim;

pub use card::{BusError, Card, CardInfo, Error, SdBus};
