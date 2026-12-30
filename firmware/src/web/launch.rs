//! The launch drive (USB-1 to USB-51): a small read-only USB mass-storage
//! volume labelled `SPORK`, generated sector by sector from snapshots of
//! the board's state (`spork_launch`).
//!
//! Core 1 runs the bulk-only transport with the command set of
//! `spork_msc`, the change cycles of USB-32 and the sectors of the
//! snapshot layout, `README.TXT`, `OPEN-SPORK.html` and `LOG-TAIL.TXT`;
//! the log ring is copied under a critical section, as the console does.
//! Core 0 renders the files whose source it owns (`drive_files`), between
//! SCSI commands. While it copies a device in initiator mode, core 1
//! writes the copy's progress as `STATUS.TXT`.

use core::sync::atomic::Ordering;

use embassy_rp::peripherals::USB;
use embassy_rp::usb::Driver;
use embassy_time::{Duration, Instant, with_deadline};
use embassy_usb::control::{InResponse, OutResponse, Recipient, Request, RequestType};
use embassy_usb::driver::{Endpoint, EndpointError, EndpointIn, EndpointOut};
use embassy_usb::types::{InterfaceNumber, StringIndex};
use embassy_usb::{Builder, Handler};
use heapless::Vec;
use spork_launch::{
    BECOMING_READY, Fresh, Gate, Kind, Layout, MAX_FILES, SECTOR, Sector, Sink, Spec, Stamp,
    Stamps, TOTAL_SECTORS, UNREADABLE, idle_stamp, pad, serial,
};
use spork_msc::{
    Blocks, Cbw, Identity as MscIdentity, Lun, Msc, Plan, REPLY_MAX, Status, Transfer, csw,
    transfer,
};
use static_cell::StaticCell;

use super::Identity;
use super::drive_files::{self, Context, Done, Job, Measured};
use crate::say;

type UsbDriver = Driver<'static, USB>;
type EpIn = <UsbDriver as embassy_usb::driver::Driver<'static>>::EndpointIn;
type EpOut = <UsbDriver as embassy_usb::driver::Driver<'static>>::EndpointOut;

const PACKET: usize = 64;

/// Most bytes of `LOG-TAIL.TXT` (USB-16).
#[cfg(feature = "rp2350")]
const LOG_TAIL: u64 = 16 * 1024;
#[cfg(feature = "rp2040")]
const LOG_TAIL: u64 = 4 * 1024;

/// Time core 0 has for a job before the command fails (USB-50).
const CORE0_WAIT: Duration = Duration::from_secs(5);
/// Size of a `STATUS.TXT` whose snapshot is taken during a copy.
const COPY_STATUS: u32 = 1024;
/// How often the transport looks for changes of the board's state.
const WATCH: Duration = Duration::from_millis(250);

/// The USB network link serves the web interface (WEB-20, WEB-25).
fn usb_link() -> bool {
    #[cfg(feature = "rp2350")]
    return true;
    #[cfg(feature = "rp2040")]
    return crate::region::now() == crate::region::Use::Usb;
}

/// The address `OPEN-SPORK.html` opens (USB-11): the USB link's, else
/// the WiFi address of a joined network; `None` for the offline page.
fn web_address(id: &Identity) -> Option<core::net::Ipv4Addr> {
    if usb_link() {
        Some(id.device_ip)
    } else {
        crate::wifi::report::address()
    }
}

/// `OPEN-SPORK.html` that forwards the browser to `ip` (USB-11, WEB-45).
fn open_page(w: &mut impl core::fmt::Write, id: &Identity, ip: core::net::Ipv4Addr) {
    let _ = write!(
        w,
        "<!doctype html>\r\n<html lang=\"en\"><head><meta charset=\"utf-8\">\r\n\
         <title>spork</title>\r\n\
         <meta http-equiv=\"refresh\" content=\"0; url=http://{ip}/\">\r\n\
         </head><body style=\"font-family: system-ui, sans-serif\">\r\n\
         <p>Opening the spork web interface at <a href=\"http://{ip}/\">http://{ip}/</a>.</p>\r\n\
         <p>The device also answers at <a href=\"http://{name}.local/\">http://{name}.local/</a>.</p>\r\n\
         </body></html>\r\n",
        name = id.unique_name.as_str(),
    );
}

fn describe(k: Kind) -> &'static str {
    match k {
        Kind::Readme => "this text",
        Kind::Open => "opens the web interface, or explains the console",
        Kind::Status => "the board's status",
        Kind::Board => "the board configuration, secrets left out",
        Kind::CardToml | Kind::CardIni => "the SD card's configuration",
        Kind::LogTail => "the newest lines of the log",
    }
}

/// `README.TXT` (USB-10) for a snapshot of `files`.
fn readme(w: &mut impl core::fmt::Write, id: &Identity, files: &[Kind]) {
    let _ = write!(
        w,
        "scsi-spork, a SCSI device emulator\r\n\
         Firmware {}, board {}\r\n\r\n\
         Reaching the board\r\n\r\n",
        env!("SPORK_VERSION"),
        id.unique_name.as_str(),
    );
    if usb_link() {
        let _ = write!(
            w,
            "  Web interface over USB: http://{}/\r\n\
             \x20   or http://{}.local/ or http://{}.local/\r\n",
            id.device_ip,
            id.unique_name.as_str(),
            id.hostname,
        );
    }
    let _ = w.write_str("  Web interface over WiFi: ");
    if !crate::wifi::report::urls(w, id.unique_name.as_str(), "\r\n    or ") {
        let _ = w.write_str("not connected");
    }
    let _ = w.write_str(if web_address(id).is_some() {
        "\r\n  OPEN-SPORK.html on this drive opens the web interface.\r\n"
    } else {
        "\r\n  OPEN-SPORK.html on this drive explains the console and writes a\r\n\
         \x20   board configuration file for the SD card.\r\n"
    });
    let _ = w.write_str(
        "\
         \x20 Serial console: /dev/cu.usbmodem... on macOS, COMn on Windows,\r\n\
         \x20   /dev/ttyACMn on Linux. The key h lists the keys; the line\r\n\
         \x20   commands :help, :board and :set show and change the board\r\n\
         \x20   configuration.\r\n\r\n\
         Files on this drive\r\n\r\n",
    );
    for &k in files {
        let _ = write!(w, "  {:<17} {}\r\n", k.name(), describe(k));
    }
    let _ = w.write_str(
        "\r\nThe files are a snapshot. The board refreshes them after changes:\r\n\
         the drive is away for two seconds and comes back with the new files.\r\n\r\n\
         This drive is read-only. Change the configuration through the web\r\n\
         interface, the console `:` commands, or by putting\r\n\
         `spork-board-import.toml` or `spork.toml` on the SD card.\r\n",
    );
}

/// The kinds of the files of `layout`.
fn kinds(layout: &Layout) -> Vec<Kind, MAX_FILES> {
    layout.files().map(|e| e.kind).collect()
}

/// The size and hash of a text.
fn measure(f: impl FnOnce(&mut Sink<'static>)) -> (u32, u32) {
    let mut s = Sink::measure();
    f(&mut s);
    (s.len(), s.hash())
}

/// Runs `job` on core 0; `None` when it is not done in time (USB-50).
async fn ask(job: Job) -> Option<Done> {
    let n = drive_files::next_job();
    let deadline = Instant::now() + CORE0_WAIT;
    drive_files::lend(n);
    let done = async {
        with_deadline(deadline, drive_files::JOBS.send((n, job)))
            .await
            .ok()?;
        loop {
            match with_deadline(deadline, drive_files::DONE.wait()).await {
                Ok((m, d)) if m == n => return Some(d),
                // The answer to a job given up on.
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    }
    .await;
    drive_files::take_back();
    done
}

/// A snapshot (USB-30) with what its rendering needs.
#[derive(Clone, Copy)]
struct Snap {
    layout: Layout,
    /// The log ring's range of `LOG-TAIL.TXT`.
    log: (u64, u64),
    /// What core 0 renders with: the uptime in `STATUS.TXT`, the cut of
    /// the card file.
    cx: Context,
    /// The address `OPEN-SPORK.html` forwards to; `None` for the offline
    /// page.
    open: Option<core::net::Ipv4Addr>,
}

struct State {
    id: &'static Identity,
    snap: Option<Snap>,
    snapshots: u32,
    stamps: Stamps,
    fresh: Fresh,
    /// The board's state at the last look, and when to look again.
    seen: Option<u32>,
    next_watch: Instant,
    /// Core 0 copies a device and renders no files (USB-50).
    copying: bool,
}

impl State {
    /// The board's state: core 0's part and the WiFi URLs (USB-31).
    fn board_state(&self) -> u32 {
        let (_, urls) = measure(|s| {
            crate::wifi::report::urls(s, self.id.unique_name.as_str(), " ");
        });
        drive_files::STATE.load(Ordering::Relaxed) ^ urls.rotate_left(7)
    }

    /// Holds the change cycles while a copy runs; its end makes one due,
    /// so `STATUS.TXT` holds the whole status again.
    fn follow_copy(&mut self) {
        let copying = crate::initiator::busy();
        if self.copying && !copying {
            self.fresh.mark_due();
        }
        self.copying = copying;
        self.fresh.hold(copying);
    }

    /// Makes a change cycle due when the board's state changed.
    fn watch(&mut self) {
        let now = Instant::now();
        if now < self.next_watch {
            return;
        }
        self.next_watch = now + WATCH;
        let h = self.board_state();
        if self.seen != Some(h) {
            self.seen = Some(h);
            self.fresh.mark_due();
        }
    }

    async fn snapshot(&mut self) {
        self.snapshots = self.snapshots.wrapping_add(1);
        self.seen = Some(self.board_state());
        let uptime_ms = Instant::now().as_millis();
        let open = web_address(self.id);
        let measured = if self.copying {
            None
        } else {
            match ask(Job::Measure {
                uptime_ms,
                offline: open.is_none(),
            })
            .await
            {
                Some(Done::Measured(m)) => Some(m),
                _ => None,
            }
        };
        if measured.is_none() {
            // Core 0 was busy: the next cycle fills in its files.
            self.fresh.mark_due();
        }
        let card = measured.and_then(|m: Measured| m.card);
        let log = crate::textlog::tail_range(LOG_TAIL);
        let mut files: Vec<Kind, MAX_FILES> = Vec::new();
        let _ = files.push(Kind::Readme);
        if open.is_some() || measured.is_some_and(|m| m.offline.is_some()) {
            let _ = files.push(Kind::Open);
        }
        if measured.is_some() || self.copying {
            let _ = files.push(Kind::Status);
        }
        if measured.is_some() {
            let _ = files.push(Kind::Board);
        }
        if let Some(c) = card {
            let _ = files.push(c.kind);
        }
        let _ = files.push(Kind::LogTail);

        let now = crate::clock::stamp().map(|s| Stamp {
            date: s.date,
            time: s.time,
        });
        let build =
            crate::clock::commit_stamp().map_or((2026 - 1980) << 9 | 1 << 5 | 1, |s| s.date);
        let idle = idle_stamp(build, self.snapshots);
        let mut specs: Vec<Spec, MAX_FILES> = Vec::new();
        for &k in files.iter() {
            let (size, hash) = match (k, measured) {
                (Kind::Readme, _) => measure(|s| readme(s, self.id, &files)),
                (
                    Kind::Open,
                    Some(Measured {
                        offline: Some(o), ..
                    }),
                ) if open.is_none() => o,
                (Kind::Open, _) => match open {
                    Some(ip) => measure(|s| open_page(s, self.id, ip)),
                    None => (0, 0),
                },
                (Kind::Status, Some(m)) => m.status,
                (Kind::Status, None) => (COPY_STATUS, uptime_ms as u32),
                (Kind::Board, Some(m)) => m.board,
                (Kind::CardToml | Kind::CardIni, _) => card.map_or((0, 0), |c| (c.size, c.hash)),
                (Kind::LogTail, _) => ((log.1 - log.0) as u32, log.1 as u32),
                _ => (0, 0),
            };
            let stamp = self.stamps.stamp(k, size, hash, now, idle);
            let _ = specs.push(Spec {
                kind: k,
                size,
                stamp,
            });
        }
        let layout = Layout::new(
            serial(self.id.chip_id as u16, self.snapshots),
            now.unwrap_or(idle),
            &specs,
        );
        self.snap = Some(Snap {
            layout,
            log,
            cx: Context {
                uptime_ms,
                cut: card.and_then(|c| c.cut),
            },
            open,
        });
        say!("launch drive: snapshot {}", self.snapshots);
    }

    /// Sector `lba` of the current snapshot into the drive's sector
    /// buffer; `false` when core 0 did not deliver it in time.
    async fn sector(&self, lba: u32) -> bool {
        // SAFETY: core 1 owns the buffer outside `ask`, and the
        // references end before it.
        let buf = || unsafe { drive_files::SECTOR.core1() };
        let Some(snap) = self.snap.as_ref() else {
            buf().fill(0);
            return true;
        };
        let Sector::File { kind, offset, size } = snap.layout.sector(lba, buf()) else {
            return true;
        };
        let rendered = match (kind, snap.open) {
            (Kind::Readme, _) => {
                let files = kinds(&snap.layout);
                let mut s = Sink::window(buf(), offset);
                readme(&mut s, self.id, &files);
                s.len()
            }
            (Kind::Open, Some(ip)) => {
                let mut s = Sink::window(buf(), offset);
                open_page(&mut s, self.id, ip);
                s.len()
            }
            (Kind::LogTail, _) => {
                let (start, end) = snap.log;
                let from = start + u64::from(offset);
                let n = end.saturating_sub(from).min(SECTOR as u64) as usize;
                crate::textlog::copy_at(from, &mut buf()[..n]);
                offset + n as u32
            }
            (Kind::Status, _) if self.copying => {
                let mut s = Sink::window(buf(), offset);
                crate::initiator::status_text(&mut s);
                s.len()
            }
            _ if self.copying => return false,
            (kind, _) => match ask(Job::Render {
                kind,
                offset,
                cx: snap.cx,
            })
            .await
            {
                Some(Done::Rendered(n)) => n,
                _ => return false,
            },
        };
        pad(buf(), offset, rendered, size);
        true
    }
}

/// Answers the bulk-only transport's class requests on the control pipe.
struct Control {
    iface: InterfaceNumber,
    name: StringIndex,
}

const REQ_GET_MAX_LUN: u8 = 0xfe;
const REQ_BULK_ONLY_RESET: u8 = 0xff;

impl Control {
    fn ours(&self, req: &Request) -> bool {
        (req.request_type, req.recipient, req.index)
            == (
                RequestType::Class,
                Recipient::Interface,
                self.iface.0 as u16,
            )
    }
}

impl Handler for Control {
    fn get_string(&mut self, index: StringIndex, _lang_id: u16) -> Option<&str> {
        (index == self.name).then_some("scsi-spork drive")
    }

    fn control_out(&mut self, req: Request, _data: &[u8]) -> Option<OutResponse> {
        if !self.ours(&req) {
            return None;
        }
        match req.request {
            REQ_BULK_ONLY_RESET => {
                say!("launch drive: bulk-only reset");
                Some(OutResponse::Accepted)
            }
            _ => Some(OutResponse::Rejected),
        }
    }

    fn control_in<'a>(&'a mut self, req: Request, buf: &'a mut [u8]) -> Option<InResponse<'a>> {
        if !self.ours(&req) {
            return None;
        }
        match req.request {
            REQ_GET_MAX_LUN => {
                buf[0] = 0;
                Some(InResponse::Accepted(&buf[..1]))
            }
            _ => Some(InResponse::Rejected),
        }
    }
}

pub struct LaunchDrive {
    ep_in: EpIn,
    ep_out: EpOut,
    id: &'static Identity,
}

impl LaunchDrive {
    /// Adds the mass-storage interface to the composite device.
    pub fn new(builder: &mut Builder<'static, UsbDriver>, id: &'static Identity) -> Self {
        static CONTROL: StaticCell<Control> = StaticCell::new();

        // Mass storage, SCSI transparent command set, bulk-only transport.
        let mut func = builder.function(0x08, 0x06, 0x50);
        let mut iface = func.interface();
        let number = iface.interface_number();
        let name = iface.string();
        let mut alt = iface.alt_setting(0x08, 0x06, 0x50, Some(name));
        let ep_out = alt.endpoint_bulk_out(None, PACKET as u16);
        let ep_in = alt.endpoint_bulk_in(None, PACKET as u16);
        drop(func);
        builder.handler(CONTROL.init(Control {
            iface: number,
            name,
        }));

        drive_files::IDENTITY.store(core::ptr::from_ref(id).cast_mut(), Ordering::Relaxed);
        LaunchDrive { ep_in, ep_out, id }
    }

    /// Ends a data-in phase of `sent` bytes short of `host`: a
    /// zero-length packet when the last one was full.
    async fn end_in(&mut self, sent: u32, host: u32) -> Result<(), EndpointError> {
        if sent < host && sent % PACKET as u32 == 0 {
            self.ep_in.write(&[]).await?;
        }
        Ok(())
    }

    /// Reads and drops `len` bytes of host data.
    async fn discard(&mut self, mut len: u32) -> Result<(), EndpointError> {
        let mut pkt = [0u8; PACKET];
        while len > 0 {
            let n = self.ep_out.read(&mut pkt).await?;
            len = len.saturating_sub(n as u32);
            if n < PACKET {
                break;
            }
        }
        Ok(())
    }

    /// The sectors of `b`: the bytes sent and whether every sector came.
    async fn read(&mut self, b: Blocks, st: &mut State) -> Result<(u32, bool), EndpointError> {
        for i in 0..b.count {
            if !st.sector(b.lba as u32 + i).await {
                return Ok((i * SECTOR as u32, false));
            }
            // SAFETY: core 1 owns the buffer until its next `ask`.
            let sector = unsafe { drive_files::SECTOR.core1() };
            for p in sector.chunks(PACKET) {
                self.ep_in.write(p).await?;
            }
        }
        Ok((b.count * SECTOR as u32, true))
    }

    async fn transaction(&mut self, msc: &mut Msc<1>, st: &mut State) -> Result<(), EndpointError> {
        // The packet and the reply go into the sector buffer, which core
        // 1 owns between its jobs (USB-51).
        // SAFETY: no job of core 0 is out; the reference ends before one.
        let pkt = unsafe { drive_files::SECTOR.core1() };
        let n = self.ep_out.read(&mut pkt[..PACKET]).await?;
        let Some(cbw) = Cbw::parse(&pkt[..n]) else {
            return Ok(());
        };
        st.follow_copy();
        if st.snap.is_none() {
            // The first snapshot, at USB start (USB-31).
            st.snapshot().await;
        }
        st.watch();
        let now = Instant::now().as_millis();
        let mut gate = st.fresh.gate(&cbw.cb, now);
        if gate == Gate::Snapshot {
            st.snapshot().await;
            st.fresh.snapped();
            gate = st.fresh.gate(&cbw.cb, now);
        }
        // SAFETY: as above; a read renders its sectors after the reply
        // is no longer used.
        let reply = unsafe { &mut drive_files::SECTOR.core1()[..REPLY_MAX] };
        let plan = match gate {
            Gate::Pass => msc.command(&cbw, reply),
            Gate::Fail(s) => msc.reject(cbw.lun, s),
            Gate::Snapshot => msc.reject(cbw.lun, BECOMING_READY),
        };
        let host = cbw.length;
        let (residue, status) = match transfer(&cbw, &plan) {
            Transfer::Phase { pad } => {
                if cbw.to_host {
                    self.end_in(0, pad).await?;
                } else {
                    self.discard(pad).await?;
                }
                (pad, Status::PhaseError)
            }
            Transfer::Move { .. } => {
                let (moved, ok) = match plan {
                    Plan::DataIn(len) => {
                        self.ep_in.write(&reply[..len]).await?;
                        (len as u32, true)
                    }
                    Plan::Read(b) => self.read(b, st).await?,
                    // The LUN is read-only: Msc fails every write.
                    Plan::Write(_) | Plan::NoData | Plan::Fail => (0, true),
                };
                if cbw.to_host {
                    self.end_in(moved, host).await?;
                } else if moved < host {
                    self.discard(host - moved).await?;
                }
                let status = msc.finish(cbw.lun, &plan, ok);
                if !ok {
                    // Hosts retry a unit becoming ready; during a copy the
                    // reader gets the error at once (USB-50).
                    st.follow_copy();
                    msc.reject(
                        cbw.lun,
                        if st.copying {
                            UNREADABLE
                        } else {
                            BECOMING_READY
                        },
                    );
                }
                (host - moved, status)
            }
        };
        self.ep_in.write(&csw(cbw.tag, residue, status)).await
    }
}

#[embassy_executor::task]
pub async fn launch_task(mut drive: LaunchDrive) -> ! {
    let mut st = State {
        id: drive.id,
        snap: None,
        snapshots: 0,
        stamps: Stamps::new(),
        fresh: Fresh::new(),
        seen: None,
        next_watch: Instant::now(),
        copying: false,
    };
    loop {
        drive.ep_out.wait_enabled().await;
        // A reset or reconnect brings an ejected medium back (USB-33).
        st.fresh.reset();
        let mut msc = Msc::<1>::new(
            &[Lun {
                block_size: SECTOR as u32,
                blocks: u64::from(TOTAL_SECTORS),
                read_only: true,
            }],
            MscIdentity {
                vendor: b"SPORK",
                product: b"scsi-spork drive",
                revision: env!("SPORK_VERSION").as_bytes(),
                removable: true,
            },
        );
        say!("launch drive: ready");
        while drive.transaction(&mut msc, &mut st).await.is_ok() {}
    }
}
