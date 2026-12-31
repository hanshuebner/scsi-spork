//! Core 0's side of the Board tab (WEB-101, WEB-111, WEB-115, WEB-116,
//! WEB-126, WEB-130, WEB-151): the working copy of the board
//! configuration, its check with messages and model, and its save. Each
//! job runs on the idle stack while the bus is free; the texts sit in the
//! disks' transfer buffer, the answer goes into the mailbox. Every text
//! the board sends has its passwords hidden; a new password reaches the
//! board as an operation and stays there.

use core::fmt::Write as _;

use spork_config::board::{BoardConfig, Key};
use spork_config::form::{self, CardView, Ctx, OpError, Severity};
use spork_config::{flash, pieces};

use super::Done;
use crate::bcf::{self, SliceWriter};
use crate::storage::SharedBuffer;

/// The longest board configuration text (BCF-2).
const TEXT_MAX: usize = spork_config::board_flash::MAX_PAYLOAD;

/// The board's RAM disk and WiFi share one region on the RP2040 (BCF-48).
const SHARED_RAM: bool = cfg!(feature = "rp2040");

/// Three text buffers: two in the transfer buffer, the third behind them
/// (RP2350) or, where the 8 KiB transfer buffer holds two, in the PHY's
/// chunk buffers, which jobs leave alone on the RP2040 since they run on
/// the main stack (`boot::on_idle_stack`).
fn texts() -> [&'static mut [u8]; 3] {
    // SAFETY: jobs run while the bus is free and no disk runs a command.
    let all = unsafe { SharedBuffer::transfer_scratch() };
    let (a, rest) = all.split_at_mut(4096);
    let (b, _rest) = rest.split_at_mut(4096);
    #[cfg(feature = "rp2350")]
    let c = _rest;
    // SAFETY: as above; the PHY runs no bus phase during a job.
    #[cfg(feature = "rp2040")]
    let c = unsafe { SharedBuffer::chunk_scratch() };
    [&mut a[..TEXT_MAX], &mut b[..TEXT_MAX], &mut c[..TEXT_MAX]]
}

fn failed(error: &'static str) -> Done {
    Done {
        error,
        ..Done::default()
    }
}

fn too_long() -> Done {
    failed(flash!("the board configuration is longer than 4064 bytes"))
}

/// Copies `text` into `out` with its passwords hidden; the length.
fn hidden(text: &[u8], out: &mut [u8]) -> Result<usize, Done> {
    out[..text.len()].copy_from_slice(text);
    form::hide_secrets(out, text.len(), bcf::board(), false).map_err(|_| too_long())
}

/// Writes `"messages":[…],"errors":N,"model":[…]` for the text `shown`
/// (passwords hidden, for the messages' places and the model) and the
/// same text with its passwords in `parse`, which is parsed in place.
fn check_and_model(w: &mut SliceWriter<'_>, shown: &[u8], parse: &mut [u8]) -> (BoardConfig, u32) {
    let ctx = Ctx {
        text: shown,
        board: true,
        ids: crate::HW.ids,
    };
    let mut errors = 0;
    let mut first = true;
    let _ = w.write_str("\"messages\":[");
    let (c, _doc) = form::check_board(parse, bcf::board(), crate::HW, SHARED_RAM, |m| {
        if m.severity == Severity::Error {
            errors += 1;
        }
        if !first {
            let _ = w.write_str(",");
        }
        first = false;
        let _ = m.json(w, &ctx);
    });
    let _ = pieces!(w, "],\"errors\":", { errors }, ",\"model\":");
    let card = bcf::card().map(|c| CardView {
        file: c.file,
        lines: &c.lines,
    });
    let _ = form::board_model(w, &c, shown, crate::HW, card.as_ref());
    (c, errors)
}

fn head(w: &mut SliceWriter<'_>) {
    let _ = pieces!(
        w,
        "{\"rev\":",
        { bcf::revision() },
        ",\"saves\":",
        { bcf::saves() },
        ",\"hw\":{\"ids\":",
        { crate::HW.ids },
        ",\"ramdisk_max\":",
        { crate::HW.ramdisk_max },
        ",\"shared_ram\":",
        { SHARED_RAM },
        "},"
    );
}

/// The working copy of a request (`ops`, an empty line, the text with
/// hidden passwords) into `a`: the passwords revealed, then the
/// operations applied. The length.
fn working(req: &[u8], a: &mut [u8]) -> Result<usize, Done> {
    let start = form::text_start(req);
    let n = req.len() - start;
    if n > a.len() {
        return Err(too_long());
    }
    a[..n].copy_from_slice(&req[start..]);
    let n = form::hide_secrets(a, n, bcf::board(), true).map_err(|_| too_long())?;
    form::apply_ops(&req[..start], a, n).map_err(|e| match e {
        OpError::TooLong => too_long(),
        OpError::Unknown => failed(flash!("unknown operation")),
    })
}

const UNSIGNED_OVER_WIFI: &str =
    "web.allow-unsigned-firmware is set over the USB link or the console, not over WiFi";

/// `web.allow-unsigned-firmware` differs from the board's (PLT-114b).
fn unsigned_changed(new: &BoardConfig) -> bool {
    new.get(Key::WebAllowUnsignedFirmware) != bcf::board().get(Key::WebAllowUnsignedFirmware)
}

/// A new update id: 16 hex digits from the ring oscillator's random bit
/// (WEB-172j).
fn new_update_id() -> Option<heapless::String<16>> {
    let mut s = heapless::String::new();
    let (hi, lo) = (
        embassy_rp::clocks::RoscRng.next_u32(),
        embassy_rp::clocks::RoscRng.next_u32(),
    );
    write!(s, "{hi:08x}{lo:08x}").ok()?;
    Some(s)
}

/// The operation that makes `web.update-id` follow `web.update-check`
/// (WEB-172j) into `op`: a new id when the check is on without one, its
/// removal when the check is off with one. False when none is due.
fn update_id_op(new: &BoardConfig, op: &mut heapless::String<48>) -> bool {
    match new.update_id_due() {
        Some(true) => new_update_id()
            .and_then(|id| writeln!(op, "set web update-id \"{id}\"").ok())
            .is_some(),
        Some(false) => op.push_str("unset web update-id\n").is_ok(),
        None => false,
    }
}

/// `GET /api/board`: the working copy's text (WEB-120), its messages and
/// model.
#[inline(never)]
pub fn get(mb: &mut [u8]) -> Done {
    let [a, b, c] = texts();
    let len = match bcf::working_text(a, b) {
        Ok(n) => n,
        Err(e) => return failed(e),
    };
    let shown = match hidden(&a[..len], b) {
        Ok(n) => n,
        Err(d) => return d,
    };
    let mut w = SliceWriter { buf: mb, len: 0 };
    head(&mut w);
    let _ = w.write_str("\"text\":");
    let _ = form::json_bytes(&mut w, &b[..shown]);
    let _ = w.write_str(",");
    c[..len].copy_from_slice(&a[..len]);
    check_and_model(&mut w, &b[..shown], &mut c[..len]);
    let _ = w.write_str("}");
    Done {
        len: w.len,
        ..Done::default()
    }
}

/// `POST /api/board/check`: applies the operations of the request in the
/// first `len` mailbox bytes to its text (WEB-115) and checks the result
/// (WEB-126). The answer has the change as `splice` (`[start, end,
/// "text"]` in bytes of the request's text) and the messages and model.
#[inline(never)]
pub fn check(mb: &mut [u8], len: usize) -> Done {
    let [a, b, _] = texts();
    let n = match working(&mb[..len], a) {
        Ok(n) => n,
        Err(d) => return d,
    };
    let shown = match hidden(&a[..n], b) {
        Ok(s) => s,
        Err(d) => return d,
    };
    let start = form::text_start(&mb[..len]);
    let (s, e, ns, ne) = form::splice(&mb[start..len], &b[..shown]);
    let mut w = SliceWriter { buf: mb, len: 0 };
    head(&mut w);
    let _ = pieces!(&mut w, "\"splice\":[", { s }, ",", { e }, ",");
    let _ = form::json_bytes(&mut w, &b[ns..ne]);
    let _ = w.write_str("],");
    check_and_model(&mut w, &b[..shown], &mut a[..n]);
    let _ = w.write_str("}");
    Done {
        len: w.len,
        ..Done::default()
    }
}

/// `PUT /api/board?rev=N[&join=1]`: saves the request in the first `len` mailbox
/// bytes (operations and text, as [`check`]) when the revision matches
/// (WEB-116) and the result has no errors (WEB-128, WEB-130); the
/// configuration takes effect at once. Returns the answer and whether the
/// targets are to be set up again (a changed RAM disk or passthrough,
/// WEB-131). With `join`, WiFi joins the saved network at once while it
/// serves the page (WEB-156).
#[inline(never)]
pub fn save(mb: &mut [u8], len: usize, rev: u32, join: bool, wifi: bool) -> (Done, bool) {
    if rev != bcf::revision() {
        let mut w = SliceWriter { buf: mb, len: 0 };
        let _ = pieces!(
            &mut w,
            "{\"conflict\":true,\"rev\":",
            { bcf::revision() },
            "}"
        );
        return (
            Done {
                error: flash!("the board configuration changed meanwhile"),
                len: w.len,
                ..Done::default()
            },
            false,
        );
    }
    let [a, b, c] = texts();
    let mut n = match working(&mb[..len], a) {
        Ok(n) => n,
        Err(d) => return (d, false),
    };
    let once = |mb: &mut [u8], a: &[u8], b: &mut [u8], c: &mut [u8], n: usize| {
        let shown = hidden(&a[..n], b)?;
        c[..n].copy_from_slice(&a[..n]);
        let mut w = SliceWriter { buf: mb, len: 0 };
        let _ = w.write_str("{");
        let (new, errors) = check_and_model(&mut w, &b[..shown], &mut c[..n]);
        Ok::<_, Done>((new, errors, w.len))
    };
    let (mut new, mut errors, mut wlen) = match once(mb, a, b, c, n) {
        Ok(r) => r,
        Err(d) => return (d, false),
    };
    // WEB-172j: the update id follows the check: created when it is
    // turned on, removed when it is turned off.
    let mut op = heapless::String::<48>::new();
    if errors == 0 && update_id_op(&new, &mut op) {
        n = match form::apply_ops(op.as_bytes(), a, n) {
            Ok(n) => n,
            Err(_) => return (too_long(), false),
        };
        (new, errors, wlen) = match once(mb, a, b, c, n) {
            Ok(r) => r,
            Err(d) => return (d, false),
        };
    }
    let mut w = SliceWriter { buf: mb, len: wlen };
    // PLT-114b: unsigned firmware is allowed over the USB link and the
    // console only.
    if wifi && unsigned_changed(&new) {
        let _ = w.write_str("}");
        return (
            Done {
                error: UNSIGNED_OVER_WIFI,
                len: w.len,
                ..Done::default()
            },
            false,
        );
    }
    if errors > 0 {
        let _ = w.write_str("}");
        return (
            Done {
                error: flash!("the board configuration has errors"),
                len: w.len,
                ..Done::default()
            },
            false,
        );
    }
    // The RAM disk and WiFi share one buffer (BCF-49).
    if let Some(k) = bcf::shared_buffer_conflict(&new) {
        let _ = w.write_str("}");
        let error = bcf::shared_buffer_message(k);
        return (
            Done {
                error,
                len: w.len,
                ..Done::default()
            },
            false,
        );
    }
    let reload = Key::ALL.into_iter().any(|k| {
        bcf::cmd::apply_class(k) == bcf::cmd::Apply::Reload && new.get(k) != bcf::board().get(k)
    });
    *bcf::board_mut() = new;
    bcf::changed(false);
    let saved = bcf::save_text(&a[..n]);
    super::save_wifi_password(bcf::board());
    let joining = join && crate::wifi::join_now(bcf::board(), crate::HW);
    let mut w = SliceWriter { buf: mb, len: 0 };
    let _ = pieces!(
        &mut w,
        "{\"saved\":",
        { saved },
        ",\"rev\":",
        { bcf::revision() },
        ",\"saves\":",
        { bcf::saves() },
        ",\"reload\":",
        { reload },
        ",\"joining\":",
        { joining },
        "}"
    );
    crate::textlog::log_info!(
        "Web interface: board configuration saved{}",
        if reload { ", applying" } else { "" }
    );
    let error = if saved {
        ""
    } else {
        flash!("writing the board's flash failed; the change applies until a restart")
    };
    (
        Done {
            error,
            len: w.len,
            ..Done::default()
        },
        reload,
    )
}

// ---------------------------------------------------------------------
// The SD card tab (WEB-101, WEB-115, WEB-116, WEB-126, WEB-130,
// WEB-140): `spork.toml` in two halves of the transfer buffer, up to
// 16 KiB on the RP2350 and 4 KiB on the RP2040.

use spork_config::card_form::{self, Present};
use spork_fs::Volume;
use spork_web::json::Window;

use crate::storage::SdHandle;

const TOML: &[u8] = b"spork.toml";
const TOML_NEW: &[u8] = b"spork.new";
const INI: &[u8] = b"bluescsi.ini";

/// The longest `spork.toml` the SD card tab edits: half the transfer
/// buffer.
pub const CARD_TEXT_BYTES: usize = crate::storage::TRANSFER / 2;

/// The answers to a `spork.toml` longer than `CARD_TEXT_BYTES`, with the
/// limit in their words.
#[cfg(feature = "rp2350")]
fn toml_limited() -> &'static str {
    const _: () = assert!(CARD_TEXT_BYTES == 16 * 1024);
    flash!("spork.toml is limited to 16 KiB")
}
#[cfg(feature = "rp2350")]
fn converted_limited() -> &'static str {
    flash!("the converted file is longer than 16 KiB")
}
#[cfg(feature = "rp2040")]
fn toml_limited() -> &'static str {
    const _: () = assert!(CARD_TEXT_BYTES == 8 * 1024);
    flash!("spork.toml is limited to 8 KiB")
}
#[cfg(feature = "rp2040")]
fn converted_limited() -> &'static str {
    flash!("the converted file is longer than 8 KiB")
}

/// Two text buffers of `CARD_TEXT_BYTES` in the transfer buffer.
fn halves() -> (&'static mut [u8], &'static mut [u8]) {
    // SAFETY: jobs run while the bus is free and no disk runs a command.
    let all = unsafe { SharedBuffer::transfer_scratch() };
    all.split_at_mut(all.len() / 2)
}

/// The revision of a card configuration text (WEB-116): its CRC-32, 0
/// without a file.
pub fn revision(text: Option<&[u8]>) -> u32 {
    text.map_or(0, spork_config::board_flash::crc32)
}

/// Whether `path` names an image, list entry or directory on the card;
/// `RAW:` ranges count as present.
async fn on_card(vol: &Volume, dev: &mut SdHandle, path: &[u8]) -> bool {
    path.len() >= 4 && path[..4].eq_ignore_ascii_case(b"RAW:")
        || matches!(vol.lookup(dev, path).await, Ok(Some(_)))
}

/// Writes `"messages":[…],"errors":N,"model":{…}` for the card text
/// `text`, parsed in `parse` (WEB-102, WEB-126); `present` tells what
/// each ID has on the bus. The number of errors.
async fn card_check_json(
    w: &mut Window<'_>,
    vol: &Volume,
    dev: &mut SdHandle,
    text: &[u8],
    parse: &mut [u8],
    present: &dyn Fn(u8) -> Present<'static>,
) -> u32 {
    let ctx = Ctx {
        text,
        board: false,
        ids: crate::BOARD.ids,
    };
    let mut errors = 0;
    let mut first = true;
    let _ = w.write_str("\"messages\":[");
    let mut each = |m: form::Message<'_>, w: &mut Window<'_>| {
        if m.severity == Severity::Error {
            errors += 1;
        }
        if !first {
            let _ = w.write_str(",");
        }
        first = false;
        let _ = m.json(w, &ctx);
    };
    let doc = spork_config::toml::Document::parse(parse, |e| {
        let d = spork_config::Diagnostic::Syntax(e);
        each(form::Message::of(d, &ctx), w);
    });
    let s = form::check_card(&doc, text, crate::BOARD, bcf::board(), crate::HW, |m| {
        each(m, w)
    });
    // WEB-126: paths that are not on the card.
    for id in 0..crate::BOARD.ids {
        let d = &s.devices[usize::from(id)];
        let mut t = heapless::String::<12>::new();
        let _ = pieces!(&mut t, "device.", { id });
        for (key, path) in d
            .images
            .iter()
            .flatten()
            .map(|p| (&b"image"[..], *p))
            .chain(d.img_dir.map(|p| (&b"image-dir"[..], p)))
            .chain(d.switch_image.map(|p| (&b"switch-image"[..], p)))
        {
            if on_card(vol, dev, path).await {
                continue;
            }
            let line = form::find_line(text, t.as_bytes(), key)
                .or_else(|| form::find_line(text, t.as_bytes(), b"images"));
            if let Some(line) = line {
                each(
                    form::Message {
                        severity: Severity::Warning,
                        line,
                        col: 1,
                        diag: form::Problem::Missing(path),
                    },
                    w,
                );
            }
        }
    }
    let _ = pieces!(w, "],\"errors\":", { errors }, ",\"model\":");
    let board_set =
        |k: &str| Key::find(b"system", k.as_bytes()).is_some_and(|k| bcf::board().is_set(k));
    let _ = card_form::card_model(
        w,
        text,
        &s,
        crate::BOARD,
        crate::PLATFORM,
        present,
        &board_set,
    );
    errors
}

/// The answer's piece in a [`Window`] (WEB-56): its bytes in the
/// mailbox, the whole answer's length in `a`.
fn piece(w: &Window<'_>) -> Done {
    Done {
        len: w.len,
        a: w.total as u64,
        ..Done::default()
    }
}

/// `POST /api/config/check`: applies the operations of the request in
/// the first `len` mailbox bytes to its text (WEB-115) and checks the
/// result (WEB-126), as the Board tab's check. The mailbox takes the
/// answer's bytes from `at` on (WEB-56).
pub async fn card_check(
    vol: &Volume,
    dev: &mut SdHandle,
    mb: &mut [u8],
    len: usize,
    at: usize,
    present: &dyn Fn(u8) -> Present<'static>,
) -> Done {
    let (a, b) = halves();
    let start = form::text_start(&mb[..len]);
    let n = len - start;
    if n > a.len() {
        return failed(toml_limited());
    }
    a[..n].copy_from_slice(&mb[start..len]);
    let n = match form::apply_ops(&mb[..start], a, n) {
        Ok(n) => n,
        Err(OpError::TooLong) => return failed(toml_limited()),
        Err(OpError::Unknown) => return failed(flash!("unknown operation")),
    };
    // The answer's text has its passwords hidden (WEB-111).
    b[..n].copy_from_slice(&a[..n]);
    let Ok(shown) = form::hide_card_secrets(b, n, None) else {
        return failed(toml_limited());
    };
    let (s, e, ns, ne) = form::splice(&mb[start..len], &b[..shown]);
    let mut w = Window::new(mb, at);
    let _ = pieces!(&mut w, "{\"splice\":[", { s }, ",", { e }, ",");
    let _ = form::json_bytes(&mut w, &b[ns..ne]);
    let _ = w.write_str("],");
    b[..n].copy_from_slice(&a[..n]);
    card_check_json(&mut w, vol, dev, &a[..n], &mut b[..n], present).await;
    let _ = w.write_str("}");
    piece(&w)
}

/// `PUT /api/config?rev=N`: saves the text in the first `len` mailbox
/// bytes as `spork.toml` through `spork.new` (WEB-130) when the file on
/// the card still has revision `rev` (WEB-116) and the text has no
/// errors (WEB-128). The answer with the messages and model of a text
/// with errors goes into the mailbox from byte `at` on (WEB-56); the
/// file is written on the request with `at` 0.
pub async fn card_save(
    vol: &Volume,
    dev: &mut SdHandle,
    mb: &mut [u8],
    len: usize,
    rev: u32,
    at: usize,
    present: &dyn Fn(u8) -> Present<'static>,
) -> Done {
    let (a, b) = halves();
    let (on_card, file_len) = match crate::cardfile::read(vol, dev, TOML, b).await {
        Ok(n) => (revision(n.map(|n| &b[..n])), n.unwrap_or(0)),
        Err(_) => return failed(flash!("reading spork.toml failed")),
    };
    if on_card != rev {
        let mut w = SliceWriter { buf: mb, len: 0 };
        let _ = pieces!(&mut w, "{\"conflict\":true,\"rev\":", { on_card }, "}");
        return Done {
            error: flash!("spork.toml on the card changed meanwhile"),
            len: w.len,
            ..Done::default()
        };
    }
    // The request: operations (new passwords), an empty line, the text
    // with its passwords hidden, which take the file's values again.
    let start = form::text_start(&mb[..len]);
    let n = len - start;
    if n > a.len() {
        return failed(toml_limited());
    }
    a[..n].copy_from_slice(&mb[start..len]);
    let n = form::hide_card_secrets(a, n, Some(&b[..file_len]))
        .and_then(|n| form::apply_ops(&mb[..start], a, n));
    let len = match n {
        Ok(n) => n,
        Err(OpError::TooLong) => return failed(toml_limited()),
        Err(OpError::Unknown) => return failed(flash!("unknown operation")),
    };
    b[..len].copy_from_slice(&a[..len]);
    let mut w = Window::new(mb, at);
    let _ = w.write_str("{");
    let errors = card_check_json(&mut w, vol, dev, &a[..len], &mut b[..len], present).await;
    if errors > 0 {
        // The error is part of the answer, so its pieces carry it.
        let has_errors = flash!("spork.toml has errors");
        let _ = pieces!(&mut w, ",\"error\":\"", has_errors, "\"}");
        if at == 0 {
            crate::textlog::log_warn!("Web interface: {}", has_errors);
        }
        return Done {
            error: super::FORMATTED,
            ..piece(&w)
        };
    }
    if at > 0 {
        return failed(flash!("the text changed between the answer's pieces"));
    }
    match crate::cardfile::replace(vol, dev, TOML, TOML_NEW, &a[..len]).await {
        Ok(()) => {
            crate::textlog::log_info!("Web interface: spork.toml saved, {} bytes", len);
            let mut w = SliceWriter { buf: mb, len: 0 };
            let _ = pieces!(
                &mut w,
                "{\"saved\":true,\"bytes\":",
                { len },
                ",\"rev\":",
                { revision(Some(&a[..len])) },
                "}"
            );
            Done {
                len: w.len,
                ..Done::default()
            }
        }
        Err(e) => {
            crate::textlog::log_warn!("Writing spork.toml failed: {:?}", e);
            failed(flash!("writing spork.toml failed"))
        }
    }
}

/// `GET /api/config?file=converted`: `bluescsi.ini` converted to
/// `spork.toml` text into the mailbox (SCF-30, WEB-140).
pub async fn card_converted(vol: &Volume, dev: &mut SdHandle, mb: &mut [u8]) -> Done {
    let (_, b) = halves();
    let n = match crate::cardfile::read(vol, dev, INI, b).await {
        Ok(Some(n)) => n,
        Ok(None) => return failed(flash!("no bluescsi.ini on the card")),
        Err(_) => return failed(flash!("reading bluescsi.ini failed")),
    };
    let ini = spork_config::Ini::new(&b[..n]);
    // The limit of the file Convert writes (`card_convert`).
    let limit = CARD_TEXT_BYTES.min(mb.len());
    match spork_config::convert::convert(&ini, &mut mb[..limit], true, |_| {}) {
        Ok(len) => {
            // Passwords never leave the board (WEB-111), nor the original
            // lines kept above the keys.
            let len = form::hide_card_secrets(mb, len, None).unwrap_or(len);
            form::hide_ini_secrets(&mut mb[..len]);
            Done {
                len,
                ..Done::default()
            }
        }
        Err(_) => failed(converted_limited()),
    }
}

/// `POST /api/config/convert`: writes `spork.toml` converted from
/// `bluescsi.ini` with each key's original line above it (SCF-4,
/// WEB-140); an existing `spork.toml` stays. Answers
/// `{"converted":true,"bytes":N,"rev":R}`.
pub async fn card_convert(vol: &Volume, dev: &mut SdHandle, mb: &mut [u8]) -> Done {
    match write_converted(vol, dev).await {
        Ok((len, rev)) => {
            crate::textlog::log_info!("Web interface: bluescsi.ini converted to spork.toml");
            let mut w = SliceWriter { buf: mb, len: 0 };
            let _ = pieces!(
                &mut w,
                "{\"converted\":true,\"bytes\":",
                { len },
                ",\"rev\":",
                { rev },
                "}"
            );
            Done {
                len: w.len,
                ..Done::default()
            }
        }
        Err(e) => failed(e),
    }
}

/// Writes `spork.toml` converted from `bluescsi.ini` (SCF-4), for the web
/// interface and the console key `c`; an existing `spork.toml` stays.
/// The written length and the file's revision (WEB-116).
pub async fn write_converted(
    vol: &Volume,
    dev: &mut SdHandle,
) -> Result<(usize, u32), &'static str> {
    if crate::cardfile::exists(vol, dev, TOML).await {
        return Err(flash!("spork.toml exists; it is not overwritten"));
    }
    let (a, b) = halves();
    let n = match crate::cardfile::read(vol, dev, INI, b).await {
        Ok(Some(n)) => n,
        Ok(None) => return Err(flash!("no bluescsi.ini on the card")),
        Err(_) => return Err(flash!("reading bluescsi.ini failed")),
    };
    let ini = spork_config::Ini::new(&b[..n]);
    let Ok(len) = spork_config::convert::convert(&ini, a, true, |_| {}) else {
        return Err(converted_limited());
    };
    match crate::cardfile::replace(vol, dev, TOML, TOML_NEW, &a[..len]).await {
        Ok(()) => Ok((len, revision(Some(&a[..len])))),
        Err(_) => Err(flash!("writing spork.toml failed")),
    }
}

/// Entries per answer of `GET /api/images` (WEB-160).
const IMAGES_PER_PAGE: usize = 128;

/// `GET /api/images?from=N`: the image candidates of the directories
/// listed one per line in the first `len` mailbox bytes (the card root,
/// the scan directories and the image directories), from entry `from` on
/// (WEB-160): path, size, read-only, a directory mark, and the device
/// type, ID and block size its name implies. Configuration, log and
/// `.ori` files, hidden and system files are left out.
pub async fn images(
    vol: &Volume,
    dev: &mut SdHandle,
    mb: &mut [u8],
    len: usize,
    from: u32,
) -> Done {
    let (dirs, _) = halves();
    let len = len.min(1024);
    dirs[..len].copy_from_slice(&mb[..len]);
    let mut w = SliceWriter { buf: mb, len: 0 };
    let _ = w.write_str("{\"images\":[");
    let mut index = 0u32;
    let mut written = 0usize;
    let mut name = [0u8; spork_fs::NAME_BUF_LEN];
    let mut path = heapless::Vec::<u8, 160>::new();
    'dirs: for dir in dirs[..len].split(|&b| b == b'\n') {
        let dir = dir.trim_ascii();
        let Ok(d) = vol.open_dir(dev, dir).await else {
            continue;
        };
        let mut it = d.iter();
        loop {
            let e = match it.next(vol, dev, &mut name).await {
                Ok(Some(e)) => e,
                Ok(None) => break,
                Err(spork_fs::Error::NameTooLong) => continue,
                Err(_) => break,
            };
            let n = &name[..e.name_len];
            let a = e.attributes;
            if a.hidden()
                || a.0 & spork_fs::Attributes::SYSTEM != 0
                || spork_config::image_name::excluded(n)
                || n.ends_with(b".ori")
                || n.eq_ignore_ascii_case(b"log.txt")
                || n.eq_ignore_ascii_case(TOML)
                || n.eq_ignore_ascii_case(INI)
                || n.starts_with(b"spork-board")
            {
                continue;
            }
            index += 1;
            if index <= from {
                continue;
            }
            if written == IMAGES_PER_PAGE {
                break 'dirs;
            }
            path.clear();
            let start = dir.iter().take_while(|&&b| b == b'/').count();
            let end = dir.len()
                - dir[start..]
                    .iter()
                    .rev()
                    .take_while(|&&b| b == b'/')
                    .count();
            let dir = &dir[start..end];
            if !dir.is_empty() {
                let _ = path.extend_from_slice(dir);
                let _ = path.push(b'/');
            }
            let _ = path.extend_from_slice(n);
            let _ = w.write_str(if written == 0 { "{\"p\":" } else { ",{\"p\":" });
            let _ = form::json_bytes(&mut w, &path);
            let _ = pieces!(
                &mut w,
                ",\"s\":",
                { e.size },
                ",\"ro\":",
                { a.read_only() },
                ",\"d\":",
                { a.is_dir() }
            );
            if let Some(i) = spork_config::image_name::image_name(n, crate::BOARD.ids > 8) {
                let t = spork_config::scf::DEVICE_TYPES
                    .iter()
                    .find(|x| x.1 == i.device_type)
                    .map_or("", |x| x.0);
                let _ = pieces!(&mut w, ",\"t\":\"", { t }, "\"");
                if let Some(id) = i.id {
                    let _ = pieces!(&mut w, ",\"id\":", { id });
                }
                if let Some(bs) = i.block_size {
                    let _ = pieces!(&mut w, ",\"bs\":", { bs });
                }
            }
            let _ = w.write_str("}");
            written += 1;
        }
    }
    let more = written == IMAGES_PER_PAGE;
    let _ = pieces!(
        &mut w,
        "],\"next\":",
        { if more { index - 1 } else { 0 } },
        "}"
    );
    Done {
        len: w.len,
        ..Done::default()
    }
}

/// `POST /api/board/import[?apply=1]`: the uploaded `spork-board.toml` in
/// the first `len` mailbox bytes, imported by BCF-64: keys it sets take
/// its values, keys it leaves out their defaults, rejected keys and the
/// secrets it leaves out keep their board values. The answer lists each
/// key applied and each entry rejected with its message (BCF-65,
/// WEB-152); with `apply` the result becomes the board configuration and
/// is saved. Returns the answer and whether the targets are to be set up
/// again.
#[inline(never)]
pub fn board_import(mb: &mut [u8], len: usize, apply: bool, wifi: bool) -> (Done, bool) {
    let [a, b, _] = texts();
    if len > a.len() {
        return (too_long(), false);
    }
    a[..len].copy_from_slice(&mb[..len]);
    b[..len].copy_from_slice(&mb[..len]);
    let ctx = Ctx {
        text: &b[..len],
        board: true,
        ids: crate::HW.ids,
    };
    let mut w = SliceWriter { buf: mb, len: 0 };
    let _ = w.write_str("{\"events\":[");
    let mut first = true;
    let (new, counts) = spork_config::board::import(&mut a[..len], bcf::board(), crate::HW, |e| {
        let _ = w.write_str(if first { "" } else { "," });
        first = false;
        match e {
            spork_config::board::ImportEvent::Applied { line, key } => {
                let _ = pieces!(
                    &mut w,
                    "{\"ok\":true,\"line\":",
                    { line },
                    ",\"key\":\"",
                    { key.def().name },
                    "\"}"
                );
            }
            spork_config::board::ImportEvent::Rejected(d) => {
                let _ = form::Message::of(d, &ctx).json(&mut w, &ctx);
            }
            spork_config::board::ImportEvent::TableRejected { line, table } => {
                let _ = pieces!(
                    &mut w,
                    "{\"sev\":\"e\",\"line\":",
                    { line },
                    ",\"m\":\"line ",
                    { line },
                    ": table [",
                    { table },
                    "] has an error; its keys keep their board values\"}"
                );
            }
        }
    });
    // The RAM disk and WiFi share one buffer (BCF-49): the key the board
    // lacks keeps its board value.
    let (mut new, mut counts) = (new, counts);
    // PLT-114b: over WiFi the key keeps its board value.
    if wifi && unsigned_changed(&new) {
        new.copy_key(bcf::board(), Key::WebAllowUnsignedFirmware);
        counts.rejected += 1;
        let _ = w.write_str(if first { "" } else { "," });
        first = false;
        let _ = w.write_str("{\"sev\":\"e\",\"m\":");
        spork_web::json::string(&mut w, UNSIGNED_OVER_WIFI.as_bytes());
        let _ = w.write_str("}");
    }
    // WEB-172j: an imported check without a board number gets one.
    match new.update_id_due() {
        Some(true) => {
            if let Some(id) = new_update_id() {
                let _ = new.set(
                    Key::WebUpdateId,
                    spork_config::board::Val::Str(id.as_bytes()),
                );
            }
        }
        Some(false) => new.unset(Key::WebUpdateId),
        None => {}
    }
    if let Some(k) = bcf::shared_buffer_conflict(&new) {
        new.copy_key(bcf::board(), k);
        counts.rejected += 1;
        let _ = w.write_str(if first { "" } else { "," });
        let _ = w.write_str("{\"sev\":\"e\",\"m\":");
        spork_web::json::string(&mut w, bcf::shared_buffer_message(k).as_bytes());
        let _ = w.write_str("}");
    }
    let _ = pieces!(
        &mut w,
        "],\"applied\":",
        { counts.applied },
        ",\"rejected\":",
        { counts.rejected }
    );
    let mut reload = false;
    if apply {
        reload = Key::ALL.into_iter().any(|k| {
            bcf::cmd::Apply::Reload == bcf::cmd::apply_class(k) && new.get(k) != bcf::board().get(k)
        });
        *bcf::board_mut() = new;
        bcf::changed(true);
        let saved = bcf::save_now();
        super::save_wifi_password(bcf::board());
        crate::textlog::log_info!(
            "Board configuration imported from the web interface: {} keys, {} rejected",
            counts.applied,
            counts.rejected
        );
        let _ = pieces!(&mut w, ",\"saved\":", { saved }, ",\"rev\":", {
            bcf::revision()
        });
    }
    let _ = w.write_str("}");
    (
        Done {
            len: w.len,
            ..Done::default()
        },
        reload,
    )
}

/// `POST /api/board/wifi-from-card`: stores the card's WiFi settings on
/// the board (BCF-32, BCF-82, WEB-151) and joins that network at once
/// where WiFi is at hand (WEB-156).
#[inline(never)]
pub fn wifi_from_card(mb: &mut [u8]) -> Done {
    let stored = bcf::card().is_some_and(|c| bcf::board_mut().wifi_from_card(&c.wifi));
    if !stored {
        return failed(flash!("the card configuration has no WiFi network"));
    }
    bcf::changed(false);
    let saved = bcf::save_now();
    let joining = crate::wifi::join_now(bcf::board(), crate::HW);
    let mut w = SliceWriter { buf: mb, len: 0 };
    let _ = pieces!(
        &mut w,
        "{\"stored\":true,\"saved\":",
        { saved },
        ",\"joining\":",
        { joining },
        ",\"rev\":",
        { bcf::revision() },
        "}"
    );
    Done {
        len: w.len,
        ..Done::default()
    }
}
