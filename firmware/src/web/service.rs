//! Core 0's side of the web interface: the status snapshot and the jobs
//! core 1 sends, served from the main loop while the bus is free (WEB-3).
//! The SD card and the log ring stay with core 0.

use core::fmt::Write as _;
use core::future::poll_fn;
use core::sync::atomic::Ordering;
use core::task::Poll;

use embassy_futures::block_on;
use embassy_time::Instant;
use heapless::String;
use scsi_target::LogicalUnit;
use spork_fs::{BlockDevice, File, Volume};

use super::{ConfigFile, DONE, Done, JOBS, Job, MAILBOX_BYTES, NOTES, SNAPSHOT, SNAPSHOT_BYTES};
use crate::boot::{Card, SPORK_SLOT_STATS, Targets, on_idle_stack};
use crate::storage::{CardState, SdHandle, SharedCard};
use crate::textlog::{self, log_info, log_warn};
use crate::unit::Unit;

const TOML: &[u8] = b"spork.toml";
const INI: &[u8] = b"bluescsi.ini";
const LOG: &[u8] = b"log.txt";

/// Longest image path shown.
const PATH_BYTES: usize = 64;

/// State only the main task (core 0) uses.
struct Local {
    /// The image path of each ID, as loaded.
    paths: [heapless::Vec<u8, PATH_BYTES>; 8],
    /// The card part of the snapshot and the slot events it reflects.
    card: String<512>,
    card_events: Option<u32>,
    reloads: u32,
}

static mut LOCAL: Local = Local {
    paths: [const { heapless::Vec::new() }; 8],
    card: String::new(),
    card_events: None,
    reloads: 0,
};

fn local() -> &'static mut Local {
    let p = &raw mut LOCAL;
    // SAFETY: the main task alone uses it, and no caller keeps the
    // reference across a call that takes another.
    unsafe { &mut *p }
}

/// Records the image path of `id` when its image is loaded.
pub fn note_image(id: u8, path: &[u8]) {
    if let Some(p) = local().paths.get_mut(usize::from(id)) {
        p.clear();
        let _ = p.extend_from_slice(&path[..path.len().min(PATH_BYTES)]);
    }
}

/// `"` and `\` escaped, control characters and non-ASCII as `?`.
fn json_str(out: &mut impl core::fmt::Write, bytes: &[u8]) {
    let _ = out.write_char('"');
    for &b in bytes {
        let _ = match b {
            b'"' => out.write_str("\\\""),
            b'\\' => out.write_str("\\\\"),
            0x20..=0x7e => out.write_char(char::from(b)),
            _ => out.write_char('?'),
        };
    }
    let _ = out.write_char('"');
}

/// Trailing spaces of an INQUIRY field dropped.
fn trimmed(b: &[u8]) -> &[u8] {
    let end = b
        .iter()
        .rposition(|&c| c != b' ' && c != 0)
        .map_or(0, |i| i + 1);
    &b[..end]
}

fn device_type_name(t: u8) -> &'static str {
    match t {
        0x00 => "disk",
        0x01 => "tape",
        0x05 => "cdrom",
        0x07 => "optical",
        _ => "other",
    }
}

/// What the snapshot shows of the card's registers.
struct CardSummary {
    cid: spork_sd::reg::Cid,
    sectors: u64,
    speed_class: u8,
    uhs_grade: u8,
    high_speed: bool,
    clock_hz: u32,
}

/// The card part: the card, its file system and the configuration files.
async fn card_part(shared: &'static SharedCard, out: &mut String<512>) {
    out.clear();
    let info = match &*shared.borrow() {
        CardState::Ready(card) => {
            let i = card.0.info();
            Some(CardSummary {
                cid: i.cid,
                sectors: i.sectors,
                speed_class: i.speed_class,
                uhs_grade: i.uhs_grade,
                high_speed: i.high_speed,
                clock_hz: i.clock_hz,
            })
        }
        CardState::Absent(_) => None,
    };
    let Some(i) = info else {
        let _ = out.push_str(
            "\"card\":{\"present\":false},\"config\":{\"source\":\"defaults\",\"toml\":false,\"ini\":false}",
        );
        return;
    };
    let _ = write!(out, "\"card\":{{\"present\":true,\"name\":");
    json_str(out, &i.cid.name);
    let _ = write!(
        out,
        ",\"manufacturer\":{},\"bytes\":{},\"speed_class\":{},\"uhs_grade\":{},\
         \"high_speed\":{},\"clock_khz\":{}",
        i.cid.manufacturer,
        i.sectors * 512,
        i.speed_class,
        i.uhs_grade,
        i.high_speed,
        i.clock_hz / 1000
    );
    let mut dev = SdHandle(shared);
    let (toml, ini) = match Volume::mount(&mut dev).await {
        Ok(vol) => {
            let _ = write!(
                out,
                ",\"fs\":\"{}\",\"fs_bytes\":{}}}",
                vol.fs_type().name(),
                vol.size_bytes()
            );
            (
                exists(&vol, &mut dev, TOML).await,
                exists(&vol, &mut dev, INI).await,
            )
        }
        Err(_) => {
            let _ = out.push_str(",\"fs\":null}");
            (false, false)
        }
    };
    let _ = write!(
        out,
        ",\"config\":{{\"source\":\"{}\",\"toml\":{},\"ini\":{}}}",
        if toml {
            "spork.toml"
        } else if ini {
            "bluescsi.ini"
        } else {
            "defaults"
        },
        toml,
        ini
    );
}

async fn exists(vol: &Volume, dev: &mut SdHandle, name: &[u8]) -> bool {
    matches!(vol.lookup(dev, name).await, Ok(Some(e)) if !e.attributes.is_dir())
}

fn targets_part(
    targets: &Targets,
    paths: &[heapless::Vec<u8, PATH_BYTES>],
    out: &mut String<SNAPSHOT_BYTES>,
) {
    let _ = out.push_str("\"targets\":[");
    for (n, (&id, target)) in targets.ids.iter().zip(targets.targets.iter()).enumerate() {
        if n > 0 {
            let _ = out.push_str(",");
        }
        let unit = target.unit();
        let inq = unit.inquiry();
        let (period, offset, width) = target.transfer_mode();
        let _ = write!(
            out,
            "{{\"id\":{},\"type\":\"{}\",\"removable\":{},\"vendor\":",
            id,
            device_type_name(inq.device_type),
            inq.removable
        );
        json_str(out, trimmed(inq.vendor));
        let _ = out.push_str(",\"product\":");
        json_str(out, trimmed(inq.product));
        let _ = out.push_str(",\"revision\":");
        json_str(out, trimmed(inq.revision));
        let _ = out.push_str(",\"image\":");
        if Some(id) == targets.ram_id() {
            json_str(out, b"RAM disk");
        } else {
            json_str(out, paths.get(usize::from(id)).map_or(&[], |p| p));
        }
        match unit {
            Unit::Disk(d) => {
                let _ = write!(
                    out,
                    ",\"block_size\":{},\"bytes\":{}",
                    d.block_size(),
                    d.capacity() * u64::from(d.block_size())
                );
            }
            Unit::Tape(_) => {}
        }
        let _ = write!(
            out,
            ",\"sync\":{{\"period\":{period},\"offset\":{offset},\"width\":{width}}}}}"
        );
    }
    let _ = out.push_str("]");
}

/// Publishes the status snapshot. The card part is read again when the
/// slot saw a removal or reinit, or after a reload.
#[inline(never)]
pub fn publish(card: &Card, targets: &Targets) {
    let events = SPORK_SLOT_STATS[3].load(Ordering::Relaxed)
        + SPORK_SLOT_STATS[4].load(Ordering::Relaxed)
        + local().reloads;
    let shared = card.shared();
    on_idle_stack(None, || {
        let l = local();
        if l.card_events != Some(events) {
            block_on(card_part(shared, &mut l.card));
            l.card_events = Some(events);
        }
        let mut s = String::<SNAPSHOT_BYTES>::new();
        let _ = s.push_str(&l.card);
        let _ = s.push_str(",");
        targets_part(targets, &l.paths, &mut s);
        let st = &SPORK_SLOT_STATS;
        let _ = write!(
            s,
            ",\"slot\":{{\"checks\":{},\"removals\":{},\"reinits\":{}}},\
             \"main_stack_unused\":{},\"published_ms\":{},\"reloads\":{}",
            st[0].load(Ordering::Relaxed),
            st[3].load(Ordering::Relaxed),
            st[4].load(Ordering::Relaxed),
            crate::stack::unused(),
            Instant::now().as_millis(),
            l.reloads
        );
        SNAPSHOT.with(|snap| {
            snap.clear();
            let _ = snap.push_str(&s);
        });
    });
}

/// A job or a log line from core 1 waits.
pub fn pending() -> bool {
    !JOBS.is_empty() || !NOTES.is_empty()
}

/// Resolves when a job or a log line from core 1 arrives.
pub async fn wait() {
    poll_fn(|cx| {
        let job = JOBS.poll_ready_to_receive(cx).is_ready();
        let note = NOTES.poll_ready_to_receive(cx).is_ready();
        if job || note {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await
}

/// Logs the lines from core 1 and runs the waiting job. Called from the
/// main loop while the bus is free; runs to the end before the loop goes
/// on. `true` when the job is a reload: the main loop then reloads the
/// card (`Card::reload`) and calls [`reloaded`].
#[inline(never)]
pub fn serve(card: &mut Card, targets: &mut Targets) -> bool {
    while let Ok(line) = NOTES.try_receive() {
        log_info!("{}", line.as_str());
    }
    let Ok(job) = JOBS.try_receive() else {
        return false;
    };
    // SAFETY: core 0 holds the mailbox from receiving the job until DONE.
    let mb = unsafe { super::mailbox() };
    let done = match job {
        Job::Reload => {
            log_info!("Web interface: reloading the configuration");
            return true;
        }
        Job::Log { from } => {
            let (start, n) = textlog::read_ring(from, mb);
            Done {
                len: n,
                a: start,
                b: start + n as u64,
                ..Done::default()
            }
        }
        job => {
            let shared = card.shared();
            let done = on_idle_stack(None, || block_on(card_job(shared, job, mb)));
            if !done.error.is_empty() {
                log_warn!("Web interface: {}", done.error);
            }
            done
        }
    };
    DONE.signal(done);
    // A changed configuration file shows in the snapshot.
    local().card_events = None;
    publish(card, targets);
    false
}

/// Ends the reload job [`serve`] handed to the main loop.
#[inline(never)]
pub fn reloaded(card: &Card, targets: &Targets) {
    local().reloads += 1;
    publish(card, targets);
    DONE.signal(Done {
        a: targets.ids.len() as u64,
        ..Done::default()
    });
}

fn failed(error: &'static str) -> Done {
    Done {
        error,
        ..Done::default()
    }
}

type FsError = spork_fs::Error<<SdHandle as BlockDevice>::Error>;

async fn card_job(shared: &'static SharedCard, job: Job, mb: &mut [u8]) -> Done {
    let mut dev = SdHandle(shared);
    if !matches!(&*shared.borrow(), CardState::Ready(_)) {
        return failed("no SD card");
    }
    let Ok(vol) = Volume::mount(&mut dev).await else {
        return failed("the SD card has no file system");
    };
    match job {
        Job::LogFile { offset } => match read_tail(&vol, &mut dev, LOG, offset, mb).await {
            Ok(Some((off, size, n))) => Done {
                len: n,
                a: off,
                b: size,
                ..Done::default()
            },
            Ok(None) => failed("no log.txt on the card"),
            Err(_) => failed("reading log.txt failed"),
        },
        Job::ConfigGet(which) => {
            let toml = exists(&vol, &mut dev, TOML).await;
            let ini = exists(&vol, &mut dev, INI).await;
            let file = match which {
                ConfigFile::Toml => toml.then_some((TOML, 1)),
                ConfigFile::Ini => ini.then_some((INI, 2)),
                ConfigFile::Active if toml => Some((TOML, 1)),
                ConfigFile::Active => ini.then_some((INI, 2)),
            };
            let mut done = Done {
                a: u64::from(toml) | u64::from(ini) << 1,
                ..Done::default()
            };
            if let Some((name, code)) = file {
                match read_tail(&vol, &mut dev, name, Some(0), mb).await {
                    Ok(Some((_, _, n))) => {
                        done.len = n;
                        done.b = code;
                    }
                    _ => return failed("reading the configuration failed"),
                }
            }
            done
        }
        Job::ConfigPut { len } => match write_file(&vol, &mut dev, TOML, &mb[..len]).await {
            Ok(()) => {
                log_info!("Web interface: spork.toml saved, {} bytes", len);
                Done::default()
            }
            Err(e) => {
                log_warn!("Writing spork.toml failed: {:?}", e);
                failed("writing spork.toml failed")
            }
        },
        Job::ConfigDelete => match vol.remove(&mut dev, TOML).await {
            Ok(()) | Err(spork_fs::Error::NotFound) => {
                log_info!("Web interface: spork.toml removed");
                Done::default()
            }
            Err(e) => {
                log_warn!("Removing spork.toml failed: {:?}", e);
                failed("removing spork.toml failed")
            }
        },
        Job::Log { .. } | Job::Reload => failed("not a card job"),
    }
}

/// Reads the file `name` from `offset` (the last mailbox-full when `None`)
/// into `buf`: the offset, the file size and the bytes read; `None` when
/// the file is missing.
async fn read_tail(
    vol: &Volume,
    dev: &mut SdHandle,
    name: &[u8],
    offset: Option<u64>,
    buf: &mut [u8],
) -> Result<Option<(u64, u64, usize)>, FsError> {
    let entry = match vol.lookup(dev, name).await {
        Ok(Some(e)) if !e.attributes.is_dir() => e,
        Ok(_) | Err(spork_fs::Error::NotFound) => return Ok(None),
        Err(e) => return Err(e),
    };
    let size = entry.size;
    let off = offset
        .unwrap_or(size.saturating_sub(MAILBOX_BYTES as u64))
        .min(size);
    let n = ((size - off) as usize).min(buf.len());
    let file: File<{ crate::storage::EXTENTS }> = File::open(vol, dev, &entry).await?;
    file.read(dev, off, &mut buf[..n]).await?;
    Ok(Some((off, size, n)))
}

/// Writes `data` as the whole content of the root file `name`, creating it
/// when missing.
async fn write_file(
    vol: &Volume,
    dev: &mut SdHandle,
    name: &[u8],
    data: &[u8],
) -> Result<(), FsError> {
    let len = data.len() as u64;
    let mut entry = match vol.lookup(dev, name).await {
        Ok(Some(mut e)) if !e.attributes.is_dir() => {
            vol.set_size(dev, &mut e, len).await?;
            e
        }
        Ok(Some(_)) => return Err(spork_fs::Error::IsADirectory),
        Ok(None) | Err(spork_fs::Error::NotFound) => {
            vol.create_file(dev, b"/", name, len).await?.entry
        }
        Err(e) => return Err(e),
    };
    vol.set_valid_size(dev, &mut entry, len).await?;
    if len > 0 {
        let file: File<4> = File::open(vol, dev, &entry).await?;
        file.write(dev, 0, data).await?;
    }
    dev.flush().await.map_err(spork_fs::Error::Device)
}
