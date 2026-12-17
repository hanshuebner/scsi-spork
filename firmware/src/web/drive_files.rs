//! Core 0's part of the launch drive (USB-50): it measures the files
//! whose source it owns for a snapshot, and renders their sectors between
//! SCSI commands, as it serves the web interface (WEB-3).
//!
//! Core 1 sends a [`Job`] through [`JOBS`]; core 0 answers through
//! [`DONE`] with the job's number, so an answer core 1 stopped waiting
//! for is told apart. A rendered sector goes into [`SECTOR`].

use core::sync::atomic::{AtomicU32, Ordering};

use embassy_futures::block_on;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use spork_fs::{File, Volume};
use spork_launch::{
    Kind, SECTOR as SECTOR_BYTES, Sink, cut_at, cut_note, cut_note_len, cut_search_end,
};

use super::CsCell;
use crate::storage::{CardState, SdHandle, SharedCard};

/// Hash of the board's state as the launch drive shows it (USB-31): the
/// card, the configurations, the images and the targets, without
/// activity counters and bus events. Core 0 sets it with every status
/// snapshot; a change makes a change cycle due.
pub static STATE: AtomicU32 = AtomicU32::new(0);

/// A card configuration file cut at `at` bytes of its `file_size`
/// (USB-15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    pub at: u32,
    pub file_size: u64,
}

/// The card configuration in a snapshot.
#[derive(Clone, Copy, Debug)]
pub struct CardFile {
    pub kind: Kind,
    pub size: u32,
    pub hash: u32,
    pub cut: Option<Cut>,
}

/// The files of core 0 for a snapshot: size and hash.
#[derive(Clone, Copy, Debug)]
pub struct Measured {
    pub board: (u32, u32),
    pub card: Option<CardFile>,
}

pub enum Job {
    Measure,
    /// The sector of `kind` from `offset`; `cut` for a cut card file.
    Render {
        kind: Kind,
        offset: u32,
        cut: Option<Cut>,
    },
}

pub enum Done {
    Measured(Measured),
    /// The sector is in [`SECTOR`]; the file's rendered length.
    Rendered(u32),
}

pub static JOBS: Channel<CriticalSectionRawMutex, (u32, Job), 1> = Channel::new();
pub static DONE: Signal<CriticalSectionRawMutex, (u32, Done)> = Signal::new();
pub static SECTOR: CsCell<[u8; SECTOR_BYTES]> = CsCell::new([0; SECTOR_BYTES]);

const TOML: &[u8] = b"spork.toml";
const INI: &[u8] = b"bluescsi.ini";

/// Runs the waiting job, if any. Called from the main loop while the bus
/// is free.
pub fn serve(shared: &'static SharedCard) {
    let Ok((n, job)) = JOBS.try_receive() else {
        return;
    };
    let done = crate::boot::on_idle_stack(None, || block_on(run(shared, job)));
    DONE.signal((n, done));
}

async fn run(shared: &'static SharedCard, job: Job) -> Done {
    match job {
        Job::Measure => {
            let mut s = Sink::measure();
            let _ = crate::bcf::files::export_to(&mut s);
            Done::Measured(Measured {
                board: (s.len(), s.hash()),
                card: measure_card(shared).await,
            })
        }
        Job::Render { kind, offset, cut } => {
            let mut b = [0u8; SECTOR_BYTES];
            let mut s = Sink::window(&mut b, offset);
            match kind {
                Kind::Board => {
                    let _ = crate::bcf::files::export_to(&mut s);
                }
                Kind::CardToml | Kind::CardIni => render_card(shared, kind, cut, &mut s).await,
                _ => {}
            }
            let n = s.len();
            SECTOR.with(|x| *x = b);
            Done::Rendered(n)
        }
    }
}

async fn mount(shared: &'static SharedCard) -> Option<(Volume, SdHandle)> {
    if !matches!(&*shared.borrow(), CardState::Ready(_)) {
        return None;
    }
    let mut dev = SdHandle(shared);
    let vol = Volume::mount(&mut dev).await.ok()?;
    Some((vol, dev))
}

/// The card configuration source (USB-15): `spork.toml`, else
/// `bluescsi.ini`; its size in the snapshot, cut when the file is over
/// 64 KiB.
async fn measure_card(shared: &'static SharedCard) -> Option<CardFile> {
    let (vol, mut dev) = mount(shared).await?;
    let mut found = None;
    for (name, kind) in [(TOML, Kind::CardToml), (INI, Kind::CardIni)] {
        if let Ok(Some(e)) = vol.lookup(&mut dev, name).await
            && !e.attributes.is_dir()
        {
            found = Some((e, kind));
            break;
        }
    }
    let (e, kind) = found?;
    let hash = (e.size as u32)
        ^ u32::from(e.modified.date) << 16
        ^ u32::from(e.modified.time)
        ^ (e.size >> 32) as u32;
    let Some(end) = cut_search_end(e.size) else {
        return Some(CardFile {
            kind,
            size: e.size as u32,
            hash,
            cut: None,
        });
    };
    let mut tail = [0u8; SECTOR_BYTES];
    let start = end - SECTOR_BYTES as u32;
    let file: File<{ crate::storage::EXTENTS }> = File::open(&vol, &mut dev, &e).await.ok()?;
    file.read(&mut dev, u64::from(start), &mut tail)
        .await
        .ok()?;
    let at = cut_at(&tail, start);
    Some(CardFile {
        kind,
        size: at + cut_note_len(e.size),
        hash,
        cut: Some(Cut {
            at,
            file_size: e.size,
        }),
    })
}

/// The bytes of the card file of `kind` in the window of `s`; nothing
/// when it has become unreadable, so the sector reads as padding.
async fn render_card(shared: &'static SharedCard, kind: Kind, cut: Option<Cut>, s: &mut Sink<'_>) {
    let Some((vol, mut dev)) = mount(shared).await else {
        return;
    };
    let name = if kind == Kind::CardToml { TOML } else { INI };
    let Ok(Some(e)) = vol.lookup(&mut dev, name).await else {
        return;
    };
    let Ok(file) = File::<{ crate::storage::EXTENTS }>::open(&vol, &mut dev, &e).await else {
        return;
    };
    let offset = s.start();
    let limit = cut.map_or(e.size, |c| u64::from(c.at)).min(e.size);
    let n = limit
        .saturating_sub(u64::from(offset))
        .min(SECTOR_BYTES as u64) as usize;
    let mut buf = [0u8; SECTOR_BYTES];
    if n > 0 {
        if file
            .read(&mut dev, u64::from(offset), &mut buf[..n])
            .await
            .is_err()
        {
            return;
        }
        s.skip_to(offset);
        s.bytes(&buf[..n]);
    }
    if let Some(c) = cut {
        s.skip_to(c.at);
        cut_note(s, c.file_size);
    }
}

/// A job from core 1 waits.
pub fn pending() -> bool {
    !JOBS.is_empty()
}

/// The next job number of core 1.
pub fn next_job() -> u32 {
    static N: AtomicU32 = AtomicU32::new(0);
    N.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
}
