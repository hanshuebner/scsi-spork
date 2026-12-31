//! Card conversions (SCF-80 to SCF-90, WEB-144 to WEB-146) and the
//! files of the Images sub-tab (WEB-164 to WEB-171) on the simulated
//! card, with the conversion logic and the JSON of `spork-config` the
//! firmware uses.

use core::fmt::Write as _;

use spork_config::card_files::{self, Open};
use spork_config::discovery::{self, Hardware, Options};
use spork_config::mode_convert::{
    self, Completion, Files, IoError, Journal, Plan, Progress, Rename, Runner, Source,
};
use spork_config::settings::{CardMode, Settings};
use spork_config::toml::Document;
use spork_config::{Ini, convert};

use crate::card::{self, Volume};
use crate::json::query;
use crate::sim::{BOARD, Done, PLATFORM, Reply, Sim};

/// The simulated card's file operations, as `spork_fs::CardFs` does them
/// on the SD card.
impl Files for Volume {
    fn exists(&mut self, path: &[u8]) -> Result<bool, IoError> {
        let p = String::from_utf8_lossy(path);
        Ok(card::norm(&p).is_empty() || self.lookup(&p).is_some())
    }

    fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<(), IoError> {
        let (from, to) = (String::from_utf8_lossy(from), String::from_utf8_lossy(to));
        if self.lookup(&to).is_some() || self.lookup(&from).is_none() {
            return Err(IoError);
        }
        let (old, new) = (card::norm(&from).to_string(), card::norm(&to).to_string());
        // A file moving into its image directory makes the folder first
        // (SCF-85).
        if let Some((dir, _)) = new.rsplit_once('/')
            && self.lookup(dir).is_none()
        {
            self.mkdir(dir);
        }
        let prefix = format!("{}/", old.to_ascii_lowercase());
        for e in &mut self.entries {
            if e.path.eq_ignore_ascii_case(&old) {
                e.path = new.clone();
            } else if e.path.to_ascii_lowercase().starts_with(&prefix) {
                e.path = format!("{new}/{}", &e.path[prefix.len()..]);
            }
        }
        Ok(())
    }

    fn write(&mut self, path: &[u8], data: &[u8]) -> Result<(), IoError> {
        Volume::write(self, &String::from_utf8_lossy(path), data);
        Ok(())
    }

    fn read(&mut self, path: &[u8], buf: &mut [u8]) -> Result<Option<usize>, IoError> {
        Ok(Volume::read(self, &String::from_utf8_lossy(path)).map(|d| {
            let n = d.len().min(buf.len());
            buf[..n].copy_from_slice(&d[..n]);
            n
        }))
    }

    fn remove(&mut self, path: &[u8]) -> Result<(), IoError> {
        Volume::remove(self, &String::from_utf8_lossy(path));
        Ok(())
    }

    fn same_file(&mut self, _: &[u8], _: &[u8]) -> Result<bool, IoError> {
        Ok(false)
    }

    fn unlink(&mut self, path: &[u8]) -> Result<(), IoError> {
        Files::remove(self, path)
    }
}

/// The card's file operations for a plan, which reads the card as
/// discovery does and writes its files (SCF-81).
impl Files for card::DiscoveryFs<'_> {
    fn exists(&mut self, path: &[u8]) -> Result<bool, IoError> {
        self.0.exists(path)
    }

    fn rename(&mut self, from: &[u8], to: &[u8]) -> Result<(), IoError> {
        Files::rename(self.0, from, to)
    }

    fn write(&mut self, path: &[u8], data: &[u8]) -> Result<(), IoError> {
        Files::write(self.0, path, data)
    }

    fn read(&mut self, path: &[u8], buf: &mut [u8]) -> Result<Option<usize>, IoError> {
        Files::read(self.0, path, buf)
    }

    fn remove(&mut self, path: &[u8]) -> Result<(), IoError> {
        Files::remove(self.0, path)
    }

    fn same_file(&mut self, a: &[u8], b: &[u8]) -> Result<bool, IoError> {
        self.0.same_file(a, b)
    }

    fn unlink(&mut self, path: &[u8]) -> Result<(), IoError> {
        self.0.unlink(path)
    }
}

/// The mailbox a page of the plan fills, as on the RP2040 (WEB-56).
const MAILBOX: usize = 8 * 1024;

/// A card conversion of the simulator: the plan shown, its run and its
/// outcome.
#[derive(Default)]
pub struct Conversion {
    plan: Option<Box<Plan>>,
    /// The fingerprint of the plan last computed (SCF-81).
    shown: Option<u32>,
    /// A request the next load carries out: its query, and for a run the
    /// fingerprint of the plan shown.
    request: Option<(String, Option<u32>)>,
    /// Why the last plan failed, for the dialog.
    error: String,
    pub outcome: String,
    /// A journal stays on the card (WEB-146).
    pub stuck: bool,
}

impl Conversion {
    pub fn completed(&mut self, c: Completion) {
        self.stuck = matches!(c, Completion::Failed { .. });
    }
}

/// The log line of a completion (SCF-86).
pub fn completion_line(c: Completion) -> Option<String> {
    Some(match c {
        Completion::None => return None,
        Completion::Discarded => "Card conversion plan removed; it did not run".into(),
        Completion::Completed { mode, done, total } => format!(
            "Completing card conversion to {}: {done} of {total} renames were done",
            mode.toml_name()
        ),
        Completion::RolledBack { mode, total } => format!(
            "Card conversion to {} rolled back: the new spork.toml was incomplete; {total} renames undone where done",
            mode.toml_name()
        ),
        Completion::Failed { index, why } => format!(
            "Card conversion journal stays on the card: rename {} failed, {why}; the card is read by its spork.toml",
            index + 1
        ),
    })
}

/// Every value of `key` in a query string, decoded.
/// Entries one deletion request removes (WEB-171).
pub const DELETE_STEPS: usize = 16;

fn all(q: &str, key: &str) -> Vec<String> {
    q.split('&')
        .filter_map(|kv| kv.split_once('='))
        .filter(|(k, _)| *k == key)
        .filter_map(|(_, v)| crate::json::query_text(&format!("x={v}"), "x"))
        .collect()
}

fn text_of(q: &str, key: &str) -> Option<String> {
    crate::json::query_text(q, key)
}

const HW: Hardware = Hardware {
    wide: false,
    ids: BOARD.ids,
    wifi: false,
};

impl Sim {
    /// Where the configuration a conversion starts from comes from
    /// (SCF-80): `spork.toml`, or `bluescsi.ini` converted into `text`.
    fn conversion_source(&self, target: CardMode, text: &mut [u8]) -> Result<Source, String> {
        let v = self.volume().ok_or("no SD card")?;
        if v.read("spork.toml").is_some() {
            return Ok(Source::Card);
        }
        if target != CardMode::Native {
            return Err("the card has no spork.toml".into());
        }
        let ini = v.read("bluescsi.ini").unwrap_or(&[]);
        let n = convert::convert(&Ini::new(ini), text, true, |_| {})
            .map_err(|_| "bluescsi.ini takes more than 16 KiB converted")?;
        Ok(Source::Text(n))
    }

    /// Refuses file operations and conversions while they cannot run
    /// (WEB-146, WEB-167).
    fn files_busy(&self) -> Result<(), String> {
        let c = self.card.as_ref().ok_or("no SD card")?;
        if c.volume.is_none() {
            return Err("the SD card has no file system".into());
        }
        if self.conv.stuck
            || self
                .volume()
                .is_some_and(|v| v.lookup("spork-convert.toml").is_some())
        {
            return Err("a conversion journal is on the card; complete it first".into());
        }
        if self
            .slots
            .iter()
            .flatten()
            .any(|s| s.path.starts_with(b"RAW:") && s.source != discovery::Source::SectorRange)
        {
            return Err("a RAW mapping of the card is presented (CFG-111)".into());
        }
        Ok(())
    }

    /// [`Sim::files_busy`] for a conversion, which a sector format card
    /// does not take (SCF-98).
    fn convert_busy(&self) -> Result<(), String> {
        self.files_busy()?;
        if self
            .slots
            .iter()
            .flatten()
            .any(|s| s.source == discovery::Source::SectorRange)
        {
            return Err("the card is in sector format (SCF-98)".into());
        }
        Ok(())
    }

    /// Refuses the file operations of the Images sub-tab (WEB-167) as
    /// [`Sim::files_busy`] and while the ROM drive is programmed from the
    /// card (PLT-122).
    fn file_ops_busy(&self) -> Result<(), String> {
        self.files_busy()?;
        if self.rom.job.is_some() {
            return Err("the ROM drive is being programmed from the card".into());
        }
        Ok(())
    }

    /// Computes the plan of the query `to`, `keep-protocol`, `keep`
    /// (SCF-81) and keeps it.
    fn make_plan(&mut self, q: &str) -> Result<(), String> {
        let target = match query(q, "to") {
            Some("native") => CardMode::Native,
            Some("compatible") => CardMode::Compatible,
            _ => return Err("to=native or to=compatible".into()),
        };
        self.convert_busy()?;
        let mut text = vec![0u8; mode_convert::TEXT_BYTES];
        let source = self.conversion_source(target, &mut text)?;
        let keep_names = all(q, "keep");
        let keep: Vec<&[u8]> = keep_names.iter().map(|k| k.as_bytes()).collect();
        let board = self.board.cfg.clone();
        let pt = board.passthrough(self.hw);
        let input = mode_convert::Input {
            target,
            board: BOARD,
            bcf: Some((&board, self.hw)),
            hw: HW,
            opts: Options {
                initiator: false,
                ramdisk: board.ramdisk(self.hw).map(|r| r.id),
                passthrough: pt.enabled.then_some(pt.id),
                volume: self.volume().map(card::Volume::sectors),
                switch_closed: self.opts.switch == Some(true),
            },
            platform: PLATFORM,
            keep_protocol: query(q, "keep-protocol") == Some("1"),
            keep_names: &keep,
        };
        let v = self.volume_mut().ok_or("no SD card")?;
        let mut plan = Box::new(Plan::new(target));
        let mut found = Box::<spork_config::discovery::Discovery>::default();
        let mut w = mode_convert::Work {
            text: &mut text,
            plan: &mut plan,
            found: &mut found,
        };
        let n = mode_convert::plan_into(&mut w, &mut card::DiscoveryFs(v), source, &input);
        if n == 0 {
            return Err("the plan could not be written to the SD card".into());
        }
        self.conv.plan = Some(plan);
        Ok(())
    }

    /// `POST /api/convert/plan` (SCF-81, PLT-057b): the plan, computed
    /// in the start-up after a restart.
    pub fn convert_ask(&mut self, q: &str) -> Done {
        if let Err(e) = self.convert_busy() {
            return Done::failed(&e);
        }
        self.conv.request = Some((q.to_string(), None));
        self.restart_to_load("the conversion plan");
        Done::ok("{\"restarting\":true}".into())
    }

    /// `GET /api/convert/plan` (WEB-145): a page of the plan on the card,
    /// from `from` on, of the plan with `fingerprint`, or without it of
    /// the start-up's plan.
    pub fn convert_plan(&mut self, q: &str) -> Done {
        let from: usize = query(q, "from").and_then(|f| f.parse().ok()).unwrap_or(0);
        let given = query(q, "fingerprint").and_then(|f| f.parse::<u32>().ok());
        if given.is_none() && !self.conv.error.is_empty() {
            return Done::failed(&self.conv.error.clone());
        }
        let shown = given.or(self.conv.shown);
        let Some(journal) = self.volume().and_then(|v| v.read("spork-convert.new")) else {
            return Done::failed("no plan on the card; plan again");
        };
        let Some(j) = Journal::new(journal) else {
            return Done::failed("no plan on the card; plan again");
        };
        if shown.is_none() || shown != j.fingerprint() {
            return Done::failed("the card changed: the plan differs from the one shown");
        }
        // The dialog notes a bluescsi.ini that stays on the card.
        let ini = self
            .volume()
            .is_some_and(|v| v.file("bluescsi.ini").is_some());
        let mut buf = vec![0u8; MAILBOX];
        match card_files::plan_page(&mut buf, &j, from, ini) {
            Some(n) => Done::ok(String::from_utf8_lossy(&buf[..n]).into_owned()),
            None => Done::failed("the plan does not fit the answer"),
        }
    }

    /// `POST /api/convert/run`: the start-up after a restart computes the
    /// plan again, compares it with the one shown (`fingerprint`) and runs
    /// it to its end (SCF-81, SCF-85).
    pub fn convert_run(&mut self, q: &str) -> Done {
        let Some(shown) = query(q, "fingerprint").and_then(|f| f.parse::<u32>().ok()) else {
            return Done::failed("fingerprint= names the plan shown");
        };
        if let Err(e) = self.convert_busy() {
            return Done::failed(&e);
        }
        self.conv.request = Some((q.to_string(), Some(shown)));
        self.restart_to_load("the card conversion");
        Done::ok("{\"restarting\":true}".into())
    }

    /// In the load, after a journal's completion: the request of the last
    /// boot (SCF-81, SCF-85).
    pub(crate) fn convert_at_load(&mut self) {
        let Some((q, run)) = self.conv.request.take() else {
            return;
        };
        self.conv.error.clear();
        if let Err(e) = self.make_plan(&q) {
            self.log(&format!("Card conversion plan: {e}"));
            self.conv.error = e;
            return;
        }
        let plan = self.conv.plan.as_ref().expect("made");
        self.conv.shown = Some(plan.fingerprint);
        let Some(shown) = run else {
            return;
        };
        if plan.blocked() {
            self.set_outcome("Not converted: conflicts block the conversion".into());
        } else if shown != plan.fingerprint {
            self.set_outcome(
                "Not converted: the card changed, the plan differs from the one shown".into(),
            );
        } else {
            self.run_plan();
        }
    }

    fn set_outcome(&mut self, o: String) {
        self.log(&o);
        self.conv.outcome = o;
    }

    /// The run of the plan to its end (SCF-85).
    fn run_plan(&mut self) {
        let plan = self.conv.plan.take().expect("planned");
        let target = plan.target.toml_name();
        let n = plan.rename_count();
        self.log(&format!(
            "Converting the card to {target} mode: {n} renames"
        ));
        let mut buf = vec![0u8; mode_convert::WORK_BYTES];
        let mut runner = Runner::new(n);
        loop {
            let progress = match self.volume_mut() {
                Some(v) => runner.step(v, &mut buf),
                None => Progress::Stuck,
            };
            match progress {
                Progress::Renamed(_) => {
                    if let Some(r) = runner.names(&buf) {
                        let line = format!(
                            "Renamed {} to {}",
                            String::from_utf8_lossy(r.old),
                            String::from_utf8_lossy(r.new)
                        );
                        self.log(&line);
                    }
                }
                Progress::Done => {
                    self.set_outcome(format!("Converted to {target} mode: {n} files renamed"));
                    break;
                }
                Progress::Undone => {
                    let (i, why) = runner.failure.unwrap_or((0, mode_convert::Failure::Io));
                    let name = plan.rename(usize::from(i)).map_or("spork.new".into(), |r| {
                        String::from_utf8_lossy(r.old).into_owned()
                    });
                    self.set_outcome(format!(
                        "Not converted: renaming {name} failed: {why}; the renames were undone"
                    ));
                    break;
                }
                Progress::Stuck => {
                    self.conv.stuck = true;
                    self.set_outcome("Not converted, and undoing failed: the journal stays on the card; try again to complete it".into());
                    break;
                }
                Progress::Working | Progress::Undid(_) | Progress::Failed(..) => {}
            }
        }
        self.conv.plan = Some(plan);
        self.files_changed();
    }

    /// `POST /api/convert/retry`: the completion of a journal that stayed
    /// (WEB-146), in the start-up after the restart (PLT-057b).
    pub fn convert_retry(&mut self) -> Done {
        if self.volume().is_none() {
            return Done::failed("no SD card");
        }
        if !self.conv.stuck {
            return Done::failed("no conversion journal to complete");
        }
        self.restart_to_load("the conversion journal");
        Done::ok("{\"restarting\":true}".into())
    }

    /// The settings of the card configuration, for the mapping column.
    fn with_settings<T>(&self, f: impl FnOnce(&Settings<'_>, &[u8]) -> T) -> T {
        let text = self
            .volume()
            .and_then(|v| v.read("spork.toml"))
            .map(<[u8]>::to_vec)
            .unwrap_or_default();
        let mut buf = text.clone();
        let doc = Document::parse(&mut buf, |_| {});
        let s = Settings::from_toml_with(&doc, BOARD, &self.board.cfg, self.hw, |_| {});
        f(&s, &text)
    }

    fn answers(&self) -> u16 {
        self.targets.iter().fold(0, |m, t| m | 1 << t.id)
    }

    /// `GET /api/files?dir=…&from=…&hidden=1`: a page of the folder's
    /// entries, folders first, each group in the name order of CFG-091,
    /// with size, attributes and uses (WEB-164, WEB-165).
    pub fn files_list(&mut self, q: &str) -> Done {
        let dir = text_of(q, "dir").unwrap_or_else(|| "/".into());
        let from: usize = query(q, "from").and_then(|f| f.parse().ok()).unwrap_or(0);
        let hidden = query(q, "hidden") == Some("1");
        let Some(v) = self.volume() else {
            return Done::failed("no SD card");
        };
        let Some(list) = v.list(&dir) else {
            return Done::failed("no such folder");
        };
        let mut list: Vec<card::Entry> = list
            .into_iter()
            .filter(|e| hidden || !e.hidden)
            .cloned()
            .collect();
        list.sort_by(|a, b| {
            b.dir.cmp(&a.dir).then_with(|| {
                spork_config::discovery::name_cmp(a.path.as_bytes(), b.path.as_bytes())
            })
        });
        let (bytes, free) = (v.bytes, v.free());
        let answers = self.answers();
        let slots = self.slots.clone();
        let uploads = self.uploads.clone();
        let s = self.with_settings(|settings, text| {
            let mut luns = heapless::Vec::new();
            card_files::lun_images(text, &mut luns);
            let open = Open {
                slots: &slots,
                answers,
            };
            let mut s = String::new();
            let _ = write!(s, "{{\"dir\":");
            spork_web::json::string(&mut s, card_files::joined(dir.as_bytes(), b"").as_slice());
            let _ = write!(s, ",\"size\":{bytes},\"free\":{free},\"entries\":[");
            let page = list.iter().skip(from).take(card_files::PAGE);
            for (i, e) in page.enumerate() {
                let name = e.path.rsplit('/').next().unwrap_or("");
                let path = card_files::joined(dir.as_bytes(), name.as_bytes());
                let _ = s.write_str(if i == 0 { "{\"n\":" } else { ",{\"n\":" });
                spork_web::json::string(&mut s, name.as_bytes());
                let part = name.ends_with(".part");
                let resumable = part
                    && uploads.contains_key(&String::from_utf8_lossy(&path[..path.len() - 5]).into_owned());
                let _ = write!(
                    s,
                    ",\"d\":{},\"s\":{},\"ro\":{},\"h\":{},\"prot\":{},\"part\":{},\"resume\":{},\"open\":",
                    e.dir,
                    e.size,
                    e.read_only,
                    e.hidden,
                    card_files::protected(&path),
                    part,
                    resumable
                );
                match open.holder(&path) {
                    Some(id) => {
                        let _ = write!(s, "{id}");
                    }
                    None => s.push_str("null"),
                }
                s.push_str(",\"uses\":[");
                let _ = card_files::write_uses(&mut s, &path, settings, &open, &luns);
                s.push_str("]}");
            }
            let next = from + card_files::PAGE;
            let _ = write!(
                s,
                "],\"next\":{}}}",
                if next < list.len() {
                    next.to_string()
                } else {
                    "null".into()
                }
            );
            s
        });
        Done::ok(s)
    }

    /// `GET /api/files/download?path=…` with an optional `Range: bytes=a-b`
    /// (WEB-171).
    pub fn download(&self, q: &str, head: &str) -> Reply {
        let Some(path) = text_of(q, "path") else {
            return Reply::error("400 Bad Request", "path= names the file");
        };
        let Some(e) = self.volume().and_then(|v| v.file(&path)) else {
            return Reply::error("404 Not Found", "no such file");
        };
        let size = e.size;
        let range = head.split("\r\n").find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if !k.trim().eq_ignore_ascii_case("range") {
                return None;
            }
            let (a, b) = v.trim().strip_prefix("bytes=")?.split_once('-')?;
            let a: u64 = a.parse().ok()?;
            let b: u64 = if b.is_empty() {
                size - 1
            } else {
                b.parse().ok()?
            };
            Some((a, b.min(size.saturating_sub(1))))
        });
        let (start, end) = range.unwrap_or((0, size.saturating_sub(1)));
        if size > 0 && start > end {
            let mut r = Reply::text("416 Range Not Satisfiable", "text/plain", Vec::new());
            r.extra = format!("Content-Range: bytes */{size}\r\n");
            return r;
        }
        if end - start >= 256 << 20 {
            return Reply::error(
                "413 Content Too Large",
                "the simulator sends at most 256 MiB at once; ask for a range",
            );
        }
        let len = if size == 0 { 0 } else { end + 1 - start };
        let body: Vec<u8> = match &e.data {
            Some(d) => d[start as usize..(start + len) as usize].to_vec(),
            None => (start..start + len).map(|i| (i % 251) as u8).collect(),
        };
        let name = path.rsplit('/').next().unwrap_or("file");
        let mut r = Reply::text(
            if range.is_some() {
                "206 Partial Content"
            } else {
                "200 OK"
            },
            "application/octet-stream",
            body,
        );
        r.extra = format!(
            "Accept-Ranges: bytes\r\nContent-Disposition: attachment; filename=\"{name}\"\r\n"
        );
        if range.is_some() {
            r.extra.push_str(&format!(
                "Content-Range: bytes {start}-{}/{size}\r\n",
                start + len.max(1) - 1
            ));
        }
        r
    }

    /// Why `path` may not be replaced or deleted (WEB-168, WEB-169).
    fn guarded(&self, path: &[u8]) -> Option<String> {
        if card_files::protected(path) {
            return Some(format!(
                "{} is a card configuration file; the Images sub-tab only downloads it",
                String::from_utf8_lossy(card_files::trim(path))
            ));
        }
        let open = Open {
            slots: &self.slots,
            answers: self.answers(),
        };
        open.holder(path).map(|id| {
            format!(
                "ID {id} has it open: choose another image for ID {id} and apply, or move its list or directory to the next image"
            )
        })
    }

    /// `GET /api/files/upload?path=…`: the bytes received of an upload
    /// that has not finished in this power-up (WEB-170, OQ-WEB-20).
    pub fn upload_state(&self, q: &str) -> Done {
        let path = text_of(q, "path").unwrap_or_default();
        let key =
            String::from_utf8_lossy(&card_files::joined(path.as_bytes(), b"")[..]).into_owned();
        let key = key.trim_end_matches('/').to_string();
        match self.uploads.get(&key) {
            Some((n, size, _)) => Done::ok(format!("{{\"received\":{n},\"size\":{size}}}")),
            None => Done::ok("{\"received\":0}".into()),
        }
    }

    /// A piece of `POST /api/files/upload?path=…&offset=…&size=…[&replace=1]`
    /// for file position `at`: written into `<name>.part`, reserved at its
    /// full size, renamed to `<name>` when complete (WEB-170). `true` with
    /// the answer when the piece was written.
    pub fn upload(&mut self, q: &str, at: u64, body: &[u8]) -> (Done, bool) {
        if let Err(e) = self.file_ops_busy() {
            return (Done::failed(&e), false);
        }
        let (Some(path), Some(size)) = (
            text_of(q, "path"),
            query(q, "size").and_then(|o| o.parse::<u64>().ok()),
        ) else {
            return (
                Done::failed("path=, offset= and size= describe the piece"),
                false,
            );
        };
        let offset = at;
        let full = card_files::joined(path.as_bytes(), b"");
        let key = String::from_utf8_lossy(&full)
            .trim_end_matches('/')
            .to_string();
        let name = key.rsplit('/').next().unwrap_or("").to_string();
        let part = format!("{key}.part");
        if offset == 0 {
            if let Some(why) = card_files::name_problem(name.as_bytes()) {
                return (Done::failed(why), false);
            }
            let v = self.volume().expect("checked");
            let exfat = v.kind == "exFAT";
            if size > card_files::max_file(exfat) {
                return (
                    Done::failed("FAT32 holds files up to 4 GiB - 1 byte"),
                    false,
                );
            }
            if v.lookup(&key).is_some() {
                if query(q, "replace") != Some("1") {
                    return (Done::failed("exists"), false);
                }
                if let Some(why) = self.guarded(key.as_bytes()) {
                    return (Done::failed(&why), false);
                }
            }
            if size > v.free() {
                return (Done::failed("the SD card has not enough free space"), false);
            }
            let v = self.volume_mut().expect("checked");
            v.write(&part, &vec![0u8; size.min(64 << 20) as usize]);
            if size > 64 << 20 {
                v.image(&part, size, false);
            }
            self.uploads
                .insert(key.clone(), (0, size, std::time::Instant::now()));
        }
        let Some(&(received, total, started)) = self.uploads.get(&key) else {
            return (
                Done::failed("no upload of this file in this power-up; start again"),
                false,
            );
        };
        if offset != received || total != size {
            return (
                Done::ok(format!(
                    "{{\"received\":{received},\"size\":{total},\"done\":false}}"
                )),
                false,
            );
        }
        let end = received + body.len() as u64;
        if end > total {
            return (Done::failed("the piece goes past the file's size"), false);
        }
        // The firmware image is checked as it arrives (WEB-172f).
        if key.eq_ignore_ascii_case(crate::update::FILE)
            && let Err(why) = self.fw_piece(received, body, total, q)
        {
            self.uploads.remove(&key);
            if let Some(v) = self.volume_mut() {
                v.remove(&part);
            }
            return (Done::failed(&why), false);
        }
        if let Some(e) = self.volume_mut().and_then(|v| {
            let i = v
                .entries
                .iter()
                .position(|e| e.path.eq_ignore_ascii_case(card::norm(&part)))?;
            Some(&mut v.entries[i])
        }) && let Some(d) = e.data.as_mut()
        {
            d[received as usize..end as usize].copy_from_slice(body);
        }
        let done = end == total;
        if done {
            self.uploads.remove(&key);
            let v = self.volume_mut().expect("checked");
            v.remove(&key);
            v.rename(&part, &key);
            let ms = started.elapsed().as_millis() as u64;
            self.log(&format!(
                "Uploaded {key}, {total} bytes in {ms} ms, {} KiB/s",
                spork_web::upload::kib_per_s(total, ms)
            ));
            self.files_changed();
        } else {
            self.uploads.insert(key, (end, total, started));
        }
        (
            Done::ok(format!(
                "{{\"received\":{end},\"size\":{total},\"done\":{done}}}"
            )),
            true,
        )
    }

    /// `POST /api/files/cancel?path=…`: the upload's `.part` file goes
    /// (WEB-170).
    pub fn upload_cancel(&mut self, q: &str) -> Done {
        let path = text_of(q, "path").unwrap_or_default();
        let key = String::from_utf8_lossy(&card_files::joined(path.as_bytes(), b""))
            .trim_end_matches('/')
            .to_string();
        self.uploads.remove(&key);
        if let Some(v) = self.volume_mut() {
            v.remove(&format!("{key}.part"));
        }
        self.files_changed();
        Done::ok("{\"cancelled\":true}".into())
    }

    /// `POST /api/files/rename?path=…&to=<name>`: a rename within the
    /// folder; references in the card configuration follow in one
    /// journaled run (WEB-171).
    pub fn file_rename(&mut self, q: &str) -> Done {
        if let Err(e) = self.file_ops_busy() {
            return Done::failed(&e);
        }
        let (Some(path), Some(to)) = (text_of(q, "path"), text_of(q, "to")) else {
            return Done::failed("path= and to= name the file and its new name");
        };
        if let Some(why) = card_files::name_problem(to.as_bytes()) {
            return Done::failed(why);
        }
        let old = card_files::joined(path.as_bytes(), b"");
        let old = String::from_utf8_lossy(&old)
            .trim_end_matches('/')
            .to_string();
        if card_files::protected(old.as_bytes()) {
            return Done::failed("a card configuration file keeps its name");
        }
        let v = self.volume().expect("checked");
        if v.lookup(&old).is_none() {
            return Done::failed("no such file or folder");
        }
        let parent = old.rsplit_once('/').map_or("", |(d, _)| d);
        let new = format!("{parent}/{to}");
        if v.lookup(&new).is_some() && !new.eq_ignore_ascii_case(&old) {
            return Done::failed("a file or folder of that name exists");
        }
        let text = v.read("spork.toml").map(<[u8]>::to_vec);
        let mut out = vec![0u8; 16 * 1024];
        let len = text
            .as_ref()
            .and_then(|t| card_files::rename_config(t, old.as_bytes(), new.as_bytes(), &mut out));
        let changes_config = text
            .as_ref()
            .zip(len)
            .is_some_and(|(t, n)| t[..] != out[..n]);
        let mode = self.mode;
        let v = self.volume_mut().expect("checked");
        if let (true, Some(n)) = (changes_config, len) {
            let config = out[..n].to_vec();
            let (o, w) = (
                mode_convert::rooted(old.as_bytes()),
                mode_convert::rooted(new.as_bytes()),
            );
            let mut journal = String::new();
            let _ = mode_convert::write_journal(
                &mut journal,
                mode,
                text.as_ref().map(|t| spork_config::board_flash::crc32(t)),
                spork_config::board_flash::crc32(&config),
                &[Rename { old: &o, new: &w }],
            );
            let _ = Files::write(v, mode_convert::JOURNAL_NEW, journal.as_bytes());
            let _ = Files::write(v, mode_convert::PLAN_CONFIG, &config);
            let mut buf = vec![0u8; mode_convert::WORK_BYTES];
            let mut r = Runner::new(1);
            while !r.finished() {
                r.step(v, &mut buf);
            }
            if r.step != mode_convert::Step::Done {
                return Done::failed("the rename failed and was undone");
            }
        } else if !Files::rename(v, old.as_bytes(), new.as_bytes()).is_ok() {
            return Done::failed("the rename failed");
        }
        self.log(&format!("Renamed {old} to {new}"));
        self.files_changed();
        // The name may assign the file in compatible mode (WEB-162).
        self.reload();
        Done::ok(format!(
            "{{\"renamed\":{}}}",
            crate::json::string(new.as_bytes())
        ))
    }

    /// `POST /api/files/delete?path=…` (WEB-171): a file, or a folder with
    /// everything in it, [`DELETE_STEPS`] entries per request; the page
    /// repeats the request until `done`. The card configuration's
    /// references to what goes are removed first, through a journal of no
    /// renames; refused for files a target has open and the configuration
    /// files.
    pub fn file_delete(&mut self, q: &str) -> Done {
        if let Err(e) = self.file_ops_busy() {
            return Done::failed(&e);
        }
        let Some(path) = text_of(q, "path") else {
            return Done::failed("path= names the file");
        };
        let p = card_files::joined(path.as_bytes(), b"");
        let p = String::from_utf8_lossy(&p)
            .trim_end_matches('/')
            .to_string();
        if let Some(why) = self.guarded(p.as_bytes()) {
            return Done::failed(&why);
        }
        if self.volume().expect("checked").lookup(&p).is_none() {
            return Done::failed("no such file or folder");
        }
        let mode = self.mode;
        let v = self.volume_mut().expect("checked");
        let mut refs = 0;
        if let Some(text) = card::Volume::read(v, "spork.toml").map(<[u8]>::to_vec) {
            let mut buf = text.clone();
            buf.resize(text.len() + 64, 0);
            let mut scratch = vec![0u8; buf.len()];
            let Some((len, count)) =
                card_files::unreference_config(&mut buf, text.len(), &mut scratch, p.as_bytes())
            else {
                return Done::failed(
                    "the card configuration's references to it cannot be removed; edit them first",
                );
            };
            refs = count;
            if count > 0 {
                let config = &buf[..len];
                let mut journal = String::new();
                let _ = mode_convert::write_journal(
                    &mut journal,
                    mode,
                    Some(spork_config::board_flash::crc32(&text)),
                    spork_config::board_flash::crc32(config),
                    &[],
                );
                let _ = Files::write(v, mode_convert::JOURNAL_NEW, journal.as_bytes());
                let _ = Files::write(v, mode_convert::PLAN_CONFIG, config);
                let mut r = Runner::new(0);
                while !r.finished() {
                    r.step(v, &mut scratch);
                }
                if r.step != mode_convert::Step::Done {
                    return Done::failed(
                        "the card configuration could not be changed; nothing was deleted",
                    );
                }
            }
        }
        // Deepest entries first, as the firmware's removal leaves them.
        let prefix = format!("{}/", card::norm(&p).to_ascii_lowercase());
        let mut inside: Vec<(usize, String)> = v
            .entries
            .iter()
            .filter(|x| x.path.to_ascii_lowercase().starts_with(&prefix))
            .map(|x| (x.path.matches('/').count(), x.path.clone()))
            .collect();
        inside.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let (mut files, mut bytes) = (0u64, 0u64);
        for (_, x) in inside.iter().take(DELETE_STEPS) {
            if let Some(i) = v.entries.iter().position(|e| &e.path == x) {
                let e = v.entries.remove(i);
                if !e.dir {
                    files += 1;
                    bytes += e.size;
                }
            }
        }
        let done = inside.len() <= DELETE_STEPS;
        if done {
            let i = v
                .entries
                .iter()
                .position(|x| x.path.eq_ignore_ascii_case(card::norm(&p)))
                .expect("looked up");
            let e = v.entries.remove(i);
            if !e.dir {
                files += 1;
                bytes += e.size;
            }
            self.log(&format!("Deleted {p}"));
        }
        self.files_changed();
        if done || refs > 0 {
            self.reload();
        }
        Done::ok(format!(
            "{{\"deleted\":{files},\"bytes\":{bytes},\"done\":{done},\"refs\":{refs}}}"
        ))
    }

    /// `POST /api/files/mkdir?path=…` (WEB-171).
    pub fn file_mkdir(&mut self, q: &str) -> Done {
        if let Err(e) = self.file_ops_busy() {
            return Done::failed(&e);
        }
        let Some(path) = text_of(q, "path") else {
            return Done::failed("path= names the folder");
        };
        let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        if let Some(why) = card_files::name_problem(name.as_bytes()) {
            return Done::failed(why);
        }
        let v = self.volume_mut().expect("checked");
        if v.lookup(&path).is_some() {
            return Done::failed("a file or folder of that name exists");
        }
        v.mkdir(&path);
        self.files_changed();
        Done::ok("{\"made\":true}".into())
    }
}
