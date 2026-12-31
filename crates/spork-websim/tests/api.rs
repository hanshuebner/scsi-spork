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
    let a = read_answer(&mut s)?;
    // A connection the server keeps (WEB-16) ends when this side closes.
    // The server frees its worker before it closes the connection, so the
    // next request finds one.
    if a.head.contains("Connection: keep-alive") {
        let _ = s.shutdown(std::net::Shutdown::Write);
    }
    let mut rest = Vec::new();
    let _ = s.read_to_end(&mut rest);
    assert!(rest.is_empty(), "{path}: bytes after the answer");
    Some(a)
}

/// One answer read by its `Content-Length`; `None` when the connection
/// ends first.
fn read_answer(s: &mut TcpStream) -> Option<Answer> {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) => head.push(b[0]),
            _ => return None,
        }
    }
    let head = String::from_utf8(head).expect("UTF-8 header");
    let head = head.trim_end().to_string();
    let status = head[9..12].parse().unwrap();
    let len: usize = head
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length: "))
        .expect("Content-Length")
        .parse()
        .unwrap();
    let mut body = vec![0u8; len];
    s.read_exact(&mut body).expect("the body of Content-Length");
    Some(Answer {
        status,
        head,
        body: String::from_utf8(body).expect("UTF-8 answer"),
    })
}

/// Sends a request on an open connection and reads its answer.
fn send_on(s: &mut TcpStream, method: &str, path: &str, body: &[u8]) -> Answer {
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: sim\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    read_answer(s).unwrap_or_else(|| panic!("{method} {path}: no answer"))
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
    assert!(log.get("text").s().starts_with("scsi-spork dev-"));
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

/// A request whose answer may come in pieces (WEB-56), joined as the page
/// joins them: the whole answer's status, text and number of pieces.
fn whole(port: u16, method: &str, path: &str, body: &str) -> (u16, String, usize) {
    let first = request(port, method, path, body.as_bytes());
    let j = first.json();
    if !j.has("part") {
        return (first.status, first.body, 1);
    }
    let (mut text, mut pieces, mut at) = (String::new(), 0, 0);
    let mut j = j;
    loop {
        assert!(j.get("part").arr().len() == 2, "{j:?}");
        text.push_str(j.get("text").s());
        pieces += 1;
        let next = j.get("part").at(0).n() as usize;
        let total = j.get("part").at(1).n() as usize;
        assert_eq!(text.len(), next, "the pieces continue each other");
        if next >= total {
            assert_eq!(text.len(), total);
            return (first.status, text, pieces);
        }
        assert!(next > at);
        at = next;
        let sep = if path.contains('?') { '&' } else { '?' };
        let a = request(
            port,
            method,
            &format!("{path}{sep}at={at}"),
            body.as_bytes(),
        );
        assert_eq!(a.status, 200, "{}", a.body);
        assert!(a.body.len() < 2 * 8192, "a piece is about a mailbox");
        j = a.json();
    }
}

/// A `spork.toml` with a device at each of the 8 IDs, each with its
/// identity, quirks, settings and LUNs 1 to 7, within the RP2040's 4 KiB.
fn eight_devices() -> String {
    let mut t = String::from("[system]\nselection-delay = 255\n");
    for id in 0..8 {
        t.push_str(&format!(
            "\n[device.{id}]\ntype = \"disk\"\nimage = \"disks/missing-{id}.hda\"\n\
             vendor = \"VENDOR{id}\"\nproduct = \"PRODUCT NAME {id}\"\nrevision = \"1.{id}\"\n\
             block-size = 512\nquirks = [\"apple\", \"vms\"]\n"
        ));
        for lun in 1..8 {
            t.push_str(&format!(
                "\n[device.{id}.lun.{lun}]\nimage = \"disks/lun-{id}-{lun}.hda\"\n"
            ));
        }
    }
    t
}

#[test]
fn web_56_web_102_web_126_model_longer_than_the_mailbox_comes_whole() {
    let s = sim("spork-toml", |o| o.chip = Chip::Rp2040);
    let p = s.addr.port();
    let text = eight_devices();
    assert!(text.len() <= 4096, "{} bytes", text.len());
    let (status, answer, pieces) = whole(p, "POST", "/api/config/check", &format!("\n{text}"));
    assert_eq!(status, 200, "{answer}");
    assert!(answer.len() > 16 * 1024, "{} bytes", answer.len());
    assert!(pieces >= 3, "{pieces} pieces");
    let j = parse(&answer);
    assert_eq!(j.get("model").get("devices").arr().len(), 8);
    assert!(j.has("splice"));
    eprintln!(
        "check answer: {} bytes in {pieces} pieces for {} bytes of text",
        answer.len(),
        text.len()
    );

    // A save with an error answers with the same model, in pieces too,
    // and leaves the file alone.
    let c = get(p, "/api/config");
    let rev = c.get("rev").n();
    let bad = text.replacen(
        "selection-delay = 255\n",
        "selection-delay = 255\nmax-volume = 120\n",
        1,
    );
    let (status, answer, pieces) = whole(
        p,
        "PUT",
        &format!("/api/config?rev={rev}"),
        &format!("\n{bad}"),
    );
    // The pieces come with 200; the joined answer carries the error.
    assert_eq!(status, 200, "{answer}");
    assert!(pieces >= 2, "{pieces} pieces");
    let j = parse(&answer);
    assert_eq!(j.get("error").s(), "spork.toml has errors");
    assert_eq!(j.get("model").get("devices").arr().len(), 8);
    assert_eq!(get(p, "/api/config").get("rev").n(), rev);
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
fn tst_8_api_outage_keeps_the_page() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    post(p, "/sim/link?outage=400", "");
    assert!(try_request(p, "GET", "/api/ping", b"", "").is_none());
    let page = try_request(p, "GET", "/", b"", "").expect("the page loads");
    assert_eq!(page.status, 200);
    std::thread::sleep(Duration::from_millis(450));
    get(p, "/api/ping");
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

// ---------------------------------------------------------------------
// Card modes, conversions and the Images sub-tab (SCF-53, WEB-145,
// WEB-146, WEB-164 to WEB-171).

fn config(port: u16) -> J {
    get(port, "/api/status").get("config").clone()
}

fn names(listing: &J) -> Vec<String> {
    listing
        .get("entries")
        .arr()
        .iter()
        .map(|e| e.get("n").s().to_string())
        .collect()
}

fn entry<'a>(listing: &'a J, name: &str) -> &'a J {
    listing
        .get("entries")
        .arr()
        .iter()
        .find(|e| e.get("n").s() == name)
        .unwrap_or_else(|| panic!("{name} not listed"))
}

fn uses(listing: &J, name: &str) -> Vec<String> {
    entry(listing, name)
        .get("uses")
        .arr()
        .iter()
        .map(|u| u.s().to_string())
        .collect()
}

#[test]
fn scf_53_web_80_status_names_the_card_mode() {
    let s = sim("disks", |_| {});
    let c = config(s.addr.port());
    assert_eq!(c.get("mode").s(), "compatible");
    assert!(!c.get("convert").get("running").b());
    let s = sim("native", |_| {});
    assert_eq!(config(s.addr.port()).get("mode").s(), "native");
}

/// Waits for the restart an answer of `{"restarting":true}` announced
/// (PLT-057b).
fn restarted(port: u16, boot: &str) {
    wait_for("the restart", || {
        try_request(port, "GET", "/api/ping", b"", "")
            .is_some_and(|a| a.json().get("boot").s() != boot)
    });
}

/// Asks for a plan, which the board computes after a restart, and reads
/// its first page (SCF-81).
fn planned(port: u16, query: &str) -> J {
    let boot = get(port, "/api/ping").get("boot").s().to_string();
    let a = post(port, &format!("/api/convert/plan?{query}"), "");
    assert_eq!(a.body, "{\"restarting\":true}");
    restarted(port, &boot);
    get(port, &format!("/api/convert/plan?{query}&from=0"))
}

fn run_conversion(port: u16, query: &str) -> J {
    let plan = planned(port, query);
    assert!(!plan.get("blocked").b(), "{plan:?}");
    // Without the fingerprint of the plan shown the run does not start.
    let a = post(port, &format!("/api/convert/run?{query}"), "");
    assert_eq!(a.status, 409, "{}", a.body);
    let f = plan.get("fingerprint").n() as u64;
    let boot = get(port, "/api/ping").get("boot").s().to_string();
    let a = post(
        port,
        &format!("/api/convert/run?{query}&fingerprint={f}"),
        "",
    );
    assert_eq!(a.status, 200, "{}", a.body);
    restarted(port, &boot);
    assert!(!config(port).get("convert").get("outcome").s().is_empty());
    plan
}

#[test]
fn web_145_scf_85_conversion_to_native_after_a_restart() {
    let s = sim("disks", |_| {});
    let p = s.addr.port();
    let plan = planned(p, "to=native");
    let renames: Vec<(String, String)> = plan
        .get("renames")
        .arr()
        .iter()
        .map(|r| (r.at(0).s().to_string(), r.at(1).s().to_string()))
        .collect();
    assert!(
        renames.contains(&("/HD0_512.hda".into(), "/scsi0-fixed.hda".into())),
        "{renames:?}"
    );
    assert!(
        renames.contains(&("/CD3_2048.iso".into(), "/scsi3-cdrom.iso".into())),
        "{renames:?}"
    );
    // The plan is on the card: its new configuration downloads (SCF-81).
    let cfg = request(p, "GET", "/api/files/download?path=spork-convert.cfg", b"");
    assert!(cfg.body.contains("card-mode = \"native\""), "{}", cfg.body);
    assert_eq!(plan.get("next"), &J::Null);
    assert_eq!(plan.get("total").n() as usize, renames.len());
    assert_eq!(plan.get("to").s(), "native");
    // A later page comes from the plan on the card, for the plan shown.
    let fp = plan.get("fingerprint").n() as u64;
    let page = get(
        p,
        &format!("/api/convert/plan?to=native&from=1&fingerprint={fp}"),
    );
    assert_eq!(
        page.get("renames").arr().len() + 1,
        renames.len(),
        "{page:?}"
    );
    let a = request(
        p,
        "GET",
        "/api/convert/plan?to=native&from=1&fingerprint=7",
        b"",
    );
    assert_eq!(a.status, 409, "{}", a.body);
    let d0 = plan
        .get("devices")
        .arr()
        .iter()
        .find(|d| d.get("id").n() == 0.0)
        .unwrap();
    assert_eq!(d0.get("after").get("path").s(), "/scsi0-fixed.hda");
    run_conversion(p, "to=native");
    let c = config(p);
    assert_eq!(c.get("mode").s(), "native");
    assert_eq!(c.get("source").s(), "spork.toml");
    assert!(
        c.get("convert")
            .get("outcome")
            .s()
            .starts_with("Converted to native mode: "),
        "{c:?}"
    );
    let root = get(p, "/api/files?dir=/");
    assert!(names(&root).contains(&"scsi0-fixed.hda".to_string()));
    assert!(!names(&root).contains(&"HD0_512.hda".to_string()));
    assert_eq!(uses(&root, "scsi0-fixed.hda"), ["ID 0 · image · open"]);
}

#[test]
fn web_145_conversion_to_compatible_hides_and_keeps() {
    let s = sim("native", |_| {});
    let p = s.addr.port();
    let plan = planned(p, "to=compatible");
    let notes = plan.get("notes").arr();
    assert!(
        notes
            .iter()
            .any(|n| n.get("kind").s() == "hidden" && n.get("path").s() == "/HD6.img"),
        "{notes:?}"
    );
    assert!(
        notes
            .iter()
            .any(|n| n.get("kind").s() == "kept-in-config" && n.get("id").n() == 2.0)
    );
    assert!(!plan.get("quirks").arr().is_empty());
    // The switch keeps HD6.img; the plan says which device it makes.
    let kept = planned(p, "to=compatible&keep=%2FHD6.img");
    assert!(
        kept.get("notes")
            .arr()
            .iter()
            .any(|n| n.get("kind").s() == "kept-name")
    );
    run_conversion(p, "to=compatible");
    let c = config(p);
    assert_eq!(c.get("mode").s(), "compatible");
    let root = get(p, "/api/files?dir=/");
    assert!(
        names(&root).contains(&"HD0-MacOS9.img".to_string()),
        "{:?}",
        names(&root)
    );
    assert!(names(&root).contains(&"_HD6.img".to_string()));
    assert_eq!(uses(&root, "HD0-MacOS9.img"), ["ID 0 · by its name · open"]);
}

#[test]
fn web_164_165_listing_with_its_mapping() {
    let s = sim("native", |_| {});
    let p = s.addr.port();
    let root = get(p, "/api/files?dir=/");
    // Folders first, then files, each without regard to case.
    assert_eq!(names(&root)[0], "discs");
    assert_eq!(uses(&root, "MacOS9.img"), ["ID 0 · image · open"]);
    assert!(entry(&root, "spork.toml").get("prot").b());
    assert!(root.get("free").n() > 0.0 && root.get("next") == &J::Null);
    let discs = get(p, "/api/files?dir=%2Fdiscs");
    assert_eq!(uses(&discs, "a.iso"), ["ID 2 · list, 1 of 2"]);
    assert_eq!(uses(&discs, "b.bin"), ["ID 2 · list, 2 of 2"]);
    assert_eq!(uses(&discs, "extra.iso"), ["ID 2 LUN 1 · not served"]);
    let s = sim("disks", |_| {});
    let root = get(s.addr.port(), "/api/files?dir=/");
    assert_eq!(uses(&root, "HD0_512.hda"), ["ID 0 · by its name · open"]);
    let s = sim("many", |_| {});
    let a = get(s.addr.port(), "/api/files?dir=archive");
    assert_eq!(a.get("entries").arr().len(), 120);
    let a = get(s.addr.port(), "/api/files?dir=archive&from=100");
    assert_eq!(names(&a)[0], "disk-100.hda");
}

#[test]
fn web_170_upload_resumes_and_lands_under_its_name() {
    let s = sim("native", |_| {});
    let p = s.addr.port();
    let a = request(
        p,
        "POST",
        "/api/files/upload?path=%2Fnew.img&offset=0&size=10",
        b"01234",
    );
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(a.json().get("received").n(), 5.0);
    let root = get(p, "/api/files?dir=/");
    assert!(entry(&root, "new.img.part").get("resume").b());
    // After a lost connection the page asks how far it got.
    assert_eq!(
        get(p, "/api/files/upload?path=%2Fnew.img")
            .get("received")
            .n(),
        5.0
    );
    let a = request(
        p,
        "POST",
        "/api/files/upload?path=%2Fnew.img&offset=5&size=10",
        b"56789",
    );
    assert!(a.json().get("done").b(), "{}", a.body);
    let root = get(p, "/api/files?dir=/");
    assert_eq!(entry(&root, "new.img").get("s").n(), 10.0);
    assert!(!names(&root).contains(&"new.img.part".to_string()));
    // A name that exists asks first; the configuration files and open
    // images are never replaced (WEB-168, WEB-169).
    let a = request(
        p,
        "POST",
        "/api/files/upload?path=%2Fnew.img&offset=0&size=3",
        b"abc",
    );
    assert_eq!((a.status, a.json().get("error").s()), (409, "exists"));
    let a = request(
        p,
        "POST",
        "/api/files/upload?path=%2Fspork.toml&offset=0&size=3&replace=1",
        b"abc",
    );
    assert_eq!(a.status, 409);
    let a = request(
        p,
        "POST",
        "/api/files/upload?path=%2FMacOS9.img&offset=0&size=3&replace=1",
        b"abc",
    );
    assert!(
        a.json().get("error").s().contains("ID 0 has it open"),
        "{}",
        a.body
    );
    let a = request(
        p,
        "POST",
        "/api/files/upload?path=%2Fbad%3F.img&offset=0&size=3",
        b"abc",
    );
    assert_eq!(a.status, 409);
    // Cancel removes the part.
    request(
        p,
        "POST",
        "/api/files/upload?path=%2Fx.img&offset=0&size=9",
        b"abc",
    );
    assert_eq!(post(p, "/api/files/cancel?path=%2Fx.img", "").status, 200);
    assert!(!names(&get(p, "/api/files?dir=/")).contains(&"x.img.part".to_string()));
}

/// File content that shows where each byte came from.
fn file_bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| b'a' + (i * 7 % 26) as u8).collect()
}

#[test]
fn web_170_upload_streams_a_body_larger_than_the_mailbox_over_a_kept_connection() {
    let s = sim("native", |o| o.chip = Chip::Rp2040);
    let p = s.addr.port();
    let data = file_bytes(40_000);
    let q = |o: usize| format!("/api/files/upload?path=%2Fbig.img&offset={o}&size=40000");
    let mut c = TcpStream::connect(("127.0.0.1", p)).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    // The first request carries one piece, so a refusal comes at once.
    let a = send_on(&mut c, "POST", &q(0), &data[..3584]);
    assert_eq!(a.json().get("received").n(), 3584.0, "{}", a.body);
    assert!(a.head.contains("Connection: keep-alive"), "{}", a.head);
    // The rest, more than four mailboxes, on the same connection.
    let a = send_on(&mut c, "POST", &q(3584), &data[3584..]);
    assert!(a.json().get("done").b(), "{}", a.body);
    assert_eq!(a.json().get("received").n(), 40000.0);
    // The status has the figures of the last upload request.
    let u = get(p, "/api/status").get("upload").clone();
    assert_eq!(u.get("bytes").n(), 36416.0);
    assert_eq!(u.get("pieces").n(), 11.0);
    for k in [
        "ms",
        "pickup_us_avg",
        "pickup_us_max",
        "write_us_avg",
        "write_us_max",
        "wait_ms",
    ] {
        assert!(u.get(k).n() >= 0.0, "{k}");
    }
    // Any request may follow on the kept connection; its answer closes it.
    let a = send_on(&mut c, "GET", "/api/files/download?path=%2Fbig.img", b"");
    assert_eq!(a.body.as_bytes(), &data[..]);
    assert!(a.head.contains("Connection: close"));
    let log = get(p, "/api/log?from=0");
    assert!(
        log.get("text")
            .s()
            .contains("Uploaded /big.img, 40000 bytes in "),
        "{}",
        log.get("text").s()
    );
}

/// Sends the header of an upload request of `len` bytes and only `sent`
/// of them, then closes the connection.
fn cut_upload(port: u16, path: &str, len: usize, sent: &[u8]) {
    let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let head = format!("POST {path} HTTP/1.1\r\nHost: sim\r\nContent-Length: {len}\r\n\r\n");
    c.write_all(head.as_bytes()).unwrap();
    c.write_all(sent).unwrap();
    c.shutdown(std::net::Shutdown::Both).unwrap();
}

#[test]
fn web_170_a_cut_request_keeps_the_pieces_written_and_resumes() {
    for (chip, piece) in [(Chip::Rp2040, 3584.0), (Chip::Rp2350, 7680.0)] {
        let s = sim("native", |o| o.chip = chip);
        let p = s.addr.port();
        let data = file_bytes(50_000);
        let q = |o: usize| format!("/api/files/upload?path=%2Fcut.img&offset={o}&size=50000");
        cut_upload(p, &q(0), 50_000, &data[..2 * piece as usize + 1000]);
        // The pieces whole before the cut are written; the page asks how
        // far it got and resumes from there.
        let mut st = J::Null;
        wait_for("the cut request to end", || {
            st = get(p, "/api/files/upload?path=%2Fcut.img");
            st.get("received").n() == 2.0 * piece
        });
        assert_eq!(st.get("size").n(), 50000.0);
        // A request from another offset writes nothing and answers with
        // the received length, after its body has been read.
        let a = request(p, "POST", &q(piece as usize), &data[..20_000]);
        assert_eq!(
            (
                a.status,
                a.json().get("received").n(),
                a.json().get("done").b()
            ),
            (200, 2.0 * piece, false),
            "{}",
            a.body
        );
        let from = 2 * piece as usize;
        let a = request(p, "POST", &q(from), &data[from..]);
        assert!(a.json().get("done").b(), "{}", a.body);
        let a = request(p, "GET", "/api/files/download?path=%2Fcut.img", b"");
        assert_eq!(a.body.as_bytes(), &data[..]);
        // A refused upload is answered after its whole body was read.
        let a = request(
            p,
            "POST",
            "/api/files/upload?path=%2Fcut.img&offset=0&size=50000",
            &data,
        );
        assert_eq!((a.status, a.json().get("error").s()), (409, "exists"));
    }
}

#[test]
fn web_171_download_answers_ranges() {
    let s = sim("native", |_| {});
    let p = s.addr.port();
    let a = request(p, "GET", "/api/files/download?path=%2FREADME.txt", b"");
    assert_eq!(a.status, 200);
    assert_eq!(a.body, "Images of the lab.\r\n");
    assert!(a.head.contains("Accept-Ranges: bytes"));
    let a = try_request(
        p,
        "GET",
        "/api/files/download?path=%2FREADME.txt",
        b"",
        "Range: bytes=7-8\r\n",
    )
    .unwrap();
    assert_eq!(a.status, 206);
    assert_eq!(a.body, "of");
    assert!(a.head.contains("Content-Range: bytes 7-8/20"), "{}", a.head);
    // The configuration files download too (WEB-169).
    assert_eq!(
        request(p, "GET", "/api/files/download?path=spork.toml", b"").status,
        200
    );
}

#[test]
fn web_168_171_rename_delete_and_folders() {
    let s = sim("native", |_| {});
    let p = s.addr.port();
    // A file the configuration names is renamed with its references.
    let a = post(p, "/api/files/rename?path=%2Fscratch.hda&to=work.hda", "");
    assert_eq!(a.status, 200, "{}", a.body);
    let toml = get(p, "/api/config?file=spork.toml");
    assert!(
        toml.get("text").s().contains("image = \"work.hda\""),
        "{toml:?}"
    );
    assert_eq!(
        uses(&get(p, "/api/files?dir=/"), "work.hda"),
        ["ID 5 · image · open"]
    );
    // Open images, named images and configuration files stay.
    let a = post(p, "/api/files/delete?path=%2FMacOS9.img", "");
    assert!(
        a.json().get("error").s().starts_with("ID 0 has it open"),
        "{}",
        a.body
    );
    let a = post(p, "/api/files/delete?path=%2Fdiscs%2Fextra.iso", "");
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(post(p, "/api/files/delete?path=spork.toml", "").status, 409);
    assert_eq!(
        post(p, "/api/files/rename?path=spork.toml&to=x.toml", "").status,
        409
    );
    assert_eq!(post(p, "/api/files/delete?path=HD6.img", "").status, 200);
    // Folders.
    assert_eq!(post(p, "/api/files/mkdir?path=%2Fold", "").status, 200);
    assert_eq!(post(p, "/api/files/mkdir?path=%2Fold", "").status, 409);
    request(
        p,
        "POST",
        "/api/files/upload?path=%2Fold%2Fa.img&offset=0&size=2",
        b"ab",
    );
    let a = post(p, "/api/files/delete?path=%2Fold", "");
    assert_eq!(a.json().get("deleted").n(), 1.0, "{}", a.body);
    assert!(!names(&get(p, "/api/files?dir=/")).contains(&"old".to_string()));
    // An image larger than the ROM drive is refused with both sizes
    // (PLT-122).
    let a = post(p, "/api/rom?path=MacOS9.img", "");
    assert!(
        a.json()
            .get("error")
            .s()
            .contains("the ROM drive holds at most"),
        "{}",
        a.body
    );
}

#[test]
fn web_171_deletion_removes_references_and_folders_at_any_depth() {
    let s = sim("native", |_| {});
    let p = s.addr.port();
    // A list entry other than the current one and a LUN's image: the
    // configuration loses them, the files go.
    let a = post(p, "/api/files/delete?path=%2Fdiscs%2Fb.bin", "");
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(a.json().get("refs").n(), 1.0, "{}", a.body);
    let text = get(p, "/api/config?file=spork.toml")
        .get("text")
        .s()
        .to_string();
    assert!(text.contains("images = [\"discs/a.iso\"]\n"), "{text}");
    let a = post(p, "/api/files/delete?path=discs%2Fextra.iso", "");
    assert_eq!(a.json().get("refs").n(), 1.0, "{}", a.body);
    let text = get(p, "/api/config?file=spork.toml")
        .get("text")
        .s()
        .to_string();
    assert!(text.contains("[device.2.lun.1]\n"), "{text}");
    assert!(!text.contains("extra.iso"), "{text}");
    assert!(
        !names(&get(p, "/api/files?dir=/&hidden=1")).contains(&"spork-convert.toml".to_string())
    );
    // A folder three levels deep with more entries than one request
    // removes; the requests repeat until it is gone.
    for d in ["old", "old/a", "old/a/b", "old/c"] {
        let a = post(
            p,
            &format!("/api/files/mkdir?path={}", d.replace('/', "%2F")),
            "",
        );
        assert_eq!(a.status, 200, "{d}: {}", a.body);
    }
    for i in 0..30 {
        let dir = ["old", "old/a", "old/a/b", "old/c"][i % 4];
        let path = format!("{dir}/f{i}.img").replace('/', "%2F");
        let a = request(
            p,
            "POST",
            &format!("/api/files/upload?path={path}&offset=0&size=2"),
            b"ab",
        );
        assert_eq!(a.status, 200, "{}", a.body);
    }
    let (mut files, mut bytes, mut requests) = (0.0, 0.0, 0);
    loop {
        requests += 1;
        assert!(requests < 10);
        let a = post(p, "/api/files/delete?path=%2Fold", "");
        assert_eq!(a.status, 200, "{}", a.body);
        let j = a.json();
        files += j.get("deleted").n();
        bytes += j.get("bytes").n();
        if j.get("done").b() {
            break;
        }
    }
    assert_eq!((files, bytes), (30.0, 60.0));
    assert!(requests > 1);
    assert!(!names(&get(p, "/api/files?dir=/")).contains(&"old".to_string()));
}
