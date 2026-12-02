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

/// Three text buffers in the transfer buffer.
fn texts() -> [&'static mut [u8]; 3] {
    // SAFETY: jobs run while the bus is free and no disk runs a command.
    let all = unsafe { SharedBuffer::transfer_scratch() };
    let (a, rest) = all.split_at_mut(4096);
    let (b, rest) = rest.split_at_mut(4096);
    [
        &mut a[..TEXT_MAX],
        &mut b[..TEXT_MAX],
        &mut rest[..TEXT_MAX],
    ]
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
pub fn save(mb: &mut [u8], len: usize, rev: u32, join: bool) -> (Done, bool) {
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
    let n = match working(&mb[..len], a) {
        Ok(n) => n,
        Err(d) => return (d, false),
    };
    let shown = match hidden(&a[..n], b) {
        Ok(s) => s,
        Err(d) => return (d, false),
    };
    c[..n].copy_from_slice(&a[..n]);
    let mut w = SliceWriter { buf: mb, len: 0 };
    let _ = w.write_str("{");
    let (new, errors) = check_and_model(&mut w, &b[..shown], &mut c[..n]);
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
    let reload = Key::ALL.into_iter().any(|k| {
        bcf::cmd::apply_class(k) == bcf::cmd::Apply::Reload && new.get(k) != bcf::board().get(k)
    });
    *bcf::board_mut() = new;
    bcf::changed(false);
    let saved = bcf::save_text(&a[..n]);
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
