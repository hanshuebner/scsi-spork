//! HTTP/1.1 server on port 80: the application and its JSON API (WEB-10,
//! WEB-11).
//!
//! Routes:
//! - `GET /` the application (`index.html`, gzipped);
//! - `GET /api/status` firmware, chip, network, card, targets;
//! - `GET /api/events?gen=N&log=P` waits up to 20 s for a change of the
//!   state generation or the log end (WEB-71);
//! - `GET /api/log?from=N` the RAM log from position N;
//! - `GET /api/logfile[?offset=N]` `log.txt` from N, or its last 16 KiB;
//! - `GET /api/config[?file=spork.toml|bluescsi.ini]` a configuration file,
//!   the active one by default;
//! - `PUT /api/config?rev=N[&apply=1]` saves the body as `spork.toml`
//!   when it has no errors and the file on the card has revision N
//!   (WEB-116, WEB-128, WEB-130), and applies it;
//! - `POST /api/config/check` applies operations to a working copy of
//!   `spork.toml` and checks it (WEB-115, WEB-126);
//! - `PUT /api/config` and `POST /api/config/check` take `at=N` for the
//!   piece of a long answer from byte N on (WEB-56);
//! - `POST /api/images?from=N` lists the image candidates of the
//!   directories in the body, one per line, 128 at a time (WEB-160);
//! - `POST /api/board/import[?apply=1]` imports an uploaded
//!   `spork-board.toml` with its report (WEB-152, BCF-64, BCF-65);
//!   `POST /api/board/reset` returns to factory defaults and restarts
//!   (BCF-70); `POST /api/board/wifi-from-card` stores the card's WiFi
//!   settings on the board (WEB-151);
//! - `GET /api/images/state` the card's free space and the blank image
//!   being written (WEB-161, WEB-163);
//! - `POST /api/images/create` creates a blank image (`path\nsize`),
//!   `POST /api/images/cancel` stops it (WEB-163);
//! - `POST /api/config/convert` converts `bluescsi.ini` (SCF-4, WEB-140);
//! - `DELETE /api/config` removes `spork.toml`;
//! - `POST /api/reload` applies the configuration on the card;
//! - `GET /api/board` the board configuration's working copy with its
//!   messages and model, values with their sources (BCF-34, WEB-151);
//! - `POST /api/board/check` applies operations to a working copy and
//!   checks it (WEB-115, WEB-126);
//! - `PUT /api/board?rev=N` saves a working copy (WEB-116, WEB-130);
//! - `GET /api/config/schema` the configuration schema (WEB-100);
//! - `GET /api/wifi/scan` scans for WiFi networks (WEB-155), or answers
//!   with the start-up scan's result on the RP2040's USB link (WEB-155a);
//! - `GET /api/ping` the boot identifier, answered by core 1 (WEB-62);
//! - `POST /api/restart` restarts the device once the bus is free
//!   (WEB-134).
//!
//! API responses allow every origin, so a page loaded under a name can
//! reach the device by its address when the name stops resolving.
//!
//! One request per connection (`Connection: close`), except that the
//! answer to an upload keeps its connection for the next request for 1 s
//! (WEB-16, WEB-170). Each worker holds one listening socket. A
//! connection that sends no complete header within 3 s or makes no
//! progress for 10 s is closed (WEB-16), so the connections a browser
//! opens ahead of time and leaves idle free their worker. The worker
//! closes a connection with its FIN and waits for the browser's, so it
//! ends without a reset.

use core::fmt::Write as _;
use core::sync::atomic::Ordering;

use embassy_net::Stack;
use embassy_net::tcp::State;
use embassy_net::tcp::TcpSocket;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use heapless::String;
use spork_web::events::{self, Known, Waiters};
use spork_web::head::{HeadReader, Step};
use spork_web::upload::{self, Pieces};
#[cfg(feature = "rp2350")]
use static_cell::ConstStaticCell;

use super::net::{DHCP_LEASED, HTTP_REQUESTS, MDNS_ANSWERS, core1_stack_unused};
use super::{
    BOOT_ID, ConfigFile, CsCell, DONE, Done, GENERATION, Identity, JOBS, Job, MAILBOX_BYTES,
    MAILBOX_LOCK, SNAPSHOT, mailbox, mailbox_part,
};
use crate::textlog;
use crate::usb::{USB_CONFIGURED, now_ms};
use crate::{say, say_debug};

/// Listening sockets of the USB link; each holds one connection: four on
/// the RP2350, two on the RP2040 (WEB-16).
#[cfg(feature = "rp2350")]
pub const WORKERS: usize = 4;
#[cfg(feature = "rp2040")]
pub const WORKERS: usize = 2;
/// Receive window of a USB-link worker.
pub const RX_BUF: usize = 1024;
/// Receive window of a WiFi worker: the TCP window bounds an upload at
/// window / round-trip time (WEB-170, OQ-WEB-21).
pub const WIFI_RX_BUF: usize = 9 * 1024;
/// Send buffer of a USB-link worker.
pub const TX_BUF: usize = 1024;
/// Send buffer of a WiFi worker: what is sent and not yet acknowledged.
/// With 1 KiB, less than one segment, every segment waited for the
/// receiver's delayed acknowledgement: 22 KiB/s for a download on the
/// Pico W. Two full segments in flight get an acknowledgement at once.
/// Each worker has 12 KiB: 9 KiB receive, 3 KiB send measured 125 to
/// 139 KB/s up, 36 to 39 KB/s down (11 + 1: 150 up, 22 down; 8 + 4:
/// 115 to 123 up, 44 to 48 down; OQ-WEB-21).
pub const WIFI_TX_BUF: usize = 3 * 1024;
const HEADER_MAX: usize = 1024;
/// Longest wait for the request header; browsers open connections ahead
/// of time and may leave them idle, and each one holds a worker.
const HEADER_TIMEOUT: Duration = Duration::from_secs(3);
/// Longest wait for one read or write during a transfer.
const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest wait for the peer to acknowledge the close and close its side.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a connection kept after an upload's answer waits for the
/// next request (WEB-16, WEB-170).
const KEEP_IDLE: Duration = Duration::from_secs(1);
/// The end of a kept connection that sends no further request; not a
/// failure.
const IDLE_END: &str = "idle";

/// The application, gzipped by `build.rs`, in the flash (`.flash_rodata`,
/// `memory/rp2350.x`).
#[unsafe(link_section = ".flash_rodata.web_index")]
static INDEX: [u8; include_bytes!(concat!(env!("OUT_DIR"), "/index.html.gz")).len()] =
    *include_bytes!(concat!(env!("OUT_DIR"), "/index.html.gz"));

/// The event requests that wait (WEB-73).
static WAITERS: Waiters = Waiters::new(events::wait_limit(WORKERS));
/// The event requests that wait on the WiFi link, half of its two
/// workers (WEB-73).
static WIFI_WAITERS: Waiters = Waiters::new(events::wait_limit(crate::wifi::HTTP_WORKERS));

/// Per-worker buffers: socket windows and the request header. All zero
/// bytes is a valid value, so they can be made in place.
pub struct Buffers<const RX: usize = RX_BUF, const TX: usize = TX_BUF> {
    rx: [u8; RX],
    tx: [u8; TX],
    header: [u8; HEADER_MAX],
}

impl<const RX: usize, const TX: usize> Buffers<RX, TX> {
    pub const fn new() -> Self {
        Self {
            rx: [0; RX],
            tx: [0; TX],
            header: [0; HEADER_MAX],
        }
    }
}

/// The USB link's workers (RP2350).
#[cfg(feature = "rp2350")]
static BUFFERS: ConstStaticCell<[Buffers; WORKERS]> =
    ConstStaticCell::new([const { Buffers::new() }; WORKERS]);

/// The buffers of all workers; call once.
#[cfg(feature = "rp2350")]
pub fn take_buffers() -> &'static mut [Buffers; WORKERS] {
    BUFFERS.take()
}

type Result<T> = core::result::Result<T, &'static str>;

struct Request<'a> {
    method: &'a str,
    path: &'a str,
    query: &'a str,
    content_length: usize,
}

fn parse(head: &str) -> Option<Request<'_>> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?;
    let target = first.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut content_length = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = v.trim().parse().ok()?;
        }
    }
    Some(Request {
        method,
        path,
        query,
        content_length,
    })
}

fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| {
        kv.split_once('=')
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
    })
}

async fn read(sock: &mut TcpSocket<'_>, buf: &mut [u8], limit: Duration) -> Result<usize> {
    match with_timeout(limit, sock.read(buf)).await {
        Ok(Ok(n)) => Ok(n),
        Ok(Err(_)) => Err("read error"),
        Err(_) => Err("read timeout"),
    }
}

/// Lets the requests that wait for the mailbox run once its lock is
/// dropped. The executor may run this task first after a yield, so it
/// yields twice.
async fn let_others() {
    embassy_futures::yield_now().await;
    embassy_futures::yield_now().await;
}

async fn write_all(sock: &mut TcpSocket<'_>, mut data: &[u8]) -> Result<()> {
    while !data.is_empty() {
        let n = match with_timeout(IO_TIMEOUT, sock.write(data)).await {
            Ok(Ok(n)) => n,
            Ok(Err(_)) => return Err("write error"),
            Err(_) => return Err("write timeout"),
        };
        if n == 0 {
            return Err("write closed");
        }
        data = &data[n..];
    }
    Ok(())
}

async fn head(sock: &mut TcpSocket<'_>, status: &str, ctype: &str, len: usize) -> Result<()> {
    head_with(sock, status, ctype, "", len).await
}

/// The response header; `extra` holds further header lines, each ending
/// in CRLF.
async fn head_with(
    sock: &mut TcpSocket<'_>,
    status: &str,
    ctype: &str,
    extra: &str,
    len: usize,
) -> Result<()> {
    head_conn(sock, status, ctype, extra, len, false).await
}

/// The response header; with `keep` the connection stays open for the
/// next request (WEB-16).
async fn head_conn(
    sock: &mut TcpSocket<'_>,
    status: &str,
    ctype: &str,
    extra: &str,
    len: usize,
    keep: bool,
) -> Result<()> {
    let mut h = String::<380>::new();
    // WEB-132: an answer the board restarts after says so; the page then
    // waits for the board to come back.
    let restarting = if super::service::restarting_now() {
        "X-Spork-Restarting: 1\r\nAccess-Control-Expose-Headers: X-Spork-Restarting\r\n"
    } else {
        ""
    };
    let _ = write!(
        h,
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {len}\r\n{extra}{restarting}\
         Access-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nConnection: {}\r\n\r\n",
        if keep {
            "keep-alive\r\nKeep-Alive: timeout=1"
        } else {
            "close"
        }
    );
    write_all(sock, h.as_bytes()).await
}

async fn respond(sock: &mut TcpSocket<'_>, status: &str, ctype: &str, body: &[u8]) -> Result<()> {
    respond_conn(sock, status, ctype, body, false).await
}

async fn respond_conn(
    sock: &mut TcpSocket<'_>,
    status: &str,
    ctype: &str,
    body: &[u8],
    keep: bool,
) -> Result<()> {
    head_conn(sock, status, ctype, "", body.len(), keep).await?;
    write_all(sock, body).await
}

async fn json_error(sock: &mut TcpSocket<'_>, status: &str, msg: &str) -> Result<()> {
    let mut b = String::<160>::new();
    let _ = write!(b, "{{\"error\":\"{msg}\"}}");
    respond(sock, status, "application/json", b.as_bytes()).await
}

/// Writes the JSON escape of `input` into `out` until either runs out;
/// the bytes consumed and produced. Invalid UTF-8 becomes `?`.
fn escape_into(input: &[u8], out: &mut [u8]) -> (usize, usize) {
    let (mut i, mut o) = (0, 0);
    while i < input.len() && out.len() - o >= 6 {
        let b = input[i];
        let simple: Option<&[u8]> = match b {
            b'"' => Some(b"\\\""),
            b'\\' => Some(b"\\\\"),
            b'\n' => Some(b"\\n"),
            b'\r' => Some(b"\\r"),
            b'\t' => Some(b"\\t"),
            _ => None,
        };
        if let Some(s) = simple {
            out[o..o + s.len()].copy_from_slice(s);
            o += s.len();
            i += 1;
            continue;
        }
        match b {
            0x00..=0x1f | 0x7f => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                out[o..o + 6].copy_from_slice(&[
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[usize::from(b >> 4)],
                    HEX[usize::from(b & 15)],
                ]);
                o += 6;
                i += 1;
            }
            0x20..=0x7e => {
                out[o] = b;
                o += 1;
                i += 1;
            }
            _ => {
                let n = match b {
                    0xc2..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf4 => 4,
                    _ => 0,
                };
                if n > 0 && i + n <= input.len() && core::str::from_utf8(&input[i..i + n]).is_ok() {
                    out[o..o + n].copy_from_slice(&input[i..i + n]);
                    o += n;
                    i += n;
                } else {
                    out[o] = b'?';
                    o += 1;
                    i += 1;
                }
            }
        }
    }
    (i, o)
}

fn escaped_len(mut input: &[u8]) -> usize {
    let mut scratch = [0u8; 128];
    let mut n = 0;
    while !input.is_empty() {
        let (i, o) = escape_into(input, &mut scratch);
        input = &input[i..];
        n += o;
    }
    n
}

async fn write_escaped(sock: &mut TcpSocket<'_>, mut input: &[u8]) -> Result<()> {
    let mut chunk = [0u8; 256];
    while !input.is_empty() {
        let (i, o) = escape_into(input, &mut chunk);
        input = &input[i..];
        write_all(sock, &chunk[..o]).await?;
    }
    Ok(())
}

/// Sends `{<prefix>"text":"<text escaped>"}`.
async fn respond_text(sock: &mut TcpSocket<'_>, prefix: &str, text: &[u8]) -> Result<()> {
    let len = 1 + prefix.len() + 8 + escaped_len(text) + 2;
    head(sock, "200 OK", "application/json", len).await?;
    write_all(sock, b"{").await?;
    write_all(sock, prefix.as_bytes()).await?;
    write_all(sock, b"\"text\":\"").await?;
    write_escaped(sock, text).await?;
    write_all(sock, b"\"}").await
}

/// How long a request waits for core 0 to serve jobs again: longer than
/// the probe of an ID without a device.
const GATE_WAIT: Duration = Duration::from_secs(1);
const GATE_CHECK: Duration = Duration::from_millis(20);

const IMAGING: &str = "imaging runs; stop it first";
const PROBING: &str = "the board is examining a device on the SCSI bus; try again shortly";

/// Passes the gate to core 0 (INI-007), or says why core 0 takes no job:
/// at once during a copy or scan, after [`GATE_WAIT`] during a probe.
async fn enter_gate() -> core::result::Result<(), &'static str> {
    let start = Instant::now();
    while !super::enter_gate() {
        if crate::initiator::busy() {
            return Err(IMAGING);
        }
        if start.elapsed() >= GATE_WAIT {
            return Err(PROBING);
        }
        Timer::after(GATE_CHECK).await;
    }
    Ok(())
}

/// Runs `job` on core 0 and waits for its answer, or says why core 0
/// takes none. The caller holds the mailbox lock.
async fn run_job(job: Job) -> Done {
    if let Err(error) = enter_gate().await {
        return Done {
            error,
            ..Done::default()
        };
    }
    JOBS.send(job).await;
    let done = DONE.wait().await;
    super::leave_gate();
    done
}

/// The configuration schema (WEB-100), generated from `spork-config` and
/// gzipped by `build.rs`, in the flash.
#[unsafe(link_section = ".flash_rodata.web_schema")]
static SCHEMA: [u8; include_bytes!(concat!(env!("OUT_DIR"), "/schema.json.gz")).len()] =
    *include_bytes!(concat!(env!("OUT_DIR"), "/schema.json.gz"));

/// Longest wait for a scan: a join in progress finishes first.
const SCAN_TIMEOUT: Duration = Duration::from_secs(45);

/// The networks of the last scan (WEB-155): `{"networks":[{"ssid",
/// "rssi","ch","protected","security"}]}`.
fn networks_json(buf: &mut [u8]) -> usize {
    let mut w = SliceWriter { buf, len: 0 };
    let _ = w.write_str("{\"networks\":[");
    crate::wifi::with_networks(|list| {
        for (i, f) in list.iter().enumerate() {
            let _ = w.write_str(if i == 0 { "{\"ssid\":" } else { ",{\"ssid\":" });
            spork_web::json::string(&mut w, &f.ssid[..usize::from(f.len)]);
            let _ = write!(
                w,
                ",\"rssi\":{},\"ch\":{},\"protected\":{},\"security\":\"{}\"}}",
                f.rssi,
                f.channel,
                f.protected,
                f.security.name()
            );
        }
    });
    let _ = w.write_str("]}");
    w.len
}

/// Reads the request body into the mailbox; its length. The caller holds
/// the mailbox lock and no job is in flight.
async fn read_body(sock: &mut TcpSocket<'_>, req: &Request<'_>, have: &[u8]) -> Result<usize> {
    let len = req.content_length;
    if len > MAILBOX_BYTES {
        json_error(sock, "413 Content Too Large", super::body_limited()).await?;
        return Err("body too large");
    }
    // SAFETY: the caller holds the lock and no job is in flight.
    let mb = unsafe { mailbox() };
    let mut got = have.len().min(len);
    mb[..got].copy_from_slice(&have[..got]);
    while got < len {
        let n = read(sock, &mut mb[got..len], IO_TIMEOUT).await?;
        if n == 0 {
            return Err("body cut short");
        }
        got += n;
    }
    Ok(len)
}

/// Answers with the JSON a job left in the mailbox; a failed job with
/// `status` and its JSON with `"error"` added, or `{"error":…}` alone.
async fn answer_job(sock: &mut TcpSocket<'_>, done: Done, status: &str) -> Result<()> {
    answer_job_conn(sock, done, status, false).await
}

/// [`answer_job`]; with `keep` the connection stays open (WEB-16).
async fn answer_job_conn(
    sock: &mut TcpSocket<'_>,
    done: Done,
    status: &str,
    keep: bool,
) -> Result<()> {
    let (error, len) = (done.error, done.len);
    // SAFETY: the job is done and the caller holds the lock.
    let mb = unsafe { mailbox() };
    if error == super::FORMATTED {
        return respond_conn(sock, status, "application/json", &mb[..len], keep).await;
    }
    if error.is_empty() {
        return respond_conn(sock, "200 OK", "application/json", &mb[..len], keep).await;
    }
    let mut w = SliceWriter {
        buf: &mut mb[..],
        len: len.saturating_sub(1),
    };
    let _ = w.write_str(if len == 0 {
        "{\"error\":\""
    } else {
        ",\"error\":\""
    });
    let _ = w.write_str(error);
    let _ = w.write_str("\"}");
    let n = w.len;
    respond_conn(sock, status, "application/json", &mb[..n], keep).await
}

/// Answers a job whose answer may be longer than the mailbox (WEB-56):
/// one that the mailbox holds whole as [`answer_job`], a piece of a
/// longer one as `{"part":[next,total],"text":"…"}`, the bytes from `at`
/// to `next` of the answer's `total` (`Done::a`).
async fn answer_piece(sock: &mut TcpSocket<'_>, done: Done, at: usize, status: &str) -> Result<()> {
    let total = done.a as usize;
    let plain_error = !done.error.is_empty() && done.error != super::FORMATTED;
    if at == 0 && total <= done.len || plain_error {
        return answer_job(sock, done, status).await;
    }
    // SAFETY: the job is done and the caller holds the lock.
    let mb = unsafe { mailbox() };
    let mut prefix = String::<48>::new();
    let _ = write!(prefix, "\"part\":[{},{}],", at + done.len, total);
    respond_text(sock, &prefix, &mb[..done.len]).await
}

/// The timing of an upload request's pieces (WEB-170), for the debug line
/// and the status.
#[derive(Clone, Copy, Default)]
pub struct UploadStats {
    pub bytes: u64,
    pub ms: u64,
    pub pieces: u32,
    pub pickup_us_sum: u64,
    pub pickup_us_max: u32,
    pub write_us_sum: u64,
    pub write_us_max: u32,
    pub wait_us: u64,
}

impl UploadStats {
    /// Adds core 0's figures of the piece it has just answered.
    fn piece(&mut self) {
        let pickup = super::PIECE_PICKUP_US.load(Ordering::Relaxed);
        let write = super::PIECE_WRITE_US.load(Ordering::Relaxed);
        self.pieces += 1;
        self.pickup_us_sum += u64::from(pickup);
        self.pickup_us_max = self.pickup_us_max.max(pickup);
        self.write_us_sum += u64::from(write);
        self.write_us_max = self.write_us_max.max(write);
    }

    fn avg(sum: u64, n: u32) -> u64 {
        sum / u64::from(n.max(1))
    }

    /// `"upload":{…}` for the status.
    fn json(&self, w: &mut SliceWriter<'_>) {
        let _ = write!(
            w,
            "\"upload\":{{\"bytes\":{},\"ms\":{},\"pieces\":{},\"pickup_us_avg\":{},\
             \"pickup_us_max\":{},\"write_us_avg\":{},\"write_us_max\":{},\"wait_ms\":{}}}",
            self.bytes,
            self.ms,
            self.pieces,
            Self::avg(self.pickup_us_sum, self.pieces),
            self.pickup_us_max,
            Self::avg(self.write_us_sum, self.pieces),
            self.write_us_max,
            self.wait_us / 1000
        );
    }
}

/// The figures of the last upload request (WEB-170).
static UPLOAD_STATS: CsCell<UploadStats> = CsCell::new(UploadStats {
    bytes: 0,
    ms: 0,
    pieces: 0,
    pickup_us_sum: 0,
    pickup_us_max: 0,
    write_us_sum: 0,
    write_us_max: 0,
    wait_us: 0,
});

/// Reads `buf.len()` body bytes: first from `have`, then from the socket.
async fn read_piece(sock: &mut TcpSocket<'_>, have: &mut &[u8], buf: &mut [u8]) -> Result<()> {
    let mut got = have.len().min(buf.len());
    buf[..got].copy_from_slice(&have[..got]);
    *have = &have[got..];
    while got < buf.len() {
        match read(sock, &mut buf[got..], IO_TIMEOUT).await? {
            0 => return Err("body cut short"),
            n => got += n,
        }
    }
    Ok(())
}

/// `POST /api/files/upload?path=…&offset=…&size=…[&replace=1]`
/// (WEB-170): the body goes to core 0 in pieces through the two halves of
/// the mailbox behind the query. Core 1 reads the next piece into one
/// half while core 0 writes the other to the card; the answer follows the
/// last piece. After [`upload::HOLD_PIECES`] pieces core 1 lets other
/// requests use the mailbox. The caller has passed the gate. `true` when the whole body was read and the
/// connection can serve the next request.
async fn upload_route(sock: &mut TcpSocket<'_>, req: &Request<'_>, have: &[u8]) -> Result<bool> {
    let q = req.query.as_bytes();
    if q.len() > upload::QUERY_MAX {
        json_error(
            sock,
            "414 URI Too Long",
            "the query is limited to 512 bytes",
        )
        .await?;
        return Ok(false);
    }
    let Some(offset) = query_value(req.query, "offset").and_then(|v| v.parse::<u64>().ok()) else {
        json_error(
            sock,
            "400 Bad Request",
            "path=, offset= and size= describe the piece",
        )
        .await?;
        return Ok(false);
    };
    let started = Instant::now();
    let total = req.content_length;
    let mut stats = UploadStats {
        bytes: total as u64,
        ..UploadStats::default()
    };
    let result = upload_pieces(sock, q, offset, total, have, &mut stats).await;
    stats.ms = started.elapsed().as_millis();
    UPLOAD_STATS.with(|s| *s = stats);
    say_debug!(
        "Upload request at {}: {} bytes in {} ms, {} KiB/s; {} pieces, pickup {}/{} us, \
         write {}/{} us (avg/max), core 1 waited {} ms",
        offset,
        total,
        stats.ms,
        upload::kib_per_s(total as u64, stats.ms),
        stats.pieces,
        UploadStats::avg(stats.pickup_us_sum, stats.pieces),
        stats.pickup_us_max,
        UploadStats::avg(stats.write_us_sum, stats.pieces),
        stats.write_us_max,
        stats.wait_us / 1000
    );
    result
}

/// Waits for the piece with core 0, if any, and answers the request when
/// that piece ends it: the last piece, a refused piece or a failure.
/// `true` when the request was answered.
async fn settle(
    sock: &mut TcpSocket<'_>,
    in_flight: &mut Option<upload::Piece>,
    unread: usize,
    stats: &mut UploadStats,
    received: &mut Option<u64>,
) -> Result<bool> {
    let Some(prev) = in_flight.take() else {
        return Ok(false);
    };
    let t = Instant::now();
    let done = DONE.wait().await;
    stats.wait_us += t.elapsed().as_micros();
    stats.piece();
    *received = Some(done.a);
    if !(prev.last || !done.error.is_empty() || done.b == 0) {
        return Ok(false);
    }
    // The rest of the body is read before the answer, so the browser
    // takes it; the answer is in the query's part of the mailbox.
    let mut rest = unread;
    while rest > 0 {
        // SAFETY: the caller holds the lock and no job is in flight.
        let scratch = unsafe {
            mailbox_part(
                upload::half_at(MAILBOX_BYTES, 0),
                2 * upload::piece_len(MAILBOX_BYTES),
            )
        };
        let want = rest.min(scratch.len());
        let n = read(sock, &mut scratch[..want], IO_TIMEOUT).await?;
        if n == 0 {
            return Err("body cut short");
        }
        rest -= n;
    }
    answer_job_conn(sock, done, "409 Conflict", true).await?;
    Ok(true)
}

/// The pipeline of [`upload_route`].
async fn upload_pieces(
    sock: &mut TcpSocket<'_>,
    q: &[u8],
    offset: u64,
    total: usize,
    have: &[u8],
    stats: &mut UploadStats,
) -> Result<bool> {
    let mut have = &have[..have.len().min(total)];
    let mut pieces = Pieces::new(offset, total as u64, MAILBOX_BYTES);
    let mut lock = MAILBOX_LOCK.lock().await;
    // SAFETY: the lock is held and no job is in flight.
    unsafe { mailbox_part(0, q.len()) }.copy_from_slice(q);
    // The piece with core 0, and the received length of the last answer.
    let mut in_flight: Option<upload::Piece> = None;
    let mut received: Option<u64> = None;
    let mut half = 0;
    let mut held = 0;
    loop {
        // Other requests get the mailbox between runs of pieces, once the
        // piece with core 0 is done and no piece waits in a half.
        if held >= upload::HOLD_PIECES {
            held = 0;
            let unread = pieces.left() as usize - have.len();
            if settle(sock, &mut in_flight, unread, stats, &mut received).await? {
                return Ok(true);
            }
            drop(lock);
            let_others().await;
            lock = MAILBOX_LOCK.lock().await;
            // SAFETY: the lock is held and no job is in flight.
            unsafe { mailbox_part(0, q.len()) }.copy_from_slice(q);
        }
        let next = pieces.next();
        if let Some(p) = next {
            // SAFETY: the lock is held, and the job in flight uses the
            // other half.
            let buf = unsafe { mailbox_part(upload::half_at(MAILBOX_BYTES, half), p.len) };
            if let Err(cut) = read_piece(sock, &mut have, buf).await {
                if in_flight.take().is_some() {
                    received = Some(DONE.wait().await.a);
                    stats.piece();
                }
                // The pieces written so far stay; an empty last piece
                // completes the card's write.
                if let Some(at) = received {
                    JOBS.send(Job::Upload {
                        qlen: q.len(),
                        half: upload::half_at(MAILBOX_BYTES, half),
                        len: 0,
                        at,
                        last: true,
                        sent: Instant::now().as_micros(),
                    })
                    .await;
                    DONE.wait().await;
                }
                return Err(cut);
            }
        }
        let unread = pieces.left() as usize - have.len();
        if settle(sock, &mut in_flight, unread, stats, &mut received).await? {
            return Ok(true);
        }
        let Some(p) = next else {
            return Ok(true);
        };
        JOBS.send(Job::Upload {
            qlen: q.len(),
            half: upload::half_at(MAILBOX_BYTES, half),
            len: p.len,
            at: p.at,
            last: p.last,
            sent: Instant::now().as_micros(),
        })
        .await;
        in_flight = Some(p);
        half ^= 1;
        held += 1;
    }
}

/// The request of the conversion dialog or the Images sub-tab a route
/// names (WEB-145, WEB-164 to WEB-171).
fn api_of(method: &str, path: &str) -> Option<super::files::Api> {
    use super::files::Api;
    Some(match (method, path) {
        ("GET", "/api/convert/plan") => Api::ConvertPlan,
        ("POST", "/api/convert/plan") => Api::ConvertAsk,
        ("POST", "/api/convert/run") => Api::ConvertRun,
        ("POST", "/api/convert/retry") => Api::ConvertRetry,
        ("GET", "/api/files") => Api::List,
        ("GET", "/api/files/download") => Api::Download,
        ("GET", "/api/files/upload") => Api::UploadState,
        ("POST", "/api/files/cancel") => Api::Cancel,
        ("POST", "/api/files/rename") => Api::Rename,
        ("POST", "/api/files/delete") => Api::Delete,
        ("POST", "/api/files/mkdir") => Api::Mkdir,
        ("POST", "/api/rom") => Api::Rom,
        ("POST", "/api/overlay") => Api::Overlay,
        ("GET", "/api/firmware/check") => Api::FirmwareCheck,
        ("POST", "/api/firmware/install") => Api::FirmwareInstall,
        ("POST", "/api/firmware/cancel") => Api::FirmwareCancel,
        _ => return None,
    })
}

/// The answer to a request for a copy or a unit (WEB-177, WEB-177a).
async fn answer_ask(
    sock: &mut TcpSocket<'_>,
    asked: core::result::Result<(), crate::initiator::Refused>,
) -> Result<()> {
    use crate::initiator::Refused;
    let (status, why) = match asked {
        Ok(()) => return respond(sock, "200 OK", "application/json", b"{\"ok\":true}").await,
        Err(Refused::NotInitiator) => ("409 Conflict", "the board is not in initiator mode"),
        Err(Refused::Busy) => (
            "409 Conflict",
            "a copy runs, or the board images automatically",
        ),
        Err(Refused::BadId) => ("400 Bad Request", "no device at that ID"),
        Err(Refused::BadName) => ("400 Bad Request", "not a valid file name (up to 64 bytes)"),
    };
    json_error(sock, status, why).await
}

/// The imaging's routes (WEB-176, WEB-177): its state, a copy to start or
/// stop, a unit to start or stop. Kept out of [`route`]'s frame and code.
#[inline(never)]
async fn initiator_route(sock: &mut TcpSocket<'_>, req: &Request<'_>) -> Result<()> {
    match (req.method, req.path) {
        ("GET", "/api/initiator") => {
            let _lock = MAILBOX_LOCK.lock().await;
            // SAFETY: the lock is held and no job is in flight.
            let mb = unsafe { mailbox() };
            let mut w = SliceWriter { buf: mb, len: 0 };
            crate::initiator::json(&mut w);
            let n = w.len;
            respond(sock, "200 OK", "application/json", &mb[..n]).await?;
        }
        ("POST", "/api/initiator/image") => {
            use crate::initiator::Req;
            let q = req.query.as_bytes();
            let r = {
                let mut out = [0u8; 256];
                let name = spork_web::query::text(q, b"name", &mut out)
                    .and_then(|n| core::str::from_utf8(n).ok())
                    .unwrap_or("");
                let mut n = heapless::String::new();
                let _ = n.push_str(name);
                Req {
                    id: spork_web::query::number(q, b"id").map_or(255, |v| v.min(255) as u8),
                    name: if n.len() == name.len() {
                        n
                    } else {
                        heapless::String::new()
                    },
                    vhd: spork_web::query::number(q, b"vhd") == Some(1),
                }
            };
            answer_ask(sock, crate::initiator::ask(r)).await?;
        }
        ("POST", "/api/initiator/unit") => {
            let n = |k: &[u8]| spork_web::query::number(req.query.as_bytes(), k);
            let id = n(b"id").map_or(255, |v| v.min(255) as u8);
            let asked = crate::initiator::ask_unit(id, n(b"start") == Some(1));
            answer_ask(sock, asked).await?;
        }
        ("POST", "/api/initiator/stop") => {
            let delete = spork_web::query::number(req.query.as_bytes(), b"delete") == Some(1);
            let body: &[u8] = if crate::initiator::stop(delete) {
                b"{\"ok\":true}"
            } else {
                b"{\"error\":\"no copy runs\"}"
            };
            respond(sock, "200 OK", "application/json", body).await?;
        }
        _ => {}
    }
    Ok(())
}

/// Runs a request of [`api_of`]: the query goes into the mailbox, the
/// body behind it; a download sends the file in mailbox-sized pieces,
/// with ranges (WEB-171).
async fn files_route(
    sock: &mut TcpSocket<'_>,
    req: &Request<'_>,
    api: super::files::Api,
    head_text: &str,
    have: &[u8],
) -> Result<()> {
    let mut lock = MAILBOX_LOCK.lock().await;
    let q = req.query.as_bytes();
    if q.len() > 512 {
        return json_error(
            sock,
            "414 URI Too Long",
            "the query is limited to 512 bytes",
        )
        .await;
    }
    if api != super::files::Api::Download {
        // SAFETY: the lock is held and no job is in flight.
        let mb = unsafe { mailbox() };
        mb[..q.len()].copy_from_slice(q);
        let qlen = q.len();
        let len = req.content_length;
        if len > MAILBOX_BYTES - qlen {
            return json_error(sock, "413 Content Too Large", super::body_limited()).await;
        }
        let mut got = have.len().min(len);
        mb[qlen..qlen + got].copy_from_slice(&have[..got]);
        while got < len {
            let n = read(sock, &mut mb[qlen + got..qlen + len], IO_TIMEOUT).await?;
            if n == 0 {
                return Err("body cut short");
            }
            got += n;
        }
        let done = run_job(Job::Api { api, qlen }).await;
        let status = match api {
            super::files::Api::List => "404 Not Found",
            _ => "409 Conflict",
        };
        return answer_job(sock, done, status).await;
    }
    // A range of the file, `bytes=a-b` or `bytes=a-`.
    let range = head_text.split("\r\n").find_map(|l| {
        let (k, v) = l.split_once(':')?;
        if !k.trim().eq_ignore_ascii_case("range") {
            return None;
        }
        let (a, b) = v.trim().strip_prefix("bytes=")?.split_once('-')?;
        Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()))
    });
    let mut offset = range.map_or(0, |r| r.0);
    let mut first = true;
    let mut end = 0u64;
    loop {
        // SAFETY: the lock is held and no job is in flight.
        let mb = unsafe { mailbox() };
        let mut w = SliceWriter {
            buf: &mut mb[..],
            len: 0,
        };
        // The first piece opens the file afresh, at its size now
        // (WEB-171a); the later ones read on from the open file.
        let _ = write!(w, "offset={offset}&{}", if first { "open=1&" } else { "" });
        let qlen = w.len + q.len();
        mb[qlen - q.len()..qlen].copy_from_slice(q);
        let done = run_job(Job::Api { api, qlen }).await;
        if !done.error.is_empty() {
            // Once the header is out, the closed connection tells the
            // client that the file is cut short.
            if !first {
                return Err("file gone during the download");
            }
            return answer_job(sock, done, "404 Not Found").await;
        }
        let size = done.a;
        if first {
            first = false;
            end = match range {
                Some((_, Some(b))) => b.min(size.saturating_sub(1)),
                _ => size.saturating_sub(1),
            };
            if size > 0 && offset > end {
                let mut extra = String::<64>::new();
                let _ = write!(extra, "Content-Range: bytes */{size}\r\n");
                return head_with(sock, "416 Range Not Satisfiable", "text/plain", &extra, 0).await;
            }
            let total = if size == 0 { 0 } else { end + 1 - offset };
            let mut extra = String::<160>::new();
            let _ = extra.push_str("Accept-Ranges: bytes\r\n");
            if range.is_some() {
                let _ = write!(extra, "Content-Range: bytes {offset}-{end}/{size}\r\n");
            }
            let status = if range.is_some() {
                "206 Partial Content"
            } else {
                "200 OK"
            };
            head_with(
                sock,
                status,
                "application/octet-stream",
                &extra,
                total as usize,
            )
            .await?;
            if total == 0 {
                return Ok(());
            }
        }
        let want = (end + 1 - offset).min(done.len as u64) as usize;
        // SAFETY: the job is done and the lock is held.
        let mb = unsafe { mailbox() };
        write_all(sock, &mb[..want]).await?;
        offset += want as u64;
        if offset > end || want == 0 {
            return Ok(());
        }
        // Other requests get the mailbox between two pieces (WEB-171a).
        drop(lock);
        let_others().await;
        lock = MAILBOX_LOCK.lock().await;
    }
}

/// `fmt::Write` into a byte slice; fails when it is full.
struct SliceWriter<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl core::fmt::Write for SliceWriter<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let end = self.len + s.len();
        if end > self.buf.len() {
            // A piece that does not fit fills the buffer, so the pieces
            // after it fail too and the caller sees the overflow.
            self.len = self.buf.len();
            return Err(core::fmt::Error);
        }
        self.buf[self.len..end].copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// The status JSON into `buf`: what core 1 knows and core 0's snapshot.
/// `via` is the link the request came over (WEB-134a).
pub(crate) fn status_json(id: &Identity, buf: &mut [u8], via: &str) -> usize {
    let mut w = SliceWriter { buf, len: 0 };
    let leased = core::net::Ipv4Addr::from(DHCP_LEASED.load(Ordering::Relaxed));
    let _ = write!(
        w,
        "{{{}\"via\":\"{}\",\"workers\":{},\"initiator\":{},\"firmware\":{{\"version\":\"{}\",\"commit\":\"{}\"}},\
         \"boot\":\"{:08x}\",\"chip\":\"{}\",\"clock_khz\":{},\"uptime_ms\":{},\
         \"network\":{{\"hostname\":\"{}\",\"unique_name\":\"{}\",\"serial\":\"{}\",\
         \"ip\":\"{}\",\"ipv6\":\"{}\",\"host_ip\":\"{}\",\"leased\":\"{}\",\
         \"usb_configured\":{},\"http_requests\":{},\"mdns_answers\":{}}},\
         \"core1_stack_unused\":{},\"selection_gap_us\":{},\"region\":{{\"now\":\"{}\",\
         \"next\":\"{}\",\"usb_off\":",
        crate::clock::StatusJson,
        via,
        // WEB-16: the page keeps its requests within the link's workers.
        if via == "wifi" {
            crate::wifi::HTTP_WORKERS
        } else {
            WORKERS
        },
        crate::initiator::active(),
        env!("SPORK_VERSION"),
        env!("SPORK_COMMIT"),
        BOOT_ID.load(Ordering::Relaxed),
        if cfg!(feature = "rp2040") {
            "RP2040"
        } else {
            "RP2350"
        },
        embassy_rp::clocks::clk_sys_freq() / 1000,
        now_ms(),
        id.hostname,
        id.unique_name.as_str(),
        id.serial.as_str(),
        id.device_ip,
        id.device_ip6,
        id.host_ip,
        leased,
        USB_CONFIGURED.load(Ordering::Relaxed),
        HTTP_REQUESTS.load(Ordering::Relaxed),
        MDNS_ANSWERS.load(Ordering::Relaxed),
        core1_stack_unused(),
        crate::latency::longest_us(),
        crate::region::now().key(),
        crate::region::next().key(),
    );
    // WEB-25, WEB-80: the link that runs and why the other is off.
    let why = |w: &mut SliceWriter<'_>, s: Option<&str>| match s {
        Some(s) => spork_web::json::string(w, s.as_bytes()),
        None => {
            let _ = w.write_str("null");
        }
    };
    why(&mut w, crate::region::usb_off());
    let _ = w.write_str(",\"wifi_off\":");
    why(&mut w, crate::region::wifi_off());
    let _ = w.write_str("},");
    UPLOAD_STATS.with(|s| *s).json(&mut w);
    let _ = w.write_str(",\"wifi\":");
    crate::wifi::report::status_json(&mut w, id.unique_name.as_str());
    let _ = w.write_str(",");
    let at = w.len;
    let n = SNAPSHOT.with(|s| {
        let n = s.len().min(w.buf.len() - at - 1);
        w.buf[at..at + n].copy_from_slice(&s.as_bytes()[..n]);
        n
    });
    if n == 0 {
        // Core 0 has not published yet.
        let _ = w.write_str("\"starting\":true");
    } else {
        w.len += n;
    }
    let _ = w.write_str("}");
    w.len
}

/// Waits until the state differs from what the page knows, for at most
/// 20 s, while the page stays connected (WEB-71). `true` when the request
/// may not wait because half the workers hold waiting requests (WEB-73).
async fn wait_for_change(sock: &mut TcpSocket<'_>, known: Known, waiters: &Waiters) -> bool {
    let changed = || known.changed(GENERATION.load(Ordering::Acquire), textlog::shared_end());
    if changed() {
        return false;
    }
    let Some(_place) = waiters.enter() else {
        return true;
    };
    // The page sends nothing while it waits; the idle timeout of the
    // other requests would end the connection, so the wait has none.
    sock.set_timeout(None);
    let end = Instant::now() + Duration::from_millis(events::WAIT_MS);
    while Instant::now() < end && sock.state() == State::Established && !changed() {
        Timer::after_millis(events::CHECK_MS).await;
    }
    sock.set_timeout(Some(IO_TIMEOUT));
    false
}

/// Serves one request; returns a short description for the log. With a
/// `password` (the WiFi link, WEB-32) every request needs it.
/// Serves one request; the short description for the log and whether
/// the connection stays open for the next request. `kept` is set on a
/// connection kept after an upload's answer (WEB-16), which ends without
/// a failure when no further request comes ([`IDLE_END`]).
async fn serve(
    sock: &mut TcpSocket<'_>,
    header: &mut [u8],
    id: &Identity,
    password: Option<&[u8]>,
    kept: bool,
) -> Result<(String<64>, bool)> {
    let mut reader = HeadReader::default();
    let mut have = 0;
    let limit = if kept { KEEP_IDLE } else { HEADER_TIMEOUT };
    let head_end = loop {
        let n = match read(sock, &mut header[have..], limit).await {
            Err(_) if kept && have == 0 => return Err(IDLE_END),
            r => r?,
        };
        if n == 0 {
            return Err(if kept && have == 0 {
                IDLE_END
            } else {
                "closed before request"
            });
        }
        match reader.step(header, have + n) {
            Step::More { have: h } => have = h,
            Step::Done { end, have: h } => {
                have = h;
                break end;
            }
            Step::TooLarge => {
                respond(
                    sock,
                    "431 Request Header Fields Too Large",
                    "text/plain",
                    b"header too large\n",
                )
                .await?;
                return Err("header too large");
            }
        }
    };
    let head_text = core::str::from_utf8(&header[..head_end]).map_err(|_| "header not UTF-8")?;
    let req = parse(head_text).ok_or("unparsable header")?;
    let body_have = &header[head_end..have];
    if password.is_some() && !super::wifi_authorized(head_text) {
        head_with(
            sock,
            "401 Unauthorized",
            "text/plain",
            spork_web::auth::CHALLENGE,
            0,
        )
        .await?;
        return Err("no password");
    }

    let mut what = String::<64>::new();
    let _ = write!(what, "{} {}", req.method, req.path);
    // The firmware update's image is an upload of spork-update.bin in the
    // SD root (WEB-172f). One call of the upload route for both, so the
    // task holds one upload's state.
    // WEB-178: while a copy runs, the card is the imaging's; what
    // changes the configuration or needs the card waits until it ends.
    if crate::initiator::busy()
        && ((req.method == "POST"
            && !req.path.starts_with("/api/initiator/")
            && req.path != "/api/time")
            || api_of(req.method, req.path).is_some())
    {
        json_error(sock, "409 Conflict", IMAGING).await?;
        return Ok((what, false));
    }
    let firmware = (req.method, req.path) == ("POST", "/api/firmware/upload");
    if firmware || (req.method, req.path) == ("POST", "/api/files/upload") {
        // All pieces of an upload pass the gate together, so no copy
        // starts between them (INI-007).
        if let Err(error) = enter_gate().await {
            json_error(sock, "409 Conflict", error).await?;
            return Ok((what, false));
        }
        let mut q = String::<{ upload::QUERY_MAX }>::new();
        let up = if firmware {
            let _ = write!(q, "path=/spork-update.bin&replace=1&{}", req.query);
            Request {
                query: q.as_str(),
                ..req
            }
        } else {
            req
        };
        let keep = upload_route(sock, &up, body_have).await;
        super::leave_gate();
        let keep = keep?;
        let _ = write!(what, " {} bytes", up.content_length);
        return Ok((what, keep));
    }
    if let Some(api) = api_of(req.method, req.path) {
        files_route(sock, &req, api, head_text, body_have).await?;
        return Ok((what, false));
    }

    match (req.method, req.path) {
        ("GET", "/" | "/index.html") => {
            head_with(
                sock,
                "200 OK",
                "text/html; charset=utf-8",
                "Content-Encoding: gzip\r\n",
                INDEX.len(),
            )
            .await?;
            write_all(sock, &INDEX).await?;
        }
        ("GET", "/api/status") => {
            let _lock = MAILBOX_LOCK.lock().await;
            // SAFETY: the lock is held and no job is in flight.
            let mb = unsafe { mailbox() };
            let n = status_json(id, mb, if password.is_some() { "wifi" } else { "usb" });
            respond(sock, "200 OK", "application/json", &mb[..n]).await?;
        }
        ("GET", "/api/events") => {
            let known = Known::parse(req.query);
            let waiters = if password.is_some() {
                &WIFI_WAITERS
            } else {
                &WAITERS
            };
            let busy = wait_for_change(sock, known, waiters).await;
            let mut b = String::<96>::new();
            events::answer(
                &mut b,
                GENERATION.load(Ordering::Acquire),
                textlog::shared_end(),
                BOOT_ID.load(Ordering::Relaxed),
                busy,
            );
            respond(sock, "200 OK", "application/json", b.as_bytes()).await?;
        }
        ("POST", "/api/restart") => {
            let _lock = MAILBOX_LOCK.lock().await;
            let done = run_job(Job::Restart).await;
            if !done.error.is_empty() {
                json_error(sock, "409 Conflict", done.error).await?;
                return Ok((what, false));
            }
            respond(sock, "200 OK", "application/json", b"{\"restarting\":true}").await?;
        }
        ("GET", "/api/wifi/scan") => {
            // The start-up scan's result while the USB link holds the
            // region (WEB-155a).
            #[cfg(feature = "rp2040")]
            if let Some(list) = crate::wifi::boot_scan::list() {
                let _lock = MAILBOX_LOCK.lock().await;
                // SAFETY: the lock is held and no job is in flight.
                let mb = unsafe { mailbox() };
                let max = mb.len();
                let mut w = SliceWriter { buf: mb, len: 0 };
                list.write_json(&mut w, max);
                let n = w.len;
                respond(sock, "200 OK", "application/json", &mb[..n]).await?;
                return Ok((what, false));
            }
            if !crate::wifi::READY.load(Ordering::Relaxed) {
                let why = if crate::region::now() == crate::region::Use::Usb {
                    "WiFi starts after a restart: the USB network link holds its RAM; \
                     enter the network by name"
                } else {
                    "WiFi is not available"
                };
                json_error(sock, "409 Conflict", why).await?;
                return Ok((what, false));
            }
            crate::wifi::START.signal(());
            crate::wifi::SCANNED.reset();
            crate::wifi::SCAN.signal(());
            if with_timeout(SCAN_TIMEOUT, crate::wifi::SCANNED.wait())
                .await
                .is_err()
            {
                json_error(sock, "504 Gateway Timeout", "the WiFi chip did not answer").await?;
                return Ok((what, false));
            }
            let _lock = MAILBOX_LOCK.lock().await;
            // SAFETY: the lock is held and no job is in flight.
            let mb = unsafe { mailbox() };
            let n = networks_json(mb);
            respond(sock, "200 OK", "application/json", &mb[..n]).await?;
        }
        // PLT-191a: the browser's clock, `?ms=<UTC milliseconds>`.
        ("GET", "/api/initiator")
        | ("POST", "/api/initiator/image" | "/api/initiator/unit" | "/api/initiator/stop") => {
            initiator_route(sock, &req).await?;
        }
        ("POST", "/api/time") => {
            let taken = query_value(req.query, "ms")
                .and_then(|v| v.parse::<i64>().ok())
                .filter(|&ms| ms > 0)
                .map(crate::clock::from_browser);
            let body: &[u8] = match taken {
                Some(true) => b"{\"taken\":true}",
                Some(false) => b"{\"taken\":false}",
                None => b"{\"error\":\"ms= gives the time in milliseconds since 1970\"}",
            };
            respond(sock, "200 OK", "application/json", body).await?;
        }
        ("GET", "/api/ping") => {
            let mut b = String::<32>::new();
            let _ = write!(
                b,
                "{{\"boot\":\"{:08x}\"}}",
                BOOT_ID.load(Ordering::Relaxed)
            );
            respond(sock, "200 OK", "application/json", b.as_bytes()).await?;
        }
        ("GET", "/api/config/schema") => {
            head_with(
                sock,
                "200 OK",
                "application/json",
                "Content-Encoding: gzip\r\n",
                SCHEMA.len(),
            )
            .await?;
            write_all(sock, &SCHEMA).await?;
        }
        ("GET", "/api/board") => {
            let _lock = MAILBOX_LOCK.lock().await;
            let done = run_job(Job::Board).await;
            answer_job(sock, done, "503 Service Unavailable").await?;
        }
        ("POST", "/api/board/check") => {
            let _lock = MAILBOX_LOCK.lock().await;
            let len = read_body(sock, &req, body_have).await?;
            let done = run_job(Job::BoardCheck { len }).await;
            answer_job(sock, done, "400 Bad Request").await?;
        }
        ("PUT" | "POST", "/api/board") => {
            let rev = query_value(req.query, "rev")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let join = query_value(req.query, "join") == Some("1");
            let _lock = MAILBOX_LOCK.lock().await;
            let len = read_body(sock, &req, body_have).await?;
            let done = run_job(Job::BoardSave {
                len,
                rev,
                join,
                wifi: password.is_some(),
            })
            .await;
            answer_job(sock, done, "409 Conflict").await?;
        }
        ("OPTIONS", _) => {
            head_with(
                sock,
                "204 No Content",
                "text/plain",
                "Access-Control-Allow-Methods: GET, PUT, POST, DELETE\r\n\
                 Access-Control-Allow-Headers: Content-Type\r\n\
                 Access-Control-Allow-Private-Network: true\r\n",
                0,
            )
            .await?;
        }
        ("GET", "/api/log") => {
            let from = query_value(req.query, "from")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let _lock = MAILBOX_LOCK.lock().await;
            // SAFETY: the lock is held and no job is in flight.
            let mb = unsafe { mailbox() };
            let (start, n) = textlog::console_read(from, mb);
            let mut prefix = String::<64>::new();
            let _ = write!(prefix, "\"start\":{},\"end\":{},", start, start + n as u64);
            respond_text(sock, &prefix, &mb[..n]).await?;
        }
        ("GET", "/api/logfile") => {
            let offset = query_value(req.query, "offset").and_then(|v| v.parse().ok());
            let _lock = MAILBOX_LOCK.lock().await;
            let done = run_job(Job::LogFile { offset }).await;
            if !done.error.is_empty() {
                return json_error(sock, "404 Not Found", done.error)
                    .await
                    .map(|_| (what, false));
            }
            // SAFETY: the job is done and the lock is held.
            let mb = unsafe { mailbox() };
            let mut prefix = String::<64>::new();
            let _ = write!(prefix, "\"offset\":{},\"size\":{},", done.a, done.b);
            respond_text(sock, &prefix, &mb[..done.len]).await?;
        }
        ("GET", "/api/config") => {
            let file = match query_value(req.query, "file") {
                Some("spork.toml") => ConfigFile::Toml,
                Some("bluescsi.ini") => ConfigFile::Ini,
                Some("converted") => ConfigFile::Converted,
                _ => ConfigFile::Active,
            };
            let _lock = MAILBOX_LOCK.lock().await;
            let done = run_job(Job::ConfigGet(file)).await;
            if !done.error.is_empty() {
                return json_error(sock, "503 Service Unavailable", done.error)
                    .await
                    .map(|_| (what, false));
            }
            // SAFETY: the job is done and the lock is held.
            let mb = unsafe { mailbox() };
            let (toml, ini) = (done.a & 1 != 0, done.a & 2 != 0);
            let mut prefix = String::<160>::new();
            let _ = write!(
                prefix,
                "\"source\":\"{}\",\"file\":{},\"toml\":{},\"ini\":{},\"max_bytes\":{},\"rev\":{},",
                if toml {
                    "spork.toml"
                } else if ini {
                    "bluescsi.ini"
                } else {
                    "defaults"
                },
                match done.b & 0xff {
                    1 => "\"spork.toml\"",
                    2 => "\"bluescsi.ini\"",
                    _ => "null",
                },
                toml,
                ini,
                super::form::CARD_TEXT_BYTES,
                done.b >> 8
            );
            respond_text(sock, &prefix, &mb[..done.len]).await?;
        }
        ("PUT" | "POST", "/api/config") => {
            let rev = query_value(req.query, "rev")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let apply = query_value(req.query, "apply") == Some("1");
            let _lock = MAILBOX_LOCK.lock().await;
            let len = read_body(sock, &req, body_have).await?;
            let at = query_value(req.query, "at")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let done = run_job(Job::ConfigSave {
                len,
                rev,
                apply,
                at,
            })
            .await;
            answer_piece(sock, done, at, "409 Conflict").await?;
            let _ = write!(what, " {len} bytes");
        }
        ("POST", "/api/config/check") => {
            let _lock = MAILBOX_LOCK.lock().await;
            let len = read_body(sock, &req, body_have).await?;
            let at = query_value(req.query, "at")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let done = run_job(Job::ConfigCheck { len, at }).await;
            answer_piece(sock, done, at, "400 Bad Request").await?;
        }
        ("POST", "/api/images") => {
            let from = query_value(req.query, "from")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let _lock = MAILBOX_LOCK.lock().await;
            let len = read_body(sock, &req, body_have).await?;
            let done = run_job(Job::Images { len, from }).await;
            answer_job(sock, done, "503 Service Unavailable").await?;
        }
        ("POST", "/api/board/import") => {
            let apply = query_value(req.query, "apply") == Some("1");
            let _lock = MAILBOX_LOCK.lock().await;
            let len = read_body(sock, &req, body_have).await?;
            let done = run_job(Job::BoardImport {
                len,
                apply,
                wifi: password.is_some(),
            })
            .await;
            answer_job(sock, done, "400 Bad Request").await?;
        }
        ("POST", "/api/board/reset") => {
            let _lock = MAILBOX_LOCK.lock().await;
            run_job(Job::BoardReset).await;
            respond(sock, "200 OK", "application/json", b"{\"restarting\":true}").await?;
        }
        ("POST", "/api/board/wifi-from-card") => {
            let _lock = MAILBOX_LOCK.lock().await;
            let done = run_job(Job::WifiFromCard).await;
            answer_job(sock, done, "409 Conflict").await?;
        }
        ("GET", "/api/images/state") => {
            let _lock = MAILBOX_LOCK.lock().await;
            let done = run_job(Job::ImagesState).await;
            answer_job(sock, done, "503 Service Unavailable").await?;
        }
        ("POST", "/api/images/create") => {
            let _lock = MAILBOX_LOCK.lock().await;
            let len = read_body(sock, &req, body_have).await?;
            let done = run_job(Job::CreateImage { len }).await;
            answer_job(sock, done, "409 Conflict").await?;
        }
        ("POST", "/api/images/cancel") => {
            let _lock = MAILBOX_LOCK.lock().await;
            let done = run_job(Job::CancelImage).await;
            answer_job(sock, done, "409 Conflict").await?;
        }
        ("POST", "/api/config/convert") => {
            let _lock = MAILBOX_LOCK.lock().await;
            let done = run_job(Job::ConfigConvert).await;
            answer_job(sock, done, "409 Conflict").await?;
        }
        ("DELETE", "/api/config") => {
            let _lock = MAILBOX_LOCK.lock().await;
            let done = run_job(Job::ConfigDelete).await;
            if !done.error.is_empty() {
                json_error(sock, "500 Internal Server Error", done.error).await?;
            } else {
                respond(sock, "200 OK", "application/json", b"{\"removed\":true}").await?;
            }
        }
        ("POST", "/api/reload") => {
            let _lock = MAILBOX_LOCK.lock().await;
            let done = run_job(Job::Reload).await;
            let mut b = String::<64>::new();
            let _ = write!(b, "{{\"reloaded\":true,\"targets\":{}}}", done.a);
            respond(sock, "200 OK", "application/json", b.as_bytes()).await?;
        }
        ("GET", _) => {
            respond(sock, "404 Not Found", "text/plain", b"not found\n").await?;
        }
        _ => {
            respond(
                sock,
                "405 Method Not Allowed",
                "text/plain",
                b"method not allowed\n",
            )
            .await?;
        }
    }
    Ok((what, false))
}

#[cfg(feature = "rp2350")]
#[embassy_executor::task(pool_size = WORKERS)]
pub async fn http_task(stack: Stack<'static>, id: &'static Identity, b: &'static mut Buffers) -> ! {
    worker(stack, id, b, None).await
}

/// One worker on `stack`; `password` is `Some` on the WiFi link, whose
/// requests need the board's web password (WEB-32), `None` on the USB
/// link.
pub async fn worker<const RX: usize, const TX: usize>(
    stack: Stack<'static>,
    id: &'static Identity,
    b: &'static mut Buffers<RX, TX>,
    password: Option<&'static [u8]>,
) -> ! {
    let Buffers { rx, tx, header } = b;
    let tag = rx.as_ptr() as u32 >> 4 & 0xff;
    loop {
        // Over WiFi the server listens only with a web password (WEB-32).
        while password.is_some() && !super::wifi_password_set() {
            Timer::after_secs(1).await;
        }
        let mut sock = TcpSocket::new(stack, &mut rx[..], &mut tx[..]);
        sock.set_timeout(Some(IO_TIMEOUT));
        if sock.accept(80).await.is_err() {
            continue;
        }
        crate::core1_mark(0x300 + tag);
        let mut kept = false;
        loop {
            let result = serve(&mut sock, header, id, password, kept).await;
            if result == Err(IDLE_END) {
                break;
            }
            let n = HTTP_REQUESTS.fetch_add(1, Ordering::Relaxed) + 1;
            match result {
                Ok((what, keep)) => {
                    say_debug!("HTTP #{} {}", n, what.as_str());
                    // WEB-132: an answer before a restart closes the
                    // connection, whose flush below tells core 0 it left.
                    if !keep || super::service::restarting_now() {
                        break;
                    }
                }
                Err(why) => {
                    say!("HTTP #{} failed: {}", n, why);
                    break;
                }
            }
            kept = true;
        }
        // The FIN goes out after the answer; once the browser has
        // acknowledged it and sent its own, the connection is closed
        // without a reset. A browser that does not close gets one.
        sock.close();
        let closed = with_timeout(CLOSE_TIMEOUT, async {
            let _ = sock.flush().await;
            if super::service::restarting_now() {
                super::service::answer_sent();
            }
            loop {
                match sock.read(&mut header[..]).await {
                    Ok(0) => return true,
                    Ok(_) => {}
                    Err(_) => return false,
                }
            }
        })
        .await;
        if closed != Ok(true) {
            sock.abort();
            let _ = with_timeout(CLOSE_TIMEOUT, sock.flush()).await;
        }
    }
}
