//! Core 0's side of the conversion dialog and the Images sub-tab
//! (WEB-145, WEB-146, WEB-164 to WEB-171): each request is one job, its
//! query string at the start of the mailbox and its body behind it, run
//! between SCSI commands with the shared logic of `spork-config`.

use core::fmt::Write as _;

use embassy_futures::block_on;
use spork_config::card_files::{self, Open};
use spork_config::discovery::{PATH_MAX, Path, Slot, split_path};
use spork_config::mode_convert::{self, Files as _};
use spork_config::settings::Settings;
use spork_config::toml::Document;
use spork_fs::{CardFs, File, FsType, Volume};
use spork_web::{query, upload};

use super::{Done, FORMATTED};
use crate::bcf::SliceWriter;
use crate::storage::{CardState, SdHandle, SharedBuffer, SharedCard};
use crate::textlog::{log_info, log_warn};

/// What a request asks of core 0.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Api {
    /// A page of the start-up's plan (WEB-145).
    ConvertPlan,
    /// A plan, computed in the start-up after a restart (SCF-81).
    ConvertAsk,
    ConvertRun,
    ConvertRetry,
    List,
    Download,
    UploadState,
    Cancel,
    Rename,
    Delete,
    Mkdir,
    Rom,
    /// `POST /api/overlay?path=…&action=…[&to=…]` (WEB-175).
    Overlay,
    /// `GET /api/firmware/check` (WEB-172f).
    FirmwareCheck,
    /// `POST /api/firmware/install` (WEB-172f).
    FirmwareInstall,
    /// `POST /api/firmware/cancel` (WEB-172f).
    FirmwareCancel,
}

/// A failure whose JSON `{"error":"…"}` is in the mailbox.
fn fail(mb: &mut [u8], args: core::fmt::Arguments<'_>) -> Done {
    let mut msg = heapless::String::<256>::new();
    let _ = msg.write_fmt(args);
    let mut w = SliceWriter { buf: mb, len: 0 };
    let _ = w.write_str("{\"error\":");
    spork_web::json::string(&mut w, msg.as_bytes());
    let _ = w.write_str("}");
    Done {
        error: FORMATTED,
        len: w.len,
        ..Done::default()
    }
}

fn ok(mb: &mut [u8], args: core::fmt::Arguments<'_>) -> Done {
    let mut w = SliceWriter { buf: mb, len: 0 };
    let _ = w.write_fmt(args);
    Done {
        len: w.len,
        ..Done::default()
    }
}

/// A decoded query value as a path with a leading `/`.
fn path_of(q: &[u8], key: &[u8]) -> Option<Path> {
    let mut buf = [0u8; PATH_MAX];
    let v = query::text(q, key, &mut buf)?;
    let mut p = Path::new();
    if v.first() != Some(&b'/') {
        p.push(b'/').ok()?;
    }
    p.extend_from_slice(v).ok()?;
    while p.len() > 1 && p.last() == Some(&b'/') {
        p.pop();
    }
    Some(p)
}

/// Memory a job may use besides the mailbox: on the RP2350 the disks'
/// transfer buffer, since the job runs on the PHY's chunk buffers as its
/// stack; on the RP2040, whose jobs run on the main stack, the whole idle
/// region.
fn work_area() -> &'static mut [u8] {
    #[cfg(feature = "rp2350")]
    // SAFETY: a job runs between commands; no disk runs a command while
    // it uses the buffer.
    unsafe {
        SharedBuffer::transfer_scratch()
    }
    #[cfg(feature = "rp2040")]
    // SAFETY: as above, and no bus phase runs.
    unsafe {
        SharedBuffer::scratch()
    }
}

/// An unfinished upload of this power-up (WEB-170, OQ-WEB-20).
struct Upload {
    path: Path,
    received: u64,
    size: u64,
    /// When its first piece arrived, in ms since start-up.
    started: u64,
}

static mut UPLOADS: [Option<Upload>; 4] = [const { None }; 4];

fn uploads() -> &'static mut [Option<Upload>; 4] {
    let p = &raw mut UPLOADS;
    // SAFETY: the main task alone uses it, one job at a time.
    unsafe { &mut *p }
}

/// The `.part` file of the upload being written, open from piece to
/// piece (WEB-170): its mapping and the volume it is on.
struct PartFile {
    path: Path,
    vol: Volume,
    file: File<{ crate::storage::EXTENTS }>,
}

static mut PART: Option<PartFile> = None;

fn part_file() -> &'static mut Option<PartFile> {
    let p = &raw mut PART;
    // SAFETY: the main task alone uses it, one job at a time.
    unsafe { &mut *p }
}

/// Closes the open `.part` file and the file being downloaded; the next
/// piece maps it again.
pub fn forget_part() {
    *part_file() = None;
    *read_file() = None;
}

/// The file being downloaded, open from piece to piece (WEB-171a): the
/// next piece of the same path is read without mounting the volume and
/// looking the path up again.
struct ReadFile {
    path: Path,
    size: u64,
    file: File<{ crate::storage::EXTENTS }>,
}

static mut READ: Option<ReadFile> = None;

fn read_file() -> &'static mut Option<ReadFile> {
    let p = &raw mut READ;
    // SAFETY: the main task alone uses it, one job at a time.
    unsafe { &mut *p }
}

/// Forgets the uploads after a card change (WEB-170).
pub fn card_changed() {
    forget_part();
    for u in uploads().iter_mut() {
        *u = None;
    }
}

/// Runs a request; `mb[..qlen]` holds its query. Each request runs in a function of its own (kept out of
/// line), so the stack holds only the frame of the one that runs.
pub fn serve(shared: &'static SharedCard, api: Api, mb: &mut [u8], qlen: usize) -> Done {
    // `service::serve` runs a conversion's plan and run itself, outside
    // the frames of the other jobs (PLT-154).
    if matches!(api, Api::ConvertPlan | Api::ConvertAsk | Api::ConvertRun) {
        return fail(mb, format_args!("a conversion runs on its own path"));
    }
    if matches!(
        api,
        Api::FirmwareCheck | Api::FirmwareInstall | Api::FirmwareCancel
    ) {
        return firmware(shared, api, mb);
    }
    if !matches!(&*shared.borrow(), CardState::Ready(_)) {
        return fail(mb, format_args!("no SD card"));
    }
    // Another file operation can rename or remove the `.part` file, or
    // change the file being downloaded.
    if !matches!(api, Api::List | Api::Download | Api::UploadState) {
        forget_part();
    }
    let mut dev = SdHandle(shared);
    let mut q = [0u8; 512];
    let qn = qlen.min(q.len());
    q[..qn].copy_from_slice(&mb[..qn]);
    let q = &q[..qn];
    if api == Api::Download
        && let Some(d) = download_open(&mut dev, q, mb)
    {
        return d;
    }
    let Ok(vol) = block_on(Volume::mount(&mut dev)) else {
        return fail(mb, format_args!("the SD card has no file system"));
    };
    match api {
        Api::List => list(vol, dev, q, mb),
        Api::Download => download(vol, dev, q, mb),
        Api::Rom => rom(vol, dev, q, mb),
        Api::Overlay => overlay(vol, dev, q, mb),
        _ => {
            if let Some(why) = busy() {
                return fail(mb, format_args!("{why}"));
            }
            match api {
                Api::UploadState => upload_state(q, mb),
                Api::Cancel => cancel(vol, dev, q, mb),
                Api::Rename => rename(vol, dev, q, mb),
                Api::Delete => delete(vol, dev, q, mb),
                _ => mkdir(vol, dev, q, mb),
            }
        }
    }
}

/// Runs a conversion's plan or run (WEB-145, WEB-146) on the stack it is
/// called on: both switch to the idle region as their stack themselves.
/// Kept apart from [`serve`], so the main stack's deepest path does not
/// run through the listing's or the journal completion's frames
/// (PLT-154).
#[inline(never)]
pub fn serve_convert(
    shared: &'static SharedCard,
    api: Api,
    mb: &mut [u8],
    qlen: usize,
) -> (Done, bool) {
    if !matches!(&*shared.borrow(), CardState::Ready(_)) {
        return (fail(mb, format_args!("no SD card")), false);
    }
    forget_part();
    if api == Api::ConvertRetry {
        // WEB-146: the start-up after the restart completes the journal.
        if !crate::convert::journal_stuck() {
            return (
                fail(mb, format_args!("no conversion journal to complete")),
                false,
            );
        }
        crate::convert::try_again();
        return (ok(mb, format_args!("{{\"restarting\":true}}")), true);
    }
    let mut q = [0u8; 512];
    let qn = qlen.min(q.len());
    q[..qn].copy_from_slice(&mb[..qn]);
    if !has_file_system(shared) {
        return (
            fail(mb, format_args!("the SD card has no file system")),
            false,
        );
    }
    convert(shared, api, &q[..qn], mb)
}

/// The card mounts: a frame of its own, off the conversion's path
/// (PLT-154).
#[inline(never)]
fn has_file_system(shared: &'static SharedCard) -> bool {
    block_on(Volume::mount(&mut SdHandle(shared))).is_ok()
}

/// Why file operations wait (WEB-146, WEB-167).
fn busy() -> Option<&'static str> {
    if crate::convert::journal_stuck() {
        return Some("a conversion journal is on the card; complete it first");
    }
    if crate::bcf::raw_active() {
        return Some("a RAW mapping of the card is presented (CFG-111)");
    }
    if crate::romdrive::busy() {
        return Some("the ROM drive is being programmed from the card");
    }
    None
}

/// The conversion dialog's requests (WEB-145, WEB-146): a plan or a run,
/// each carried out by the start-up after a restart (`true`), and the
/// pages of the start-up's plan.
#[inline(never)]
fn convert(shared: &'static SharedCard, api: Api, q: &[u8], mb: &mut [u8]) -> (Done, bool) {
    use spork_config::settings::CardMode;
    let target = match query::raw(q, b"to").next() {
        Some(b"native") => CardMode::Native,
        Some(b"compatible") => CardMode::Compatible,
        _ => return (fail(mb, format_args!("to=native or to=compatible")), false),
    };
    // The fingerprint of the plan the page shows (SCF-81).
    let shown = query::number(q, b"fingerprint").and_then(|f| u32::try_from(f).ok());
    if api == Api::ConvertPlan {
        let from = query::number(q, b"from").unwrap_or(0) as usize;
        return match crate::convert::page(shared, target, shown, from, mb) {
            Ok(n) => (
                Done {
                    len: n,
                    ..Done::default()
                },
                false,
            ),
            Err(e) => (fail(mb, format_args!("{e}")), false),
        };
    }
    let run = if api == Api::ConvertRun {
        match shown {
            Some(s) => Some(s),
            None => {
                return (
                    fail(mb, format_args!("fingerprint= names the plan shown")),
                    false,
                );
            }
        }
    } else {
        None
    };
    let mut keep_buf = [[0u8; 96]; 8];
    let mut keep: heapless::Vec<&[u8], 8> = heapless::Vec::new();
    for (v, buf) in query::raw(q, b"keep").zip(keep_buf.iter_mut()) {
        if let Some(d) = query::decode(v, buf) {
            let _ = keep.push(d);
        }
    }
    let req = crate::convert::Request {
        target,
        keep_protocol: query::raw(q, b"keep-protocol").next() == Some(b"1"),
        keep_names: &keep,
    };
    let r = crate::boot::on_idle_stack(None, || crate::convert::request(shared, &req, run, false));
    match r {
        Ok(()) => (ok(mb, format_args!("{{\"restarting\":true}}")), true),
        Err(e) => (fail(mb, format_args!("{e}")), false),
    }
}

/// The card configuration's settings and the images open now, for the
/// mapping and the in-use rules.
fn with_settings<R>(
    vol: Volume,
    dev: SdHandle,
    text: &mut [u8],
    doc: &mut [u8],
    slots: &mut [Option<Slot>; 16],
    f: impl FnOnce(&Settings<'_>, &[u8], &Open<'_>) -> R,
) -> R {
    let mut fs = CardFs::new(dev, vol);
    let n = fs
        .read(mode_convert::CONFIG, text)
        .ok()
        .flatten()
        .unwrap_or(0);
    let n = n.min(doc.len());
    doc[..n].copy_from_slice(&text[..n]);
    let d = Document::parse(&mut doc[..n], |_| {});
    let s = Settings::from_toml_with(&d, crate::BOARD, crate::bcf::board(), crate::HW, |_| {});
    let mut answers = 0u16;
    super::service::open_slots(slots, &mut answers);
    let open = Open { slots, answers };
    f(&s, &text[..n], &open)
}

/// Bytes the listing keeps for the open images' slots.
const SLOTS_BYTES: usize = core::mem::size_of::<[Option<Slot>; 16]>() + 8;

/// One packed listing entry: name length, flags (bit 0 folder, 1
/// read-only, 2 hidden), size, name.
const ENTRY_HEAD: usize = 10;

/// The folder flag and the name of the packed entry at `i`.
fn name_at(names: &[u8], i: u16) -> (bool, &[u8]) {
    let i = usize::from(i);
    let n = usize::from(names[i]);
    (names[i + 1] & 1 != 0, &names[i + 10..i + 10 + n])
}

/// `GET /api/files?dir=…&from=…&hidden=1` (WEB-164, WEB-165): folders
/// first, each group in the name order of CFG-091, 128 per page.
#[inline(never)]
fn list(vol: Volume, dev: SdHandle, q: &[u8], mb: &mut [u8]) -> Done {
    let dir = path_of(q, b"dir").unwrap_or_else(|| Path::from_slice(b"/").unwrap_or_default());
    let from = query::number(q, b"from").unwrap_or(0) as usize;
    let hidden = query::raw(q, b"hidden").next() == Some(b"1");
    let region = work_area();
    // The open images' slots at the end of the area, off the stack.
    let (region, tail) = region.split_at_mut(region.len() - SLOTS_BYTES);
    let (slots_at, _) =
        crate::storage::carve::<[Option<Slot>; 16]>(tail).expect("SLOTS_BYTES holds the slots");
    // SAFETY: aligned, inside the work area apart from the other parts,
    // initialized here; nothing else uses the area during the job.
    let slots = unsafe {
        slots_at.write([const { None }; 16]);
        &mut *slots_at
    };
    let third = region.len() * 3 / 8;
    let (text, rest) = region.split_at_mut(third);
    let (doc, names) = rest.split_at_mut(third);
    let mut dev2 = dev;
    let collected = block_on(async {
        let d = vol.open_dir(&mut dev2, &dir).await.ok()?;
        let mut it = d.iter();
        let mut name = [0u8; spork_fs::NAME_BUF_LEN];
        let mut at = 0usize;
        let mut index: heapless::Vec<u16, 512> = heapless::Vec::new();
        let mut complete = true;
        while let Ok(Some(e)) = it.next(&vol, &mut dev2, &mut name).await {
            let n = &name[..e.name_len];
            if n == b"." || n == b".." || (e.attributes.hidden() && !hidden) {
                continue;
            }
            let need = ENTRY_HEAD + n.len();
            if at + need > names.len() || index.push(at as u16).is_err() {
                complete = false;
                break;
            }
            names[at] = n.len() as u8;
            names[at + 1] = u8::from(e.attributes.is_dir())
                | u8::from(e.attributes.read_only()) << 1
                | u8::from(e.attributes.hidden()) << 2;
            names[at + 2..at + 10].copy_from_slice(&e.size.to_le_bytes());
            names[at + 10..at + need].copy_from_slice(n);
            at += need;
        }
        Some((index, complete))
    });
    let Some((mut index, complete)) = collected else {
        return fail(mb, format_args!("no such folder"));
    };

    index.sort_unstable_by(|&a, &b| {
        let (da, na) = name_at(names, a);
        let (db, nb) = name_at(names, b);
        db.cmp(&da)
            .then_with(|| spork_config::discovery::name_cmp(na, nb))
    });
    let free = super::images::free_for_listing();
    let size = vol.size_bytes();
    let names = &*names;
    with_settings(vol, dev, text, doc, slots, |settings, text, open| {
        let mut luns = heapless::Vec::new();
        card_files::lun_images(text, &mut luns);
        let mut w = SliceWriter { buf: mb, len: 0 };
        let _ = w.write_str("{\"dir\":");
        spork_web::json::string(&mut w, &dir);
        let _ = write!(w, ",\"size\":{size},\"free\":");
        let _ = match free {
            Some(f) => write!(w, "{f}"),
            None => w.write_str("null"),
        };
        let _ = write!(w, ",\"complete\":{complete},\"entries\":[");
        let mut shown = 0;
        for (k, &i) in index.iter().enumerate().skip(from).take(card_files::PAGE) {
            let at = usize::from(i);
            let flags = names[at + 1];
            let size = u64::from_le_bytes(names[at + 2..at + 10].try_into().unwrap_or([0; 8]));
            let (_, n) = name_at(names, i);
            let path = card_files::joined(&dir, n);
            let mark = w.len;
            let _ = w.write_str(if k == from { "{\"n\":" } else { ",{\"n\":" });
            spork_web::json::string(&mut w, n);
            let part = n.ends_with(b".part");
            let resume = part
                && uploads()
                    .iter()
                    .flatten()
                    .any(|u| u.path.as_slice() == &path[..path.len() - 5]);
            let _ = write!(
                w,
                ",\"d\":{},\"s\":{size},\"ro\":{},\"h\":{},\"prot\":{},\"part\":{part},\"resume\":{resume},\"open\":",
                flags & 1 != 0,
                flags & 2 != 0,
                flags & 4 != 0,
                card_files::protected(&path)
            );
            let _ = match open.holder(&path) {
                Some(id) => write!(w, "{id}"),
                None => w.write_str("null"),
            };
            let _ = w.write_str(",\"uses\":[");
            let _ = card_files::write_uses(&mut w, &path, settings, open, &luns);
            if w.write_str("]}").is_err() {
                // The mailbox is full: the page asks for the rest.
                w.len = mark;
                break;
            }
            shown += 1;
        }
        let next = from + shown;
        let _ = if next < index.len() {
            write!(w, "],\"next\":{next}}}")
        } else {
            w.write_str("],\"next\":null}")
        };
        Done {
            len: w.len,
            ..Done::default()
        }
    })
}

/// `GET /api/files/download?path=…&offset=…`: a piece of the file into
/// the mailbox; `a` the file size, `len` the bytes (WEB-171).
#[inline(never)]
fn download(vol: Volume, mut dev: SdHandle, q: &[u8], mb: &mut [u8]) -> Done {
    let Some(path) = path_of(q, b"path") else {
        return fail(mb, format_args!("path= names the file"));
    };
    let offset = query::number(q, b"offset").unwrap_or(0);
    let r = block_on(async {
        let mut e = vol.lookup(&mut dev, &path).await.ok()??;
        if e.attributes.is_dir() {
            return None;
        }
        // PLT-073b: the open log with every line written so far.
        if let Some(size) = crate::textlog::written_size(&e) {
            e.size = e.size.max(size);
            e.valid_size = e.size;
        }
        let n = (e.size.saturating_sub(offset) as usize).min(mb.len());
        let file: File<{ crate::storage::EXTENTS }> = File::open(&vol, &mut dev, &e).await.ok()?;
        file.read(&mut dev, offset, &mut mb[..n]).await.ok()?;
        *read_file() = Some(ReadFile {
            path: path.clone(),
            size: e.size,
            file,
        });
        Some((e.size, n))
    });
    match r {
        Some((size, n)) => Done {
            len: n,
            a: size,
            ..Done::default()
        },
        None => fail(mb, format_args!("no such file")),
    }
}

/// The next piece of the file still open from the previous piece
/// (WEB-171a); `None` when another file is asked for or the read fails,
/// and [`download`] opens it.
fn download_open(dev: &mut SdHandle, q: &[u8], mb: &mut [u8]) -> Option<Done> {
    if query::number(q, b"open") == Some(1) {
        *read_file() = None;
        return None;
    }
    let open = read_file().as_ref()?;
    let path = path_of(q, b"path")?;
    if open.path != path {
        return None;
    }
    let offset = query::number(q, b"offset").unwrap_or(0);
    let size = open.size;
    let n = (size.saturating_sub(offset) as usize).min(mb.len());
    if block_on(open.file.read(dev, offset, &mut mb[..n])).is_err() {
        *read_file() = None;
        return None;
    }
    Some(Done {
        len: n,
        a: size,
        ..Done::default()
    })
}

/// `POST /api/rom?path=…` (WEB-166, SCF-63): starts programming the
/// file into the ROM drive (PLT-122); the status shows the progress.
#[inline(never)]
fn rom(vol: Volume, dev: SdHandle, q: &[u8], mb: &mut [u8]) -> Done {
    let Some(path) = path_of(q, b"path") else {
        return fail(mb, format_args!("path= names the file"));
    };
    let rename = !crate::convert::mode().is_native();
    match block_on(crate::romdrive::start(
        vol,
        dev,
        &path,
        crate::romdrive::header_for,
        rename,
    )) {
        Ok(h) => ok(
            mb,
            format_args!(
                "{{\"started\":true,\"bytes\":{},\"id\":{},\"block_size\":{},\"device\":\"{}\",\"renamed\":{}}}",
                h.size,
                h.id,
                h.block_size,
                spork_config::rom_drive::type_name(h.device_type),
                rename
            ),
        ),
        Err(e) => fail(mb, format_args!("{e}")),
    }
}

/// `path` with `.ovl` appended: the overlay of an image (DSK-101).
fn ovl_of(path: &[u8]) -> Option<Path> {
    let mut p = Path::new();
    p.extend_from_slice(path).ok()?;
    p.extend_from_slice(b".ovl").ok()?;
    Some(p)
}

/// `POST /api/overlay?path=…&action=discard|consolidate|copy[&to=…]`
/// (WEB-175): writes the request the start-up carries out and restarts
/// the board (DSK-111, PLT-057b); `a` bit 0 set asks for the restart.
#[inline(never)]
fn overlay(vol: Volume, dev: SdHandle, q: &[u8], mb: &mut [u8]) -> Done {
    use spork_config::overlay_request::{Action, Request};
    let Some(path) = path_of(q, b"path") else {
        return fail(mb, format_args!("path= names the image"));
    };
    let Some(action) = query::raw(q, b"action").next().and_then(Action::from_word) else {
        return fail(mb, format_args!("action= is discard, consolidate or copy"));
    };
    let to = path_of(q, b"to");
    if action == Action::Copy {
        match &to {
            None => return fail(mb, format_args!("to= names the new file")),
            Some(t) => {
                if let Some(d) = guarded(t, mb) {
                    return d;
                }
            }
        }
    }
    let r = Request {
        action,
        image: &path,
        to: if action == Action::Copy {
            to.as_deref()
        } else {
            None
        },
    };
    match crate::overlays::request(vol, dev, &r) {
        Ok(()) => Done {
            a: 1,
            ..ok(mb, format_args!("{{\"restarting\":true}}"))
        },
        Err(e) => fail(mb, format_args!("{e}")),
    }
}

/// Why `path` may not be replaced or deleted (WEB-168, WEB-169).
fn guarded(path: &[u8], mb: &mut [u8]) -> Option<Done> {
    if card_files::protected(path) {
        return Some(fail(
            mb,
            format_args!("a card configuration file; the Images sub-tab only downloads it"),
        ));
    }
    let mut slots: [Option<Slot>; 16] = Default::default();
    let mut answers = 0u16;
    super::service::open_slots(&mut slots, &mut answers);
    let open = Open {
        slots: &slots,
        answers,
    };
    open.holder(path).map(|id| {
        fail(
            mb,
            format_args!(
                "ID {id} has it open: choose another image for ID {id} and apply, or move its list or directory to the next image"
            ),
        )
    })
}

#[inline(never)]
fn upload_state(q: &[u8], mb: &mut [u8]) -> Done {
    let path = path_of(q, b"path").unwrap_or_default();
    match uploads().iter().flatten().find(|u| u.path == path) {
        Some(u) => ok(
            mb,
            format_args!("{{\"received\":{},\"size\":{}}}", u.received, u.size),
        ),
        None => ok(mb, format_args!("{{\"received\":0}}")),
    }
}

/// A piece of `POST /api/files/upload?path=…&offset=…&size=…[&replace=1]`
/// (WEB-170): `mb[..qlen]` holds the request's query, `body` the piece
/// for file position `at`, in the half of the mailbox core 1 handed over.
/// The piece goes into `<name>.part`, reserved at its full size when the
/// upload starts and renamed to `<name>` when complete; the file stays
/// open for the next piece, and the card's write is completed after the
/// request's `last` piece. [`Done::a`] is the received length,
/// [`Done::b`] 1 when the piece was written. A piece that is written and
/// ends neither the request nor the upload leaves `mb` alone; every other
/// answer is JSON in `mb`, which holds the query's 512 bytes.
pub fn upload_piece(
    shared: &'static SharedCard,
    mb: &mut [u8],
    body: &[u8],
    qlen: usize,
    at: u64,
    last: bool,
) -> Done {
    // The upload may replace the file being downloaded.
    *read_file() = None;
    let len = body.len();
    if !matches!(&*shared.borrow(), CardState::Ready(_)) {
        forget_part();
        return fail(mb, format_args!("no SD card"));
    }
    if let Some(why) = busy() {
        forget_part();
        return fail(mb, format_args!("{why}"));
    }
    let mut q = [0u8; upload::QUERY_MAX];
    let qn = qlen.min(q.len());
    q[..qn].copy_from_slice(&mb[..qn]);
    let q = &q[..qn];
    let (Some(path), Some(size)) = (path_of(q, b"path"), query::number(q, b"size")) else {
        return fail(
            mb,
            format_args!("path=, offset= and size= describe the piece"),
        );
    };
    let mut dev = SdHandle(shared);
    if at == 0 {
        forget_part();
        if let Some(d) = upload_start(&mut dev, &path, size, q, mb) {
            return d;
        }
    }
    let Some(u) = uploads().iter_mut().flatten().find(|u| u.path == path) else {
        return fail(
            mb,
            format_args!("no upload of this file in this power-up; start again"),
        );
    };
    let (received, total) = (u.received, u.size);
    if at != received || total != size {
        return Done {
            a: received,
            ..ok(
                mb,
                format_args!("{{\"received\":{received},\"size\":{total},\"done\":false}}"),
            )
        };
    }
    let end = received + len as u64;
    if end > total {
        return fail(mb, format_args!("the piece goes past the file's size"));
    }
    let done = end == total;
    // The firmware update's image is checked as it arrives (WEB-172f).
    if path.as_slice() == crate::update::FILE
        && let Err(why) = crate::update::piece(received, body, total, q)
    {
        forget_part();
        for slot in uploads().iter_mut() {
            if slot.as_ref().is_some_and(|u| u.path == path) {
                *slot = None;
            }
        }
        if let Ok(vol) = block_on(Volume::mount(&mut dev)) {
            let mut part = path.clone();
            let _ = part.extend_from_slice(b".part");
            let _ = CardFs::new(SdHandle(shared), vol).remove(&part);
        }
        return fail(mb, format_args!("{why}"));
    }
    let t0 = embassy_time::Instant::now();
    let mut written = write_part(&mut dev, &path, received, body, last || done);
    if written.is_none() {
        // The card's write is closed after the failure; the piece goes
        // once more into the file mapped again.
        forget_part();
        let _ = block_on(dev_flush(&mut dev));
        log_warn!(
            "Upload of {}: writing {} bytes at {} failed; trying once more",
            mode_convert::Shown(&path),
            len,
            received
        );
        written = write_part(&mut dev, &path, received, body, last || done);
    }
    super::PIECE_WRITE_US.store(
        u32::try_from(t0.elapsed().as_micros()).unwrap_or(u32::MAX),
        core::sync::atomic::Ordering::Relaxed,
    );
    let Some(vol) = written else {
        forget_part();
        return fail(mb, format_args!("writing the SD card failed"));
    };
    u.received = end;
    if done {
        let ms = crate::usb::now_ms().saturating_sub(u.started);
        forget_part();
        for slot in uploads().iter_mut() {
            if slot.as_ref().is_some_and(|u| u.path == path) {
                *slot = None;
            }
        }
        let mut part = path.clone();
        let _ = part.extend_from_slice(b".part");
        let mut fs = CardFs::new(dev, vol);
        let _ = fs.remove(&path);
        if fs.rename(&part, &path).is_err() {
            return fail(mb, format_args!("renaming the finished upload failed"));
        }
        log_info!(
            "Uploaded {}, {} bytes in {} ms, {} KiB/s",
            mode_convert::Shown(&path),
            total,
            ms,
            upload::kib_per_s(total, ms)
        );
        super::images::files_changed();
    }
    if !last && !done {
        return Done {
            a: end,
            b: 1,
            ..Done::default()
        };
    }
    Done {
        a: end,
        b: 1,
        ..ok(
            mb,
            format_args!("{{\"received\":{end},\"size\":{total},\"done\":{done}}}"),
        )
    }
}

/// Starts an upload at its first piece: checks the name, the size and an
/// existing file, and reserves `<name>.part` at the full size. `Some`
/// with the answer when it cannot start.
#[inline(never)]
fn upload_start(
    dev: &mut SdHandle,
    path: &Path,
    size: u64,
    q: &[u8],
    mb: &mut [u8],
) -> Option<Done> {
    let Ok(vol) = block_on(Volume::mount(dev)) else {
        return Some(fail(mb, format_args!("the SD card has no file system")));
    };
    let mut part = path.clone();
    if part.extend_from_slice(b".part").is_err() {
        return Some(fail(mb, format_args!("the name is too long")));
    }
    let (dir, name) = split_path(path);
    let (_, part_name) = split_path(&part);
    if let Some(why) = card_files::name_problem(name) {
        return Some(fail(mb, format_args!("{why}")));
    }
    if size > card_files::max_file(vol.fs_type() == FsType::ExFat) {
        return Some(fail(
            mb,
            format_args!("FAT32 holds files up to 4 GiB - 1 byte"),
        ));
    }
    if block_on(vol.lookup(dev, path)).ok().flatten().is_some() {
        if query::raw(q, b"replace").next() != Some(b"1") {
            return Some(fail(mb, format_args!("exists")));
        }
        if let Some(d) = guarded(path, mb) {
            return Some(d);
        }
    }
    let _ = block_on(vol.remove(dev, &part));
    let made = block_on(async {
        let mut e = vol.create_file(dev, dir, part_name, size).await?.entry;
        vol.set_valid_size(dev, &mut e, size).await?;
        dev_flush(dev).await
    });
    if made.is_err() {
        return Some(fail(
            mb,
            format_args!("the file cannot be made: no space, or a bad name"),
        ));
    }
    let ups = uploads();
    let slot = ups
        .iter()
        .position(|u| u.as_ref().is_some_and(|u| u.path == *path))
        .or_else(|| ups.iter().position(Option::is_none))
        .unwrap_or(0);
    ups[slot] = Some(Upload {
        path: path.clone(),
        received: 0,
        size,
        started: crate::usb::now_ms(),
    });
    None
}

/// Writes `body` at `at` into the `.part` file of `path`, mapped first
/// when it is not open; with `complete` the card's write is completed.
/// The volume, or `None` when the card failed.
fn write_part(
    dev: &mut SdHandle,
    path: &Path,
    at: u64,
    body: &[u8],
    complete: bool,
) -> Option<Volume> {
    block_on(async {
        let open = part_file();
        if open.as_ref().is_none_or(|p| p.path != *path) {
            let vol = Volume::mount(&mut *dev).await.ok()?;
            let mut part = path.clone();
            part.extend_from_slice(b".part").ok()?;
            let e = vol.lookup(&mut *dev, &part).await.ok()??;
            let file = File::open(&vol, &mut *dev, &e).await.ok()?;
            *open = Some(PartFile {
                path: path.clone(),
                vol,
                file,
            });
        }
        let p = open.as_ref()?;
        p.file.write(&mut *dev, at, body).await.ok()?;
        if complete {
            dev_flush(dev).await.ok()?;
        }
        Some(p.vol)
    })
}

async fn dev_flush(
    dev: &mut SdHandle,
) -> Result<(), spork_fs::Error<<SdHandle as spork_fs::BlockDevice>::Error>> {
    spork_fs::BlockDevice::flush(dev)
        .await
        .map_err(spork_fs::Error::Device)
}

#[inline(never)]
fn cancel(vol: Volume, dev: SdHandle, q: &[u8], mb: &mut [u8]) -> Done {
    let path = path_of(q, b"path").unwrap_or_default();
    for slot in uploads().iter_mut() {
        if slot.as_ref().is_some_and(|u| u.path == path) {
            *slot = None;
        }
    }
    let mut part = path;
    let _ = part.extend_from_slice(b".part");
    let mut fs = CardFs::new(dev, vol);
    let _ = fs.remove(&part);
    super::images::files_changed();
    ok(mb, format_args!("{{\"cancelled\":true}}"))
}

/// The firmware update's requests (WEB-172f).
#[inline(never)]
fn firmware(shared: &'static SharedCard, api: Api, mb: &mut [u8]) -> Done {
    match api {
        Api::FirmwareCheck => {
            let mut w = SliceWriter { buf: mb, len: 0 };
            let _ = crate::update::check_json(&mut w);
            Done {
                len: w.len,
                ..Done::default()
            }
        }
        Api::FirmwareInstall => match crate::update::request_install(shared) {
            Ok(r) => {
                let mut w = SliceWriter { buf: mb, len: 0 };
                let _ = w.write_str("{\"installing\":");
                spork_web::json::string(&mut w, r.version().as_bytes());
                let _ = w.write_str("}");
                Done {
                    len: w.len,
                    ..Done::default()
                }
            }
            Err(why) => fail(mb, format_args!("{why}")),
        },
        _ => {
            crate::update::cancel();
            forget_part();
            let fw = Path::from_slice(crate::update::FILE).unwrap_or_default();
            for slot in uploads().iter_mut() {
                if slot.as_ref().is_some_and(|u| u.path == fw) {
                    *slot = None;
                }
            }
            if matches!(&*shared.borrow(), CardState::Ready(_)) {
                let mut dev = SdHandle(shared);
                if let Ok(vol) = block_on(Volume::mount(&mut dev)) {
                    let mut fs = CardFs::new(dev, vol);
                    let mut part = fw.clone();
                    let _ = part.extend_from_slice(b".part");
                    let _ = fs.remove(&part);
                    let _ = fs.remove(&fw);
                }
            }
            ok(mb, format_args!("{{\"cancelled\":true}}"))
        }
    }
}

/// `POST /api/files/rename?path=…&to=<name>` (WEB-171): references in
/// the card configuration follow in one journaled run.
#[inline(never)]
fn rename(vol: Volume, dev: SdHandle, q: &[u8], mb: &mut [u8]) -> Done {
    let Some(old) = path_of(q, b"path") else {
        return fail(mb, format_args!("path= names the file"));
    };
    let mut to = [0u8; 255];
    let Some(to) = query::text(q, b"to", &mut to) else {
        return fail(mb, format_args!("to= names the new name"));
    };
    if let Some(why) = card_files::name_problem(to) {
        return fail(mb, format_args!("{why}"));
    }
    if card_files::protected(&old) {
        return fail(mb, format_args!("a card configuration file keeps its name"));
    }
    let (dir, _) = split_path(&old);
    let Some(new) = spork_config::discovery::join(dir, to) else {
        return fail(mb, format_args!("the name is too long"));
    };
    let mut fs = CardFs::new(dev, vol);
    if !fs.exists(&old).unwrap_or(false) {
        return fail(mb, format_args!("no such file or folder"));
    }
    if fs.exists(&new).unwrap_or(false) && !new.eq_ignore_ascii_case(&old) {
        return fail(mb, format_args!("a file or folder of that name exists"));
    }
    let region = work_area();
    let half = region.len() / 2;
    let (text, out) = region.split_at_mut(half);
    let n = fs.read(mode_convert::CONFIG, text).ok().flatten();
    let len = n.and_then(|n| card_files::rename_config(&text[..n], &old, &new, out));
    let follows = n.zip(len).is_some_and(|(n, l)| text[..n] != out[..l]);
    if let (true, Some(l), Some(n)) = (follows, len, n) {
        // One journaled rename (SCF-85): the journal and the new
        // configuration as a plan, then the run.
        let config = &out[..l];
        let (o, w) = (mode_convert::rooted(&old), mode_convert::rooted(&new));
        let mut journal = heapless::String::<1024>::new();
        let _ = mode_convert::write_journal(
            &mut journal,
            crate::convert::mode(),
            Some(spork_config::board_flash::crc32(&text[..n])),
            spork_config::board_flash::crc32(config),
            &[mode_convert::Rename { old: &o, new: &w }],
        );
        if fs
            .write(mode_convert::JOURNAL_NEW, journal.as_bytes())
            .is_err()
            || fs.write(mode_convert::PLAN_CONFIG, config).is_err()
        {
            return fail(mb, format_args!("writing the journal failed"));
        }
        let mut r = mode_convert::Runner::new(1);
        while !r.finished() {
            r.step(&mut fs, text);
        }
        if r.step != mode_convert::Step::Done {
            return fail(mb, format_args!("the rename failed and was undone"));
        }
    } else if fs.rename(&old, &new).is_err() {
        return fail(mb, format_args!("the rename failed"));
    }
    // DSK-101: an image's overlay moves with it.
    if let (Some(o), Some(n)) = (ovl_of(&old), ovl_of(&new))
        && fs.exists(&o).unwrap_or(false)
        && fs.rename(&o, &n).is_err()
    {
        log_warn!("{} was not renamed with its image", mode_convert::Shown(&o));
    }
    log_info!(
        "Renamed {} to {}",
        mode_convert::Shown(&old),
        mode_convert::Shown(&new)
    );
    super::service::renamed(&old, &new);
    super::images::files_changed();
    // PLT-057b: only a rename that can change the devices restarts.
    let restart = follows || card_files::sets_up_devices(&old) || card_files::sets_up_devices(&new);
    let mut w = SliceWriter { buf: mb, len: 0 };
    let _ = w.write_str("{\"renamed\":");
    spork_web::json::string(&mut w, &new);
    let _ = write!(w, ",\"reload\":{restart}}}");
    Done {
        len: w.len,
        a: u64::from(restart),
        ..Done::default()
    }
}

/// Card time one deletion request removes entries for (WEB-167, WEB-171).
const DELETE_SLICE: embassy_time::Duration = embassy_time::Duration::from_millis(5);

/// `POST /api/files/delete?path=…` (WEB-171): a file, or a folder with
/// everything in it, entries removed for at most [`DELETE_SLICE`] per
/// request; the page repeats the request until `done`. The card
/// configuration's references to what goes are removed first, through a
/// journal of no renames.
#[inline(never)]
fn delete(vol: Volume, dev: SdHandle, q: &[u8], mb: &mut [u8]) -> Done {
    let Some(path) = path_of(q, b"path") else {
        return fail(mb, format_args!("path= names the file"));
    };
    if let Some(d) = guarded(&path, mb) {
        return d;
    }
    let region = work_area();
    let half = region.len() / 2;
    let (text, scratch) = region.split_at_mut(half);
    let mut fs = CardFs::new(dev, vol);
    let mut refs = 0u16;
    if let Ok(Some(n)) = fs.read(mode_convert::CONFIG, text)
        && n < text.len()
    {
        let old_crc = spork_config::board_flash::crc32(&text[..n]);
        let Some((l, count)) = card_files::unreference_config(text, n, scratch, &path) else {
            return fail(
                mb,
                format_args!(
                    "the card configuration's references to it cannot be removed; edit them first"
                ),
            );
        };
        refs = count;
        if count > 0 {
            let mut journal = heapless::String::<256>::new();
            let _ = mode_convert::write_journal(
                &mut journal,
                crate::convert::mode(),
                Some(old_crc),
                spork_config::board_flash::crc32(&text[..l]),
                &[],
            );
            if fs
                .write(mode_convert::JOURNAL_NEW, journal.as_bytes())
                .is_err()
                || fs.write(mode_convert::PLAN_CONFIG, &text[..l]).is_err()
            {
                return fail(mb, format_args!("writing the journal failed"));
            }
            let mut r = mode_convert::Runner::new(0);
            while !r.finished() {
                r.step(&mut fs, scratch);
            }
            if r.step != mode_convert::Step::Done {
                return fail(
                    mb,
                    format_args!(
                        "the card configuration could not be changed; nothing was deleted"
                    ),
                );
            }
            log_info!(
                "Removed {} references to {} from spork.toml",
                count,
                mode_convert::Shown(&path)
            );
        }
    }
    let mut dev = fs.into_inner();
    let start = embassy_time::Instant::now();
    let r = block_on(async {
        let e = vol.lookup(&mut dev, &path).await.ok()??;
        if !e.attributes.is_dir() {
            vol.remove_entry(&mut dev, &e).await.ok()?;
            // DSK-101: an image's overlay goes with it.
            if let Some(o) = ovl_of(&path)
                && let Ok(Some(oe)) = vol.lookup(&mut dev, &o).await
            {
                let _ = vol.remove_entry(&mut dev, &oe).await;
            }
            dev_flush(&mut dev).await.ok()?;
            return Some((1u32, e.size, true));
        }
        let mut t = spork_fs::RemoveTree::<PATH_MAX>::new(&path)?;
        while !t.done() && start.elapsed() < DELETE_SLICE {
            t.step(&vol, &mut dev).await.ok()?;
        }
        dev_flush(&mut dev).await.ok()?;
        Some((t.files, t.bytes, t.done()))
    });
    super::images::files_changed();
    match r {
        Some((files, bytes, done)) => {
            if done {
                log_info!("Deleted {}", mode_convert::Shown(&path));
            }
            // PLT-057b: removed references restart, and the end of a
            // deletion that can change the devices.
            let restart = refs > 0 || (done && card_files::sets_up_devices(&path));
            Done {
                a: u64::from(restart),
                ..ok(
                    mb,
                    format_args!(
                        "{{\"deleted\":{files},\"bytes\":{bytes},\"done\":{done},\"refs\":{refs}}}"
                    ),
                )
            }
        }
        // References removed before the card error still restart.
        None => Done {
            a: u64::from(refs > 0),
            ..fail(
                mb,
                format_args!("not deleted: a card error, or a path longer than {PATH_MAX} bytes"),
            )
        },
    }
}

/// `POST /api/files/mkdir?path=…` (WEB-171).
#[inline(never)]
fn mkdir(vol: Volume, mut dev: SdHandle, q: &[u8], mb: &mut [u8]) -> Done {
    let Some(path) = path_of(q, b"path") else {
        return fail(mb, format_args!("path= names the folder"));
    };
    let (dir, name) = split_path(&path);
    if let Some(why) = card_files::name_problem(name) {
        return fail(mb, format_args!("{why}"));
    }
    let r = block_on(async {
        vol.make_dir(&mut dev, dir, name).await?;
        dev_flush(&mut dev).await
    });
    super::images::files_changed();
    match r {
        Ok(()) => ok(mb, format_args!("{{\"made\":true}}")),
        Err(spork_fs::Error::Exists) => {
            fail(mb, format_args!("a file or folder of that name exists"))
        }
        Err(e) => {
            log_warn!("Folder {} not made: {:?}", spork_log::Text(&path), e);
            fail(mb, format_args!("the folder cannot be made: {e:?}"))
        }
    }
}
