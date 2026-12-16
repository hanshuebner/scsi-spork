//! The firmware update as the board does it (WEB-172f, PLT-114 to
//! PLT-116): the uploaded image is checked with the firmware's own
//! session and keys; "installing" restarts the simulator, which then
//! reports the image's version.

use spork_config::board::{Key, Val};
use spork_update::session::{self, Step};
use spork_update::sig::Key as ReleaseKey;
use spork_update::{Expect, Session};

use crate::sim::Done;
use crate::sim::Sim;

/// The image's file in the SD root, as on the board.
pub const FILE: &str = "/spork-update.bin";

/// The release keys the firmware trusts.
pub const KEYS: [ReleaseKey; 2] = [
    ReleaseKey {
        number: 1,
        public: *include_bytes!("../../../firmware/keys/release-1.pub.bin"),
    },
    ReleaseKey {
        number: 2,
        public: *include_bytes!("../../../firmware/keys/release-2.pub.bin"),
    },
];

/// The board family (PLT-001).
pub const FAMILY: &str = "v2";

/// The simulated board's update state.
pub struct FwSim {
    /// The running firmware's version (PLT-001a).
    pub version: String,
    session: Option<Session>,
    /// The version an installation restarts into.
    installing: Option<String>,
}

impl Default for FwSim {
    fn default() -> Self {
        FwSim::running(None)
    }
}

impl FwSim {
    /// Runs `version`, or a development build without one.
    pub fn running(version: Option<String>) -> Self {
        FwSim {
            version: version.unwrap_or_else(|| crate::sim::VERSION.to_string()),
            session: None,
            installing: None,
        }
    }
}

impl Sim {
    /// The chip as the image's record names it.
    pub fn chip_key(&self) -> &'static str {
        if self.opts.chip.name().contains("2350") {
            "rp2350"
        } else {
            "rp2040"
        }
    }

    fn expect(&self) -> Expect<'static> {
        let rp2350 = self.chip_key() == "rp2350";
        Expect {
            chip: self.chip_key(),
            family: FAMILY,
            region_start: 0x1000_0000,
            region_len: if rp2350 { 3 << 20 } else { 1664 * 1024 },
        }
    }

    fn unsigned_allowed(&self) -> bool {
        self.board.cfg.get(Key::WebAllowUnsignedFirmware) == Some(Val::Bool(true))
    }

    /// Takes a piece of the upload of [`FILE`] before it is written.
    pub fn fw_piece(&mut self, at: u64, body: &[u8], total: u64, q: &str) -> Result<(), String> {
        if at == 0 {
            let sha = spork_web::query::raw(q.as_bytes(), b"sha256")
                .next()
                .and_then(session::sha256_of_hex);
            self.fw.session = Some(Session::new(total, sha));
        }
        let expect = self.expect();
        let Some(s) = self.fw.session.as_mut() else {
            return Err("the upload of the image started before this power-up; start again".into());
        };
        let r = s.piece(&expect, &KEYS, at, body);
        if let Err(why) = r {
            self.log(&format!("Invalid firmware file spork-update.bin: {why}"));
        }
        r.map_err(String::from)
    }

    /// The signature check, every step at once (the board takes one per
    /// pass of its bus loop).
    pub fn fw_tick(&mut self) {
        let Some(s) = self.fw.session.as_mut() else {
            return;
        };
        loop {
            match s.step() {
                Step::Idle => return,
                Step::Busy => {}
                Step::Done(signed) => {
                    let v = s.record().map(|r| r.version().to_string());
                    if let Some(v) = v {
                        self.log(&format!(
                            "Firmware {v} in spork-update.bin, {}",
                            session::signed_text(signed)
                        ));
                    }
                    return;
                }
            }
        }
    }

    /// `GET /api/firmware/check`.
    pub fn fw_check(&self) -> Done {
        let mut s = String::new();
        match &self.fw.session {
            Some(u) => {
                let _ = u.json(&mut s, &self.fw.version, self.unsigned_allowed());
            }
            None => s.push_str(session::NONE_JSON),
        }
        Done::ok(s)
    }

    /// `POST /api/firmware/cancel`: forgets the image and removes its file.
    pub fn fw_cancel(&mut self) -> Done {
        self.fw.session = None;
        self.uploads.remove(FILE);
        if let Some(v) = self.volume_mut() {
            v.remove(&format!("{FILE}.part"));
            v.remove(FILE);
        }
        self.files_changed();
        Done::ok("{\"cancelled\":true}".into())
    }

    /// `POST /api/firmware/install`: the board restarts into the image.
    pub fn fw_install(&mut self) -> Done {
        if !self.installs() {
            return Done::failed(
                "installing from the web interface is not available on this board",
            );
        }
        let ready = match &self.fw.session {
            Some(s) => s.ready(self.unsigned_allowed()),
            None => Err("no firmware image was uploaded in this power-up"),
        };
        match ready {
            Ok(r) => {
                let v = r.version().to_string();
                self.log(&format!("Installing firmware {v}, the board restarts"));
                self.fw.installing = Some(v.clone());
                self.fw.session = None;
                self.restart_for_install();
                let mut body = String::from("{\"installing\":");
                spork_web::json::string(&mut body, v.as_bytes());
                body.push('}');
                Done::ok(body)
            }
            Err(why) => Done::failed(why),
        }
    }

    /// At boot: the installed version runs (PLT-115).
    pub fn fw_boot(&mut self) {
        if let Some(v) = self.fw.installing.take() {
            self.fw.version = v;
        }
    }

    /// Once the card is loaded: the image file goes (PLT-116).
    pub fn fw_startup(&mut self) {
        let installed = self.volume().and_then(|v| v.lookup(FILE)).is_some();
        if let Some(v) = self.volume_mut() {
            v.remove(&format!("{FILE}.part"));
            v.remove(FILE);
        }
        if installed {
            let msg = format!("Firmware {} installed", self.fw.version);
            self.log(&msg);
        }
    }

    /// The `update` part of the status (WEB-172a, WEB-172i, WEB-172j).
    pub fn update_part(&self, out: &mut impl std::fmt::Write) {
        let b = &self.board.cfg;
        let _ = out.write_str(",\"update\":{\"check\":");
        let _ = out.write_str(match b.get(Key::WebUpdateCheck) {
            Some(Val::Bool(true)) => "true",
            Some(_) => "false",
            None => "null",
        });
        let str_of = |k| match b.value(k, self.hw) {
            Some(Val::Str(v)) => v.to_vec(),
            _ => Vec::new(),
        };
        let _ = out.write_str(",\"feed\":");
        spork_web::json::string(out, &str_of(Key::WebUpdateFeed));
        let _ = out.write_str(",\"id\":");
        spork_web::json::string(out, &str_of(Key::WebUpdateId));
        let _ = write!(
            out,
            ",\"family\":\"{FAMILY}\",\"chip\":\"{}\",\"install\":{}}}",
            self.chip_key(),
            self.installs()
        );
    }

    /// `--update-check`: the stored configuration gets the answer, and a
    /// board number with a yes (WEB-172j).
    pub fn answer_update_check(&mut self, on: bool) {
        let mut buf = vec![0u8; crate::sim::TEXT_MAX];
        let text = self.board.stored.clone().unwrap_or_default();
        let n = text.len().min(buf.len());
        buf[..n].copy_from_slice(&text[..n]);
        let mut ops = format!("set web update-check {on}\n");
        if on {
            ops += &format!("set web update-id \"{}\"\n", self.new_update_id());
        }
        if let Ok(n) = spork_config::form::apply_ops(ops.as_bytes(), &mut buf, n) {
            self.board.stored = Some(buf[..n].to_vec());
        }
    }

    /// `GET /sim/firmware-image?version=V&len=N`: an unsigned image of
    /// `len` bytes for the simulated chip, for tests of the installation
    /// from a feed or a file.
    pub fn test_image(&self, version: &str, len: usize) -> Vec<u8> {
        let e = self.expect();
        let mut b = vec![0x5Au8; len];
        let at = if e.chip == "rp2040" { 0x100 } else { 0 };
        b[at..at + 4].copy_from_slice(&0x2003_EE00u32.to_le_bytes());
        b[at + 4..at + 8].copy_from_slice(&(e.region_start + at as u32 + 0xF7).to_le_bytes());
        let r = spork_update::Record::bytes(e.chip, FAMILY, version, e.region_start, len as u32);
        b[0x1C0..0x1C0 + r.len()].copy_from_slice(&r);
        b
    }

    /// The web interface installs firmware on this chip (WEB-172k): both
    /// chips do.
    pub fn installs(&self) -> bool {
        true
    }

    /// A new update id: 16 hex digits (WEB-172j).
    pub fn new_update_id(&mut self) -> String {
        format!("{:016x}", self.random())
    }
}
