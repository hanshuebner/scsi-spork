//! Removable media on the card: per SCSI ID the image a target holds and
//! how discovery found it, the image lists (CFG-095), moving to the next
//! image after an eject and to the first after a reset (DSK-80, CDR-61,
//! CDR-66, TAP-11), the disks' events, and the eject buttons (DSK-84,
//! PLT-091). Runs between commands, from the flash on the RP2350
//! (`memory/rp2350.x`).

use scsi_target::Target;
use spork_config::DeviceType;
use spork_config::discovery::{
    ImageLists, Moved, Path, Slot, Source, first_in_set, next_in_set, split_path,
};
use spork_disk::eject::Press;
use spork_fs::{CardFs, Volume};
use spork_log::Text;

use crate::storage::SdHandle;
use crate::textlog::{log_info, log_warn};
use crate::unit::{DiskUnit, Unit};

/// How a held image was found: [`Source`] without the directory, which
/// is the directory of the image's path.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Directory,
    List(u8),
    Scan,
    Raw,
    SectorRange,
}

/// The image a target holds.
struct Holding {
    path: Path,
    kind: Kind,
    device_type: DeviceType,
    block_size: u32,
    /// The image is the first of its set (CDR-66).
    first: bool,
}

impl Holding {
    fn of(slot: &Slot, first: bool) -> Self {
        Holding {
            path: slot.path.clone(),
            kind: match slot.source {
                Source::Directory(_) => Kind::Directory,
                Source::List(i) => Kind::List(i as u8),
                Source::Scan => Kind::Scan,
                Source::RawFallback => Kind::Raw,
                Source::SectorRange => Kind::SectorRange,
            },
            device_type: slot.device_type,
            block_size: slot.block_size,
            first,
        }
    }

    fn slot(&self) -> Slot {
        let source = match self.kind {
            Kind::Directory => {
                let (dir, _) = split_path(&self.path);
                Source::Directory(Path::from_slice(dir).unwrap_or_default())
            }
            Kind::List(i) => Source::List(usize::from(i)),
            Kind::Scan => Source::Scan,
            Kind::Raw => Source::RawFallback,
            Kind::SectorRange => Source::SectorRange,
        };
        Slot {
            path: self.path.clone(),
            device_type: self.device_type,
            block_size: self.block_size,
            source,
            rom: false,
        }
    }
}

struct Media {
    card: Option<(Volume, SdHandle)>,
    held: [Option<Holding>; 8],
    lists: ImageLists,
    /// The IDs with an image switch (DSK-120).
    switched: u8,
}

/// The image paths of the LUNs 1 to 7 being served (SCF-71), for their
/// geometry files (SAS-3a); in the main RAM, apart from [`MEDIA`].
static mut LUN_PATHS: [Option<(u8, u8, Path)>; spork_config::settings::LUN_POOL] =
    [const { None }; spork_config::settings::LUN_POOL];

fn lun_paths() -> &'static mut [Option<(u8, u8, Path)>; spork_config::settings::LUN_POOL] {
    // SAFETY: as for `media`: the targets task is the only user, one
    // command or step at a time.
    #[allow(static_mut_refs, reason = "the one user, see above")]
    unsafe {
        &mut LUN_PATHS
    }
}

#[cfg_attr(feature = "rp2040", unsafe(link_section = ".scratch_data"))]
static mut MEDIA: Media = Media {
    card: None,
    held: [const { None }; 8],
    lists: ImageLists::new(),
    switched: 0,
};

fn media() -> &'static mut Media {
    // SAFETY: the targets task is the only user, one command or step
    // between commands at a time, and holds no reference across calls.
    unsafe { &mut *(&raw mut MEDIA).cast::<Media>() }
}

/// The card and volume the images are on; `None` without a card.
pub fn set_card(card: Option<(Volume, SdHandle)>) {
    media().card = card;
}

pub fn card() -> Option<(Volume, SdHandle)> {
    media().card
}

/// The image lists, which the settings of a load fill.
pub fn lists() -> &'static mut ImageLists {
    &mut media().lists
}

/// Records the IDs whose image the image switch selects (DSK-120).
pub fn set_switched(ids: u8) {
    media().switched = ids;
}

/// Records the image a target loaded from the configuration: the first
/// of its set.
pub fn remember(id: u8, slot: &Slot) {
    if let Some(h) = media().held.get_mut(usize::from(id)) {
        *h = Some(Holding::of(slot, true));
    }
}

/// Records the image of LUN `lun` (1 to 7) of `id` (SCF-71).
pub fn remember_lun(id: u8, lun: u8, slot: &Slot) {
    let luns = lun_paths();
    if let Some(free) = luns
        .iter_mut()
        .find(|l| l.as_ref().is_none_or(|l| (l.0, l.1) == (id, lun)))
    {
        *free = Some((id, lun, slot.path.clone()));
    }
}

/// The image path of LUN `lun` of `id`: the held image for LUN 0.
pub fn image_path(id: u8, lun: u8) -> Option<&'static Path> {
    let m = media();
    if lun == 0 {
        m.held.get(usize::from(id))?.as_ref().map(|h| &h.path)
    } else {
        lun_paths()
            .iter()
            .flatten()
            .find(|l| (l.0, l.1) == (id, lun))
            .map(|l| &l.2)
    }
}

/// Records the image a target moved to.
pub fn moved(id: u8, slot: &Slot, first: bool) {
    if let Some(h) = media().held.get_mut(usize::from(id)) {
        *h = Some(Holding::of(slot, first));
    }
    crate::web::note_image(id, slot);
}

/// The image target `id` holds.
pub fn slot(id: u8) -> Option<Slot> {
    media()
        .held
        .get(usize::from(id))?
        .as_ref()
        .map(Holding::slot)
}

/// Forgets the images of the IDs outside `ids`.
pub fn retain(ids: u16) {
    for (id, h) in media().held.iter_mut().enumerate() {
        if ids & 1 << id == 0 {
            *h = None;
        }
    }
}

/// The image after the one target `id` holds (DSK-80, CDR-61, TAP-11);
/// `None` keeps it.
#[inline(never)]
pub fn next(id: u8) -> Option<Moved> {
    let m = media();
    let (vol, card) = m.card?;
    // An eject keeps the image the switch selects (DSK-122).
    if m.switched & 1 << (id & 7) != 0 {
        return None;
    }
    let slot = m.held.get(usize::from(id))?.as_ref()?.slot();
    let mut fs = CardFs::new(card, vol);
    next_in_set(&mut fs, &m.lists, id, &slot, false)
}

/// The first image of the set of target `id` when it holds another one
/// (CDR-66).
#[inline(never)]
pub fn first(id: u8) -> Option<Slot> {
    let m = media();
    let held = m.held.get(usize::from(id))?.as_ref()?;
    if held.first {
        return None;
    }
    let (vol, card) = m.card?;
    let slot = held.slot();
    let mut fs = CardFs::new(card, vol);
    first_in_set(&mut fs, &m.lists, id, &slot, false)
}

/// The geometry file of `image` (SAS-3a): its path with
/// `.geometry.txt` appended.
fn geometry_path(
    image: &[u8],
) -> Option<heapless::Vec<u8, { spork_config::discovery::PATH_MAX + 16 }>> {
    let mut p = heapless::Vec::new();
    p.extend_from_slice(image).ok()?;
    p.extend_from_slice(b".geometry.txt").ok()?;
    Some(p)
}

/// The geometry stored with `image` (SAS-3a), `None` without a readable
/// file. Out of line, on the idle stack.
#[inline(never)]
pub fn load_geometry(
    vol: Volume,
    card: SdHandle,
    image: &[u8],
) -> Option<spork_disk::HostGeometry> {
    use spork_config::mode_convert::Files as _;
    crate::boot::on_idle_stack(None, || {
        let path = geometry_path(image)?;
        let mut text = [0u8; spork_disk::sasi::TEXT_MAX];
        let mut fs = CardFs::new(card, vol);
        let n = fs.read(&path, &mut text).ok()??;
        let g = spork_disk::HostGeometry::from_text(&text[..n]);
        if g.is_none() {
            log_warn!("{}: no geometry in it, ignored", Text(&path));
        }
        g
    })
}

/// Stores the geometry the host set on disk `id` next to its image
/// (SAS-3a).
#[inline(never)]
fn store_geometry(d: &DiskUnit, id: u8, lun: u8) {
    use spork_config::mode_convert::Files as _;
    let Some(g) = d.host_geometry() else { return };
    let Some((vol, card)) = card() else { return };
    let Some(image) = image_path(id, lun) else {
        return;
    };
    let Some(path) = geometry_path(image) else {
        return;
    };
    crate::boot::on_idle_stack(None, || {
        let mut text = [0u8; spork_disk::sasi::TEXT_MAX];
        let n = g.to_text(&mut text);
        let mut fs = CardFs::new(card, vol);
        match fs.write(&path, &text[..n]) {
            Ok(()) => log_info!(
                "SCSI ID {}: geometry {} cylinders, {} heads, {} sectors stored in {}",
                id,
                g.cylinders,
                g.heads,
                g.sectors,
                Text(&path)
            ),
            Err(_) => log_warn!("SCSI ID {}: writing {} failed", id, Text(&path)),
        }
    });
}

/// Acts on what happened in a disk (DSK-52, DSK-80, DSK-84): logs, and
/// mounts the next image of its set after an eject, so that closing the
/// tray presents it.
#[inline(never)]
pub fn disk_events(d: &mut DiskUnit, id: u8, lun: u8, events: spork_disk::Events) {
    if events.geometry_set {
        store_geometry(d, id, lun);
    }
    if events.geometry_mismatch {
        log_warn!(
            "SCSI ID {}: the capacity is not a whole number of cylinders of the reported geometry",
            id
        );
    }
    if events.eject_prevented {
        log_info!("ID {}: eject prevented by the host", id);
    }
    if !events.ejected {
        return;
    }
    // A LUN from 1 to 7 has no image list; its medium stays out.
    if lun != 0 {
        log_info!("SCSI ID {} LUN {}: medium ejected", id, lun);
        return;
    }
    log_info!("SCSI ID {}: medium ejected", id);
    crate::led::eject(id);
    let Some(m) = crate::boot::on_idle_stack(Some("Choosing the next image"), || next(id)) else {
        return;
    };
    mount(d, id, &m.slot, m.first);
}

/// Puts the image of `slot` into disk `id`; an image that does not open
/// leaves the one before.
#[inline(never)]
fn mount(d: &mut DiskUnit, id: u8, slot: &Slot, first: bool) {
    let vol = card().map(|(v, _)| v);
    let handle = card().map(|(_, c)| c);
    let Some(handle) = handle else { return };
    let img = crate::boot::on_idle_stack(Some("Opening the next image"), || {
        embassy_futures::block_on(crate::boot::open(vol.as_ref(), handle, slot))
    });
    if let Some(img) = img {
        log_info!("SCSI ID {}: next image {}", id, Text(&slot.path));
        // The image before frees its overlay slot first.
        d.replace_image(None);
        let config = *d.config();
        let img = crate::boot::with_overlay(vol.as_ref(), handle, slot, img, &config);
        d.replace_image(Some(img));
        moved(id, slot, first);
        if d.config().sasi.is_some() {
            let g = vol.and_then(|v| load_geometry(v, handle, &slot.path));
            d.set_host_geometry(g);
        }
    }
}

/// The bus was reset: each disk of `ids` whose image is not the one of
/// the image switch's position changes to it (DSK-123).
#[inline(never)]
pub fn follow_switch(targets: &mut [Target<Unit>], ids: u8) {
    let Some(closed) = crate::buttons::image_switch() else {
        return;
    };
    for t in targets.iter_mut() {
        let (id, lun) = (t.id(), t.lun());
        if lun != 0 || id > 7 || ids & 1 << id == 0 {
            continue;
        }
        let Unit::Disk(d) = t.unit_mut() else {
            continue;
        };
        let Some(held) = slot(id) else { continue };
        let index = usize::from(closed);
        if held.source == Source::List(index) {
            continue;
        }
        let Some(path) = media()
            .lists
            .entries(id)
            .find(|e| e.0 == index)
            .and_then(|(_, p)| Path::from_slice(p).ok())
        else {
            continue;
        };
        log_info!(
            "SCSI ID {}: image switch {}",
            id,
            if closed { "closed" } else { "open" }
        );
        let to = Slot {
            path,
            source: Source::List(index),
            ..held
        };
        mount(d, id, &to, !closed);
    }
}

/// Button `button` (1 or 2) was pressed: every target whose mask holds it
/// toggles its medium (DSK-84, PLT-091, TAP-9), and acts on the result.
#[inline(never)]
pub fn eject_button(targets: &mut [Target<Unit>], masks: &[u8; 8], button: u8, press: Press) {
    let long = press == Press::Long;
    let mut any = false;
    for t in targets.iter_mut() {
        let id = t.id();
        if masks[usize::from(id) & 7] & button == 0 {
            continue;
        }
        any = true;
        match t.unit_mut() {
            Unit::Disk(d) => d.eject_button(long),
            Unit::Cd(c) => c.eject_button(long),
            Unit::Tape(tape) => {
                if tape.is_ejected() {
                    tape.load();
                } else {
                    tape.eject();
                }
            }
            Unit::Printer(_) => {}
            #[cfg(feature = "rp2350")]
            Unit::Net(_) => {}
        }
        let lun = t.lun();
        t.unit_mut().after_command(id, lun);
    }
    if !any {
        log_info!(
            "Eject button {} pressed, but no drives with EjectButton={} setting found!",
            button,
            button
        );
    }
}
