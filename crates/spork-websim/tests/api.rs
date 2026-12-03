//! The simulator's API against the firmware's routes and shapes
//! (`firmware/src/web/http.rs`), driven over HTTP as the page drives it.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use spork_websim::{Chip, Link, Options, http};

/// A JSON value, enough for the checks.
#[derive(Clone, Debug, PartialEq)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(BTreeMap<String, J>),
}

impl J {
    fn get(&self, k: &str) -> &J {
        match self {
            J::Obj(m) => m.get(k).unwrap_or(&J::Null),
            _ => &J::Null,
        }
    }
    fn at(&self, i: usize) -> &J {
        match self {
            J::Arr(a) => a.get(i).unwrap_or(&J::Null),
            _ => &J::Null,
        }
    }
    fn arr(&self) -> &[J] {
        match self {
            J::Arr(a) => a,
            _ => &[],
        }
    }
    fn s(&self) -> &str {
        match self {
            J::Str(s) => s,
            _ => "",
        }
    }
    fn n(&self) -> f64 {
        match self {
            J::Num(n) => *n,
            _ => f64::NAN,
        }
    }
    fn b(&self) -> bool {
        matches!(self, J::Bool(true))
    }
    fn has(&self, k: &str) -> bool {
        matches!(self, J::Obj(m) if m.contains_key(k))
    }
}

fn parse(text: &str) -> J {
    let b = text.as_bytes();
    let mut i = 0;
    let v = value(b, &mut i);
    ws(b, &mut i);
    assert_eq!(i, b.len(), "trailing text after JSON: {text}");
    v
}

fn ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn value(b: &[u8], i: &mut usize) -> J {
    ws(b, i);
    match b[*i] {
        b'{' => {
            *i += 1;
            let mut m = BTreeMap::new();
            ws(b, i);
            if b[*i] == b'}' {
                *i += 1;
                return J::Obj(m);
            }
            loop {
                ws(b, i);
                let J::Str(k) = value(b, i) else {
                    panic!("key expected at {i}")
                };
                ws(b, i);
                assert_eq!(b[*i], b':');
                *i += 1;
                let v = value(b, i);
                m.insert(k, v);
                ws(b, i);
                match b[*i] {
                    b',' => *i += 1,
                    b'}' => {
                        *i += 1;
                        return J::Obj(m);
                    }
                    c => panic!("unexpected {} at {i}", c as char),
                }
            }
        }
        b'[' => {
            *i += 1;
            let mut a = Vec::new();
            ws(b, i);
            if b[*i] == b']' {
                *i += 1;
                return J::Arr(a);
            }
            loop {
                a.push(value(b, i));
                ws(b, i);
                match b[*i] {
                    b',' => *i += 1,
                    b']' => {
                        *i += 1;
                        return J::Arr(a);
                    }
                    c => panic!("unexpected {} at {i}", c as char),
                }
            }
        }
        b'"' => {
            *i += 1;
            let mut s = Vec::new();
            while b[*i] != b'"' {
                if b[*i] == b'\\' {
                    *i += 1;
                    match b[*i] {
                        b'n' => s.push(b'\n'),
                        b'r' => s.push(b'\r'),
                        b't' => s.push(b'\t'),
                        b'u' => {
                            let h = std::str::from_utf8(&b[*i + 1..*i + 5]).unwrap();
                            let c = char::from_u32(u32::from_str_radix(h, 16).unwrap()).unwrap();
                            let mut buf = [0; 4];
                            s.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                            *i += 4;
                        }
                        c => s.push(c),
                    }
                } else {
                    assert!(b[*i] >= 0x20, "raw control character in a string");
                    s.push(b[*i]);
                }
                *i += 1;
            }
            *i += 1;
            J::Str(String::from_utf8(s).expect("UTF-8"))
        }
        b't' => {
            *i += 4;
            J::Bool(true)
        }
        b'f' => {
            *i += 5;
            J::Bool(false)
        }
        b'n' => {
            *i += 4;
            J::Null
        }
        _ => {
            let start = *i;
            while *i < b.len() && matches!(b[*i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                *i += 1;
            }
            J::Num(std::str::from_utf8(&b[start..*i]).unwrap().parse().unwrap())
        }
    }
}

struct Answer {
    status: u16,
    head: String,
    body: String,
}

impl Answer {
    fn json(&self) -> J {
        parse(&self.body)
    }
}

/// One request on its own connection; `None` when the connection ends
/// without an answer.
fn try_request(port: u16, method: &str, path: &str, body: &[u8], extra: &str) -> Option<Answer> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: sim\r\nContent-Length: {}\r\n{extra}\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    if out.is_empty() {
        return None;
    }
    let text = String::from_utf8(out).expect("UTF-8 answer");
    let (head, body) = text.split_once("\r\n\r\n").expect("header end");
    let status = head[9..12].parse().unwrap();
    let len: usize = head
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length: "))
        .expect("Content-Length")
        .parse()
        .unwrap();
    assert_eq!(len, body.len(), "Content-Length of {path}");
    Some(Answer {
        status,
        head: head.into(),
        body: body.into(),
    })
}

fn request(port: u16, method: &str, path: &str, body: &[u8]) -> Answer {
    try_request(port, method, path, body, "")
        .unwrap_or_else(|| panic!("{method} {path}: no answer"))
}

fn get(port: u16, path: &str) -> J {
    let a = request(port, "GET", path, b"");
    assert_eq!(a.status, 200, "{path}: {}", a.body);
    a.json()
}

fn post(port: u16, path: &str, body: &str) -> Answer {
    request(port, "POST", path, body.as_bytes())
}

fn sim(scenario: &str, f: impl FnOnce(&mut Options)) -> http::Server {
    let mut o = Options {
        scenario: scenario.into(),
        seed: 7,
        ..Options::default()
    };
    f(&mut o);
    http::start(o, "127.0.0.1", 0).expect("start")
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn web_10_web_11_page_and_cors() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    let page = request(p, "GET", "/", b"");
    assert_eq!(page.status, 200);
    assert!(page.head.contains("Content-Type: text/html; charset=utf-8"));
    assert!(page.body.contains("<script>"));
    let st = request(p, "GET", "/api/status", b"");
    assert!(st.head.contains("Access-Control-Allow-Origin: *"));
    assert!(st.head.contains("Connection: close"));
    let o = request(p, "OPTIONS", "/api/config", b"");
    assert_eq!(o.status, 204);
    assert!(
        o.head
            .contains("Access-Control-Allow-Methods: GET, PUT, POST, DELETE")
    );
    assert!(
        o.head
            .contains("Access-Control-Allow-Private-Network: true")
    );
    assert_eq!(request(p, "GET", "/nothing", b"").status, 404);
    assert_eq!(request(p, "PATCH", "/api/status", b"").status, 405);
}

#[test]
fn web_108b_board_states_its_sca_connector() {
    let s = sim("disks", |_| {});
    assert!(
        !get(s.addr.port(), "/api/status")
            .get("board")
            .get("sca")
            .b()
    );
    let s = sim("disks", |o| o.sca = true);
    assert!(
        get(s.addr.port(), "/api/status")
            .get("board")
            .get("sca")
            .b()
    );
}

#[test]
fn web_80_web_81_status_as_the_firmware_writes_it() {
    let s = sim("disks", |_| {});
    let st = get(s.addr.port(), "/api/status");
    for k in [
        "firmware",
        "boot",
        "chip",
        "clock_khz",
        "uptime_ms",
        "network",
        "core1_stack_unused",
        "selection_gap_us",
        "region",
        "wifi",
        "card",
        "config",
        "board",
        "bus",
        "load",
        "targets",
        "create",
        "activity",
        "slot",
        "main_stack_unused",
        "published_ms",
        "reloads",
        "gen",
    ] {
        assert!(st.has(k), "status lacks {k}");
    }
    assert_eq!(st.get("chip").s(), "RP2350");
    assert_eq!(st.get("boot").s().len(), 8);
    assert!(st.get("network").get("ip").s().starts_with("127.0.0.1:"));
    assert_eq!(st.get("card").get("fs").s(), "exFAT");
    assert_eq!(st.get("config").get("source").s(), "defaults");
    let ids: Vec<f64> = st
        .get("targets")
        .arr()
        .iter()
        .map(|t| t.get("id").n())
        .collect();
    assert_eq!(
        ids,
        [0.0, 1.0, 2.0, 4.0],
        "disks by name, the CD-ROM not served"
    );
    let t0 = st.get("targets").at(0);
    assert_eq!(t0.get("device").s(), "fixed");
    assert_eq!(t0.get("medium").get("from").s(), "name");
    assert_eq!(t0.get("blocks").n(), 2_097_152.0);
    let t2 = st.get("targets").at(2);
    assert_eq!(t2.get("medium").get("path").s(), "/HD2_512.hda");
    assert!(t2.get("medium").get("ro").b());
    assert_eq!(st.get("targets").at(3).get("device").s(), "tape");
    assert_eq!(st.get("activity").arr().len(), 4);
}

#[test]
fn web_70_web_71_events_wait_for_a_change() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    let now = get(p, "/api/events");
    assert!(!now.get("busy").b());
    let g = now.get("gen").n();
    let log = now.get("log").n();
    let t = Instant::now();
    let waiter = std::thread::spawn(move || get(p, &format!("/api/events?gen={g}&log={log}")));
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(post(p, "/sim/card?present=0", "").status, 200);
    let ev = waiter.join().unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));
    assert_ne!(ev.get("gen").n(), g, "the generation moved with the card");
    assert_eq!(ev.get("boot").s(), now.get("boot").s());
    let st = get(p, "/api/status");
    assert!(!st.get("card").get("present").b());
    assert_eq!(st.get("config").get("source").s(), "defaults");
}

#[test]
fn web_73_half_the_workers_wait() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    let g = get(p, "/api/status").get("gen").n();
    let q = format!("/api/events?gen={g}");
    let a = std::thread::spawn({
        let q = q.clone();
        move || get(p, &q)
    });
    let b = std::thread::spawn({
        let q = q.clone();
        move || get(p, &q)
    });
    std::thread::sleep(Duration::from_millis(400));
    let third = get(p, &q);
    assert!(
        third.get("busy").b(),
        "the third waiter of four workers is busy"
    );
    post(p, "/sim/log?n=1", "");
    post(p, "/sim/card?present=0", "");
    assert!(!a.join().unwrap().get("busy").b());
    assert!(!b.join().unwrap().get("busy").b());
}

#[test]
fn web_62_web_134_restart_changes_the_boot_identifier() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    let boot = get(p, "/api/ping").get("boot").s().to_string();
    let r = post(p, "/api/restart", "");
    assert_eq!(r.body, "{\"restarting\":true}");
    std::thread::sleep(Duration::from_millis(600));
    assert!(
        try_request(p, "GET", "/api/ping", b"", "").is_none(),
        "the link is gone"
    );
    wait_for("the restart", || {
        try_request(p, "GET", "/api/ping", b"", "")
            .is_some_and(|a| a.json().get("boot").s() != boot)
    });
    let log = get(p, "/api/log?from=0");
    assert_eq!(log.get("start").n(), 0.0);
    assert!(log.get("text").s().starts_with("scsi-spork v"));
}

#[test]
fn web_116_web_128_web_130_card_save_with_revision() {
    let s = sim("spork-toml", |_| {});
    let p = s.addr.port();
    let c = get(p, "/api/config");
    assert_eq!(c.get("file").s(), "spork.toml");
    let rev = c.get("rev").n() as u32;
    let text = c.get("text").s().to_string();
    let wrong = request(
        p,
        "PUT",
        "/api/config?rev=1",
        format!("\n{text}").as_bytes(),
    );
    assert_eq!(wrong.status, 409);
    let j = wrong.json();
    assert!(j.get("conflict").b());
    assert_eq!(j.get("rev").n() as u32, rev);
    assert_eq!(
        j.get("error").s(),
        "spork.toml on the card changed meanwhile"
    );
    let bad = request(
        p,
        "PUT",
        &format!("/api/config?rev={rev}"),
        format!("set system max-volume 120\n\n{text}").as_bytes(),
    );
    assert_eq!(bad.status, 409);
    assert_eq!(bad.json().get("error").s(), "spork.toml has errors");
    let ok = request(
        p,
        "PUT",
        &format!("/api/config?rev={rev}&apply=1"),
        format!("set system debug true\n\n{text}").as_bytes(),
    );
    assert_eq!(ok.status, 200, "{}", ok.body);
    let j = ok.json();
    assert!(j.get("saved").b());
    let after = get(p, "/api/config");
    assert_eq!(after.get("rev").n(), j.get("rev").n());
    assert!(after.get("text").s().contains("debug = true"));
    assert!(
        after
            .get("text")
            .s()
            .starts_with("# spork.toml of the lab Macintosh")
    );
}

#[test]
fn web_115_web_126_check_reports_messages_and_splice() {
    let s = sim("errors", |_| {});
    let p = s.addr.port();
    let c = get(p, "/api/config");
    let text = c.get("text").s().to_string();
    let r = post(p, "/api/config/check", &format!("\n{text}"));
    assert_eq!(r.status, 200);
    let j = r.json();
    let msgs: Vec<&str> = j
        .get("messages")
        .arr()
        .iter()
        .map(|m| m.get("m").s())
        .collect();
    assert!(
        msgs.iter()
            .any(|m| m.contains("selction-delay") && m.contains("did you mean selection-delay")),
        "{msgs:?}"
    );
    assert!(
        msgs.iter().any(|m| m.contains("disks/missing.hda")),
        "{msgs:?}"
    );
    assert!(j.get("errors").n() >= 1.0);
    assert!(j.has("model"));
    let r = post(
        p,
        "/api/config/check",
        &format!("set device.2 type \"removable\"\n\n{text}"),
    )
    .json();
    let sp = r.get("splice");
    assert_eq!(sp.at(2).s(), "\n[device.2]\ntype = \"removable\"\n");
}

#[test]
fn web_111_passwords_never_leave_the_board() {
    let s = sim("ini", |_| {});
    let p = s.addr.port();
    let ini = get(p, "/api/config?file=bluescsi.ini");
    assert!(ini.get("text").s().contains("WiFiPassword=*********"));
    let conv = get(p, "/api/config?file=converted");
    assert!(conv.get("text").s().contains("password = \"********\""));
    let r = request(
        p,
        "PUT",
        "/api/board?rev=1",
        b"set web password \"webpw123\"\nset wifi ssid \"lab\"\n\n",
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let b = get(p, "/api/board");
    assert!(b.get("text").s().contains("password = \"********\""));
    assert!(!b.body_contains("webpw123"));
}

trait Body {
    fn body_contains(&self, s: &str) -> bool;
}

impl Body for J {
    fn body_contains(&self, s: &str) -> bool {
        format!("{self:?}").contains(s)
    }
}

#[test]
fn web_131_web_150_board_save_reloads_the_ram_disk() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    let b = get(p, "/api/board");
    assert_eq!(b.get("hw").get("ramdisk_max").n(), 131_072.0);
    let rev = b.get("rev").n();
    let r = request(
        p,
        "PUT",
        &format!("/api/board?rev={rev}"),
        b"set ramdisk id 6\n\n",
    );
    let j = r.json();
    assert!(j.get("saved").b() && j.get("reload").b(), "{}", r.body);
    let st = get(p, "/api/status");
    let ram = st
        .get("targets")
        .arr()
        .iter()
        .find(|t| t.get("id").n() == 6.0)
        .cloned();
    assert_eq!(
        ram.expect("RAM disk target").get("medium").get("kind").s(),
        "ram"
    );
    assert_eq!(st.get("board").get("ramdisk_src").s(), "board");
    let stale = request(p, "PUT", &format!("/api/board?rev={rev}"), b"\n\n");
    assert_eq!(stale.status, 409);
    assert!(stale.json().get("conflict").b());
}

#[test]
fn web_140_convert_writes_spork_toml() {
    let s = sim("ini", |_| {});
    let p = s.addr.port();
    assert_eq!(get(p, "/api/config").get("file").s(), "bluescsi.ini");
    let r = post(p, "/api/config/convert", "");
    assert_eq!(r.status, 200);
    let j = r.json();
    assert!(j.get("converted").b());
    assert!(!j.has("error"), "the page reads a conversion as JSON");
    let c = get(p, "/api/config");
    assert_eq!(c.get("source").s(), "spork.toml");
    assert_eq!(c.get("rev").n(), j.get("rev").n());
    assert!(c.get("ini").b());
    let again = post(p, "/api/config/convert", "");
    assert_eq!(again.status, 409);
    assert_eq!(
        again.json().get("error").s(),
        "spork.toml exists; it is not overwritten"
    );
    assert_eq!(
        request(p, "DELETE", "/api/config", b"").body,
        "{\"removed\":true}"
    );
}

#[test]
fn web_152_import_with_report() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    let r = post(
        p,
        "/api/board/import",
        "[ramdisk]\nid = 3\n\n[web]\nhostname = \"a_b\"\n",
    );
    let j = r.json();
    assert_eq!(j.get("applied").n(), 1.0, "{}", r.body);
    assert_eq!(j.get("rejected").n(), 1.0);
    assert!(j.get("events").at(0).get("ok").b());
    let r = post(p, "/api/board/import?apply=1", "[ramdisk]\nid = 3\n").json();
    assert!(r.get("saved").b());
    assert_eq!(
        get(p, "/api/status")
            .get("board")
            .get("ramdisk")
            .get("id")
            .n(),
        3.0
    );
}

#[test]
fn web_155_web_156_scan_and_join() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    let scan = get(p, "/api/wifi/scan");
    let rssi: Vec<f64> = scan
        .get("networks")
        .arr()
        .iter()
        .map(|n| n.get("rssi").n())
        .collect();
    assert!(rssi.windows(2).all(|w| w[0] >= w[1]), "by signal strength");
    assert_eq!(scan.get("networks").at(0).get("security").s(), "wpa2");
    let rev = get(p, "/api/board").get("rev").n();
    let r = request(
        p,
        "PUT",
        &format!("/api/board?rev={rev}&join=1"),
        b"set wifi ssid \"lab\"\nset wifi password \"secret123\"\nset web password \"webpw123\"\n\n",
    )
    .json();
    assert!(r.get("joining").b());
    assert_eq!(get(p, "/api/status").get("wifi").get("state").n(), 1.0);
    wait_for("the join", || {
        get(p, "/api/status").get("wifi").get("state").n() == 2.0
    });
    let w = get(p, "/api/status").get("wifi").clone();
    assert!(w.get("serving").b());
    assert_eq!(w.get("urls").at(0).s(), "http://192.168.1.57/");
    post(p, "/sim/wifi?do=fail&why=1", "");
    let w = get(p, "/api/status").get("wifi").clone();
    assert_eq!(w.get("state").n(), 3.0);
    assert_eq!(
        w.get("reason").s(),
        "authentication failed; check [wifi] password and [wifi] security"
    );
}

#[test]
fn web_160_image_list_is_paged() {
    let s = sim("many", |_| {});
    let p = s.addr.port();
    let a = post(p, "/api/images", "/\narchive\ncds").json();
    assert_eq!(a.get("images").arr().len(), 128);
    let next = a.get("next").n();
    assert!(next > 0.0);
    let b = post(p, &format!("/api/images?from={next}"), "/\narchive\ncds").json();
    assert_eq!(b.get("next").n(), 0.0);
    let total = 128 + b.get("images").arr().len();
    assert_eq!(
        total,
        2 + 1 + 120 + 80,
        "two folders, HD0 and the files in them"
    );
}

#[test]
fn web_161_web_163_free_space_and_blank_image() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    let st = post(p, "/api/images/create", "x.img\n1024");
    assert_eq!(st.status, 409);
    assert_eq!(
        st.json().get("error").s(),
        "the name needs more than 5 characters, and the path at most 64"
    );
    let first = get(p, "/api/images/state");
    assert!(first.get("counting").b());
    wait_for("the free space", || {
        get(p, "/api/images/state").get("free").n() > 0.0
    });
    let r = post(p, "/api/images/create", "HD6_512.hda\n52428800");
    assert_eq!(r.body, "{\"created\":true,\"pieces\":1}");
    assert_eq!(
        post(p, "/api/images/create", "HD6_512.hda\n512")
            .json()
            .get("error")
            .s(),
        "another blank image is being written"
    );
    wait_for("the blank image", || {
        get(p, "/api/images/state").get("create").get("state").s() == "done"
    });
    let c = post(p, "/api/images/cancel", "");
    assert_eq!(c.status, 200);
    assert!(!c.json().get("cancelled").b(), "nothing is being written");
    let st = get(p, "/api/status");
    assert_eq!(st.get("create").get("path").s(), "HD6_512.hda");
    assert_eq!(st.get("create").get("done").n(), 52_428_800.0);
}

#[test]
fn cfg_110_web_104_passthrough_in_the_card_model() {
    let s = sim("empty", |_| {});
    let p = s.addr.port();
    post(p, "/sim/passthrough?on=1", "");
    post(p, "/api/reload", "");
    let c = post(p, "/api/config/check", "\n").json();
    let d = c.get("model").get("devices").at(1);
    assert_eq!(d.get("state").s(), "passthrough");
    assert_eq!(d.get("image").s(), "");
}

#[test]
fn web_75_web_104_a_new_load_shows_only_its_images() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    let images = || {
        let c = post(p, "/api/config/check", "\n").json();
        c.get("model")
            .get("devices")
            .arr()
            .iter()
            .map(|d| d.get("image").s().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(images()[1], "/HD1_512.hda");
    // The page reloads its card form when either counter moves.
    let st = get(p, "/api/status");
    let (reinits, reloads) = (st.get("slot").get("reinits").n(), st.get("reloads").n());
    post(p, "/sim/scenario?name=spork-toml", "");
    let st = get(p, "/api/status");
    assert!(st.get("card").get("present").b());
    assert!(st.get("slot").get("reinits").n() > reinits);
    let after = images();
    assert_eq!(after[1], "", "{after:?}");
    assert_eq!(after[2], "", "{after:?}");
    post(p, "/api/reload", "");
    assert!(get(p, "/api/status").get("reloads").n() > reloads);
}

#[test]
fn web_75_without_a_card() {
    let s = sim("no-card", |_| {});
    let p = s.addr.port();
    let c = request(p, "GET", "/api/config", b"");
    assert_eq!(c.status, 503);
    assert_eq!(c.body, "{\"error\":\"no SD card\"}");
    let l = request(p, "GET", "/api/logfile", b"");
    assert_eq!(l.status, 404);
    assert!(
        get(p, "/api/board").has("model"),
        "the Board tab works without a card"
    );
    assert_eq!(get(p, "/api/images/state").get("free"), &J::Null);
}

#[test]
fn web_56_scf_5_card_text_limit_per_chip() {
    let s = sim("spork-toml", |o| o.chip = Chip::Rp2350);
    assert_eq!(
        get(s.addr.port(), "/api/config").get("max_bytes").n(),
        16384.0
    );
    let s = sim("spork-toml", |o| o.chip = Chip::Rp2040);
    let p = s.addr.port();
    let c = get(p, "/api/config");
    assert_eq!(c.get("max_bytes").n(), 4096.0);
    let text = format!("\n{}", "# comment line\n".repeat(300));
    let r = post(p, "/api/config/check", &text);
    assert_eq!(r.status, 400);
    assert_eq!(r.json().get("error").s(), "spork.toml is limited to 4 KiB");
    let rev = c.get("rev").n();
    let r = request(p, "PUT", &format!("/api/config?rev={rev}"), text.as_bytes());
    assert_eq!(r.json().get("error").s(), "spork.toml is limited to 4 KiB");
}

#[test]
fn bcf_48_web_155a_rp2040_usb_link_holds_the_region() {
    let s = sim("disks", |o| o.chip = Chip::Rp2040);
    let p = s.addr.port();
    let st = get(p, "/api/status");
    assert_eq!(st.get("chip").s(), "RP2040");
    assert_eq!(st.get("region").get("now").s(), "usb");
    assert!(!st.get("wifi").get("ready").b());
    // The start-up scan's list, without powering the chip (WEB-155a).
    let scan = request(p, "GET", "/api/wifi/scan", b"");
    assert_eq!(scan.status, 200);
    let j = scan.json();
    assert!(j.get("boot").b());
    assert_eq!(j.get("networks").at(0).get("ssid").s(), "lab");
    assert!(!get(p, "/api/status").get("wifi").get("ready").b());
    assert!(get(p, "/api/board").get("hw").get("shared_ram").b());
    // Two workers: one event request waits, the next is busy (WEB-73).
    let g = st.get("gen").n();
    let q = format!("/api/events?gen={g}");
    let w = std::thread::spawn({
        let q = q.clone();
        move || get(p, &q)
    });
    std::thread::sleep(Duration::from_millis(300));
    assert!(get(p, &q).get("busy").b());
    post(p, "/sim/card?present=0", "");
    w.join().unwrap();
    // WiFi set on the board: the region goes to WiFi after a restart.
    let rev = get(p, "/api/board").get("rev").n();
    request(
        p,
        "PUT",
        &format!("/api/board?rev={rev}"),
        b"set wifi ssid \"lab\"\n\n",
    );
    assert_eq!(get(p, "/api/status").get("region").get("next").s(), "wifi");
}

#[test]
fn web_32_wifi_link_needs_the_web_password() {
    let s = sim("disks", |o| {
        o.link = Link::Wifi;
        o.board = Some(b"[web]\npassword = \"webpw123\"\n".to_vec());
    });
    let p = s.addr.port();
    let a = request(p, "GET", "/api/ping", b"");
    assert_eq!(a.status, 401);
    assert!(
        a.head
            .contains("WWW-Authenticate: Basic realm=\"scsi-spork\"")
    );
    // "x:webpw123" in Base64.
    let ok = try_request(
        p,
        "GET",
        "/api/ping",
        b"",
        "Authorization: Basic eDp3ZWJwdzEyMw==\r\n",
    )
    .expect("an answer");
    assert_eq!(ok.status, 200);
    // The control page needs no password.
    assert_eq!(request(p, "GET", "/sim/state", b"").status, 200);
}

#[test]
fn web_32_web_134a_removed_password_applies_at_restart() {
    let s = sim("disks", |o| {
        o.link = Link::Wifi;
        o.board = Some(b"[web]\npassword = \"webpw123\"\n".to_vec());
    });
    let p = s.addr.port();
    // "x:webpw123" in Base64.
    let auth = "Authorization: Basic eDp3ZWJwdzEyMw==\r\n";
    let call = |method: &str, path: &str, body: &[u8]| {
        try_request(p, method, path, body, auth).expect("an answer")
    };
    let status = call("GET", "/api/status", b"");
    assert!(status.json().get("via").s() == "wifi");
    let rev = call("GET", "/api/board", b"").json().get("rev").n();
    let put = call(
        "PUT",
        &format!("/api/board?rev={rev}"),
        b"unset web password\n\n",
    );
    assert_eq!(put.status, 200, "{}", put.body);
    assert!(!call("GET", "/api/board", b"").body.contains("password ="));
    // The page that removed the password can still restart the board.
    assert_eq!(call("GET", "/api/ping", b"").status, 200);
}

#[test]
fn web_16_link_down_and_slow_answers() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    post(p, "/sim/link?unplugged=1", "");
    assert!(try_request(p, "GET", "/api/ping", b"", "").is_none());
    post(p, "/sim/link?unplugged=0&slow=300", "");
    let t = Instant::now();
    get(p, "/api/ping");
    assert!(t.elapsed() >= Duration::from_millis(300));
    s.with(|sim| assert_eq!(sim.ctl.slow_ms, 300));
}

#[test]
fn scf_10_web_80_load_counts_problems_and_logs_notices() {
    let s = sim("spork-toml", |_| {});
    let p = s.addr.port();
    let st = get(p, "/api/status");
    assert_eq!(st.get("load").get("messages").n(), 0.0);
    let log = get(p, "/api/log?from=0");
    assert!(
        format!("{log:?}").contains("Using system preset"),
        "the notice is logged: {log:?}"
    );
    let c = get(p, "/api/config");
    let rev = c.get("rev").n() as u32;
    let text = c.get("text").s().to_string();
    let ok = request(
        p,
        "PUT",
        &format!("/api/config?rev={rev}&apply=1"),
        format!("\n{text}\n[device.0]\nfoo = 1\n").as_bytes(),
    );
    assert_eq!(ok.status, 200, "{}", ok.body);
    let st = get(p, "/api/status");
    assert_eq!(st.get("load").get("messages").n(), 1.0);
    let saved = get(p, "/api/config").get("text").s().to_string();
    let check = post(p, "/api/config/check", &format!("\n{saved}")).json();
    let msgs = check.get("messages").arr();
    assert_eq!(msgs.len(), 1, "{msgs:?}");
    assert_eq!(msgs[0].get("t").s(), "device.0");
}
