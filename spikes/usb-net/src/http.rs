//! Minimal HTTP/1.1 server on port 80.
//!
//! Routes:
//! - `GET /` the test page;
//! - `GET /api/status` identity, addresses, counters as JSON;
//! - `GET /api/blob?size=N` N bytes of data, for download throughput;
//! - `PUT` or `POST /api/blob` reads and discards the body and reports the
//!   byte count and the device-side time, for upload throughput.
//!
//! One request per connection (`Connection: close`); several workers accept
//! in parallel so a browser's concurrent requests are served.

use core::fmt::Write as _;
use core::net::Ipv4Addr;
use core::sync::atomic::Ordering;

use embassy_net::tcp::TcpSocket;
use embassy_net::{IpAddress, Stack};
use embassy_time::{Duration, Instant, with_timeout};
use heapless::String;
use static_cell::ConstStaticCell;

use crate::{DHCP_LEASED, HTTP_REQUESTS, Identity, MDNS_ANSWERS, now_ms, say, since_configured_ms};

pub const WORKERS: usize = 4;
const SOCKET_BUF: usize = 16 * 1024;
const HEADER_MAX: usize = 2048;
const CHUNK: usize = 4096;
/// Longest wait for the request header; browsers open connections ahead of
/// time and may leave them idle, and each one holds a worker.
const HEADER_TIMEOUT: Duration = Duration::from_secs(3);
/// Longest wait for one read or write during a transfer.
const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest wait for the peer to acknowledge the close.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

async fn read(
    sock: &mut TcpSocket<'_>,
    buf: &mut [u8],
    limit: Duration,
) -> Result<usize, &'static str> {
    match with_timeout(limit, sock.read(buf)).await {
        Ok(Ok(n)) => Ok(n),
        Ok(Err(_)) => Err("read error"),
        Err(_) => Err("read timeout"),
    }
}

static INDEX: &str = include_str!("index.html");

/// Per-worker buffers: socket windows and request scratch space.
pub struct Buffers {
    rx: [u8; SOCKET_BUF],
    tx: [u8; SOCKET_BUF],
    header: [u8; HEADER_MAX],
    chunk: [u8; CHUNK],
}

impl Buffers {
    const fn new() -> Self {
        Self {
            rx: [0; SOCKET_BUF],
            tx: [0; SOCKET_BUF],
            header: [0; HEADER_MAX],
            chunk: [0; CHUNK],
        }
    }
}

static BUFFERS: ConstStaticCell<[Buffers; WORKERS]> =
    ConstStaticCell::new([const { Buffers::new() }; WORKERS]);

/// The buffers of all workers; call once.
pub fn take_buffers() -> &'static mut [Buffers; WORKERS] {
    BUFFERS.take()
}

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

async fn write_all(sock: &mut TcpSocket<'_>, mut data: &[u8]) -> Result<(), &'static str> {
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

async fn respond(
    sock: &mut TcpSocket<'_>,
    status: &str,
    ctype: &str,
    body: &[u8],
) -> Result<(), &'static str> {
    let mut head = String::<256>::new();
    let _ = write!(
        head,
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    write_all(sock, head.as_bytes()).await?;
    write_all(sock, body).await
}

fn status_json(id: &Identity, client: Option<IpAddress>) -> String<700> {
    let mut s = String::new();
    let leased = Ipv4Addr::from(DHCP_LEASED.load(Ordering::Relaxed));
    let _ = write!(
        s,
        "{{\"chip_id\":\"{}\",\"hostname\":\"{}\",\"unique_name\":\"{}\",\
         \"device_ip\":\"{}\",\"host_ip\":\"{}\",\"leased_ip\":\"{}\",\
         \"uptime_ms\":{},\"usb_configured_ms_ago\":{},\
         \"http_requests\":{},\"mdns_answers\":{},\"client\":\"",
        id.serial.as_str(),
        id.hostname,
        id.unique_name.as_str(),
        id.device_ip,
        id.host_ip,
        leased,
        now_ms(),
        since_configured_ms().unwrap_or(0),
        HTTP_REQUESTS.load(Ordering::Relaxed),
        MDNS_ANSWERS.load(Ordering::Relaxed),
    );
    if let Some(c) = client {
        let _ = write!(s, "{c}");
    }
    let _ = s.push_str("\"}");
    s
}

/// Serves one request; returns a short description for the log.
async fn serve(
    sock: &mut TcpSocket<'_>,
    header: &mut [u8],
    chunk: &mut [u8],
    id: &Identity,
    client: Option<IpAddress>,
) -> Result<String<96>, &'static str> {
    // Read the header.
    let mut have = 0;
    let head_end = loop {
        if have == header.len() {
            respond(
                sock,
                "431 Request Header Fields Too Large",
                "text/plain",
                b"header too large\n",
            )
            .await?;
            return Err("header too large");
        }
        let n = read(sock, &mut header[have..], HEADER_TIMEOUT).await?;
        if n == 0 {
            return Err("closed before request");
        }
        have += n;
        if let Some(p) = header[..have].windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = core::str::from_utf8(&header[..head_end]).map_err(|_| "header not UTF-8")?;
    let req = parse(head).ok_or("unparsable header")?;
    let body_have = have - head_end;

    let mut what = String::<96>::new();
    let _ = write!(what, "{} {}", req.method, req.path);
    if !req.query.is_empty() {
        let _ = write!(what, "?{}", req.query);
    }

    match (req.method, req.path) {
        ("GET" | "HEAD", "/") | ("GET" | "HEAD", "/index.html") => {
            respond(sock, "200 OK", "text/html; charset=utf-8", INDEX.as_bytes()).await?;
        }
        ("GET", "/api/status") => {
            respond(
                sock,
                "200 OK",
                "application/json",
                status_json(id, client).as_bytes(),
            )
            .await?;
        }
        ("GET", "/api/blob") => {
            let size: usize = query_value(req.query, "size")
                .and_then(|v| v.parse().ok())
                .unwrap_or(1 << 20);
            let mut head = String::<200>::new();
            let _ = write!(
                head,
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {size}\r\n\
                 Cache-Control: no-store\r\nConnection: close\r\n\r\n"
            );
            write_all(sock, head.as_bytes()).await?;
            for (i, byte) in chunk.iter_mut().enumerate() {
                *byte = b'a' + (i % 26) as u8;
            }
            let start = Instant::now();
            let mut left = size;
            while left > 0 {
                let n = left.min(CHUNK);
                write_all(sock, &chunk[..n]).await?;
                left -= n;
            }
            match with_timeout(IO_TIMEOUT, sock.flush()).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => return Err("flush error"),
                Err(_) => return Err("flush timeout"),
            }
            let ms = start.elapsed().as_millis().max(1);
            let _ = write!(
                what,
                " {} bytes in {} ms, {} KiB/s",
                size,
                ms,
                size as u64 * 1000 / 1024 / ms
            );
        }
        ("PUT" | "POST", "/api/blob") => {
            let start = Instant::now();
            let mut got = body_have;
            while got < req.content_length {
                let n = read(sock, chunk, IO_TIMEOUT).await?;
                if n == 0 {
                    break;
                }
                got += n;
            }
            let ms = start.elapsed().as_millis().max(1);
            let mut body = String::<128>::new();
            let _ = write!(body, "{{\"bytes\":{got},\"device_ms\":{ms}}}");
            respond(sock, "200 OK", "application/json", body.as_bytes()).await?;
            let _ = write!(
                what,
                " {} bytes in {} ms, {} KiB/s",
                got,
                ms,
                got as u64 * 1000 / 1024 / ms
            );
        }
        _ => {
            respond(sock, "404 Not Found", "text/plain", b"not found\n").await?;
        }
    }
    Ok(what)
}

#[embassy_executor::task(pool_size = WORKERS)]
pub async fn http_task(stack: Stack<'static>, id: &'static Identity, b: &'static mut Buffers) -> ! {
    let Buffers {
        rx,
        tx,
        header,
        chunk,
    } = b;
    loop {
        let mut sock = TcpSocket::new(stack, &mut rx[..], &mut tx[..]);
        sock.set_timeout(Some(Duration::from_secs(10)));
        if sock.accept(80).await.is_err() {
            continue;
        }
        let client = sock.remote_endpoint().map(|e| e.addr);
        let result = serve(&mut sock, header, chunk, id, client).await;
        let n = HTTP_REQUESTS.fetch_add(1, Ordering::Relaxed) + 1;
        let after = since_configured_ms().unwrap_or(0);
        match (result, client) {
            (Ok(what), Some(c)) => {
                say!(
                    "HTTP #{} {} from {} ({} ms after USB configured)",
                    n,
                    what.as_str(),
                    c,
                    after
                )
            }
            (Ok(what), None) => say!("HTTP #{} {}", n, what.as_str()),
            (Err(why), _) => say!("HTTP #{} failed: {}", n, why),
        }
        sock.close();
        let _ = with_timeout(CLOSE_TIMEOUT, sock.flush()).await;
        sock.abort();
        let _ = with_timeout(CLOSE_TIMEOUT, sock.flush()).await;
    }
}
