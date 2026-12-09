//! Firmware update (PLT-110 to PLT-119, WEB-172): this image's
//! identification record and the release keys it trusts.

use spork_update::record::field;
use spork_update::sig::Key;

/// The chip and board family this firmware is built for (PLT-114a).
#[cfg(feature = "rp2040")]
pub const CHIP: &str = "rp2040";
#[cfg(feature = "rp2350")]
pub const CHIP: &str = "rp2350";
pub const FAMILY: &str = "v2";

/// The main firmware region (PLT-120).
pub const REGION_START: u32 = 0x1000_0000;
#[cfg(feature = "rp2040")]
pub const REGION_LEN: u32 = 1664 * 1024;
#[cfg(feature = "rp2350")]
pub const REGION_LEN: u32 = 3 * 1024 * 1024;

/// The record's layout (`spork_update::record`), with the length as the
/// linker's symbol.
#[repr(C, align(16))]
pub struct IdRecord {
    magic: [u8; 8],
    chip: [u8; 8],
    family: [u8; 16],
    version: [u8; 32],
    start: u32,
    /// The address of an absolute symbol: its value.
    len: *const u8,
}

// SAFETY: read-only data; the pointer is never dereferenced.
unsafe impl Sync for IdRecord {}

unsafe extern "C" {
    /// An absolute symbol whose value is the image's length
    /// (memory/<chip>.x).
    static __spork_image_len: u8;
}

/// The record, after the vector table in the first 4 KiB (section
/// `.spork_id`, memory/<chip>.x).
#[unsafe(link_section = ".spork_id")]
#[used]
pub static ID: IdRecord = IdRecord {
    magic: spork_update::record::MAGIC,
    chip: field(CHIP),
    family: field(FAMILY),
    version: field(env!("SPORK_VERSION")),
    start: REGION_START,
    len: &raw const __spork_image_len,
};

/// The release keys (PLT-114b): key 1 signs releases; key 2, kept
/// offline, signs once key 1 has to be replaced.
pub const KEYS: [Key; 2] = [
    Key {
        number: 1,
        public: *include_bytes!("../../keys/release-1.pub.bin"),
    },
    Key {
        number: 2,
        public: *include_bytes!("../../keys/release-2.pub.bin"),
    },
];

#[cfg(feature = "rp2040")]
mod installer;

use core::fmt::Write;

use spork_update::ed25519::Verify;
use spork_update::{Check, Expect, Signed, Verdict};

use crate::textlog::{log_info, log_warn};

/// The image the web interface uploads (PLT-113, WEB-172f), in the SD
/// root.
pub const FILE: &[u8] = b"/spork-update.bin";

const EXPECT: Expect<'static> = Expect {
    chip: CHIP,
    family: FAMILY,
    region_start: REGION_START,
    region_len: REGION_LEN,
};

/// The running firmware's version (PLT-001a).
pub const VERSION: &str = env!("SPORK_VERSION");

/// Where the image of [`FILE`] stands (WEB-172f).
// One instance, in a static: the verifier's state stays inline (no heap).
#[allow(clippy::large_enum_variant)]
enum Stage {
    /// Pieces arrive.
    Receiving,
    /// Every byte is in; the signature is checked a step at a time.
    Verifying(u32, Verify),
    /// Checked.
    Checked(Signed),
    /// Refused, with the reason.
    Refused(&'static str),
}

struct Update {
    check: Check,
    total: u64,
    sha256: Option<[u8; 32]>,
    verdict: Option<Verdict>,
    stage: Stage,
}

static mut UPDATE: Option<Update> = None;

fn update() -> &'static mut Option<Update> {
    let p = &raw mut UPDATE;
    // SAFETY: the main task alone uses it: the web jobs and the bus
    // loop's steps run there, one at a time.
    unsafe { &mut *p }
}

/// The SHA-256 the query `sha256=` gives (WEB-172f).
fn sha256_of(q: &[u8]) -> Option<[u8; 32]> {
    let hex = spork_web::query::raw(q, b"sha256").next()?;
    if hex.len() != 64 {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = digit(hex[2 * i])? << 4 | digit(hex[2 * i + 1])?;
    }
    Some(out)
}

/// Takes the piece at `at` of the upload of [`FILE`] before it is
/// written (WEB-172f, PLT-114): the reason when the image is refused,
/// which ends the upload.
pub fn piece(at: u64, body: &[u8], total: u64, q: &[u8]) -> Result<(), &'static str> {
    let u = update();
    if at == 0 {
        *u = Some(Update {
            check: Check::new(),
            total,
            sha256: sha256_of(q),
            verdict: None,
            stage: Stage::Receiving,
        });
    }
    let Some(u) = u.as_mut() else {
        return Err("the upload of the image started before this power-up; start again");
    };
    if !matches!(u.stage, Stage::Receiving) {
        return Err("the image is already complete; start again");
    }
    if let Err(p) = u.check.feed(&EXPECT, at, body, total) {
        u.stage = Stage::Refused(p.text());
        log_warn!("Invalid firmware file spork-update.bin: {}", p.text());
        return Err(p.text());
    }
    if u.check.pos() == total {
        match u.check.finish(u.sha256.as_ref()) {
            Ok(v) => {
                u.stage = match v.verifier(&KEYS) {
                    Ok((key, verify)) => Stage::Verifying(key, verify),
                    Err(s) => Stage::Checked(s),
                };
                u.verdict = Some(v);
            }
            Err(p) => {
                u.stage = Stage::Refused(p.text());
                log_warn!("Invalid firmware file spork-update.bin: {}", p.text());
                return Err(p.text());
            }
        }
    }
    Ok(())
}

/// One step of the signature check, between commands (PLT-114b); `true`
/// when there was one.
pub fn step() -> bool {
    let Some(u) = update().as_mut() else {
        return false;
    };
    let Stage::Verifying(key, v) = &mut u.stage else {
        return false;
    };
    if let Some(ok) = v.step(1) {
        let signed = if ok {
            Signed::Release(*key)
        } else {
            Signed::Invalid
        };
        u.stage = Stage::Checked(signed);
        if let Some(v) = &u.verdict {
            log_info!(
                "Firmware {} in spork-update.bin, {}",
                v.record.version(),
                signed_text(signed)
            );
        }
    }
    true
}

fn signed_text(s: Signed) -> &'static str {
    match s {
        Signed::Release(_) => "signed release",
        Signed::Unsigned => "not signed",
        Signed::Invalid => "signature not valid",
    }
}

/// `[web] allow-unsigned-firmware` (BCF-21, PLT-114b).
fn unsigned_allowed() -> bool {
    matches!(
        crate::bcf::board().get(spork_config::board::Key::WebAllowUnsignedFirmware),
        Some(spork_config::board::Val::Bool(true))
    )
}

/// The answer of `GET /api/firmware/check` (WEB-172f).
pub fn check_json(w: &mut impl Write) -> core::fmt::Result {
    let Some(u) = update().as_ref() else {
        return w.write_str("{\"state\":\"none\"}");
    };
    let state = match u.stage {
        Stage::Receiving => "receiving",
        Stage::Verifying(..) => "checking",
        Stage::Checked(_) => "checked",
        Stage::Refused(_) => "refused",
    };
    write!(
        w,
        "{{\"state\":\"{state}\",\"received\":{},\"size\":{},\"running\":",
        u.check.pos(),
        u.total
    )?;
    spork_web::json::string(w, VERSION.as_bytes());
    if let Some(r) = u.check.record() {
        w.write_str(",\"version\":")?;
        spork_web::json::string(w, r.version().as_bytes());
        w.write_str(",\"chip\":")?;
        spork_web::json::string(w, r.chip().as_bytes());
        w.write_str(",\"family\":")?;
        spork_web::json::string(w, r.family().as_bytes());
        write!(w, ",\"length\":{}", r.len)?;
    }
    match u.stage {
        Stage::Checked(s) => {
            let (signed, key) = match s {
                Signed::Release(k) => ("release", k),
                Signed::Unsigned => ("unsigned", 0),
                Signed::Invalid => ("invalid", 0),
            };
            let allowed = matches!(s, Signed::Release(_)) || unsigned_allowed();
            write!(
                w,
                ",\"signed\":\"{signed}\",\"key\":{key},\"allowed\":{allowed}"
            )?;
        }
        Stage::Refused(why) => {
            w.write_str(",\"error\":")?;
            spork_web::json::string(w, why.as_bytes());
        }
        _ => {}
    }
    w.write_str("}")
}

/// Forgets the image (WEB-172f, `POST /api/firmware/cancel`); the caller
/// removes the file.
pub fn cancel() {
    *update() = None;
}

/// The image is ready to install (PLT-114, PLT-114b): its record, or why
/// not.
pub fn ready() -> Result<spork_update::Record, &'static str> {
    let Some(u) = update().as_ref() else {
        return Err("no firmware image was uploaded in this power-up");
    };
    let Some(v) = u.verdict.as_ref() else {
        return Err(match u.stage {
            Stage::Refused(why) => why,
            _ => "the image is not complete",
        });
    };
    match u.stage {
        Stage::Checked(Signed::Release(_)) => Ok(v.record),
        Stage::Checked(_) if unsigned_allowed() => Ok(v.record),
        Stage::Checked(_) => Err("This image is not signed as a scsi-spork release"),
        Stage::Verifying(..) => Err("the signature is still being checked"),
        Stage::Refused(why) => Err(why),
        Stage::Receiving => Err("the image is not complete"),
    }
}

/// The card the image is on, for the installation.
static CARD: core::sync::atomic::AtomicPtr<crate::storage::SharedCard> =
    core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

/// Starts the installation of the checked image (WEB-172f, `POST
/// /api/firmware/install`): core 0 restarts into it between commands,
/// after the answer has gone out. The record of the image, or why not.
pub fn request_install(
    shared: &'static crate::storage::SharedCard,
) -> Result<spork_update::Record, &'static str> {
    if cfg!(not(feature = "rp2040")) {
        return Err("installing from the web interface is not available on the RP2350 yet");
    }
    let r = ready()?;
    CARD.store(
        core::ptr::from_ref(shared).cast_mut(),
        core::sync::atomic::Ordering::Relaxed,
    );
    crate::bcf::request_restart(crate::bcf::Restart::Install);
    Ok(r)
}

/// The installation, from the restart (PLT-115); returns when it cannot
/// start, with the reason in the log.
pub fn install_now() {
    let p = CARD.load(core::sync::atomic::Ordering::Relaxed);
    let Ok(r) = ready() else {
        return;
    };
    if p.is_null() {
        return;
    }
    // SAFETY: a `&'static SharedCard` stored by `request_install`.
    let shared: &'static crate::storage::SharedCard = unsafe { &*p };
    #[cfg(feature = "rp2040")]
    if let Err(why) = installer::install(shared, r.len, r.version()) {
        installer::refused(why);
    }
    #[cfg(not(feature = "rp2040"))]
    let _ = (shared, r);
}

/// At start-up, with the card mounted (PLT-116): the image file of the
/// running version is deleted with `Firmware <version> installed`; one of
/// another version, left from an upload that was not installed, and a
/// `.part` of one are removed.
pub async fn startup<D: spork_fs::BlockDevice>(vol: &spork_fs::Volume, dev: &mut D) {
    // Once per power-up: a later load (a reload, a card change) leaves an
    // upload in progress alone.
    static DONE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    if DONE.load(core::sync::atomic::Ordering::Relaxed) {
        return;
    }
    DONE.store(true, core::sync::atomic::Ordering::Relaxed);
    let mut part = heapless::Vec::<u8, 32>::new();
    let _ = part.extend_from_slice(FILE);
    let _ = part.extend_from_slice(b".part");
    let _ = vol.remove(dev, &part).await;
    let Ok(Some(e)) = vol.lookup(dev, FILE).await else {
        return;
    };
    // The record lies in the first KiB (at 0x1C0 in this firmware).
    let mut head = [0u8; spork_update::check::HEAD];
    let version = match spork_fs::File::<{ crate::storage::EXTENTS }>::open(vol, dev, &e).await {
        Ok(f) => match f.read(dev, 0, &mut head).await {
            Ok(_) => spork_update::Record::find(&head),
            Err(_) => None,
        },
        Err(_) => None,
    };
    let _ = vol.remove(dev, FILE).await;
    match version {
        Some(r) if r.version() == VERSION => log_info!("Firmware {} installed", VERSION),
        Some(r) => log_info!(
            "spork-update.bin of firmware {} was not installed; removed",
            r.version()
        ),
        None => log_info!("spork-update.bin is not a firmware image; removed"),
    }
}
