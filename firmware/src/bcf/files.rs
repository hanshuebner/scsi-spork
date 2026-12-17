//! The board configuration's files in the card's root (BCF-60 to BCF-71):
//! the export `spork-board.toml`, the import `spork-board-import.toml`
//! with its result files, the reset file `spork-board-reset` and the
//! backup `spork-board.old`. They run while the bus is free and leave the
//! card alone while a RAW mapping is presented (CFG-111).
//!
//! Their callers run them on the idle stack (`boot::on_idle_stack`, with
//! `block_on`): the file system and the parser need more stack than the
//! RP2350's main stack has.

use core::fmt::Write as _;

use spork_config::board::{BoardConfig, ExportInfo, ImportEvent};
use spork_fs::Volume;

use super::{SliceWriter, board, board_mut, buffers, changed, raw_active, saves};
use crate::cardfile;
use crate::storage::{CardState, SdHandle};
use crate::textlog::{log_info, log_warn};

const EXPORT: &[u8] = b"spork-board.toml";
const EXPORT_NEW: &[u8] = b"spork-board.new";
const OLD: &[u8] = b"spork-board.old";
const IMPORT: &[u8] = b"spork-board-import.toml";
const IMPORT_DONE: &[u8] = b"spork-board-import.done";
const IMPORT_REPORT: &[u8] = b"spork-board-import.txt";
const RESET: &[u8] = b"spork-board-reset";
const RESET_DONE: &[u8] = b"spork-board-reset.done";

/// The mounted card, when one with a file system is in the slot.
pub(super) async fn volume() -> Option<(Volume, SdHandle)> {
    let shared = super::card_handle()?;
    if !matches!(&*shared.borrow(), CardState::Ready(_)) {
        return None;
    }
    let mut dev = SdHandle(shared);
    let vol = Volume::mount(&mut dev).await.ok()?;
    Some((vol, dev))
}

/// Writes the export text into `buf`; its length.
fn export_text(buf: &mut [u8], c: &BoardConfig, secrets: bool) -> Result<usize, &'static str> {
    let info = ExportInfo {
        firmware: env!("SPORK_VERSION"),
        unique_name: super::unique_name(),
        saves: saves(),
    };
    let mut w = SliceWriter { buf, len: 0 };
    board::write_export(&mut w, c, crate::HW, &info, secrets)
        .map_err(|_| "the export text does not fit its buffer")?;
    Ok(w.len)
}

/// Writes the export of the board configuration without the values of
/// its secrets, as the automatic export does (BCF-60, BCF-62): the launch
/// drive's `spork-board.toml` (USB-14).
#[cfg(feature = "rp2350")]
pub fn export_to(out: &mut impl core::fmt::Write) -> core::fmt::Result {
    let info = ExportInfo {
        firmware: env!("SPORK_VERSION"),
        unique_name: super::unique_name(),
        saves: saves(),
    };
    board::write_export(out, board(), crate::HW, &info, false)
}

/// Exports the board configuration to `spork-board.toml` (BCF-60, BCF-62),
/// replacing an existing one through `spork-board.new`. `auto`: the
/// export after a save (BCF-61), which needs no answer when no card
/// takes it.
pub async fn export(secrets: bool, auto: bool) -> Result<(), &'static str> {
    if raw_active() {
        if !auto {
            log_info!("Board configuration not exported: a RAW mapping of the card is active");
        }
        return Err("a RAW mapping of the card is active, the card is not written");
    }
    let Some((vol, mut dev)) = volume().await else {
        return Err("no SD card with a file system");
    };
    // SAFETY: the bus is free and no disk runs a command.
    let (a, _) = unsafe { buffers() };
    let n = export_text(a, board(), secrets)?;
    match cardfile::replace(&vol, &mut dev, EXPORT, EXPORT_NEW, &a[..n]).await {
        Ok(()) => {
            log_info!(
                "Board configuration exported to spork-board.toml{}",
                if secrets { " with secrets" } else { "" }
            );
            Ok(())
        }
        Err(e) => {
            log_warn!("Writing spork-board.toml failed: {:?}", e);
            Err("writing spork-board.toml failed")
        }
    }
}

/// The automatic export after a save in two steps of the main loop
/// (PLT-161): [`ExportStep::Write`] writes `spork-board.new`,
/// [`ExportStep::Rename`] renames it to `spork-board.toml`, so a power
/// loss between them leaves the old file (WEB-130). `Ok(true)` when the
/// step ran and the next one is due.
pub async fn export_step(step: ExportStep) -> Result<bool, &'static str> {
    if raw_active() {
        return Err("a RAW mapping of the card is active, the card is not written");
    }
    let Some((vol, mut dev)) = volume().await else {
        return Err("no SD card with a file system");
    };
    match step {
        ExportStep::Write => {
            // SAFETY: the bus is free and no disk runs a command.
            let (a, _) = unsafe { buffers() };
            let n = export_text(a, board(), false)?;
            match cardfile::write(&vol, &mut dev, EXPORT_NEW, &a[..n]).await {
                Ok(()) => Ok(true),
                Err(e) => {
                    log_warn!("Writing spork-board.toml failed: {:?}", e);
                    Err("writing spork-board.toml failed")
                }
            }
        }
        ExportStep::Rename => match cardfile::rename(&vol, &mut dev, EXPORT_NEW, EXPORT).await {
            Ok(()) => {
                log_info!("Board configuration exported to spork-board.toml");
                Ok(false)
            }
            Err(e) => {
                log_warn!("Writing spork-board.toml failed: {:?}", e);
                Err("writing spork-board.toml failed")
            }
        },
    }
}

/// The steps of [`export_step`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExportStep {
    Write,
    Rename,
}

/// Imports a file of the card (BCF-63 to BCF-65): `spork-board-import.toml`,
/// or with `fallback` (a request from the console or the web interface)
/// `spork-board.toml` when that is absent. The result is saved; an
/// imported `spork-board-import.toml` is renamed to
/// `spork-board-import.done` and the keys applied and rejected go to
/// `spork-board-import.txt`. `Ok(false)` when there is no file to import.
pub async fn import(fallback: bool) -> Result<bool, &'static str> {
    let Some((vol, mut dev)) = volume().await else {
        return Err("no SD card with a file system");
    };
    // SAFETY: the bus is free and no disk runs a command.
    let (report, text) = unsafe { buffers() };
    let mut name = IMPORT;
    let mut read = cardfile::read(&vol, &mut dev, IMPORT, text).await;
    if fallback && matches!(read, Ok(None)) {
        name = EXPORT;
        read = cardfile::read(&vol, &mut dev, EXPORT, text).await;
    }
    let len = match read {
        Ok(Some(n)) if n < text.len() => n,
        Ok(Some(_)) => {
            log_warn!(
                "{} is longer than {} bytes, not imported",
                spork_log::Text(name),
                text.len() - 1
            );
            return Err("the file is longer than the board configuration holds");
        }
        Ok(None) => return Ok(false),
        Err(e) => {
            log_warn!("Reading {} failed: {:?}", spork_log::Text(name), e);
            return Err("reading the file failed");
        }
    };
    let (counts, report_len) = {
        let mut w = SliceWriter {
            buf: report,
            len: 0,
        };
        let _ = writeln!(
            w,
            "Import of {} into the board configuration",
            spork_log::Text(name)
        );
        let (new, counts) = board::import(&mut text[..len], board(), crate::HW, |e| {
            let _ = match e {
                ImportEvent::Applied { line, key } => {
                    writeln!(w, "line {line}: {} applied", key.def().name)
                }
                ImportEvent::Rejected(d) => writeln!(w, "rejected: {d}"),
                ImportEvent::TableRejected { line, table } => writeln!(
                    w,
                    "line {line}: table [{table}] rejected, its keys keep their board values"
                ),
            };
        });
        let mut new = new;
        let mut counts = counts;
        if let Some(k) = super::shared_buffer_conflict(&new) {
            new.copy_key(board(), k);
            counts.rejected += 1;
            let _ = writeln!(w, "rejected: {}", super::shared_buffer_message(k));
        }
        *board_mut() = new;
        let _ = writeln!(
            w,
            "{} keys applied, {} rejected",
            counts.applied, counts.rejected
        );
        (counts, w.len)
    };
    changed(true);
    log_info!(
        "Board configuration imported from {}: {} keys, {} rejected",
        spork_log::Text(name),
        counts.applied,
        counts.rejected
    );
    super::log_values(board());
    if name == IMPORT && !raw_active() {
        if let Err(e) = cardfile::rename(&vol, &mut dev, IMPORT, IMPORT_DONE).await {
            log_warn!("Renaming spork-board-import.toml failed: {:?}", e);
        }
        if let Err(e) = cardfile::write(&vol, &mut dev, IMPORT_REPORT, &report[..report_len]).await
        {
            log_warn!("Writing spork-board-import.txt failed: {:?}", e);
        }
    }
    Ok(true)
}

/// Returns the board configuration to factory defaults (BCF-70, BCF-71):
/// the old one goes with secrets to `spork-board.old` when a writable
/// card is present, the defaults are saved at once, and the device
/// restarts.
pub async fn reset(trigger: &str) -> ! {
    if !raw_active()
        && let Some((vol, mut dev)) = volume().await
    {
        // SAFETY: the bus is free and no disk runs a command.
        let (a, _) = unsafe { buffers() };
        if let Ok(n) = export_text(a, board(), true) {
            match cardfile::write(&vol, &mut dev, OLD, &a[..n]).await {
                Ok(()) => log_info!("Old board configuration saved to spork-board.old"),
                Err(e) => log_warn!("Writing spork-board.old failed: {:?}", e),
            }
        }
    }
    *board_mut() = BoardConfig::new();
    changed(true);
    super::save_now();
    log_info!("Board configuration reset to defaults ({})", trigger);
    crate::textlog::flush();
    // Blink code 2 plays to its end before the restart (PLT-083a).
    crate::led::reset_code();
    cortex_m::peripheral::SCB::sys_reset()
}

/// At every (re)initialization of a card with a file system, before the
/// card configuration and discovery (BCF-63, BCF-70): a `spork-board-reset`
/// file resets the board configuration (renamed to
/// `spork-board-reset.done`, then the device restarts), a
/// `spork-board-import.toml` is imported.
pub async fn at_init(vol: &Volume, mut dev: SdHandle) {
    // WEB-130: a save cut short leaves spork.new; without spork.toml it
    // is the new file, beside one it is a leftover.
    // While a conversion journal is on the card, spork.new is its new
    // configuration (SCF-86).
    if cardfile::exists(vol, &mut dev, b"spork.new").await
        && !crate::convert::journal_on_card(*vol, dev)
    {
        let r = if cardfile::exists(vol, &mut dev, b"spork.toml").await {
            cardfile::remove(vol, &mut dev, b"spork.new").await
        } else {
            cardfile::rename(vol, &mut dev, b"spork.new", b"spork.toml").await
        };
        match r {
            Ok(()) => log_info!("spork.new from an interrupted save handled"),
            Err(e) => log_warn!("Handling spork.new failed: {:?}", e),
        }
    }
    if cardfile::exists(vol, &mut dev, RESET).await {
        // The file goes first, so the restart does not reset again.
        match cardfile::rename(vol, &mut dev, RESET, RESET_DONE).await {
            Ok(()) => reset("spork-board-reset file").await,
            Err(e) => log_warn!(
                "Renaming spork-board-reset failed: {:?}; the board configuration stays",
                e
            ),
        }
    }
    if cardfile::exists(vol, &mut dev, IMPORT).await
        && let Err(e) = import(false).await
    {
        log_warn!("Board configuration import failed: {}", e);
    }
}
