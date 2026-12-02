//! Whole files in the card's root: reading, writing, replacing through a
//! temporary name (WEB-130), renaming and removing. Used between
//! commands, while the bus is free, by the board configuration's files
//! (BCF-60 to BCF-71) and the web interface.

use spork_fs::{BlockDevice, File, Volume};

use crate::storage::SdHandle;

pub type FsError = spork_fs::Error<<SdHandle as BlockDevice>::Error>;

/// Reads the root file `name` into `buf`; `None` when it is missing. A
/// longer file is read up to the buffer's end.
pub async fn read(
    vol: &Volume,
    dev: &mut SdHandle,
    name: &[u8],
    buf: &mut [u8],
) -> Result<Option<usize>, FsError> {
    let entry = match vol.lookup(dev, name).await {
        Ok(Some(e)) if !e.attributes.is_dir() => e,
        Ok(_) | Err(spork_fs::Error::NotFound) => return Ok(None),
        Err(e) => return Err(e),
    };
    let n = (entry.size as usize).min(buf.len());
    let file: File<4> = File::open(vol, dev, &entry).await?;
    file.read(dev, 0, &mut buf[..n]).await?;
    Ok(Some(n))
}

/// Whether the root file `name` exists.
pub async fn exists(vol: &Volume, dev: &mut SdHandle, name: &[u8]) -> bool {
    matches!(vol.lookup(dev, name).await, Ok(Some(e)) if !e.attributes.is_dir())
}

/// Writes `data` as the whole content of the root file `name`, creating it
/// when missing.
pub async fn write(
    vol: &Volume,
    dev: &mut SdHandle,
    name: &[u8],
    data: &[u8],
) -> Result<(), FsError> {
    let len = data.len() as u64;
    let mut entry = match vol.lookup(dev, name).await {
        Ok(Some(mut e)) if !e.attributes.is_dir() => {
            vol.set_size(dev, &mut e, len).await?;
            e
        }
        Ok(Some(_)) => return Err(spork_fs::Error::IsADirectory),
        Ok(None) | Err(spork_fs::Error::NotFound) => {
            vol.create_file_in_free_slots(dev, b"/", name, len)
                .await?
                .entry
        }
        Err(e) => return Err(e),
    };
    vol.set_valid_size(dev, &mut entry, len).await?;
    if len > 0 {
        let file: File<4> = File::open(vol, dev, &entry).await?;
        file.write(dev, 0, data).await?;
    }
    dev.flush().await.map_err(spork_fs::Error::Device)
}

/// Removes the root file `name`; a missing file is no error.
pub async fn remove(vol: &Volume, dev: &mut SdHandle, name: &[u8]) -> Result<(), FsError> {
    match vol.remove(dev, name).await {
        Ok(()) | Err(spork_fs::Error::NotFound) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Renames the root file `from` to `to`, replacing an existing `to`.
pub async fn rename(
    vol: &Volume,
    dev: &mut SdHandle,
    from: &[u8],
    to: &[u8],
) -> Result<(), FsError> {
    let Some(entry) = vol.lookup(dev, from).await? else {
        return Err(spork_fs::Error::IsADirectory);
    };
    remove(vol, dev, to).await?;
    vol.rename(dev, b"/", &entry, to).await?;
    dev.flush().await.map_err(spork_fs::Error::Device)
}

/// Replaces the root file `name` with `data` through `tmp`: `tmp` is
/// written, `name` removed and `tmp` renamed, so a power loss or card
/// removal leaves the old or the new content (WEB-130).
pub async fn replace(
    vol: &Volume,
    dev: &mut SdHandle,
    name: &[u8],
    tmp: &[u8],
    data: &[u8],
) -> Result<(), FsError> {
    write(vol, dev, tmp, data).await?;
    rename(vol, dev, tmp, name).await
}
