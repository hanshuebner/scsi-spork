//! Removing a folder with everything in it (WEB-171), one entry per
//! step, in a fixed amount of memory: the path of the folder the removal
//! works in. Each step looks that folder up, takes its first entry and
//! removes it when it is a file, goes into it when it is a folder, and
//! removes the folder itself when it is empty and goes back up.

use crate::block::BlockDevice;
use crate::dir::{Dir, NAME_BUF_LEN};
use crate::error::Error;
use crate::volume::Volume;

/// A folder being removed with its content; `N` bytes hold the path of
/// the folder the next step works in.
pub struct RemoveTree<const N: usize> {
    path: [u8; N],
    len: usize,
    /// Length of the path of the folder the removal started at.
    top: usize,
    /// Files removed.
    pub files: u32,
    /// Bytes of the files removed.
    pub bytes: u64,
    /// Folders removed.
    pub folders: u32,
    done: bool,
}

/// What one step of a [`RemoveTree`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeStep {
    /// A file was removed or the removal went into a folder.
    Working,
    /// A folder was removed; the removal goes on in its parent.
    Folder,
    /// The folder the removal started at is gone.
    Done,
}

impl<const N: usize> RemoveTree<N> {
    /// The removal of the folder at `path`; `None` when the path does
    /// not fit or names the root directory.
    pub fn new(path: &[u8]) -> Option<Self> {
        let mut len = path.len();
        while len > 0 && path[len - 1] == b'/' {
            len -= 1;
        }
        if len == 0 || len > N {
            return None;
        }
        let mut p = [0u8; N];
        p[..len].copy_from_slice(&path[..len]);
        Some(RemoveTree {
            path: p,
            len,
            top: len,
            files: 0,
            bytes: 0,
            folders: 0,
            done: false,
        })
    }

    /// The folder the removal is in.
    pub fn current(&self) -> &[u8] {
        &self.path[..self.len]
    }

    /// The removal is complete.
    pub fn done(&self) -> bool {
        self.done
    }

    /// Steps until the removal is complete, or until `expired` once an
    /// entry is gone: a removal that starts again from its path at each
    /// call reaches its end, however long one step takes.
    pub async fn steps<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
        expired: impl Fn() -> bool,
    ) -> Result<(), Error<D::Error>> {
        let before = self.files + self.folders;
        while !self.done && (self.files + self.folders == before || !expired()) {
            self.step(vol, dev).await?;
        }
        Ok(())
    }

    /// Removes one entry, or goes into one folder.
    /// [`Error::NameTooLong`] when a folder's path does not fit `N` bytes;
    /// [`Error::NotADirectory`] when the path names a file.
    pub async fn step<D: BlockDevice>(
        &mut self,
        vol: &Volume,
        dev: &mut D,
    ) -> Result<TreeStep, Error<D::Error>> {
        if self.done {
            return Ok(TreeStep::Done);
        }
        let here = &self.path[..self.len];
        let Some(e) = vol.lookup(dev, here).await? else {
            return Err(Error::InvalidName);
        };
        let d = Dir::of(vol, &e)?;
        let mut it = d.iter();
        let mut name = [0u8; NAME_BUF_LEN];
        let first = loop {
            match it.next(vol, dev, &mut name).await? {
                Some(x) if matches!(&name[..x.name_len], b"." | b"..") => {}
                other => break other,
            }
        };
        match first {
            Some(x) if x.attributes.is_dir() => {
                let n = &name[..x.name_len];
                let end = self.len + 1 + n.len();
                if end > N {
                    return Err(Error::NameTooLong);
                }
                self.path[self.len] = b'/';
                self.path[self.len + 1..end].copy_from_slice(n);
                self.len = end;
                Ok(TreeStep::Working)
            }
            Some(x) => {
                vol.remove_entry(dev, &x).await?;
                self.files += 1;
                self.bytes += x.size;
                Ok(TreeStep::Working)
            }
            None => {
                vol.remove_dir(dev, here).await?;
                self.folders += 1;
                if self.len <= self.top {
                    self.done = true;
                    return Ok(TreeStep::Done);
                }
                let up = self.path[..self.len]
                    .iter()
                    .rposition(|&b| b == b'/')
                    .unwrap_or(0);
                self.len = up.max(self.top);
                Ok(TreeStep::Folder)
            }
        }
    }
}
