//! Kiosk restore (CFG-105): before images are configured, every
//! `<name>.ori` in the root of the card is copied to `<name>`.

use heapless::Vec;

use crate::adapters::{CardFs, CardHooks};
use crate::block::{BlockDevice, SECTOR_SIZE};
use crate::error::Error;
use crate::file::File;

/// Longest name handled (with its `.ori`).
const NAME_MAX: usize = 255;
/// Extents of a source or target file; one more fragmented than this is
/// not restored.
const EXTENTS: usize = 16;
/// Progress is reported every 10 MB (CFG-105).
const REPORT: u64 = 10 * 1024 * 1024;
/// Read errors of one restore before it gives up.
const ERRORS_MAX: u32 = 10;

fn is_ori(name: &[u8]) -> bool {
    name.len() > 4 && name[name.len() - 4..].eq_ignore_ascii_case(b".ori")
}

impl<D: BlockDevice, H: CardHooks> CardFs<D, H> {
    /// Restores every `<name>.ori` of the root to `<name>` (CFG-105) and
    /// returns how many restores succeeded. The hooks hear of each
    /// restore and of its progress.
    pub async fn kiosk_restore(&mut self) -> u32 {
        let mut done = 0u32;
        let mut ok = 0u32;
        loop {
            // The `done`-th .ori of the root; a restore changes the
            // directory, so the listing starts over each time.
            let mut name: Vec<u8, NAME_MAX> = Vec::new();
            let mut seen = 0;
            let mut found = false;
            let vol = self.vol;
            let Ok(dir) = vol.open_dir(&mut self.dev, b"/").await else {
                return ok;
            };
            let mut it = dir.iter();
            let mut buf = [0u8; NAME_MAX];
            loop {
                let e = match it.next(&vol, &mut self.dev, &mut buf).await {
                    Ok(Some(e)) => e,
                    Err(Error::NameTooLong) => continue,
                    Ok(None) | Err(_) => break,
                };
                let n = &buf[..e.name_len];
                if e.attributes.is_dir() || !is_ori(n) {
                    continue;
                }
                if seen == done {
                    let _ = name.extend_from_slice(n);
                    found = true;
                    break;
                }
                seen += 1;
            }
            if !found {
                break;
            }
            done += 1;
            if self.restore(&name).await {
                ok += 1;
            }
        }
        self.reset_cursors();
        ok
    }

    async fn restore(&mut self, ori: &[u8]) -> bool {
        let target = &ori[..ori.len() - 4];
        let mut src_path: Vec<u8, { NAME_MAX + 1 }> = Vec::new();
        let _ = src_path.push(b'/');
        let _ = src_path.extend_from_slice(ori);
        let mut dst_path: Vec<u8, { NAME_MAX + 1 }> = Vec::new();
        let _ = dst_path.push(b'/');
        let _ = dst_path.extend_from_slice(target);
        let vol = self.vol;

        let Ok(src) = vol.open_file::<D, EXTENTS>(&mut self.dev, &src_path).await else {
            self.hooks.kiosk_finished(target, false);
            return false;
        };
        let size = src.size();
        self.hooks.kiosk_started(target, size);
        // An existing target of the same size is reused; any other goes.
        let reuse = match vol.open_file::<D, EXTENTS>(&mut self.dev, &dst_path).await {
            Ok(f) if f.size() == size => Some(f),
            Ok(_) => {
                if vol.remove(&mut self.dev, &dst_path).await.is_err() {
                    self.hooks.kiosk_finished(target, false);
                    return false;
                }
                None
            }
            Err(_) => None,
        };
        let dst: File<EXTENTS> = match reuse {
            Some(f) => f,
            None => {
                // On exFAT the whole file counts as written at once; a
                // failed copy removes it (below).
                let made = match vol.create_file(&mut self.dev, b"/", target, size).await {
                    Ok(mut c) => vol
                        .set_valid_size(&mut self.dev, &mut c.entry, size)
                        .await
                        .is_ok(),
                    Err(_) => false,
                };
                if !made {
                    let _ = vol.remove(&mut self.dev, &dst_path).await;
                    self.hooks.kiosk_finished(target, false);
                    return false;
                }
                match vol.open_file(&mut self.dev, &dst_path).await {
                    Ok(f) => f,
                    Err(_) => {
                        self.hooks.kiosk_finished(target, false);
                        return false;
                    }
                }
            }
        };

        let mut sector = [0u8; SECTOR_SIZE];
        let mut fill = self.fill.take();
        let buf: &mut [u8] = match fill.as_deref_mut() {
            Some(b) if b.len() >= SECTOR_SIZE => b,
            _ => &mut sector,
        };
        let ok = copy(&mut self.dev, &mut self.hooks, &src, &dst, size, buf).await;
        self.fill = fill;
        if !ok {
            let _ = vol.remove(&mut self.dev, &dst_path).await;
        }
        let _ = self.dev.flush().await;
        self.hooks.kiosk_finished(target, ok);
        ok
    }
}

/// Copies `size` bytes from `src` to `dst` through `buf`. A failed read
/// is read again in sectors, with a pause before each retry; the copy
/// gives up after [`ERRORS_MAX`] errors (CFG-105).
async fn copy<D: BlockDevice, H: CardHooks>(
    dev: &mut D,
    hooks: &mut H,
    src: &File<EXTENTS>,
    dst: &File<EXTENTS>,
    size: u64,
    buf: &mut [u8],
) -> bool {
    let chunk = buf.len() / SECTOR_SIZE * SECTOR_SIZE;
    let mut at = 0u64;
    let mut errors = 0u32;
    let mut next_report = REPORT;
    while at < size {
        let n = ((size - at) as usize).min(chunk);
        if src.read(dev, at, &mut buf[..n]).await.is_err() {
            // Sector by sector, each retried after a pause.
            let mut off = 0;
            while off < n {
                let m = (n - off).min(SECTOR_SIZE);
                loop {
                    match src.read(dev, at + off as u64, &mut buf[off..off + m]).await {
                        Ok(()) => break,
                        Err(_) => {
                            errors += 1;
                            if errors >= ERRORS_MAX {
                                return false;
                            }
                            hooks.kiosk_retry_wait();
                        }
                    }
                }
                off += m;
            }
        }
        if dst.write(dev, at, &buf[..n]).await.is_err() {
            return false;
        }
        at += n as u64;
        hooks.create_progress(at, size);
        if at >= next_report || at == size {
            hooks.kiosk_progress(at, size);
            next_report = (at / REPORT + 1) * REPORT;
        }
    }
    true
}
