//! The HTTP server: the routes of `firmware/src/web/http.rs` with the
//! same headers, status lines and error answers, one request per
//! connection except after an upload's answer, which keeps it for the
//! next request (WEB-16, WEB-170), and the control routes under `/sim`.
//!
//! Like the firmware it has a fixed number of workers (WEB-16): a
//! connection holds one from its accept until it closes, and one that
//! sends no complete header within 3 s is closed. A connection that
//! finds every worker busy gets no answer, as the device's port refuses
//! it; requests to `/sim` are exempt, so the control page always works.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use spork_web::events::{self, Known, Waiters};
use spork_web::head::{HeadReader, Step};

use crate::jobs::ConfigFile;
use crate::json::{query, query_text};
use crate::sim::{Reply, Sim};
use crate::{Link, Options, card};

const HEADER_MAX: usize = 1024;
const HEADER_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a connection kept after an upload's answer waits for the
/// next request (WEB-16, WEB-170).
const KEEP_IDLE: Duration = Duration::from_secs(1);
const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a WiFi scan takes (WEB-155).
const SCAN_TIME: Duration = Duration::from_millis(2000);

const PANEL: &str = include_str!("panel.html");

struct Shared {
    sim: Mutex<Sim>,
    waiters: Waiters,
    workers: usize,
    busy: AtomicUsize,
    page: PathBuf,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Sim> {
        self.sim.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs a request that needs core 0: it waits for a free bus first
    /// (WEB-3).
    fn job<T>(&self, f: impl FnOnce(&mut Sim) -> T) -> T {
        let busy = self.lock().ctl.busy_ms;
        if busy > 0 {
            thread::sleep(Duration::from_millis(busy));
        }
        f(&mut self.lock())
    }
}

/// A running simulator.
pub struct Server {
    pub addr: SocketAddr,
    shared: Arc<Shared>,
}

impl Server {
    /// Runs `f` on the simulated board, for tests.
    pub fn with<T>(&self, f: impl FnOnce(&mut Sim) -> T) -> T {
        f(&mut self.shared.lock())
    }
}

/// Binds `bind:port` (port 0 picks one) and serves in background
/// threads.
pub fn start(mut opts: Options, bind: &str, port: u16) -> io::Result<Server> {
    let listener = TcpListener::bind((bind, port))?;
    let addr = listener.local_addr()?;
    if opts.device_ip.is_empty() {
        let host = if addr.ip().is_unspecified() {
            "127.0.0.1".to_string()
        } else {
            addr.ip().to_string()
        };
        opts.device_ip = format!("{host}:{}", addr.port());
    }
    let page = opts.page.clone();
    let sim = Sim::new(opts);
    let workers = sim.workers();
    let shared = Arc::new(Shared {
        waiters: Waiters::new(events::wait_limit(workers.max(1))),
        workers,
        busy: AtomicUsize::new(0),
        page,
        sim: Mutex::new(sim),
    });
    let s = shared.clone();
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_millis(100));
            s.lock().tick();
        }
    });
    let s = shared.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let s = s.clone();
            thread::spawn(move || connection(&s, stream));
        }
    });
    Ok(Server { addr, shared })
}

/// A worker held by a connection; dropping it frees it.
struct Slot<'a>(Option<&'a AtomicUsize>);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if let Some(b) = self.0.take() {
            b.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

struct Request {
    method: String,
    path: String,
    query: String,
    head: String,
    content_length: usize,
    /// Body bytes that came with the header.
    have: Vec<u8>,
}

fn read_head(stream: &mut TcpStream, limit: Duration) -> io::Result<Option<Request>> {
    stream.set_read_timeout(Some(limit))?;
    let start = Instant::now();
    let mut buf = vec![0u8; HEADER_MAX];
    let mut reader = HeadReader::default();
    let mut have = 0;
    let end = loop {
        let n = stream.read(&mut buf[have..])?;
        if n == 0 {
            return Ok(None);
        }
        match reader.step(&mut buf, have + n) {
            Step::More { have: h } => have = h,
            Step::Done { end, have: h } => {
                have = h;
                break end;
            }
            Step::TooLarge => {
                write_reply(
                    stream,
                    &Reply::text(
                        "431 Request Header Fields Too Large",
                        "text/plain",
                        "header too large\n",
                    ),
                )?;
                return Ok(None);
            }
        }
        if start.elapsed() > limit {
            return Ok(None);
        }
    };
    let Ok(head) = core::str::from_utf8(&buf[..end]) else {
        return Ok(None);
    };
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let method = first.next().unwrap_or("").to_string();
    let target = first.next().unwrap_or("");
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let mut content_length = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            match v.trim().parse() {
                Ok(n) => content_length = n,
                Err(_) => return Ok(None),
            }
        }
    }
    Ok(Some(Request {
        method,
        path: path.to_string(),
        query: q.to_string(),
        head: head.to_string(),
        content_length,
        have: buf[end..have].to_vec(),
    }))
}

fn read_body(stream: &mut TcpStream, req: &Request) -> io::Result<Vec<u8>> {
    let len = req.content_length;
    let mut body = req.have[..req.have.len().min(len)].to_vec();
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    while body.len() < len {
        let mut chunk = vec![0u8; (len - body.len()).min(4096)];
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "body cut short",
            ));
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Ok(body)
}

fn write_reply(stream: &mut TcpStream, r: &Reply) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}\
         Access-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nConnection: {}\r\n\r\n",
        r.status,
        r.ctype,
        r.body.len(),
        r.extra,
        if r.keep {
            "keep-alive\r\nKeep-Alive: timeout=1"
        } else {
            "close"
        }
    );
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    stream.write_all(head.as_bytes())?;
    stream.write_all(&r.body)?;
    stream.flush()
}

/// The peer has closed the connection.
fn closed(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let mut b = [0u8; 1];
    let gone = match stream.peek(&mut b) {
        Ok(0) => true,
        Ok(_) => false,
        Err(e) => e.kind() != io::ErrorKind::WouldBlock,
    };
    let _ = stream.set_nonblocking(false);
    gone
}

fn connection(shared: &Shared, mut stream: TcpStream) {
    let n = shared.busy.fetch_add(1, Ordering::AcqRel);
    let mut slot = Slot(Some(&shared.busy));
    let full = shared.workers > 0 && n >= shared.workers;
    if full {
        // The connection does not hold a worker it did not get.
        drop(slot);
        slot = Slot(None);
    }
    let mut limit = HEADER_TIMEOUT;
    // The answer to an upload keeps the connection for the next request
    // (WEB-16, WEB-170).
    while let Ok(Some(req)) = read_head(&mut stream, limit) {
        if !request(shared, &mut stream, req, full) {
            break;
        }
        limit = KEEP_IDLE;
    }
    drop(slot);
}

/// Serves one request of a connection; `true` when the connection stays
/// open for the next one.
fn request(shared: &Shared, stream: &mut TcpStream, req: Request, full: bool) -> bool {
    if req.path == "/sim" || req.path.starts_with("/sim/") {
        let reply = control(shared, stream, &req);
        let _ = write_reply(stream, &reply);
        return false;
    }
    if full {
        return false;
    }
    let (down, slow, drop_it, password) = {
        let mut s = shared.lock();
        let r = s.random() % 100;
        let password = (s.opts.link == Link::Wifi).then(|| s.web_password());
        (
            s.link_down() || req.path.starts_with("/api/") && s.api_down(),
            s.ctl.slow_ms,
            r < u64::from(s.ctl.drop_percent),
            password,
        )
    };
    if down || drop_it {
        return false;
    }
    if let Some(pw) = password {
        // Over WiFi the server listens only with a web password, and
        // every request needs it (WEB-32).
        if pw.is_empty() {
            return false;
        }
        if !spork_web::auth::authorized(&req.head, &pw) {
            let mut r = Reply::text("401 Unauthorized", "text/plain", Vec::new());
            r.extra = spork_web::auth::CHALLENGE.into();
            let _ = write_reply(stream, &r);
            return false;
        }
    }
    if slow > 0 {
        thread::sleep(Duration::from_millis(slow));
    }
    let reply = route(shared, stream, &req);
    shared.lock().http_requests += 1;
    if let Some(r) = reply
        && !shared.lock().link_down()
    {
        return write_reply(stream, &r).is_ok() && r.keep;
    }
    false
}

/// `POST /api/files/upload?path=…&offset=…&size=…[&replace=1]` as the
/// firmware streams it (WEB-170): the body goes to the board in pieces
/// that fit the mailbox behind the query, and the answer follows the
/// last piece; a refused piece ends the request after the rest of the
/// body has been read. The answer keeps the connection (WEB-16).
fn upload(shared: &Shared, stream: &mut TcpStream, req: &Request) -> Option<Reply> {
    let q = req.query.as_str();
    if q.len() > spork_web::upload::QUERY_MAX {
        return Some(Reply::error(
            "414 URI Too Long",
            "the query is limited to 512 bytes",
        ));
    }
    let Some(offset) = num::<u64>(q, "offset") else {
        return Some(Reply::error(
            "400 Bad Request",
            "path=, offset= and size= describe the piece",
        ));
    };
    let mailbox = shared.lock().mailbox();
    let total = req.content_length;
    let mut have = &req.have[..req.have.len().min(total)];
    let mut pieces = spork_web::upload::Pieces::new(offset, total as u64, mailbox);
    let started = Instant::now();
    let mut stats = crate::sim::UploadStats {
        bytes: total as u64,
        ..Default::default()
    };
    stream.set_read_timeout(Some(IO_TIMEOUT)).ok()?;
    while let Some(p) = pieces.next() {
        let mut piece = vec![0u8; p.len];
        let got = have.len().min(p.len);
        piece[..got].copy_from_slice(&have[..got]);
        have = &have[got..];
        stream.read_exact(&mut piece[got..]).ok()?;
        let t = Instant::now();
        let (done, taken) = shared.job(|s| s.upload(q, p.at, &piece));
        let us = t.elapsed().as_micros() as u32;
        stats.pieces += 1;
        stats.write_us_sum += u64::from(us);
        stats.write_us_max = stats.write_us_max.max(us);
        stats.ms = started.elapsed().as_millis() as u64;
        shared.lock().upload_stats = stats;
        if p.last || !done.error.is_empty() || !taken {
            let rest = pieces.left() as usize - have.len();
            io::copy(&mut (&mut *stream).take(rest as u64), &mut io::sink()).ok()?;
            let mut r = done.answer("409 Conflict");
            r.keep = true;
            return Some(r);
        }
    }
    None
}

fn num<T: core::str::FromStr>(q: &str, key: &str) -> Option<T> {
    query(q, key).and_then(|v| v.parse().ok())
}

/// The request body of a route that reads one into the mailbox; an
/// answer when it is too large or cut short.
fn body(shared: &Shared, stream: &mut TcpStream, req: &Request) -> Result<Vec<u8>, Option<Reply>> {
    let max = shared.lock().mailbox();
    // The file routes carry their query in the mailbox ahead of the body,
    // as on the board.
    let query = if req.path.starts_with("/api/files/") {
        req.query.len()
    } else {
        0
    };
    if req.content_length > max - query {
        return Err(Some(Reply::error(
            "413 Content Too Large",
            &format!("the body is limited to {} KiB", max / 1024),
        )));
    }
    read_body(stream, req).map_err(|_| None)
}

/// Answers a request of the API; `None` closes without an answer.
fn route(shared: &Shared, stream: &mut TcpStream, req: &Request) -> Option<Reply> {
    let q = req.query.as_str();
    macro_rules! body {
        () => {
            match body(shared, stream, req) {
                Ok(b) => b,
                Err(r) => return r,
            }
        };
    }
    let r = match (req.method.as_str(), req.path.as_str()) {
        // The page in the form the firmware stores (WEB-10).
        ("GET", "/" | "/index.html") => match std::fs::read_to_string(&shared.page) {
            Ok(source) => {
                let mut page = String::new();
                let _ = spork_web::page::compact(&source, &mut page);
                Reply::text("200 OK", "text/html; charset=utf-8", page)
            }
            Err(e) => Reply::text(
                "500 Internal Server Error",
                "text/plain",
                format!("reading {}: {e}\n", shared.page.display()),
            ),
        },
        ("GET", "/api/status") => Reply::ok(shared.lock().status_json()),
        ("GET", "/api/initiator") => Reply::ok(match shared.lock().initiator.as_mut() {
            Some(i) => i.json(),
            None => "{\"active\":false}".to_string(),
        }),
        ("POST", "/api/initiator/image" | "/api/initiator/unit" | "/api/initiator/stop") => {
            let mut s = shared.lock();
            let Some(i) = s.initiator.as_mut() else {
                return Some(Reply::error(
                    "409 Conflict",
                    "the board is not in initiator mode",
                ));
            };
            let r = if req.path.ends_with("stop") {
                if i.stop(num::<u8>(q, "delete") == Some(1)) {
                    Ok(())
                } else {
                    Err("no copy runs")
                }
            } else if req.path.ends_with("unit") {
                i.unit(
                    num::<u8>(q, "id").unwrap_or(255),
                    num::<u8>(q, "start") == Some(1),
                )
            } else {
                let mut out = [0u8; 256];
                let name = spork_web::query::text(q.as_bytes(), b"name", &mut out)
                    .and_then(|n| std::str::from_utf8(n).ok())
                    .unwrap_or("")
                    .to_string();
                i.image(num::<u8>(q, "id").unwrap_or(255), &name)
            };
            match r {
                Ok(()) => Reply::ok("{\"ok\":true}".to_string()),
                Err(e) if req.path.ends_with("stop") => Reply::ok(format!("{{\"error\":\"{e}\"}}")),
                Err(e) => Reply::error("409 Conflict", e),
            }
        }
        ("GET", "/api/events") => return events(shared, stream, Known::parse(q)),
        ("POST", "/api/restart") => {
            shared.job(|s| s.restart(false));
            Reply::ok("{\"restarting\":true}")
        }
        ("GET", "/api/wifi/scan") => {
            let (ready, usb, boot) = {
                let s = shared.lock();
                (
                    s.wifi.ready,
                    s.region.now == crate::sim::Use::Usb,
                    s.wifi.boot_scan.clone(),
                )
            };
            // The start-up scan's result on the RP2040's USB link
            // (WEB-155a).
            if let Some(list) = boot {
                return Some(Reply::ok(list));
            }
            if !ready {
                return Some(Reply::error(
                    "409 Conflict",
                    if usb {
                        "WiFi starts after a restart: the USB network link holds its RAM; enter the network by name"
                    } else {
                        "WiFi is not available"
                    },
                ));
            }
            thread::sleep(SCAN_TIME);
            Reply::ok(shared.lock().scanned())
        }
        ("GET", "/api/ping") => {
            Reply::ok(format!("{{\"boot\":\"{:08x}\"}}", shared.lock().boot_id))
        }
        // PLT-191a: the browser's time sets the simulated clock.
        ("POST", "/api/time") => match num::<i64>(q, "ms").filter(|&ms| ms > 0) {
            Some(ms) => Reply::ok(format!("{{\"taken\":{}}}", shared.lock().browser_time(ms))),
            None => Reply::ok(
                "{\"error\":\"ms= gives the time in milliseconds since 1970\"}".to_string(),
            ),
        },
        ("GET", "/api/config/schema") => {
            let mut s = String::new();
            let _ = spork_config::schema::write_json(&mut s);
            Reply::ok(s)
        }
        ("GET", "/api/board") => shared
            .job(|s| s.board_get())
            .answer("503 Service Unavailable"),
        ("POST", "/api/board/check") => {
            let b = body!();
            shared.job(|s| s.board_check(&b)).answer("400 Bad Request")
        }
        ("PUT" | "POST", "/api/board") => {
            let rev = num(q, "rev").unwrap_or(0);
            let join = query(q, "join") == Some("1");
            let b = body!();
            shared
                .job(|s| s.board_save(&b, rev, join))
                .answer("409 Conflict")
        }
        ("OPTIONS", _) => {
            let mut r = Reply::text("204 No Content", "text/plain", Vec::new());
            r.extra = "Access-Control-Allow-Methods: GET, PUT, POST, DELETE\r\n\
                       Access-Control-Allow-Headers: Content-Type\r\n\
                       Access-Control-Allow-Private-Network: true\r\n"
                .into();
            r
        }
        ("GET", "/api/log") => {
            let from = num(q, "from").unwrap_or(0);
            let s = shared.lock();
            let (start, text) = s.log_read(from, s.mailbox());
            text_reply(
                &format!("\"start\":{},\"end\":{},", start, start + text.len() as u64),
                &text,
            )
        }
        ("GET", "/api/logfile") => {
            let offset = num(q, "offset");
            match shared.job(|s| s.logfile(offset)) {
                Ok((off, size, text)) => {
                    text_reply(&format!("\"offset\":{off},\"size\":{size},"), &text)
                }
                Err(d) => Reply::error("404 Not Found", &d.error),
            }
        }
        ("GET", "/api/config") => {
            let file = match query(q, "file") {
                Some("spork.toml") => ConfigFile::Toml,
                Some("bluescsi.ini") => ConfigFile::Ini,
                Some("converted") => ConfigFile::Converted,
                _ => ConfigFile::Active,
            };
            match shared.job(|s| s.config_get(file)) {
                Ok((prefix, text)) => text_reply(&prefix, &text),
                Err(d) => Reply::error("503 Service Unavailable", &d.error),
            }
        }
        ("PUT" | "POST", "/api/config") => {
            let rev = num(q, "rev").unwrap_or(0);
            let apply = query(q, "apply") == Some("1");
            let at = num(q, "at").unwrap_or(0);
            let b = body!();
            let mb = shared.lock().mailbox();
            let done = shared.job(|s| s.card_save(&b, rev, apply, at));
            piece_reply(done, at, mb, "409 Conflict")
        }
        ("POST", "/api/config/check") => {
            let at = num(q, "at").unwrap_or(0);
            let b = body!();
            let mb = shared.lock().mailbox();
            let done = shared.job(|s| s.card_check(&b));
            piece_reply(done, at, mb, "400 Bad Request")
        }
        ("POST", "/api/images") => {
            let from = num(q, "from").unwrap_or(0);
            let b = body!();
            shared
                .job(|s| s.images(&b, from))
                .answer("503 Service Unavailable")
        }
        ("POST", "/api/board/import") => {
            let apply = query(q, "apply") == Some("1");
            let b = body!();
            shared
                .job(|s| s.board_import(&b, apply))
                .answer("400 Bad Request")
        }
        ("POST", "/api/board/reset") => {
            shared.job(|s| s.board_reset());
            Reply::ok("{\"restarting\":true}")
        }
        ("POST", "/api/board/wifi-from-card") => {
            shared.job(|s| s.wifi_from_card()).answer("409 Conflict")
        }
        ("GET", "/api/images/state") => shared
            .job(|s| s.images_state())
            .answer("503 Service Unavailable"),
        ("POST", "/api/images/create") => {
            let b = body!();
            shared.job(|s| s.create_image(&b)).answer("409 Conflict")
        }
        ("POST", "/api/images/cancel") => shared.job(|s| s.cancel_image()).answer("409 Conflict"),
        ("POST", "/api/config/convert") => shared.job(|s| s.card_convert()).answer("409 Conflict"),
        ("GET", "/api/convert/plan") => shared.job(|s| s.convert_plan(q)).answer("409 Conflict"),
        ("POST", "/api/convert/plan") => shared.job(|s| s.convert_ask(q)).answer("409 Conflict"),
        ("POST", "/api/convert/run") => shared.job(|s| s.convert_run(q)).answer("409 Conflict"),
        ("POST", "/api/convert/retry") => shared.job(|s| s.convert_retry()).answer("409 Conflict"),
        ("GET", "/api/files") => shared.job(|s| s.files_list(q)).answer("404 Not Found"),
        ("GET", "/api/files/download") => shared.job(|s| s.download(q, &req.head)),
        ("GET", "/api/files/upload") => shared.job(|s| s.upload_state(q)).answer("409 Conflict"),
        ("POST", "/api/files/upload") => return upload(shared, stream, req),
        // The firmware image is an upload of spork-update.bin (WEB-172f).
        ("POST", "/api/firmware/upload") => {
            let fw = Request {
                query: format!("path=/spork-update.bin&replace=1&{}", req.query),
                method: req.method.clone(),
                path: req.path.clone(),
                head: req.head.clone(),
                content_length: req.content_length,
                have: req.have.clone(),
            };
            return upload(shared, stream, &fw);
        }
        ("GET", "/api/firmware/check") => shared.job(|s| s.fw_check()).answer("409 Conflict"),
        ("POST", "/api/firmware/install") => shared.job(|s| s.fw_install()).answer("409 Conflict"),
        ("POST", "/api/firmware/cancel") => shared.job(|s| s.fw_cancel()).answer("409 Conflict"),
        ("POST", "/api/files/cancel") => shared.job(|s| s.upload_cancel(q)).answer("409 Conflict"),
        ("POST", "/api/files/rename") => shared.job(|s| s.file_rename(q)).answer("409 Conflict"),
        ("POST", "/api/files/delete") => shared.job(|s| s.file_delete(q)).answer("409 Conflict"),
        ("POST", "/api/files/mkdir") => shared.job(|s| s.file_mkdir(q)).answer("409 Conflict"),
        ("POST", "/api/rom") => shared.job(|s| s.rom(q)).answer("409 Conflict"),
        ("DELETE", "/api/config") => {
            let d = shared.job(|s| s.card_delete());
            if d.error.is_empty() {
                Reply::ok("{\"removed\":true}")
            } else {
                Reply::error("500 Internal Server Error", &d.error)
            }
        }
        ("POST", "/api/reload") => {
            let n = shared.job(|s| {
                s.log("Web interface: reloading the configuration");
                s.reload();
                s.targets.len()
            });
            Reply::ok(format!("{{\"reloaded\":true,\"targets\":{n}}}"))
        }
        ("GET", _) => Reply::text("404 Not Found", "text/plain", "not found\n"),
        _ => Reply::text(
            "405 Method Not Allowed",
            "text/plain",
            "method not allowed\n",
        ),
    };
    Some(r)
}

/// `{<prefix>"text":"<text escaped>"}`, the text's invalid UTF-8 as `?`.
/// Answers as `answer_piece` of `firmware/src/web/http.rs` (WEB-56): an
/// answer that fits the mailbox `mb` whole as it is, a piece of a longer
/// one as `{"part":[next,total],"text":"…"}`, its bytes from `at` on.
fn piece_reply(done: crate::sim::Done, at: usize, mb: usize, status: &'static str) -> Reply {
    let plain_error = !done.error.is_empty() && done.error != crate::sim::FORMATTED;
    let reply = done.answer(status);
    if plain_error || at == 0 && reply.body.len() <= mb {
        return reply;
    }
    let mut buf = vec![0u8; mb];
    let mut w = spork_web::json::Window::new(&mut buf, at);
    let _ = std::fmt::Write::write_str(&mut w, &String::from_utf8_lossy(&reply.body));
    let (len, total) = (w.len, w.total);
    text_reply(&format!("\"part\":[{},{total}],", at + len), &buf[..len])
}

fn text_reply(prefix: &str, text: &[u8]) -> Reply {
    let mut s = String::from("{");
    s.push_str(prefix);
    s.push_str("\"text\":\"");
    crate::json::escape_text(&mut s, text);
    s.push_str("\"}");
    Reply::ok(s)
}

/// `GET /api/events`: waits up to 20 s for a change (WEB-71); at most
/// half the workers wait (WEB-73).
fn events(shared: &Shared, stream: &TcpStream, known: Known) -> Option<Reply> {
    let changed = || {
        let s = shared.lock();
        known.changed(s.gen_value, s.log_end())
    };
    let mut busy = false;
    if !changed() {
        match shared.waiters.enter() {
            None => busy = true,
            Some(_place) => {
                let end = Instant::now() + Duration::from_millis(events::WAIT_MS);
                while Instant::now() < end && !changed() {
                    if closed(stream) || shared.lock().link_down() {
                        return None;
                    }
                    thread::sleep(Duration::from_millis(events::CHECK_MS));
                }
            }
        }
    }
    let s = shared.lock();
    let mut b = String::new();
    events::answer(&mut b, s.gen_value, s.log_end(), s.boot_id, busy);
    Some(Reply::ok(b))
}

/// The control routes (`docs/testing/web-simulator.md`).
fn control(shared: &Shared, stream: &mut TcpStream, req: &Request) -> Reply {
    let q = req.query.as_str();
    if req.method == "GET" && req.path == "/sim" {
        return Reply::text("200 OK", "text/html; charset=utf-8", PANEL);
    }
    if req.method == "GET" && req.path == "/sim/state" {
        return Reply::ok(shared.lock().sim_json());
    }
    if req.method == "GET" && req.path == "/sim/firmware-image" {
        let v = query_text(q, "version").unwrap_or_else(|| "0.0.1".into());
        // A length that is no multiple of 256, as a real build has,
        // leaves padding in the last block of a UF2 made from the image.
        let len = query(q, "len")
            .and_then(|l| l.parse().ok())
            .unwrap_or(16384usize)
            .clamp(4096, 65536);
        let img = shared.lock().test_image(&v, len);
        return Reply::text("200 OK", "application/octet-stream", img);
    }
    if req.method != "POST" {
        return Reply::text(
            "405 Method Not Allowed",
            "text/plain",
            "method not allowed\n",
        );
    }
    let body = read_body(stream, req).unwrap_or_default();
    let mut s = shared.lock();
    let flag = |k: &str| query(q, k).map(|v| v == "1" || v == "true" || v == "on");
    let result: Result<(), String> = match req.path.as_str() {
        "/sim/scenario" => {
            let name = query_text(q, "name").unwrap_or_default();
            match card::scenario(&name) {
                Some(c) => {
                    s.scenario = name;
                    s.pulled = None;
                    s.insert_card(c);
                    Ok(())
                }
                None => Err(format!("no scenario {name}")),
            }
        }
        "/sim/card" => {
            if flag("present") == Some(false) {
                s.pull_card();
            } else if s.card.is_none() {
                let c = s
                    .pulled
                    .take()
                    .or_else(|| card::scenario(&s.scenario.clone()).flatten());
                s.insert_card(c);
            }
            Ok(())
        }
        "/sim/ramdisk" => match query_text(q, "id").as_deref() {
            None | Some("off") => s.console_set(spork_config::board::Key::RamdiskId, None),
            Some(id) => {
                let r = s.console_set(spork_config::board::Key::RamdiskId, Some(id));
                match (r, query_text(q, "size")) {
                    (Ok(()), Some(size)) => s.console_set(
                        spork_config::board::Key::RamdiskSize,
                        Some(&format!("\"{size}\"")),
                    ),
                    (r, _) => r,
                }
            }
        },
        "/sim/passthrough" => s.console_set(
            spork_config::board::Key::PassthroughEnabled,
            Some(if flag("on") == Some(true) {
                "true"
            } else {
                "false"
            }),
        ),
        "/sim/board" => {
            // The board configuration text as stored, taken after a
            // restart.
            match query_text(q, "key") {
                Some(name) => match spork_config::board::Key::named(name.as_bytes()) {
                    Some(k) => {
                        let v = query_text(q, "value");
                        s.console_set(k, v.as_deref())
                    }
                    None => Err(format!("no board key {name}")),
                },
                None => Err("key=table.key and value=TOML value, or no value to remove it".into()),
            }
        }
        "/sim/wifi" => {
            let what = query_text(q, "do").unwrap_or_default();
            s.wifi_control(&what, num(q, "why"))
        }
        "/sim/wifi/networks" => {
            s.wifi.networks = query_text(q, "set").unwrap_or_else(|| "default".into());
            Ok(())
        }
        "/sim/activity" => {
            s.ctl.activity = flag("on").unwrap_or(true);
            Ok(())
        }
        "/sim/chatter" => {
            s.ctl.chatter = flag("on").unwrap_or(true);
            Ok(())
        }
        "/sim/log" => {
            let n: u32 = num(q, "n").unwrap_or(1);
            let text = String::from_utf8_lossy(&body).into_owned();
            for i in 0..n {
                if text.is_empty() {
                    s.log(&format!("Simulated log line {}", i + 1));
                } else {
                    s.log(&text);
                }
            }
            Ok(())
        }
        "/sim/link" => {
            if let Some(u) = flag("unplugged") {
                s.ctl.unplugged = u;
            }
            if let Some(v) = num(q, "slow") {
                s.ctl.slow_ms = v;
            }
            if let Some(v) = num(q, "drop") {
                s.ctl.drop_percent = v;
            }
            if let Some(v) = num(q, "busy") {
                s.ctl.busy_ms = v;
            }
            if let Some(v) = num(q, "outage") {
                s.ctl.api_down_until = Some(Instant::now() + Duration::from_millis(v));
            }
            Ok(())
        }
        "/sim/restart" => {
            s.restart(false);
            Ok(())
        }
        "/sim/bus-reset" => {
            s.bus_reset();
            Ok(())
        }
        "/sim/switch" => {
            s.opts.switch = flag("closed").or(s.opts.switch.map(|c| !c));
            Ok(())
        }
        "/sim/eject" => s.eject(num(q, "id").unwrap_or(0)),
        _ => Err(format!("no control {}", req.path)),
    };
    match result {
        Ok(()) => {
            s.publish();
            Reply::ok(s.sim_json())
        }
        Err(e) => Reply::json(
            "400 Bad Request",
            format!("{{\"error\":{}}}", crate::json::string(e.as_bytes())),
        ),
    }
}
