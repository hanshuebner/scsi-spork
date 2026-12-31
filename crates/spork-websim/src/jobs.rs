//! The requests core 0 serves in the firmware: the Board tab
//! (`firmware/src/web/form.rs`), the SD card tab and the image picker
//! (`form.rs`, `service.rs`, `images.rs`), each built from the same
//! `spork-config` calls with buffers of the firmware's sizes.

use core::fmt::Write as _;
use std::time::{Duration, Instant};

use spork_config::board::{self, BoardConfig, Key};
use spork_config::card_form;
use spork_config::form::{self, CardView, Ctx, Message, OpError, Severity};
use spork_config::toml::Document;
use spork_config::{Diagnostic, Ini};

use crate::Chip;
use crate::json::Cap;
use crate::sim::{
    BOARD, Create, Done, FORMATTED, Free, PLATFORM, Phase, Sim, TEXT_MAX, present, reloads,
};

/// PLT-114b: the key is set over the USB link or the console only.
const UNSIGNED_OVER_WIFI: &str =
    "web.allow-unsigned-firmware is set over the USB link or the console, not over WiFi";

/// Which configuration file `GET /api/config` reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFile {
    Active,
    Toml,
    Ini,
    Converted,
}

/// Entries per answer of `POST /api/images` (WEB-160).
const IMAGES_PER_PAGE: usize = 128;

fn too_long() -> Done {
    Done::failed("the board configuration is longer than 4064 bytes")
}

/// Messages into the answer, with their count of errors.
struct Msgs<'w> {
    w: &'w mut Cap,
    errors: u32,
    first: bool,
}

impl Msgs<'_> {
    fn push(&mut self, m: Message<'_>, ctx: &Ctx<'_>) {
        if m.severity == Severity::Error {
            self.errors += 1;
        }
        if !self.first {
            let _ = self.w.write_str(",");
        }
        self.first = false;
        let _ = m.json(self.w, ctx);
    }
}

impl Sim {
    /// A capacity-checked writer of the mailbox's size.
    fn mb(&self) -> Cap {
        Cap::new(self.mailbox())
    }

    /// Half the transfer buffer: the texts of the SD card tab.
    fn half(&self) -> usize {
        self.opts.chip.transfer() / 2
    }

    /// The answer to a `spork.toml` longer than half the transfer buffer.
    fn toml_limited(&self) -> String {
        format!("spork.toml is limited to {} KiB", self.half() / 1024)
    }

    /// The answer to a conversion longer than half the transfer buffer.
    fn converted_limited(&self) -> String {
        format!(
            "the converted file is longer than {} KiB",
            self.half() / 1024
        )
    }

    fn mailbox_full(&self, w: &Cap, what: &str) {
        if w.overflow {
            eprintln!(
                "websim: the answer of {what} outgrows the {} mailbox of {} bytes",
                self.opts.chip.name(),
                self.mailbox()
            );
        }
    }

    // -----------------------------------------------------------------
    // The Board tab.

    fn hidden(&self, text: &[u8], out: &mut [u8]) -> Result<usize, Done> {
        if text.len() > out.len() {
            return Err(too_long());
        }
        out[..text.len()].copy_from_slice(text);
        form::hide_secrets(out, text.len(), &self.board.cfg, false).map_err(|_| too_long())
    }

    fn board_head(&self, w: &mut Cap) {
        let _ = write!(
            w,
            "{{\"rev\":{},\"saves\":{},\"hw\":{{\"ids\":{},\"ramdisk_max\":{},\"shared_ram\":{}}},",
            self.revision(),
            self.board.saves,
            self.hw.ids,
            self.hw.ramdisk_max,
            self.shared_ram()
        );
    }

    /// `"messages":[…],"errors":N,"model":[…]` for the text `shown` and
    /// the same text with its passwords in `parse`.
    fn check_and_model(&self, w: &mut Cap, shown: &[u8], parse: &mut [u8]) -> (BoardConfig, u32) {
        let ctx = Ctx {
            text: shown,
            board: true,
            ids: self.hw.ids,
        };
        let _ = w.write_str("\"messages\":[");
        let mut m = Msgs {
            w,
            errors: 0,
            first: true,
        };
        let (c, _doc) =
            form::check_board(parse, &self.board.cfg, self.hw, self.shared_ram(), |msg| {
                m.push(msg, &ctx)
            });
        let errors = m.errors;
        let _ = write!(w, "],\"errors\":{errors},\"model\":");
        let card = self.card_info.as_ref().map(|c| CardView {
            file: c.file,
            lines: &c.lines,
        });
        let _ = form::board_model(w, &c, shown, self.hw, card.as_ref());
        (c, errors)
    }

    /// The request's working copy: the passwords revealed, the
    /// operations applied.
    fn working(&self, req: &[u8], a: &mut [u8]) -> Result<usize, Done> {
        let start = form::text_start(req);
        let n = req.len() - start;
        if n > a.len() {
            return Err(too_long());
        }
        a[..n].copy_from_slice(&req[start..]);
        let n = form::hide_secrets(a, n, &self.board.cfg, true).map_err(|_| too_long())?;
        form::apply_ops(&req[..start], a, n).map_err(|e| match e {
            OpError::TooLong => too_long(),
            OpError::Unknown => Done::failed("unknown operation"),
        })
    }

    /// `GET /api/board`.
    pub fn board_get(&self) -> Done {
        let a = match self.working_text() {
            Ok(t) => t,
            Err(e) => return Done::failed(e),
        };
        let mut b = vec![0u8; TEXT_MAX];
        let shown = match self.hidden(&a, &mut b) {
            Ok(n) => n,
            Err(d) => return d,
        };
        let mut w = self.mb();
        self.board_head(&mut w);
        let _ = w.write_str("\"text\":");
        let _ = form::json_bytes(&mut w, &b[..shown]);
        let _ = w.write_str(",");
        let mut c = a.clone();
        self.check_and_model(&mut w, &b[..shown], &mut c);
        let _ = w.write_str("}");
        self.mailbox_full(&w, "GET /api/board");
        Done::ok(w.s)
    }

    /// `POST /api/board/check`.
    pub fn board_check(&self, req: &[u8]) -> Done {
        let mut a = vec![0u8; TEXT_MAX];
        let mut b = vec![0u8; TEXT_MAX];
        let n = match self.working(req, &mut a) {
            Ok(n) => n,
            Err(d) => return d,
        };
        let shown = match self.hidden(&a[..n], &mut b) {
            Ok(s) => s,
            Err(d) => return d,
        };
        let start = form::text_start(req);
        let (s, e, ns, ne) = form::splice(&req[start..], &b[..shown]);
        let mut w = self.mb();
        self.board_head(&mut w);
        let _ = write!(w, "\"splice\":[{s},{e},");
        let _ = form::json_bytes(&mut w, &b[ns..ne]);
        let _ = w.write_str("],");
        self.check_and_model(&mut w, &b[..shown], &mut a[..n]);
        let _ = w.write_str("}");
        self.mailbox_full(&w, "POST /api/board/check");
        Done::ok(w.s)
    }

    /// `PUT /api/board?rev=N[&join=1]`; the answer and whether the
    /// targets were set up again.
    pub fn board_save(&mut self, req: &[u8], rev: u32, join: bool) -> Done {
        if rev != self.revision() {
            return Done {
                body: format!("{{\"conflict\":true,\"rev\":{}}}", self.revision()),
                error: "the board configuration changed meanwhile".into(),
            };
        }
        let mut a = vec![0u8; TEXT_MAX];
        let mut b = vec![0u8; TEXT_MAX];
        let n = match self.working(req, &mut a) {
            Ok(n) => n,
            Err(d) => return d,
        };
        let shown = match self.hidden(&a[..n], &mut b) {
            Ok(s) => s,
            Err(d) => return d,
        };
        let mut c = a[..n].to_vec();
        let mut w = self.mb();
        let _ = w.write_str("{");
        let (mut new, mut errors) = self.check_and_model(&mut w, &b[..shown], &mut c);
        // WEB-172j: the update id follows the check.
        let mut n = n;
        if errors == 0
            && let Some(create) = new.update_id_due()
        {
            let op = if create {
                format!("set web update-id \"{}\"\n", self.new_update_id())
            } else {
                "unset web update-id\n".to_string()
            };
            n = match form::apply_ops(op.as_bytes(), &mut a, n) {
                Ok(n) => n,
                Err(_) => return too_long(),
            };
            let shown = match self.hidden(&a[..n], &mut b) {
                Ok(s) => s,
                Err(d) => return d,
            };
            let mut c = a[..n].to_vec();
            w = self.mb();
            let _ = w.write_str("{");
            (new, errors) = self.check_and_model(&mut w, &b[..shown], &mut c);
        }
        // PLT-114b: unsigned firmware is allowed over the USB link only.
        if self.opts.link == crate::Link::Wifi
            && new.get(Key::WebAllowUnsignedFirmware)
                != self.board.cfg.get(Key::WebAllowUnsignedFirmware)
        {
            let _ = w.write_str("}");
            return Done {
                body: w.s,
                error: UNSIGNED_OVER_WIFI.into(),
            };
        }
        if errors > 0 {
            let _ = w.write_str("}");
            return Done {
                body: w.s,
                error: "the board configuration has errors".into(),
            };
        }
        if let Some(k) = self.shared_buffer_conflict(&new) {
            let _ = w.write_str("}");
            return Done {
                body: w.s,
                error: self.shared_buffer_message(k),
            };
        }
        let reload = Key::ALL
            .into_iter()
            .any(|k| reloads(k) && new.get(k) != self.board.cfg.get(k));
        self.board.cfg = new;
        self.changed(false);
        let saved = self.save_text(&a[..n]);
        self.save_web_password();
        let joining = join && self.join_now();
        let body = format!(
            "{{\"saved\":{saved},\"rev\":{},\"saves\":{},\"reload\":{reload},\"joining\":{joining}}}",
            self.revision(),
            self.board.saves
        );
        self.log(&format!(
            "Web interface: board configuration saved{}",
            if reload { ", applying" } else { "" }
        ));
        if reload {
            self.reload();
        }
        Done::ok(body)
    }

    /// `POST /api/board/import[?apply=1]` (BCF-64, BCF-65).
    pub fn board_import(&mut self, req: &[u8], apply: bool) -> Done {
        if req.len() > TEXT_MAX {
            return too_long();
        }
        let mut a = req.to_vec();
        let b = req.to_vec();
        let ctx = Ctx {
            text: &b,
            board: true,
            ids: self.hw.ids,
        };
        let mut w = self.mb();
        let _ = w.write_str("{\"events\":[");
        let mut first = true;
        let (new, counts) = board::import(&mut a, &self.board.cfg, self.hw, |e| {
            let _ = w.write_str(if first { "" } else { "," });
            first = false;
            match e {
                board::ImportEvent::Applied { line, key } => {
                    let _ = write!(
                        w,
                        "{{\"ok\":true,\"line\":{line},\"key\":\"{}\"}}",
                        key.def().name
                    );
                }
                board::ImportEvent::Rejected(d) => {
                    let _ = Message::of(d, &ctx).json(&mut w, &ctx);
                }
                board::ImportEvent::TableRejected { line, table } => {
                    let _ = write!(
                        w,
                        "{{\"sev\":\"e\",\"line\":{line},\"m\":\"line {line}: table [{table}] has an error; its keys keep their board values\"}}"
                    );
                }
            }
        });
        let (mut new, mut counts) = (new, counts);
        // PLT-114b: over WiFi the key keeps its board value.
        if self.opts.link == crate::Link::Wifi
            && new.get(Key::WebAllowUnsignedFirmware)
                != self.board.cfg.get(Key::WebAllowUnsignedFirmware)
        {
            new.copy_key(&self.board.cfg, Key::WebAllowUnsignedFirmware);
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
                let id = self.new_update_id();
                let _ = new.set(Key::WebUpdateId, board::Val::Str(id.as_bytes()));
            }
            Some(false) => new.unset(Key::WebUpdateId),
            None => {}
        }
        if let Some(k) = self.shared_buffer_conflict(&new) {
            new.copy_key(&self.board.cfg, k);
            counts.rejected += 1;
            let _ = w.write_str(if first { "" } else { "," });
            let _ = w.write_str("{\"sev\":\"e\",\"m\":");
            spork_web::json::string(&mut w, self.shared_buffer_message(k).as_bytes());
            let _ = w.write_str("}");
        }
        let _ = write!(
            w,
            "],\"applied\":{},\"rejected\":{}",
            counts.applied, counts.rejected
        );
        if apply {
            let reload = Key::ALL
                .into_iter()
                .any(|k| reloads(k) && new.get(k) != self.board.cfg.get(k));
            self.board.cfg = new;
            self.changed(true);
            let saved = self.save_now();
            self.save_web_password();
            self.log(&format!(
                "Board configuration imported from the web interface: {} keys, {} rejected",
                counts.applied, counts.rejected
            ));
            let _ = write!(w, ",\"saved\":{saved},\"rev\":{}", self.revision());
            if reload {
                self.reload();
            }
            self.board_changed();
        }
        let _ = w.write_str("}");
        Done::ok(w.s)
    }

    /// `POST /api/board/wifi-from-card` (BCF-32, WEB-151).
    pub fn wifi_from_card(&mut self) -> Done {
        let stored = match &self.card_info {
            Some(c) => {
                let wifi = c.wifi.clone();
                self.board.cfg.wifi_from_card(&wifi)
            }
            None => false,
        };
        if !stored {
            return Done::failed("the card configuration has no WiFi network");
        }
        self.changed(false);
        let saved = self.save_now();
        self.board_changed();
        let joining = self.join_now();
        Done::ok(format!(
            "{{\"stored\":true,\"saved\":{saved},\"joining\":{joining},\"rev\":{}}}",
            self.revision()
        ))
    }

    // -----------------------------------------------------------------
    // The SD card tab.

    fn card_volume(&self) -> Result<(), Done> {
        let Some(c) = &self.card else {
            return Err(Done::failed("no SD card"));
        };
        if c.volume.is_none() {
            return Err(Done::failed("the SD card has no file system"));
        }
        Ok(())
    }

    fn file(&self, name: &str) -> Option<Vec<u8>> {
        self.volume().and_then(|v| v.read(name)).map(<[u8]>::to_vec)
    }

    /// The revision of a card configuration text (WEB-116).
    pub fn card_revision(text: Option<&[u8]>) -> u32 {
        text.map_or(0, spork_config::board_flash::crc32)
    }

    /// `GET /api/logfile[?offset=N]`: offset, size and text.
    pub fn logfile(&self, offset: Option<u64>) -> Result<(u64, u64, Vec<u8>), Done> {
        self.card_volume()?;
        let Some(d) = self.file("log.txt") else {
            return Err(Done::failed("no log.txt on the card"));
        };
        let size = d.len() as u64;
        let off = offset
            .unwrap_or(size.saturating_sub(self.mailbox() as u64))
            .min(size);
        let n = ((size - off) as usize).min(self.mailbox());
        Ok((off, size, d[off as usize..off as usize + n].to_vec()))
    }

    /// `GET /api/config[?file=…]`: the prefix members and the text.
    pub fn config_get(&self, which: ConfigFile) -> Result<(String, Vec<u8>), Done> {
        self.card_volume()?;
        let toml = self.file("spork.toml");
        let ini = self.file("bluescsi.ini");
        let (has_toml, has_ini) = (toml.is_some(), ini.is_some());
        let (a, b, text) = if which == ConfigFile::Converted {
            let Some(ini) = ini else {
                return Err(Done::failed("no bluescsi.ini on the card"));
            };
            let half = self.half();
            let ini = &ini[..ini.len().min(half)];
            let mut mb = vec![0u8; self.mailbox()];
            let limit = half.min(mb.len());
            let len = match spork_config::convert::convert(
                &Ini::new(ini),
                &mut mb[..limit],
                true,
                |_| {},
            ) {
                Ok(len) => len,
                Err(_) => return Err(Done::failed(&self.converted_limited())),
            };
            let len = form::hide_card_secrets(&mut mb, len, None).unwrap_or(len);
            mb.truncate(len);
            (u64::from(has_toml) | 2, 0u64, mb)
        } else {
            let file = match which {
                ConfigFile::Toml => toml.map(|t| (t, 1u64)),
                ConfigFile::Ini => ini.map(|t| (t, 2)),
                ConfigFile::Active if has_toml => toml.map(|t| (t, 1)),
                _ => ini.map(|t| (t, 2)),
            };
            let a = u64::from(has_toml) | u64::from(has_ini) << 1;
            match file {
                None => (a, 0, Vec::new()),
                Some((data, code)) => {
                    let n = data.len().min(self.mailbox());
                    let mut mb = vec![0u8; self.mailbox()];
                    mb[..n].copy_from_slice(&data[..n]);
                    let rev = if code == 1 {
                        Self::card_revision(Some(&mb[..n]))
                    } else {
                        0
                    };
                    let len = if code == 1 {
                        form::hide_card_secrets(&mut mb, n, None).unwrap_or(n)
                    } else {
                        form::hide_ini_secrets(&mut mb[..n]);
                        n
                    };
                    mb.truncate(len);
                    (a, code | u64::from(rev) << 8, mb)
                }
            }
        };
        let (t, i) = (a & 1 != 0, a & 2 != 0);
        let prefix = format!(
            "\"source\":\"{}\",\"file\":{},\"toml\":{},\"ini\":{},\"max_bytes\":{},\"rev\":{},",
            if t {
                "spork.toml"
            } else if i {
                "bluescsi.ini"
            } else {
                "defaults"
            },
            match b & 0xff {
                1 => "\"spork.toml\"",
                2 => "\"bluescsi.ini\"",
                _ => "null",
            },
            t,
            i,
            self.half(),
            b >> 8
        );
        Ok((prefix, text))
    }

    /// `"messages":[…],"errors":N,"model":{…}` for the card text `text`,
    /// parsed in `parse` (WEB-102, WEB-126).
    fn card_check_json(&self, w: &mut Cap, text: &[u8], parse: &mut [u8]) -> u32 {
        let ctx = Ctx {
            text,
            board: false,
            ids: BOARD.ids,
        };
        let _ = w.write_str("\"messages\":[");
        let mut m = Msgs {
            w,
            errors: 0,
            first: true,
        };
        let doc = Document::parse(parse, |e| {
            m.push(Message::of(Diagnostic::Syntax(e), &ctx), &ctx);
        });
        let s = form::check_card(&doc, text, BOARD, &self.board.cfg, self.hw, |msg| {
            m.push(msg, &ctx)
        });
        let v = self.volume();
        let on_card = |path: &[u8]| {
            path.len() >= 4 && path[..4].eq_ignore_ascii_case(b"RAW:")
                || v.is_some_and(|v| v.lookup(&String::from_utf8_lossy(path)).is_some())
        };
        for id in 0..BOARD.ids {
            let d = &s.devices[usize::from(id)];
            let table = format!("device.{id}");
            for (key, path) in d
                .images
                .iter()
                .flatten()
                .map(|p| (&b"image"[..], *p))
                .chain(d.img_dir.map(|p| (&b"image-dir"[..], p)))
                .chain(d.switch_image.map(|p| (&b"switch-image"[..], p)))
            {
                if on_card(path) {
                    continue;
                }
                let line = form::find_line(text, table.as_bytes(), key)
                    .or_else(|| form::find_line(text, table.as_bytes(), b"images"));
                if let Some(line) = line {
                    m.push(
                        Message {
                            severity: Severity::Warning,
                            line,
                            col: 1,
                            diag: form::Problem::Missing(path),
                        },
                        &ctx,
                    );
                }
            }
        }
        let errors = m.errors;
        let _ = write!(w, "],\"errors\":{errors},\"model\":");
        let board_set =
            |k: &str| Key::find(b"system", k.as_bytes()).is_some_and(|k| self.board.cfg.is_set(k));
        let present = |id: u8| present(self, id);
        let _ = card_form::card_model(w, text, &s, BOARD, PLATFORM, &present, &board_set);
        errors
    }

    /// `POST /api/config/check` (WEB-115, WEB-126): the whole answer,
    /// which the route serves in pieces of the mailbox's size (WEB-56).
    pub fn card_check(&self, req: &[u8]) -> Done {
        if let Err(d) = self.card_volume() {
            return d;
        }
        let half = self.half();
        let limited = &self.toml_limited();
        let start = form::text_start(req);
        let n = req.len() - start;
        if n > half {
            return Done::failed(limited);
        }
        let mut a = vec![0u8; half];
        let mut b = vec![0u8; half];
        a[..n].copy_from_slice(&req[start..]);
        let n = match form::apply_ops(&req[..start], &mut a, n) {
            Ok(n) => n,
            Err(OpError::TooLong) => return Done::failed(limited),
            Err(OpError::Unknown) => return Done::failed("unknown operation"),
        };
        b[..n].copy_from_slice(&a[..n]);
        let Ok(shown) = form::hide_card_secrets(&mut b, n, None) else {
            return Done::failed(limited);
        };
        let (s, e, ns, ne) = form::splice(&req[start..], &b[..shown]);
        let mut w = Cap::new(usize::MAX);
        let _ = write!(w, "{{\"splice\":[{s},{e},");
        let _ = form::json_bytes(&mut w, &b[ns..ne]);
        let _ = w.write_str("],");
        b[..n].copy_from_slice(&a[..n]);
        self.card_check_json(&mut w, &a[..n], &mut b[..n]);
        let _ = w.write_str("}");
        Done::ok(w.s)
    }

    /// `PUT /api/config?rev=N[&apply=1][&at=N]` (WEB-116, WEB-128,
    /// WEB-130): the whole answer, which the route serves in pieces of the
    /// mailbox's size (WEB-56); the file is written with `at` 0.
    pub fn card_save(&mut self, req: &[u8], rev: u32, apply: bool, at: usize) -> Done {
        if let Err(d) = self.card_volume() {
            return d;
        }
        let half = self.half();
        let limited = &self.toml_limited();
        let file = self.file("spork.toml");
        let on_card = Self::card_revision(file.as_deref());
        let file = file.unwrap_or_default();
        let file = &file[..file.len().min(half)];
        if on_card != rev {
            return Done {
                body: format!("{{\"conflict\":true,\"rev\":{on_card}}}"),
                error: "spork.toml on the card changed meanwhile".into(),
            };
        }
        let start = form::text_start(req);
        let n = req.len() - start;
        if n > half {
            return Done::failed(limited);
        }
        let mut a = vec![0u8; half];
        a[..n].copy_from_slice(&req[start..]);
        let n = form::hide_card_secrets(&mut a, n, Some(file))
            .and_then(|n| form::apply_ops(&req[..start], &mut a, n));
        let len = match n {
            Ok(n) => n,
            Err(OpError::TooLong) => return Done::failed(limited),
            Err(OpError::Unknown) => return Done::failed("unknown operation"),
        };
        let mut b = a[..len].to_vec();
        let mut w = Cap::new(usize::MAX);
        let _ = w.write_str("{");
        let errors = self.card_check_json(&mut w, &a[..len], &mut b);
        if errors > 0 {
            let _ = w.write_str(",\"error\":\"spork.toml has errors\"}");
            return Done {
                body: w.s,
                error: FORMATTED.into(),
            };
        }
        if at > 0 {
            return Done::failed("the text changed between the answer's pieces");
        }
        let text = a[..len].to_vec();
        if let Some(v) = self.volume_mut() {
            v.write("spork.new", &text);
            v.rename("spork.new", "spork.toml");
        }
        self.log(&format!("Web interface: spork.toml saved, {len} bytes"));
        self.files_changed();
        let body = format!(
            "{{\"saved\":true,\"bytes\":{len},\"rev\":{}}}",
            Self::card_revision(Some(&text))
        );
        if apply {
            self.reload();
        }
        Done::ok(body)
    }

    /// `POST /api/config/convert` (SCF-4, WEB-140):
    /// `{"converted":true,"bytes":N,"rev":R}`.
    pub fn card_convert(&mut self) -> Done {
        if let Err(d) = self.card_volume() {
            return d;
        }
        if self.file("spork.toml").is_some() {
            return Done::failed("spork.toml exists; it is not overwritten");
        }
        let Some(ini) = self.file("bluescsi.ini") else {
            return Done::failed("no bluescsi.ini on the card");
        };
        let half = self.half();
        let ini = &ini[..ini.len().min(half)];
        let mut a = vec![0u8; half];
        let Ok(len) = spork_config::convert::convert(&Ini::new(ini), &mut a, true, |_| {}) else {
            return Done::failed(&self.converted_limited());
        };
        if let Some(v) = self.volume_mut() {
            v.write("spork.new", &a[..len]);
            v.rename("spork.new", "spork.toml");
        }
        self.files_changed();
        self.log("Web interface: bluescsi.ini converted to spork.toml");
        Done::ok(format!(
            "{{\"converted\":true,\"bytes\":{len},\"rev\":{}}}",
            Self::card_revision(Some(&a[..len]))
        ))
    }

    /// `DELETE /api/config`.
    pub fn card_delete(&mut self) -> Done {
        if let Err(d) = self.card_volume() {
            return d;
        }
        if let Some(v) = self.volume_mut() {
            v.remove("spork.toml");
        }
        self.files_changed();
        self.log("Web interface: spork.toml removed");
        Done::ok(String::new())
    }

    /// `POST /api/images?from=N` (WEB-160).
    pub fn images(&self, req: &[u8], from: u32) -> Done {
        if let Err(d) = self.card_volume() {
            return d;
        }
        let v = self.volume().expect("checked");
        let dirs = &req[..req.len().min(1024)];
        let mut w = self.mb();
        let _ = w.write_str("{\"images\":[");
        let mut index = 0u32;
        let mut written = 0usize;
        'dirs: for dir in dirs.split(|&b| b == b'\n') {
            let dir = String::from_utf8_lossy(dir.trim_ascii()).into_owned();
            let Some(list) = v.list(&dir) else {
                continue;
            };
            for e in list {
                let n = e.path.rsplit('/').next().unwrap_or("");
                let nb = n.as_bytes();
                if e.hidden
                    || spork_config::image_name::excluded(nb)
                    || nb.ends_with(b".ori")
                    || nb.eq_ignore_ascii_case(b"log.txt")
                    || nb.eq_ignore_ascii_case(b"spork.toml")
                    || nb.eq_ignore_ascii_case(b"bluescsi.ini")
                    || nb.starts_with(b"spork-board")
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
                let d = dir.trim_matches('/');
                let path = if d.is_empty() {
                    n.to_string()
                } else {
                    format!("{d}/{n}")
                };
                let _ = w.write_str(if written == 0 { "{\"p\":" } else { ",{\"p\":" });
                let _ = form::json_bytes(&mut w, path.as_bytes());
                let _ = write!(
                    w,
                    ",\"s\":{},\"ro\":{},\"d\":{}",
                    e.size, e.read_only, e.dir
                );
                if let Some(i) = spork_config::image_name::image_name(nb, BOARD.ids > 8) {
                    let t = spork_config::scf::DEVICE_TYPES
                        .iter()
                        .find(|x| x.1 == i.device_type)
                        .map_or("", |x| x.0);
                    let _ = write!(w, ",\"t\":\"{t}\"");
                    if let Some(id) = i.id {
                        let _ = write!(w, ",\"id\":{id}");
                    }
                    if let Some(bs) = i.block_size {
                        let _ = write!(w, ",\"bs\":{bs}");
                    }
                }
                let _ = w.write_str("}");
                written += 1;
            }
        }
        let more = written == IMAGES_PER_PAGE;
        let _ = write!(w, "],\"next\":{}}}", if more { index - 1 } else { 0 });
        self.mailbox_full(&w, "POST /api/images");
        Done::ok(w.s)
    }

    /// `"free":N` or `"free":null,"counting":true`; starts counting when
    /// the free space is unknown (WEB-161).
    fn free_json(&mut self, w: &mut Cap) {
        let Some(v) = self.volume() else {
            let _ = w.write_str("\"free\":null");
            return;
        };
        let (kind, bytes, free) = (v.kind, v.bytes, v.free());
        if self.free == Free::Unknown {
            // FAT32 keeps the count in its FSInfo sector; exFAT is counted
            // in pieces, about a second for a card of 32 GB.
            self.free = if kind == "FAT32" {
                Free::Known(free)
            } else {
                Free::Counting(Instant::now() + Duration::from_millis(bytes / 32_000_000 + 300))
            };
        }
        match self.free {
            Free::Known(n) => {
                let _ = write!(w, "\"free\":{n}");
            }
            _ => {
                let _ = w.write_str("\"free\":null,\"counting\":true");
            }
        }
    }

    /// `GET /api/images/state`.
    pub fn images_state(&mut self) -> Done {
        let mut w = self.mb();
        let _ = w.write_str("{");
        self.free_json(&mut w);
        let _ = w.write_str(",\"create\":");
        let mut p = String::new();
        self.progress_json(&mut p);
        let _ = w.write_str(&p);
        let _ = w.write_str("}");
        Done::ok(w.s)
    }

    /// `POST /api/images/create`: the path, a line break and the size
    /// (WEB-163, CFG-100, CFG-101).
    pub fn create_image(&mut self, req: &[u8]) -> Done {
        let nl = req.iter().position(|&b| b == b'\n').unwrap_or(req.len());
        let path = String::from_utf8_lossy(req[..nl].trim_ascii()).into_owned();
        let size = core::str::from_utf8(&req[(nl + 1).min(req.len())..])
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let name = path.rsplit('/').next().unwrap_or("");
        if self
            .create
            .as_ref()
            .is_some_and(|c| c.phase == Phase::Writing)
        {
            return Done::failed("another blank image is being written");
        }
        if name.len() <= 5 || path.len() > 64 {
            return Done::failed("the name needs more than 5 characters, and the path at most 64");
        }
        if size == 0 || size % 512 != 0 {
            return Done::failed("the size is a whole number of 512-byte sectors");
        }
        let Some(v) = self.volume() else {
            return Done::failed("no SD card with a file system");
        };
        if v.lookup(&path).is_some() {
            return Done::failed("a file with this name exists");
        }
        let (free, cluster) = (v.free(), v.cluster);
        if let Free::Known(known) = self.free
            && size > known
        {
            return Done::failed("the SD card lacks the space");
        }
        if size > free {
            return Done::failed("the SD card lacks the space");
        }
        let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
        if !dir.is_empty()
            && !self
                .volume()
                .is_some_and(|v| v.lookup(dir).is_some_and(|e| e.dir))
        {
            return Done::failed("creating the file failed");
        }
        if let Some(v) = self.volume_mut() {
            v.image(&path, size, false);
        }
        self.log(&format!(
            "Web interface: blank image {path}, {size} bytes, 1 piece (contiguous)"
        ));
        if let Free::Known(f) = self.free {
            self.free = Free::Known(f.saturating_sub(size.next_multiple_of(cluster)));
        }
        self.create = Some(Create {
            path,
            size,
            done: 0,
            phase: Phase::Writing,
            cancel: false,
        });
        Done::ok("{\"created\":true,\"pieces\":1}".into())
    }

    /// `POST /api/images/cancel` (WEB-163): `{"cancelled":B}`, `true`
    /// when an image was being written.
    pub fn cancel_image(&mut self) -> Done {
        let writing = match &mut self.create {
            Some(c) if c.phase == Phase::Writing => {
                c.cancel = true;
                true
            }
            _ => false,
        };
        Done::ok(format!("{{\"cancelled\":{writing}}}"))
    }

    /// The chip's name for messages that depend on it.
    pub fn chip(&self) -> Chip {
        self.opts.chip
    }
}
