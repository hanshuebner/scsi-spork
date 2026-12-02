//! Launch drive: a small read-only USB mass-storage volume labelled `SPORK`
//! (WEB-45).
//!
//! The volume is generated from the device identity at start-up and holds
//! `OPEN-SPORK.html`, which forwards the browser to the device's `http://`
//! address, and `README.TXT` with the URLs. It is a FAT12 volume without a
//! partition table, served through the USB bulk-only transport with the
//! SCSI commands that macOS, Linux and Windows send to a removable disk.
//! Writes are refused with DATA PROTECT, and MODE SENSE reports the medium
//! as write-protected, so hosts mount it read-only.

use core::fmt::Write as _;
use core::sync::atomic::{AtomicU32, Ordering};

use embassy_rp::peripherals::USB;
use embassy_rp::usb::Driver;
use embassy_usb::control::{InResponse, OutResponse, Recipient, Request, RequestType};
use embassy_usb::driver::{Endpoint, EndpointError, EndpointIn, EndpointOut};
use embassy_usb::types::{InterfaceNumber, StringIndex};
use embassy_usb::{Builder, Handler};
use heapless::String;
use static_cell::StaticCell;

use super::Identity;
use crate::say;

type UsbDriver = Driver<'static, USB>;
type EpIn = <UsbDriver as embassy_usb::driver::Driver<'static>>::EndpointIn;
type EpOut = <UsbDriver as embassy_usb::driver::Driver<'static>>::EndpointOut;

/// Sectors read by the host.
pub static SECTORS_READ: AtomicU32 = AtomicU32::new(0);

const PACKET: usize = 64;
const SECTOR: usize = 512;

// Volume layout: boot sector, two FATs, one root directory sector, data.
const TOTAL_SECTORS: u32 = 2048;
const FAT_SECTORS: u32 = 6;
const FAT_START: u32 = 1;
const ROOT_LBA: u32 = FAT_START + 2 * FAT_SECTORS;
const DATA_LBA: u32 = ROOT_LBA + 1;
const FIRST_CLUSTER: u16 = 2;

/// 2026-01-01 12:00 in FAT date and time format.
const FAT_DATE: u16 = ((2026 - 1980) << 9) | (1 << 5) | 1;
const FAT_TIME: u16 = 12 << 11;

const HTML_LONG_NAME: &str = "OPEN-SPORK.html";
const HTML_SHORT_NAME: &[u8; 11] = b"OPEN-S~1HTM";
const README_SHORT_NAME: &[u8; 11] = b"README  TXT";

struct File {
    data: &'static [u8],
    first_cluster: u16,
}

impl File {
    fn clusters(&self) -> u16 {
        self.data.len().div_ceil(SECTOR).max(1) as u16
    }
}

/// The generated volume.
pub struct Volume {
    id: &'static Identity,
    volume_id: u32,
    root: [u8; SECTOR],
    files: [File; 2],
}

fn put16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn fat12_set(fat: &mut [u8], n: usize, v: u16) {
    let at = n * 3 / 2;
    if n % 2 == 0 {
        fat[at] = v as u8;
        fat[at + 1] = (fat[at + 1] & 0xf0) | ((v >> 8) as u8 & 0x0f);
    } else {
        fat[at] = (fat[at] & 0x0f) | ((v as u8 & 0x0f) << 4);
        fat[at + 1] = (v >> 4) as u8;
    }
}

fn short_entry(e: &mut [u8], name: &[u8; 11], attr: u8, cluster: u16, size: u32) {
    e[..11].copy_from_slice(name);
    e[11] = attr;
    put16(e, 14, FAT_TIME);
    put16(e, 16, FAT_DATE);
    put16(e, 18, FAT_DATE);
    put16(e, 22, FAT_TIME);
    put16(e, 24, FAT_DATE);
    put16(e, 26, cluster);
    put32(e, 28, size);
}

fn lfn_checksum(name: &[u8; 11]) -> u8 {
    name.iter().fold(0u8, |sum, &c| {
        (sum >> 1).wrapping_add(sum << 7).wrapping_add(c)
    })
}

/// Writes the long-name entries for `long` into `dir`, last part first as
/// FAT requires, and returns the number of entries written.
fn lfn_entries(dir: &mut [u8], long: &str, short: &[u8; 11]) -> usize {
    const POS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
    let chars = long.as_bytes();
    let count = chars.len().div_ceil(13);
    let sum = lfn_checksum(short);
    for part in 0..count {
        let e = &mut dir[(count - 1 - part) * 32..][..32];
        e[0] = (part as u8 + 1) | if part == count - 1 { 0x40 } else { 0 };
        e[11] = 0x0f;
        e[13] = sum;
        for (k, &pos) in POS.iter().enumerate() {
            let i = part * 13 + k;
            let c: u16 = match i.cmp(&chars.len()) {
                core::cmp::Ordering::Less => chars[i] as u16,
                core::cmp::Ordering::Equal => 0,
                core::cmp::Ordering::Greater => 0xffff,
            };
            put16(e, pos, c);
        }
    }
    count
}

impl Volume {
    fn new(id: &'static Identity, html: &'static [u8], readme: &'static [u8]) -> Self {
        let html_file = File {
            data: html,
            first_cluster: FIRST_CLUSTER,
        };
        let readme_file = File {
            data: readme,
            first_cluster: FIRST_CLUSTER + html_file.clusters(),
        };
        let mut v = Volume {
            id,
            volume_id: id.chip_id as u32,
            root: [0; SECTOR],
            files: [html_file, readme_file],
        };

        let mut label = [b' '; 11];
        label[..5].copy_from_slice(b"SPORK");
        short_entry(&mut v.root[0..32], &label, 0x08, 0, 0);
        let n = lfn_entries(&mut v.root[32..], HTML_LONG_NAME, HTML_SHORT_NAME);
        let at = 32 * (1 + n);
        short_entry(
            &mut v.root[at..at + 32],
            HTML_SHORT_NAME,
            0x01,
            v.files[0].first_cluster,
            html.len() as u32,
        );
        short_entry(
            &mut v.root[at + 32..at + 64],
            README_SHORT_NAME,
            0x01,
            v.files[1].first_cluster,
            readme.len() as u32,
        );
        v
    }

    fn boot_sector(&self, b: &mut [u8; SECTOR]) {
        b[0..3].copy_from_slice(&[0xeb, 0x3c, 0x90]);
        b[3..11].copy_from_slice(b"MSDOS5.0");
        put16(b, 11, SECTOR as u16);
        b[13] = 1; // sectors per cluster
        put16(b, 14, FAT_START as u16); // reserved sectors
        b[16] = 2; // FATs
        put16(b, 17, 16); // root directory entries: one sector
        put16(b, 19, TOTAL_SECTORS as u16);
        b[21] = 0xf8;
        put16(b, 22, FAT_SECTORS as u16);
        put16(b, 24, 32); // sectors per track
        put16(b, 26, 2); // heads
        b[36] = 0x80;
        b[38] = 0x29;
        put32(b, 39, self.volume_id);
        b[43..54].copy_from_slice(b"SPORK      ");
        b[54..62].copy_from_slice(b"FAT12   ");
        b[510] = 0x55;
        b[511] = 0xaa;
    }

    /// The FAT entry of cluster `c`: the next cluster of a file, or the
    /// end mark of its last cluster.
    fn fat_entry(&self, c: usize) -> u16 {
        if c < 2 {
            return [0xff8, 0xfff][c];
        }
        for f in &self.files {
            let first = f.first_cluster as usize;
            let last = first + f.clusters() as usize - 1;
            if (first..last).contains(&c) {
                return c as u16 + 1;
            }
            if c == last {
                return 0xfff;
            }
        }
        0
    }

    /// The first FAT sector (341 entries); the rest are zero.
    fn fat_sector(&self, b: &mut [u8; SECTOR]) {
        let last = self
            .files
            .iter()
            .map(|f| f.first_cluster + f.clusters())
            .max();
        for c in 0..usize::from(last.unwrap_or(2)) {
            fat12_set(b, c, self.fat_entry(c));
        }
    }

    fn read_sector(&self, lba: u32, b: &mut [u8; SECTOR]) {
        b.fill(0);
        match lba {
            0 => self.boot_sector(b),
            l if l < ROOT_LBA => {
                // The files' chains fit in the first FAT sector.
                if (l - FAT_START) % FAT_SECTORS == 0 {
                    self.fat_sector(b);
                }
            }
            ROOT_LBA => b.copy_from_slice(&self.root),
            l => {
                let cluster = (l - DATA_LBA) as usize + FIRST_CLUSTER as usize;
                for (i, f) in self.files.iter().enumerate() {
                    let first = f.first_cluster as usize;
                    if (first..first + f.clusters() as usize).contains(&cluster) {
                        // README is written when it is read, so it lists
                        // the WiFi URLs once the link has an address.
                        let readme;
                        let data = if i == 1 {
                            readme = readme_text(self.id);
                            &readme.as_bytes()[(cluster - first) * SECTOR..]
                        } else {
                            &f.data[(cluster - first) * SECTOR..]
                        };
                        let n = data.len().min(SECTOR);
                        b[..n].copy_from_slice(&data[..n]);
                    }
                }
            }
        }
    }
}

fn html_text(id: &Identity) -> String<1024> {
    let mut s = String::new();
    let _ = write!(
        s,
        "<!doctype html>\r\n<html lang=\"en\"><head><meta charset=\"utf-8\">\r\n\
         <title>spork</title>\r\n\
         <meta http-equiv=\"refresh\" content=\"0; url=http://{ip}/\">\r\n\
         </head><body style=\"font-family: system-ui, sans-serif\">\r\n\
         <p>Opening the spork web interface at <a href=\"http://{ip}/\">http://{ip}/</a>.</p>\r\n\
         <p>The device also answers at <a href=\"http://{name}.local/\">http://{name}.local/</a>.</p>\r\n\
         </body></html>\r\n",
        ip = id.device_ip,
        name = id.unique_name.as_str(),
    );
    s
}

/// Bytes of `README.TXT`: the text, padded with blank lines, so its size
/// stays when the WiFi URLs appear (USB-10).
const README_BYTES: usize = 1024;

fn readme_text(id: &Identity) -> String<README_BYTES> {
    let mut s = String::new();
    let _ = write!(
        s,
        "spork web interface\r\n\r\n\
         Open OPEN-SPORK.html from this drive, or one of these addresses\r\n\
         in a web browser, typed with http:// in front:\r\n\r\n\
         \x20 http://{}/\r\n\
         \x20 http://{}.local/\r\n\
         \x20 http://{}.local/\r\n",
        id.device_ip,
        id.unique_name.as_str(),
        id.hostname,
    );
    let mut wifi = String::<160>::new();
    if crate::wifi::report::urls(&mut wifi, id.unique_name.as_str(), "\r\n  ") {
        let _ = write!(s, "\r\nOver WiFi:\r\n\r\n  {}\r\n", wifi.as_str());
    }
    while s.len() + 2 <= README_BYTES {
        let _ = s.push_str("\r\n");
    }
    if s.len() < README_BYTES {
        let _ = s.push(' ');
    }
    s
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
    volume: &'static Volume,
}

impl LaunchDrive {
    /// Adds the mass-storage interface to the composite device and builds
    /// the volume for `id`.
    pub fn new(builder: &mut Builder<'static, UsbDriver>, id: &'static Identity) -> Self {
        static HTML: StaticCell<String<1024>> = StaticCell::new();
        static README: StaticCell<String<README_BYTES>> = StaticCell::new();
        static VOLUME: StaticCell<Volume> = StaticCell::new();
        static CONTROL: StaticCell<Control> = StaticCell::new();

        let html = HTML.init(html_text(id));
        let readme = README.init(readme_text(id));
        let volume = VOLUME.init(Volume::new(id, html.as_bytes(), readme.as_bytes()));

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

        LaunchDrive {
            ep_in,
            ep_out,
            volume,
        }
    }
}

#[derive(Clone, Copy)]
struct Sense {
    key: u8,
    asc: u8,
    ascq: u8,
}

const NO_SENSE: Sense = Sense {
    key: 0,
    asc: 0,
    ascq: 0,
};
const INVALID_OPCODE: Sense = Sense {
    key: 0x05,
    asc: 0x20,
    ascq: 0,
};
const INVALID_FIELD: Sense = Sense {
    key: 0x05,
    asc: 0x24,
    ascq: 0,
};
const LBA_OUT_OF_RANGE: Sense = Sense {
    key: 0x05,
    asc: 0x21,
    ascq: 0,
};
const WRITE_PROTECTED: Sense = Sense {
    key: 0x07,
    asc: 0x27,
    ascq: 0,
};

/// Data-in phase: packs bytes into packets and stops at the length the
/// host asked for.
struct DataIn {
    limit: u32,
    sent: u32,
    buf: [u8; PACKET],
    fill: usize,
}

impl DataIn {
    fn new(limit: u32) -> Self {
        DataIn {
            limit,
            sent: 0,
            buf: [0; PACKET],
            fill: 0,
        }
    }

    async fn push(&mut self, ep: &mut EpIn, mut data: &[u8]) -> Result<(), EndpointError> {
        while !data.is_empty() && self.sent + (self.fill as u32) < self.limit {
            let room = (PACKET - self.fill)
                .min(data.len())
                .min((self.limit - self.sent) as usize - self.fill);
            self.buf[self.fill..self.fill + room].copy_from_slice(&data[..room]);
            self.fill += room;
            data = &data[room..];
            if self.fill == PACKET {
                ep.write(&self.buf).await?;
                self.sent += PACKET as u32;
                self.fill = 0;
            }
        }
        Ok(())
    }

    /// Sends the last partial packet, or a zero-length packet when the
    /// data ends short on a packet boundary, and returns the residue.
    async fn finish(mut self, ep: &mut EpIn) -> Result<u32, EndpointError> {
        if self.fill > 0 {
            ep.write(&self.buf[..self.fill]).await?;
            self.sent += self.fill as u32;
            self.fill = 0;
        } else if self.sent < self.limit {
            ep.write(&[]).await?;
        }
        Ok(self.limit - self.sent)
    }
}

/// Result of one command: the bytes of a short data-in phase or a read
/// of sectors, and the sense to report.
enum Reply {
    NoData,
    Data([u8; 36], usize),
    Read { lba: u32, count: u32 },
    Write,
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn command(cb: &[u8; 16], sense: &Sense) -> Result<Reply, Sense> {
    let mut d = [0u8; 36];
    match cb[0] {
        // TEST UNIT READY, PREVENT ALLOW MEDIUM REMOVAL, START STOP UNIT,
        // VERIFY(10), SYNCHRONIZE CACHE(10)
        0x00 | 0x1e | 0x1b | 0x2f | 0x35 => Ok(Reply::NoData),
        // REQUEST SENSE
        0x03 => {
            d[0] = 0x70;
            d[2] = sense.key;
            d[7] = 10;
            d[12] = sense.asc;
            d[13] = sense.ascq;
            Ok(Reply::Data(d, 18.min(cb[4] as usize)))
        }
        // INQUIRY
        0x12 => {
            if cb[1] & 0x01 != 0 {
                return Err(INVALID_FIELD);
            }
            d[1] = 0x80; // removable
            d[2] = 0x04;
            d[3] = 0x02;
            d[4] = 31;
            d[8..16].copy_from_slice(b"SPORK   ");
            d[16..32].copy_from_slice(b"Launch drive    ");
            d[32..36].copy_from_slice(b"0.1 ");
            let alloc = u16::from_be_bytes([cb[3], cb[4]]) as usize;
            Ok(Reply::Data(d, 36.min(alloc)))
        }
        // MODE SENSE(6): header only, write-protected
        0x1a => {
            d[0] = 3;
            d[2] = 0x80;
            Ok(Reply::Data(d, 4.min(cb[4] as usize)))
        }
        // MODE SENSE(10): header only, write-protected
        0x5a => {
            d[1] = 6;
            d[3] = 0x80;
            let alloc = u16::from_be_bytes([cb[7], cb[8]]) as usize;
            Ok(Reply::Data(d, 8.min(alloc)))
        }
        // READ FORMAT CAPACITIES
        0x23 => {
            d[3] = 8;
            d[4..8].copy_from_slice(&TOTAL_SECTORS.to_be_bytes());
            d[8] = 0x02; // formatted media
            d[9..12].copy_from_slice(&(SECTOR as u32).to_be_bytes()[1..]);
            let alloc = u16::from_be_bytes([cb[7], cb[8]]) as usize;
            Ok(Reply::Data(d, 12.min(alloc)))
        }
        // READ CAPACITY(10)
        0x25 => {
            d[0..4].copy_from_slice(&(TOTAL_SECTORS - 1).to_be_bytes());
            d[4..8].copy_from_slice(&(SECTOR as u32).to_be_bytes());
            Ok(Reply::Data(d, 8))
        }
        // READ(10)
        0x28 => {
            let lba = be32(&cb[2..6]);
            let count = u16::from_be_bytes([cb[7], cb[8]]) as u32;
            if lba + count > TOTAL_SECTORS {
                return Err(LBA_OUT_OF_RANGE);
            }
            Ok(Reply::Read { lba, count })
        }
        // WRITE(10), WRITE(12), WRITE AND VERIFY(10)
        0x2a | 0xaa | 0x2e => Ok(Reply::Write),
        _ => Err(INVALID_OPCODE),
    }
}

async fn discard(ep: &mut EpOut, mut len: u32) -> Result<(), EndpointError> {
    let mut pkt = [0u8; PACKET];
    while len > 0 {
        let n = ep.read(&mut pkt).await?;
        len = len.saturating_sub(n as u32);
        if n < PACKET {
            break;
        }
    }
    Ok(())
}

impl LaunchDrive {
    async fn transaction(&mut self, sense: &mut Sense) -> Result<(), EndpointError> {
        let mut cbw = [0u8; PACKET];
        let n = self.ep_out.read(&mut cbw).await?;
        if n != 31 || cbw[0..4] != *b"USBC" {
            return Ok(());
        }
        let tag = [cbw[4], cbw[5], cbw[6], cbw[7]];
        let dlen = u32::from_le_bytes([cbw[8], cbw[9], cbw[10], cbw[11]]);
        let dir_in = cbw[12] & 0x80 != 0;
        let mut cb = [0u8; 16];
        cb.copy_from_slice(&cbw[15..31]);

        let reply = command(&cb, sense);
        let mut residue = dlen;
        let mut data_done = false;
        let mut failed = None;
        match reply {
            Ok(Reply::Data(d, len)) => {
                if cb[0] == 0x03 {
                    *sense = NO_SENSE;
                }
                if dir_in && dlen > 0 {
                    let mut out = DataIn::new(dlen);
                    out.push(&mut self.ep_in, &d[..len]).await?;
                    residue = out.finish(&mut self.ep_in).await?;
                    data_done = true;
                }
                if cb[0] == 0x12 || cb[0] == 0x25 {
                    say!("launch drive: SCSI {:02x}", cb[0]);
                }
            }
            Ok(Reply::Read { lba, count }) if dir_in => {
                let mut out = DataIn::new(dlen);
                let mut sector = [0u8; SECTOR];
                for l in lba..lba + count {
                    self.volume.read_sector(l, &mut sector);
                    out.push(&mut self.ep_in, &sector).await?;
                }
                residue = out.finish(&mut self.ep_in).await?;
                data_done = true;
                SECTORS_READ.fetch_add(count, Ordering::Relaxed);
            }
            Ok(Reply::Read { .. }) => failed = Some(INVALID_FIELD),
            Ok(Reply::NoData) => {}
            Ok(Reply::Write) => {
                say!("launch drive: write refused (write-protected)");
                failed = Some(WRITE_PROTECTED);
            }
            Err(s) => {
                say!("launch drive: SCSI {:02x} rejected", cb[0]);
                failed = Some(s);
            }
        }
        // Data the host sends to a command that takes none is read and dropped;
        // a data-in phase the command leaves empty ends with a short packet.
        if !data_done && dlen > 0 {
            if dir_in {
                DataIn::new(dlen).finish(&mut self.ep_in).await?;
            } else {
                discard(&mut self.ep_out, dlen).await?;
            }
        }
        let status = match failed {
            Some(s) => {
                *sense = s;
                1
            }
            None => {
                if cb[0] != 0x03 {
                    *sense = NO_SENSE;
                }
                0
            }
        };

        let mut csw = [0u8; 13];
        csw[0..4].copy_from_slice(b"USBS");
        csw[4..8].copy_from_slice(&tag);
        csw[8..12].copy_from_slice(&residue.to_le_bytes());
        csw[12] = status;
        self.ep_in.write(&csw).await
    }
}

#[embassy_executor::task]
pub async fn launch_task(mut drive: LaunchDrive) -> ! {
    let mut sense = NO_SENSE;
    loop {
        drive.ep_out.wait_enabled().await;
        say!("launch drive: ready");
        while drive.transaction(&mut sense).await.is_ok() {}
    }
}
