//! Printers (PRN-1 to PRN-13): the spool slot on the card that all
//! printer targets share, and their log lines.

use embassy_time::Instant;
use spork_disk::ImageStore as _;
use spork_fs::{TapeFileStore, Volume};
use spork_printer::{Events, Spool, SpoolError};

use crate::cell::Core0Cell;
use crate::storage::{SdHandle, SharedCard};
use crate::textlog::{log_info, log_warn};

/// Extents of the open spool file. A file the card fragments into more
/// pieces fails with a logged write error; 8 keeps the slot small, and
/// the code of 8-extent files exists already.
const EXTENTS: usize = 8;

/// The open spool file and its printer (PRN-12), shared by every printer
/// target; only core 0's bus loop uses it.
struct Slot {
    card: Option<&'static SharedCard>,
    file: Option<TapeFileStore<SdHandle, EXTENTS>>,
    /// The open file's path, for its removal (PRN-9).
    path: heapless::Vec<u8, 24>,
    len: u64,
    owner: Option<u8>,
}

static SLOT: Core0Cell<Slot> = Core0Cell::new(Slot {
    card: None,
    file: None,
    path: heapless::Vec::new(),
    len: 0,
    owner: None,
});

/// The spool of a printer target.
pub struct CardSpool;

/// The ID character of `/PR<n>` (`A` for ID 10, PRN-1).
pub fn dir_char(id: u8) -> u8 {
    match char::from_digit(u32::from(id), 36) {
        Some(c) => c.to_ascii_uppercase() as u8,
        None => b'0',
    }
}

fn dir_path(dir: u8) -> [u8; 4] {
    [b'/', b'P', b'R', dir]
}

async fn volume(s: &Slot) -> Result<(Volume, SdHandle), SpoolError> {
    let card = s.card.ok_or(SpoolError)?;
    let mut h = SdHandle(card);
    let vol = Volume::mount(&mut h).await.map_err(|_| SpoolError)?;
    Ok((vol, h))
}

/// The spool directory `/PR<dir>`, made when missing (PRN-1).
#[inline(never)]
pub fn prepare(card: &'static SharedCard, vol: &Volume, dir: u8) {
    SLOT.with(|s| s.card = Some(card));
    let mut h = SdHandle(card);
    let path = dir_path(dir);
    // Runs to its end here, so its state is not part of the card load's
    // future (and with it the main task's).
    let made = embassy_futures::block_on(async {
        matches!(vol.lookup(&mut h, &path).await, Ok(Some(_)))
            || vol.make_dir(&mut h, b"/", &path[1..]).await.is_ok()
    });
    if !made {
        log_warn!(
            "Printer: the spool folder /PR{} cannot be made",
            char::from(dir)
        );
    }
}

// The card operations run to their end in functions of their own, with
// `block_on`: the printer's future, part of the bus loop's, then holds
// none of their state (they take milliseconds, between bus phases).
impl Spool for CardSpool {
    async fn next_number(&mut self, dir: u8) -> Result<u32, SpoolError> {
        next_number(dir)
    }

    async fn create(&mut self, dir: u8, number: u32) -> Result<(), SpoolError> {
        create(dir, number)
    }

    async fn append(&mut self, data: &[u8]) -> Result<(), SpoolError> {
        append(data)
    }

    async fn close(&mut self) -> Result<(), SpoolError> {
        close()
    }

    async fn delete(&mut self) -> Result<(), SpoolError> {
        delete()
    }

    fn owner(&self) -> Option<u8> {
        SLOT.with(|s| s.owner)
    }

    fn set_owner(&mut self, id: Option<u8>) {
        SLOT.with(|s| s.owner = id);
    }

    fn now_ms(&self) -> u64 {
        Instant::now().as_millis()
    }
}

/// The first free number of `/PR<dir>` (PRN-4).
#[inline(never)]
fn next_number(dir: u8) -> Result<u32, SpoolError> {
    SLOT.with(|s| embassy_futures::block_on(next_number_in(s, dir)))
}

async fn next_number_in(s: &Slot, dir: u8) -> Result<u32, SpoolError> {
    {
        let (vol, mut h) = volume(s).await?;
        let path = dir_path(dir);
        let d = match vol.open_dir(&mut h, &path).await {
            Ok(d) => d,
            Err(_) => {
                vol.make_dir(&mut h, b"/", &path[1..])
                    .await
                    .map_err(|_| SpoolError)?;
                return Ok(0);
            }
        };
        let mut it = d.iter();
        let mut name = [0u8; 64];
        let mut next = 0u32;
        loop {
            let e = match it.next(&vol, &mut h, &mut name).await {
                Ok(Some(e)) => e,
                Ok(None) => break,
                Err(spork_fs::Error::NameTooLong) => continue,
                Err(_) => return Err(SpoolError),
            };
            let n = &name[..e.name_len];
            if n.len() >= 10 && n[..6].eq_ignore_ascii_case(b"print_") {
                let digits = &n[6..10];
                if digits.iter().all(u8::is_ascii_digit) {
                    let v = digits
                        .iter()
                        .fold(0u32, |a, &d| a * 10 + u32::from(d - b'0'));
                    next = next.max(v + 1);
                }
            }
        }
        Ok(next)
    }
}

/// Creates `/PR<dir>/print_<number>.bin` as the open file.
#[inline(never)]
fn create(dir: u8, number: u32) -> Result<(), SpoolError> {
    SLOT.with(|s| embassy_futures::block_on(create_in(s, dir, number)))
}

async fn create_in(s: &mut Slot, dir: u8, number: u32) -> Result<(), SpoolError> {
    {
        let (vol, mut h) = volume(s).await?;
        let mut name: heapless::Vec<u8, 16> = heapless::Vec::new();
        let _ = name.extend_from_slice(b"print_");
        for d in [1000, 100, 10, 1] {
            let _ = name.push(b'0' + (number / d % 10) as u8);
        }
        let _ = name.extend_from_slice(b".bin");
        let created = vol
            .create_file(&mut h, &dir_path(dir), &name, 0)
            .await
            .map_err(|_| SpoolError)?;
        let file = TapeFileStore::open(&vol, h, created.entry)
            .await
            .map_err(|_| SpoolError)?;
        s.path.clear();
        let _ = s.path.extend_from_slice(&dir_path(dir));
        let _ = s.path.push(b'/');
        let _ = s.path.extend_from_slice(&name);
        s.file = Some(file);
        s.len = 0;
        Ok(())
    }
}

#[inline(never)]
fn append(data: &[u8]) -> Result<(), SpoolError> {
    SLOT.with(|s| {
        embassy_futures::block_on(async {
            let f = s.file.as_mut().ok_or(SpoolError)?;
            f.write(s.len, data).await.map_err(|_| SpoolError)?;
            s.len += data.len() as u64;
            Ok(())
        })
    })
}

#[inline(never)]
fn close() -> Result<(), SpoolError> {
    SLOT.with(|s| {
        embassy_futures::block_on(async {
            match s.file.take() {
                Some(mut f) => f.flush().await.map_err(|_| SpoolError),
                None => Ok(()),
            }
        })
    })
}

#[inline(never)]
fn delete() -> Result<(), SpoolError> {
    SLOT.with(|s| {
        s.file = None;
        embassy_futures::block_on(async {
            let (vol, mut h) = volume(s).await?;
            vol.remove(&mut h, &s.path).await.map_err(|_| SpoolError)
        })
    })
}

/// The printer's log lines.
pub struct PrinterLog;

impl Events for PrinterLog {
    fn paper(&mut self, id: u8, name: &'static str) {
        log_info!("SCSI ID {}: page setup for {}", id, name);
    }

    fn printed(&mut self, id: u8, number: u32) {
        log_info!(
            "SCSI ID {}: page printed into /PR{}/print_{:04}.bin",
            id,
            char::from_digit(u32::from(id), 36).map_or('?', |c| c.to_ascii_uppercase()),
            number
        );
    }

    fn spool_failed(&mut self, id: u8) {
        log_warn!("SCSI ID {}: writing the spool file failed", id);
    }
}
