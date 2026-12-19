//! The tape after an unload (TAP-11, TAP-98): the next image of the
//! tape's image directory, or a new empty volume when a full volume was
//! the last one; after the last image of its set a tape the host
//! unloaded stays unloaded (TAP-99).

use spork_config::discovery::{Fs, Path, Slot, Source, following_image, join, split_path};

use crate::name::next_name;
use crate::store::NAME_MAX;

/// What an unloaded tape is replaced with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NextVolume {
    /// Load this image (it may be the current one, for a directory with a
    /// single image).
    Load(Path),
    /// Create this empty image file, then load it (TAP-98).
    Create(Path),
    /// Load the current image again: an image list or the RAW mapping.
    Keep,
    /// Leave the tape unloaded: the host unloaded the last image of its
    /// set (TAP-99).
    Stay,
}

/// The tape that follows the image of `slot` on an unload. The image that
/// sorts next in its directory comes first (TAP-11, CFG-092, CFG-096);
/// after the last one, `create` (a full volume the host wrote, on a file
/// image with `TapeCreateVolumes` set) names a new volume after the
/// current one (TAP-36, TAP-98). Otherwise an unload by the host
/// (`by_host`, LOAD UNLOAD) leaves the tape unloaded (TAP-99), and the
/// eject button wraps the directory to its first image.
pub fn next_volume<F: Fs>(
    fs: &mut F,
    slot: &Slot,
    wide: bool,
    create: bool,
    by_host: bool,
) -> NextVolume {
    if let Some(next) = following_image(fs, slot, wide, false) {
        return NextVolume::Load(next);
    }
    if create {
        if let Some(path) = new_volume(slot) {
            return NextVolume::Create(path);
        }
    }
    if by_host {
        return NextVolume::Stay;
    }
    match following_image(fs, slot, wide, true) {
        Some(first) => NextVolume::Load(first),
        None => NextVolume::Keep,
    }
}

/// The path of the volume following the image of `slot`: its name per
/// TAP-36. A scanned image keeps its ID prefix (`TP` with the ID character
/// and an optional LUN digit, CFG-096), so the new volume belongs to the
/// same ID.
fn new_volume(slot: &Slot) -> Option<Path> {
    let scanned = match slot.source {
        Source::Directory(_) => false,
        Source::Scan => true,
        Source::List(_) | Source::RawFallback | Source::SectorRange => return None,
    };
    let (dir, name) = split_path(&slot.path);
    let keep = if scanned {
        if name.len() > 3 && name[3].is_ascii_digit() {
            4
        } else {
            3
        }
    } else {
        0
    };
    let (prefix, rest) = name.split_at(keep.min(name.len()));
    let mut next = [0u8; NAME_MAX];
    let n = next_name(rest, &mut next)?;
    let mut full = [0u8; NAME_MAX];
    let len = prefix.len() + n;
    if len > NAME_MAX {
        return None;
    }
    full[..prefix.len()].copy_from_slice(prefix);
    full[prefix.len()..len].copy_from_slice(&next[..n]);
    join(dir, &full[..len])
}
