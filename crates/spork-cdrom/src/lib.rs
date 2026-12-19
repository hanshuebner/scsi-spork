//! CD-ROM device personality (`docs/requirements/block-and-optical.md`
//! section 9): single-file images and BIN/CUE discs on one or more data
//! files, data reads in user-data and raw formats, the TOC, disc and track
//! information, sub-channel data, CD audio playback state, tray handling
//! with media events, and the CD mode pages.

#![no_std]
#![allow(async_fn_in_trait)]

pub mod audio;
mod cdrom;
pub mod cue;
pub mod files;
pub mod msf;

pub use audio::{AudioFrame, AudioStatus, Port, Ports};
pub use cdrom::{CdConfig, CdRom, Events, MIN_BUFFER, RAW_SECTOR};
pub use cue::{CueError, CueErrorKind, CueParser, CueSheet, FileType, Track, TrackMode};
pub use files::{CdFiles, Disc, Layout, SingleImage};
