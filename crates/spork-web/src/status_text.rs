//! `STATUS.TXT` of the launch drive (USB-13): the facts of the status
//! view (WEB-80 to WEB-86) as plain text, written from the JSON of
//! `GET /api/status` in the page's words.
//!
//! The launch drive renders the file again for every sector the host
//! reads, from the current status, and keeps the size of its snapshot
//! (USB-30). So the values that change without a snapshot have fixed
//! widths: counters right-aligned in 10 digits, the last command padded
//! to 16 characters; the age of the last command is left out, and the
//! uptime is the one at the snapshot.

use core::fmt::{self, Write};

use crate::jread::J;

const LABEL: usize = 21;

/// A byte count in binary units, as the page writes it.
struct Bytes(u64);

impl fmt::Display for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const UNITS: [&str; 5] = ["bytes", "KiB", "MiB", "GiB", "TiB"];
        let mut i = 0;
        // Hundredths of the unit.
        let mut v = self.0.saturating_mul(100);
        while v >= 1024 * 100 && i < UNITS.len() - 1 {
            v /= 1024;
            i += 1;
        }
        if i == 0 {
            return write!(f, "{} bytes", self.0);
        }
        // Two decimals below 10, else one; trailing zeros dropped.
        let (int, frac, digits) = if v < 1000 {
            (v / 100, v % 100, 2)
        } else {
            let t = (v + 5) / 10;
            (t / 10, t % 10, 1)
        };
        write!(f, "{int}")?;
        let mut frac = frac;
        let mut digits = digits;
        while digits > 0 && frac % 10 == 0 {
            frac /= 10;
            digits -= 1;
        }
        if digits > 0 {
            write!(f, ".{frac:0digits$}")?;
        }
        write!(f, " {}", UNITS[i])
    }
}

/// A count with thousands separators.
struct Num(u64);

impl fmt::Display for Num {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = [0u16; 7];
        let mut n = self.0;
        let mut k = 0;
        loop {
            parts[k] = (n % 1000) as u16;
            n /= 1000;
            k += 1;
            if n == 0 {
                break;
            }
        }
        write!(f, "{}", parts[k - 1])?;
        for p in parts[..k - 1].iter().rev() {
            write!(f, ",{p:03}")?;
        }
        Ok(())
    }
}

/// A duration as the page writes it: `1d 2h 3m 4s`.
struct Dur(u64);

impl fmt::Display for Dur {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = self.0 / 1000;
        let (d, h, m, s) = (s / 86400, s / 3600 % 24, s / 60 % 60, s % 60);
        if d > 0 {
            write!(f, "{d}d ")?;
        }
        if d > 0 || h > 0 {
            write!(f, "{h}h ")?;
        }
        write!(f, "{m}m {s}s")
    }
}

/// The emulated device in words (WEB-81).
pub fn device_words(code: &str) -> &str {
    match code {
        "fixed" => "Hard disk",
        "removable" => "Removable disk",
        "cdrom" => "CD-ROM drive",
        "floppy" => "Floppy drive",
        "mo" => "Magneto-optical drive",
        "tape" => "Tape drive",
        "zip" => "Zip 100",
        "network" => "Network adapter",
        "printer" => "Printer",
        other => other,
    }
}

/// The name of a command (WEB-84).
pub fn op_name(op: u8, tape: bool) -> Option<&'static str> {
    if tape {
        let t = match op {
            0x01 => "REWIND",
            0x05 => "READ BLOCK LIMITS",
            0x08 => "READ",
            0x0a => "WRITE",
            0x10 => "WRITE FILEMARKS",
            0x11 => "SPACE",
            0x13 => "VERIFY",
            0x18 => "COPY",
            0x19 => "ERASE",
            0x1b => "LOAD UNLOAD",
            0x2b => "LOCATE",
            0x34 => "READ POSITION",
            _ => "",
        };
        if !t.is_empty() {
            return Some(t);
        }
    }
    Some(match op {
        0x00 => "TEST UNIT READY",
        0x01 => "REZERO UNIT",
        0x03 => "REQUEST SENSE",
        0x04 => "FORMAT UNIT",
        0x07 => "REASSIGN BLOCKS",
        0x08 => "READ(6)",
        0x0a => "WRITE(6)",
        0x0b => "SEEK(6)",
        0x12 => "INQUIRY",
        0x15 => "MODE SELECT(6)",
        0x16 => "RESERVE",
        0x17 => "RELEASE",
        0x1a => "MODE SENSE(6)",
        0x1b => "START STOP UNIT",
        0x1c => "RECEIVE DIAGNOSTIC RESULTS",
        0x1d => "SEND DIAGNOSTIC",
        0x1e => "PREVENT ALLOW MEDIUM REMOVAL",
        0x23 => "READ FORMAT CAPACITIES",
        0x25 => "READ CAPACITY(10)",
        0x28 => "READ(10)",
        0x2a => "WRITE(10)",
        0x2b => "SEEK(10)",
        0x2e => "WRITE AND VERIFY(10)",
        0x2f => "VERIFY(10)",
        0x35 => "SYNCHRONIZE CACHE(10)",
        0x37 => "READ DEFECT DATA(10)",
        0x3b => "WRITE BUFFER",
        0x3c => "READ BUFFER",
        0x42 => "READ SUB-CHANNEL",
        0x43 => "READ TOC",
        0x44 => "READ HEADER",
        0x45 => "PLAY AUDIO(10)",
        0x46 => "GET CONFIGURATION",
        0x47 => "PLAY AUDIO MSF",
        0x4a => "GET EVENT STATUS NOTIFICATION",
        0x4b => "PAUSE/RESUME",
        0x51 => "READ DISC INFORMATION",
        0x55 => "MODE SELECT(10)",
        0x5a => "MODE SENSE(10)",
        0xa0 => "REPORT LUNS",
        0xa5 => "PLAY AUDIO(12)",
        0xa8 => "READ(12)",
        0xaa => "WRITE(12)",
        0xbe => "READ CD",
        _ => return None,
    })
}

/// Writes up to `width` characters of a command name, padded.
fn op_field(w: &mut (impl Write + ?Sized), op: u8, tape: bool) {
    let mut name = Field::<32>::new();
    match op_name(op, tape) {
        Some(n) => {
            let _ = name.write_str(n);
        }
        None => {
            let _ = write!(name, "operation {op:02X}h");
        }
    }
    let _ = write!(w, "{:<16}", name.as_str());
}

/// A small text buffer.
struct Field<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> Field<N> {
    fn new() -> Self {
        Field {
            buf: [0; N],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl<const N: usize> Write for Field<N> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for c in s.chars() {
            let mut b = [0u8; 4];
            let e = c.encode_utf8(&mut b).as_bytes();
            if self.len + e.len() > N {
                break;
            }
            self.buf[self.len..self.len + e.len()].copy_from_slice(e);
            self.len += e.len();
        }
        Ok(())
    }
}

/// The label of a `label  value` line of a group.
fn label(w: &mut dyn Write, indent: usize, label: &str) {
    let _ = write!(
        w,
        "{:indent$}{:<width$} ",
        "",
        label,
        width = LABEL - indent
    );
}

/// The end of a line.
fn eol(w: &mut dyn Write) {
    let _ = w.write_str("\r\n");
}

fn u(j: Option<J<'_>>) -> u64 {
    j.and_then(J::u64).unwrap_or(0)
}

fn flag(j: Option<J<'_>>) -> bool {
    j.and_then(J::bool).unwrap_or(false)
}

fn ids(mask: u64) -> impl Iterator<Item = u64> {
    (0..16).filter(move |i| mask & (1 << i) != 0)
}

fn list(w: &mut dyn Write, items: impl Iterator<Item = u64>, prefix: &str) -> bool {
    let mut any = false;
    for i in items {
        let _ = write!(w, "{}{prefix}{i}", if any { ", " } else { "" });
        any = true;
    }
    any
}

fn plural(w: &mut dyn Write, n: u64, one: &str, many: &str) {
    let _ = write!(w, "{} {}", Num(n), if n == 1 { one } else { many });
}

/// The words of a medium (WEB-82).
fn medium(w: &mut dyn Write, m: J<'_>, source: &str) {
    let ro = flag(m.get("ro"));
    let configured = match source {
        "bluescsi.ini" => "from bluescsi.ini",
        "spork.toml" => "configured in the card configuration",
        _ => "configured",
    };
    let kind = m.get("kind").and_then(J::raw).unwrap_or("");
    match kind {
        "file" => {
            if let Some(p) = m.get("path") {
                p.text(w);
            }
            if ro {
                let _ = w.write_str(", read-only");
            }
            let _ = w.write_str(", ");
            match m.get("from").and_then(J::raw) {
                Some("config") => {
                    let _ = w.write_str(configured);
                    if let Some(i) = m.get("index").and_then(J::u64).filter(|&i| i > 0) {
                        let _ = write!(w, ", image {} of the list", i + 1);
                    }
                }
                Some("dir") => {
                    let _ = w.write_str("the current file of an image directory");
                }
                _ => {
                    let _ = w.write_str("found by its file name");
                }
            }
        }
        "sectors" => {
            let _ = write!(
                w,
                "SD card sectors {} to {}{}, {configured}",
                Num(u(m.get("first"))),
                Num(u(m.get("last"))),
                if ro { ", read-only" } else { "" }
            );
        }
        "passthrough" => {
            let _ = write!(
                w,
                "Whole SD card (passthrough, no image files found){}, board configuration",
                if ro { ", read-only" } else { "" }
            );
        }
        "ram" => {
            let _ = w.write_str("RAM disk, contents lost at power-off, board configuration");
        }
        "rom" => {
            let _ = write!(
                w,
                "ROM drive in the board's flash{}, programmed from a .rom file",
                if ro { ", read-only" } else { "" }
            );
        }
        "ejected" => {
            let _ = w.write_str("No medium (ejected)");
        }
        other => {
            let _ = w.write_str(other);
        }
    }
}

/// The transfer agreed (WEB-83).
fn transfer(w: &mut dyn Write, s: J<'_>) {
    let by = s.get("by").filter(|b| !b.is_null()).and_then(J::u64);
    let wide = if u(s.get("width")) != 0 { ", wide" } else { "" };
    let offset = u(s.get("offset"));
    let who = |w: &mut dyn Write| match by {
        Some(16) => {
            let _ = w.write_str("a host without ID");
        }
        Some(i) => {
            let _ = write!(w, "ID {i}");
        }
        None => {}
    };
    if offset == 0 {
        let _ = write!(w, "asynchronous{wide}");
        if by.is_none() {
            let _ = w.write_str(" (not negotiated)");
        } else {
            let _ = w.write_str(", agreed with ");
            who(w);
        }
        return;
    }
    // Period in tenths of ns (SPI factor).
    let f = u(s.get("period"));
    let tenths = match f {
        10 => 250,
        11 => 303,
        12 => 500,
        f => f * 40,
    };
    let mult = if wide.is_empty() { 1 } else { 2 };
    // MB/s in tenths: 1000 / ns.
    let mbs = (100_000 * mult + tenths / 2) / tenths.max(1);
    let _ = write!(
        w,
        "synchronous, {}.{} MB/s{wide}, {}{} ns, offset {offset}, agreed with ",
        mbs / 10,
        mbs % 10,
        tenths / 10,
        if tenths % 10 != 0 {
            // 30.3 ns.
            ".3"
        } else {
            ""
        }
    );
    who(w);
}

/// The status of `s` (`GET /api/status`) as `STATUS.TXT`, with the
/// uptime `uptime_ms` of the snapshot.
pub fn write(w: &mut dyn Write, s: J<'_>, uptime_ms: u64) {
    let net = s.get("network");
    let mut name = Field::<32>::new();
    if let Some(n) = net.and_then(|n| n.get("unique_name")) {
        n.text(&mut name);
    }
    let _ = write!(w, "scsi-spork {} status\r\n", name.as_str());
    let _ = w.write_str("Firmware ");
    if let Some(v) = s.at("firmware.version") {
        v.text(w);
    }
    let _ = w.write_str(", ");
    if let Some(c) = s.get("chip") {
        c.text(w);
    }
    let _ = write!(w, ", up {} at this snapshot\r\n\r\n", Dur(uptime_ms));

    if flag(s.get("starting")) {
        let _ = w.write_str("The board is starting.\r\n");
        return;
    }
    let source = s.at("config.source").and_then(J::raw).unwrap_or("defaults");
    let initiator = flag(s.get("initiator"));

    // WEB-80.
    let _ = w.write_str("This board\r\n");
    label(w, 2, "Role");
    {
        let _ = w.write_str(if initiator {
            "initiator, copies the devices on the bus to the SD card"
        } else {
            "target, emulates SCSI devices"
        });
    }
    eol(w);
    let targets = s.get("targets");
    let mut answered = 0u64;
    for t in targets.into_iter().flat_map(J::items) {
        answered |= 1 << u(t.get("id"));
    }
    let unserved = s.at("load.unserved");
    let off_bus = s.at("load.off");
    if !initiator {
        label(w, 2, "SCSI IDs");
        {
            if !list(w, ids(answered), "") {
                let _ = w.write_str("none");
            }
            let mut m = 0u64;
            for x in unserved.into_iter().flat_map(J::items) {
                m |= 1 << u(x.get("id"));
            }
            if m != 0 {
                let _ = w.write_str("; ");
                list(w, ids(m), "");
                let _ = w.write_str(" not served: not enough system RAM");
            }
            let mut m = 0u64;
            for x in off_bus.into_iter().flat_map(J::items) {
                m |= 1 << u(x.get("id"));
            }
            if m != 0 {
                let _ = w.write_str("; ");
                list(w, ids(m), "");
                let _ = w.write_str(" off the bus");
            }
        }
        eol(w);
    }
    let hosts = u(s.at("bus.hosts"));
    label(w, 2, "Hosts seen");
    {
        if !list(w, ids(hosts), "ID ") {
            let _ = w.write_str("none");
        }
    }
    eol(w);
    label(w, 2, "Bus resets");
    {
        let _ = write!(w, "{:>10}", u(s.at("bus.resets")));
    }
    eol(w);
    let card_present = flag(s.at("card.present"));
    if card_present {
        label(w, 2, "Card configuration");
        {
            let _ = w.write_str(match source {
                "spork.toml" => "on the SD card",
                "bluescsi.ini" => "converted from bluescsi.ini",
                _ => "built-in defaults",
            });
            if let Some(m) = s.at("config.mode").and_then(J::raw) {
                let _ = write!(w, ", {m} mode");
            }
            let problems =
                u(s.at("load.messages")) + unserved.into_iter().flat_map(J::items).count() as u64;
            if problems > 0 {
                let _ = w.write_str(", ");
                plural(w, problems, "problem", "problems");
            } else {
                let _ = w.write_str(", no problems");
            }
        }
        eol(w);
    }
    if let Some(b) = s.get("board") {
        let set_by_card = |w: &mut dyn Write, src: Option<J<'_>>| {
            if src.is_some_and(|x| x.is("card")) {
                let _ = w.write_str(", set by the card configuration");
            }
        };
        label(w, 2, "RAM disk");
        {
            match b.get("ramdisk").filter(|r| !r.is_null()) {
                Some(r) => {
                    let _ = write!(w, "on, ID {}, {}", u(r.get("id")), Bytes(u(r.get("bytes"))));
                }
                None => {
                    let _ = w.write_str("off");
                }
            }
            set_by_card(w, b.get("ramdisk_src"));
        }
        eol(w);
        label(w, 2, "Passthrough");
        {
            if flag(b.at("passthrough.on")) {
                let _ = write!(w, "on, ID {}", u(b.at("passthrough.id")));
                if flag(b.at("passthrough.ro")) {
                    let _ = w.write_str(", read-only");
                }
            } else {
                let _ = w.write_str("off");
            }
            set_by_card(w, b.get("passthrough_src"));
        }
        eol(w);
        if let Some(r) = s.get("rom").filter(|r| u(r.get("capacity")) > 0) {
            label(w, 2, "ROM drive");
            {
                match r.get("content").filter(|c| !c.is_null()) {
                    Some(c) => {
                        let _ = write!(
                            w,
                            "{} {}, {}-byte blocks",
                            Bytes(u(c.get("bytes"))),
                            c.get("device").and_then(J::raw).unwrap_or(""),
                            Num(u(c.get("block_size")))
                        );
                        if let Some(id) = c.get("id").and_then(J::u64) {
                            let _ = write!(w, ", stored ID {id}");
                        }
                    }
                    None => {
                        let _ = w.write_str("empty");
                    }
                }
                let _ = write!(w, ", holds up to {}", Bytes(u(r.get("capacity"))));
            }
            eol(w);
        }
        label(w, 2, "Board settings");
        {
            let _ = w.write_str(if flag(b.get("loaded")) {
                "stored on the board"
            } else {
                "factory defaults"
            });
            let m = u(b.get("messages"));
            if m > 0 {
                let _ = w.write_str(", ");
                plural(w, m, "problem", "problems");
            }
        }
        eol(w);
    }

    // The card.
    let _ = w.write_str("\r\nSD card\r\n");
    match s.get("card").filter(|_| card_present) {
        Some(c) => {
            label(w, 2, "Card");
            {
                if let Some(n) = c.get("name") {
                    n.text(w);
                }
                let _ = write!(w, ", {}", Bytes(u(c.get("bytes"))));
            }
            eol(w);
            label(w, 2, "File system");
            {
                match c.get("fs").filter(|f| !f.is_null()) {
                    Some(f) => {
                        f.text(w);
                        let _ = write!(w, ", {}", Bytes(u(c.get("fs_bytes"))));
                    }
                    None => {
                        let _ = w.write_str("no file system the board can read");
                    }
                }
            }
            eol(w);
            label(w, 2, "Speed");
            {
                let khz = u(c.get("clock_khz"));
                let _ = write!(
                    w,
                    "class {}, UHS {}, {}.{} MHz{}",
                    u(c.get("speed_class")),
                    u(c.get("uhs_grade")),
                    khz / 1000,
                    khz % 1000 / 100,
                    if flag(c.get("high_speed")) {
                        " (high speed)"
                    } else {
                        ""
                    }
                );
            }
            eol(w);
        }
        None => {
            let _ = w.write_str("  No SD card\r\n");
        }
    }

    // WEB-81 to WEB-85.
    let _ = w.write_str("\r\nDevices on the SCSI bus\r\n");
    let activity = s.get("activity");
    let mut shown = 0u64;
    for id in 0..16u64 {
        if let Some(t) = targets
            .into_iter()
            .flat_map(J::items)
            .find(|t| u(t.get("id")) == id)
        {
            shown |= 1 << id;
            let device = t.get("device").and_then(J::raw).unwrap_or("");
            let _ = write!(w, "  ID {id}: {}\r\n", device_words(device));
            label(w, 4, "Reports as");
            {
                // Inner runs of spaces kept, trailing spaces dropped.
                let mut f = Field::<48>::new();
                for (i, k) in ["vendor", "product", "revision"].into_iter().enumerate() {
                    if i > 0 {
                        let _ = f.write_str(" ");
                    }
                    if let Some(v) = t.get(k) {
                        v.text(&mut f);
                    }
                }
                let _ = w.write_str(f.as_str().trim_end());
            }
            eol(w);
            if let Some(m) = t.get("medium") {
                label(w, 4, "Medium");
                medium(w, m, source);
                eol(w);
            }
            label(w, 4, "Capacity");
            {
                if let Some(blocks) = t.get("blocks").and_then(J::u64) {
                    let bs = u(t.get("block_size"));
                    let _ = write!(
                        w,
                        "{}, {} blocks of {} bytes",
                        Bytes(blocks * bs),
                        Num(blocks),
                        Num(bs)
                    );
                } else if device == "tape" {
                    match t.get("tape_bytes").and_then(J::u64) {
                        Some(b) => {
                            let _ = write!(w, "{}", Bytes(b));
                        }
                        None => {
                            let _ = w.write_str("–");
                        }
                    }
                    match u(t.get("tape_limit_mb")) {
                        0 => {
                            let _ = w.write_str(", no capacity limit");
                        }
                        l => {
                            let _ = write!(w, ", limit {} MB", Num(l));
                        }
                    }
                } else {
                    let _ = w.write_str("–");
                }
            }
            eol(w);
            if let Some(sync) = t.get("sync") {
                label(w, 4, "Transfer");
                transfer(w, sync);
                eol(w);
            }
            let a = activity
                .into_iter()
                .flat_map(J::items)
                .find(|a| u(a.get("id")) == id);
            if let Some(a) = a {
                let n = u(a.get("n"));
                let chk = u(a.get("chk"));
                let flt = u(a.get("flt"));
                label(w, 4, "Last command");
                {
                    if n == 0 {
                        let _ = write!(w, "{:<16}", "none yet");
                    } else {
                        op_field(w, u(a.get("op")) as u8, device == "tape");
                    }
                }
                eol(w);
                label(w, 4, "Commands");
                {
                    let _ = write!(
                        w,
                        "{n:>10}, faults {flt:>10}, other CHECK CONDITIONs {:>10}",
                        chk - flt.min(chk)
                    );
                }
                eol(w);
                label(w, 4, "Bytes");
                {
                    let _ = write!(
                        w,
                        "{:>10} read, {:>10} written",
                        u(a.get("rd")),
                        u(a.get("wr"))
                    );
                }
                eol(w);
            }
        }
        for l in s
            .get("luns")
            .into_iter()
            .flat_map(J::items)
            .filter(|l| u(l.get("id")) == id)
        {
            let _ = write!(w, "  ID {id} LUN {}: ", u(l.get("lun")));
            if let Some(p) = l.get("path") {
                p.text(w);
            }
            let _ = w.write_str("\r\n");
        }
        for x in unserved
            .into_iter()
            .flat_map(J::items)
            .filter(|x| u(x.get("id")) == id)
        {
            shown |= 1 << id;
            let _ = write!(
                w,
                "  ID {id}: {}, ",
                device_words(x.get("device").and_then(J::raw).unwrap_or(""))
            );
            if let Some(p) = x.get("path") {
                p.text(w);
            }
            let _ = w.write_str(", not served: not enough system RAM for another tape or CD-ROM");
            if let Some(n) = s.at("load.media_slots").and_then(J::u64) {
                let _ = write!(w, " (this board serves {n} at a time)");
            }
            let _ = w.write_str("\r\n");
        }
        for x in off_bus
            .into_iter()
            .flat_map(J::items)
            .filter(|x| u(x.get("id")) == id)
        {
            shown |= 1 << id;
            let _ = write!(
                w,
                "  ID {id}: {}, off the bus",
                device_words(x.get("device").and_then(J::raw).unwrap_or(""))
            );
            if let Some(p) = x
                .get("path")
                .filter(|p| p.raw().is_some_and(|r| !r.is_empty()))
            {
                let _ = w.write_str(", ");
                p.text(w);
            }
            let _ = w.write_str("\r\n");
        }
        if shown & (1 << id) == 0 && hosts & (1 << id) != 0 {
            shown |= 1 << id;
            let _ = write!(
                w,
                "  ID {id}: Host, initiator, seen selecting devices on the bus\r\n"
            );
        }
    }
    let bus_ids = s.at("bus.ids").and_then(J::u64).unwrap_or(8).min(16);
    let _ = w.write_str("  IDs not used: ");
    let free = (0..bus_ids).filter(|i| shown & (1 << i) == 0);
    if !list(w, free, "") {
        let _ = w.write_str("none");
    }
    let _ = w.write_str("\r\n");
    if flag(s.at("load.no_images")) && card_present {
        let _ = write!(
            w,
            "\r\n  No images found on the SD card. The card is not presented on the SCSI bus\r\n  \
             because SD card passthrough is off. The board looks for files named HD, CD,\r\n  \
             RE, MO, TP, FD or ZP followed by an ID from 0 to {} (for example HD1.hda)\r\n  \
             in the card root and the scan directories, and in image directories HD0 to ZP{}.\r\n",
            bus_ids - 1,
            bus_ids - 1
        );
    }

    // The messages of the last loads (SCF-10, BCF-91).
    let card_msgs = u(s.at("load.messages"));
    let board_msgs = s.at("board.messages").and_then(J::u64).unwrap_or(0);
    let _ = w.write_str("\r\nConfiguration messages\r\n");
    label(w, 2, "Card configuration");
    {
        plural(w, card_msgs, "message", "messages")
    }
    eol(w);
    label(w, 2, "Board configuration");
    {
        plural(w, board_msgs, "message", "messages")
    }
    eol(w);
    if card_msgs + board_msgs > 0 {
        let _ = w.write_str(
            "  The web interface's SD card and Board tabs show each at its setting;\r\n  \
             the log (LOG-TAIL.TXT, log.txt on the card) has them from the last load.\r\n",
        );
    }

    // WEB-86.
    let _ = w.write_str("\r\nHardware\r\n");
    label(w, 2, "Chip");
    {
        if let Some(c) = s.get("chip") {
            c.text(w);
        }
        let khz = u(s.get("clock_khz"));
        let _ = write!(w, ", {}.{} MHz", khz / 1000, khz % 1000 / 100);
    }
    eol(w);
    if let Some(wifi) = s.get("wifi") {
        label(w, 2, "WiFi chip");
        {
            let _ = w.write_str(if flag(wifi.get("module")) {
                "CYW43439"
            } else {
                "none"
            });
        }
        eol(w);
    }
    if let Some(b) = s.get("board") {
        label(w, 2, "SCA connector");
        {
            let _ = w.write_str(if flag(b.get("sca")) { "yes" } else { "none" });
        }
        eol(w);
    }

    let _ = w.write_str("\r\nFirmware\r\n");
    label(w, 2, "Version");
    {
        if let Some(v) = s.at("firmware.version") {
            v.text(w);
        }
        let _ = w.write_str(", commit ");
        if let Some(v) = s.at("firmware.commit") {
            v.text(w);
        }
    }
    eol(w);
    if let Some(b) = s.get("board") {
        label(w, 2, "Board settings");
        {
            plural(w, u(b.get("saves")), "save", "saves");
            let _ = w.write_str(if flag(b.get("pending")) {
                ", a change waits to be saved"
            } else {
                ", nothing waits to be saved"
            });
        }
        eol(w);
    }

    let _ = w.write_str("\r\nNetwork\r\n");
    let region = s.get("region");
    let off_reason = |w: &mut dyn Write, why: J<'_>| {
        let _ = w.write_str("off (");
        why.text(w);
        let _ = w.write_str(")");
    };
    label(w, 2, "USB");
    {
        match region
            .and_then(|r| r.get("usb_off"))
            .filter(|x| !x.is_null())
        {
            Some(why) => off_reason(w, why),
            None => {
                if let Some(ip) = net.and_then(|n| n.get("ip")) {
                    let _ = w.write_str("http://");
                    ip.text(w);
                    let _ = w.write_str("/");
                }
            }
        }
    }
    eol(w);
    label(w, 2, "WiFi");
    {
        match region
            .and_then(|r| r.get("wifi_off"))
            .filter(|x| !x.is_null())
        {
            Some(why) => off_reason(w, why),
            None => match s.get("wifi") {
                Some(wf)
                    if u(wf.get("state")) == 2
                        && wf.get("ip").is_some_and(|i| !i.is("0.0.0.0")) =>
                {
                    let _ = w.write_str("http://");
                    if let Some(ip) = wf.get("ip") {
                        ip.text(w);
                    }
                    let _ = w.write_str("/");
                }
                _ => {
                    let _ = w.write_str("not joined");
                }
            },
        }
    }
    eol(w);
    if let Some(n) = net {
        label(w, 2, "Names");
        {
            if let Some(h) = n.get("hostname") {
                h.text(w);
            }
            let _ = w.write_str(".local, ");
            if let Some(h) = n.get("unique_name") {
                h.text(w);
            }
            let _ = w.write_str(".local");
        }
        eol(w);
        label(w, 2, "HTTP requests");
        {
            let _ = write!(w, "{:>10}", u(n.get("http_requests")));
        }
        eol(w);
        label(w, 2, "mDNS answers");
        {
            let _ = write!(w, "{:>10}", u(n.get("mdns_answers")));
        }
        eol(w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::string::String;

    fn render(json: &str, up: u64) -> String {
        let mut s = String::new();
        write(&mut s, J(json), up);
        s
    }

    #[test]
    fn usb_13_formats_as_the_page_does() {
        let f = |n| std::format!("{}", Bytes(n));
        assert_eq!(f(512), "512 bytes");
        assert_eq!(f(262_144), "256 KiB");
        assert_eq!(f(1 << 30), "1 GiB");
        assert_eq!(f(1_572_864), "1.5 MiB");
        assert_eq!(f(31_914_983_424), "29.7 GiB");
        assert_eq!(std::format!("{}", Num(2_097_152)), "2,097,152");
        assert_eq!(std::format!("{}", Num(7)), "7");
        assert_eq!(std::format!("{}", Dur(125_000)), "2m 5s");
        assert_eq!(std::format!("{}", Dur(90_061_000)), "1d 1h 1m 1s");
    }

    #[test]
    fn usb_13_status_text_holds_the_facts_of_the_status_view() {
        let t = render(include_str!("../testdata/status.json"), 125_000);
        for want in [
            "scsi-spork spork-1a2b status\r\n",
            "Firmware 0.1.0, RP2350, up 2m 5s at this snapshot",
            "  Role                target, emulates SCSI devices\r\n",
            "  SCSI IDs            0, 3, 4, 5, 6\r\n",
            "  Hosts seen          ID 7\r\n",
            "  Card configuration  on the SD card, 1 problem\r\n",
            "  RAM disk            on, ID 5, 256 KiB\r\n",
            "  Card                SC32G, 29.7 GiB\r\n",
            "  ID 0: Hard disk\r\n",
            "    Reports as        QUANTUM FIREBALL  1080S 1.0\r\n",
            "    Medium            images/HD0_512.hda, read-only, found by its file name\r\n",
            "    Capacity          1 GiB, 2,097,152 blocks of 512 bytes\r\n",
            "    Transfer          synchronous, 10.0 MB/s, 100 ns, offset 15, agreed with ID 7\r\n",
            "    Reports as        ARCHIVE VIPER 150  21247\r\n",
            "    Last command      READ(10)        \r\n",
            "    Commands                1203, faults          0, other CHECK CONDITIONs          1\r\n",
            "    Medium            CD3/b.iso, configured in the card configuration, image 2 of the list\r\n",
            "    Medium            No medium (ejected)\r\n",
            "    Medium            SD card sectors 2,048 to 4,095, configured in the card configuration\r\n",
            "  ID 7: Host, initiator, seen selecting devices on the bus\r\n",
            "  IDs not used: 1, 2\r\n",
            "  Chip                RP2350, 150.0 MHz\r\n",
            "  Board settings      4 saves, nothing waits to be saved\r\n",
            "  USB                 http://10.83.0.1/\r\n",
        ] {
            assert!(t.contains(want), "missing {want:?} in\n{t}");
        }
        assert!(!t.contains("\n\n"), "line ends are CRLF only");
        assert!(
            t.lines()
                .all(|l| l.trim_end_matches('\r').chars().count() <= 100),
            "{t}"
        );
    }

    #[test]
    fn usb_13_counters_keep_the_size() {
        let a = include_str!("../testdata/status.json");
        let b = a
            .replace("\"n\":1203", "\"n\":99999")
            .replace("\"op\":40", "\"op\":0")
            .replace("\"resets\":2", "\"resets\":30");
        assert_ne!(a, b);
        assert_eq!(render(a, 1).len(), render(&b, 1).len());
    }

    #[test]
    fn usb_13_without_a_card() {
        let t = render(include_str!("../testdata/status-nocard.json"), 1000);
        assert!(t.contains("SD card\r\n  No SD card\r\n"), "{t}");
    }
}
