//! Copy-on-write overlays (DSK-100 to DSK-112): the host's writes go to a
//! companion file, and reads take each block from it when it holds the
//! block, else from the image.
//!
//! The overlay file (DSK-102), little-endian:
//! - the header, the first 512 bytes ([`Header`]);
//! - the chunk table from byte 512, rounded up to 512 bytes: a 32-bit
//!   entry per chunk of the image, 0 for "not in the overlay", else the
//!   chunk's position in units of 512 bytes;
//! - the chunks, appended as they are first written: a bitmap sector with
//!   one bit per block of the chunk, then the chunk's blocks.
//!
//! The state that outlives a command (the file, the caches) is an
//! [`OverlayState`] the caller keeps; [`Overlay`] joins it with the image
//! for the time of a target's life. The caches hold parts of the table and
//! of the bitmaps, write-through (DSK-106): two table sectors and four
//! bitmaps, about 1.3 KiB.

use crate::store::{ImageStore, StoreError};

/// Bytes of image data a chunk holds (DSK-102).
pub const CHUNK_BYTES: u32 = 64 * 1024;
/// At most this many blocks a chunk: its bitmap fits [`BITMAP_BYTES`].
const CHUNK_BLOCKS_MAX: u32 = 512;
/// Bytes of a cached bitmap: one bit per block of a chunk.
pub const BITMAP_BYTES: usize = (CHUNK_BLOCKS_MAX / 8) as usize;
const SECTOR: u64 = 512;
const MAGIC: &[u8; 8] = b"SPORKOVL";
const VERSION: u32 = 1;
/// Table entries a cached table sector holds.
const ENTRIES: usize = 128;
const TABLE_CACHE: usize = 2;
const BITMAP_CACHE: usize = 4;

/// What identifies the image an overlay belongs to (DSK-103).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    /// Bytes of the image file.
    pub size: u64,
    /// Its first cluster.
    pub cluster: u32,
    /// Its modification time as FAT date and time (date high), 0 when the
    /// board's clock was not valid.
    pub modified: u32,
}

impl Identity {
    /// Two identities name the same image: the times count only when
    /// both are known.
    fn matches(&self, other: &Identity) -> bool {
        self.size == other.size
            && self.cluster == other.cluster
            && (self.modified == 0 || other.modified == 0 || self.modified == other.modified)
    }
}

/// The header (DSK-102).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub block_size: u32,
    pub blocks: u64,
    pub chunk_blocks: u32,
    pub image: Identity,
    /// Set while the overlay is copied into its image (DSK-108).
    pub consolidating: bool,
}

/// Header byte offsets.
const H_VERSION: usize = 8;
const H_BLOCK_SIZE: usize = 12;
const H_BLOCKS: usize = 16;
const H_CHUNK: usize = 24;
const H_SIZE: usize = 28;
const H_CLUSTER: usize = 36;
const H_MODIFIED: usize = 40;
const H_STATE: usize = 44;
const H_CRC: usize = 48;

impl Header {
    /// The header of a new overlay for an image of `blocks` blocks of
    /// `block_size` bytes.
    pub fn new(block_size: u32, blocks: u64, image: Identity) -> Self {
        Header {
            block_size,
            blocks,
            chunk_blocks: chunk_blocks(block_size),
            image,
            consolidating: false,
        }
    }

    pub fn encode(&self) -> [u8; 64] {
        let mut h = [0u8; 64];
        h[..8].copy_from_slice(MAGIC);
        h[H_VERSION..H_VERSION + 4].copy_from_slice(&VERSION.to_le_bytes());
        h[H_BLOCK_SIZE..H_BLOCK_SIZE + 4].copy_from_slice(&self.block_size.to_le_bytes());
        h[H_BLOCKS..H_BLOCKS + 8].copy_from_slice(&self.blocks.to_le_bytes());
        h[H_CHUNK..H_CHUNK + 4].copy_from_slice(&self.chunk_blocks.to_le_bytes());
        h[H_SIZE..H_SIZE + 8].copy_from_slice(&self.image.size.to_le_bytes());
        h[H_CLUSTER..H_CLUSTER + 4].copy_from_slice(&self.image.cluster.to_le_bytes());
        h[H_MODIFIED..H_MODIFIED + 4].copy_from_slice(&self.image.modified.to_le_bytes());
        h[H_STATE..H_STATE + 4].copy_from_slice(&u32::from(self.consolidating).to_le_bytes());
        let crc = spork_config::board_flash::crc32(&h[..H_CRC]);
        h[H_CRC..H_CRC + 4].copy_from_slice(&crc.to_le_bytes());
        h
    }

    pub fn decode(h: &[u8; 64]) -> Option<Self> {
        let u32_at = |at: usize| u32::from_le_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
        let u64_at = |at: usize| u64::from(u32_at(at)) | u64::from(u32_at(at + 4)) << 32;
        if &h[..8] != MAGIC
            || u32_at(H_VERSION) != VERSION
            || u32_at(H_CRC) != spork_config::board_flash::crc32(&h[..H_CRC])
        {
            return None;
        }
        let header = Header {
            block_size: u32_at(H_BLOCK_SIZE),
            blocks: u64_at(H_BLOCKS),
            chunk_blocks: u32_at(H_CHUNK),
            image: Identity {
                size: u64_at(H_SIZE),
                cluster: u32_at(H_CLUSTER),
                modified: u32_at(H_MODIFIED),
            },
            consolidating: u32_at(H_STATE) != 0,
        };
        (header.block_size != 0
            && header.chunk_blocks == chunk_blocks(header.block_size)
            && header.chunks() <= u64::from(u32::MAX))
        .then_some(header)
    }

    /// Chunks of the image.
    pub fn chunks(&self) -> u64 {
        self.blocks.div_ceil(u64::from(self.chunk_blocks))
    }

    /// The position of the first chunk, in 512-byte units: after the
    /// header and the table.
    fn first_chunk(&self) -> u32 {
        (1 + (self.chunks() * 4).div_ceil(SECTOR)) as u32
    }

    /// 512-byte units a chunk takes: its bitmap sector and its blocks.
    fn chunk_units(&self) -> u32 {
        1 + (u64::from(self.chunk_blocks) * u64::from(self.block_size)).div_ceil(SECTOR) as u32
    }

    /// Bytes of a chunk's bitmap that carry bits.
    fn bitmap_len(&self) -> usize {
        (self.chunk_blocks as usize).div_ceil(8)
    }
}

/// Blocks per chunk for a block size: 64 KiB of data, at most
/// [`CHUNK_BLOCKS_MAX`] blocks, at least one.
pub fn chunk_blocks(block_size: u32) -> u32 {
    (CHUNK_BYTES / block_size.max(1)).clamp(1, CHUNK_BLOCKS_MAX)
}

/// The overlay file: an [`ImageStore`] over the whole file that can grow.
pub trait OverlayFile: ImageStore {
    /// Makes the file at least `size` bytes long. The added bytes hold
    /// whatever the card held there.
    async fn grow(&mut self, size: u64) -> Result<(), StoreError>;
}

/// Why an overlay is not used (DSK-103).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum OpenError {
    /// The image changed since the overlay was made.
    Changed,
    /// The file is not an overlay of this format, or its header is
    /// damaged.
    NotAnOverlay,
    /// The overlay's block size or block count differs from the image's.
    Mismatch,
    /// Reading or writing the file failed.
    Io(StoreError),
}

impl From<StoreError> for OpenError {
    fn from(e: StoreError) -> Self {
        OpenError::Io(e)
    }
}

/// An overlay's file and caches; the caller keeps it while the target
/// lives.
pub struct OverlayState<F> {
    file: F,
    header: Header,
    /// The next chunk's position, in 512-byte units.
    next: u32,
    /// Blocks the overlay holds (DSK-112).
    held: u64,
    table: [(u32, [u32; ENTRIES]); TABLE_CACHE],
    bitmaps: [(u32, [u8; BITMAP_BYTES]); BITMAP_CACHE],
    /// Round-robin replacement of the caches.
    table_next: u8,
    bitmap_next: u8,
}

static ZERO: [u8; SECTOR as usize] = [0; SECTOR as usize];

/// No cached sector: table sector and chunk positions are never this.
const NONE: u32 = u32::MAX;

impl<F: OverlayFile> OverlayState<F> {
    /// Opens the overlay in `file` for an image of `blocks` blocks of
    /// `block_size` bytes, identified by `image`: [`OverlayState::check`],
    /// [`OverlayState::new`] and [`OverlayState::scan`] in one.
    pub async fn open(
        mut file: F,
        block_size: u32,
        blocks: u64,
        image: Identity,
    ) -> Result<Self, (F, OpenError)> {
        match Self::check(&mut file, block_size, blocks, image).await {
            Ok(header) => {
                let mut st = Self::new(file, header);
                match st.scan().await {
                    Ok(()) => Ok(st),
                    Err(e) => Err((st.file, OpenError::Io(e))),
                }
            }
            Err(e) => Err((file, e)),
        }
    }

    /// The header of the overlay in `file`, checked against the image
    /// (DSK-103). An empty file gets a new header and an empty table.
    pub async fn check(
        file: &mut F,
        block_size: u32,
        blocks: u64,
        image: Identity,
    ) -> Result<Header, OpenError> {
        Self::read_header(file, block_size, blocks, image).await
    }

    /// The state of a checked overlay; [`OverlayState::scan`] reads its
    /// table before it is used.
    pub fn new(file: F, header: Header) -> Self {
        OverlayState {
            file,
            header,
            next: header.first_chunk(),
            held: 0,
            table: [(NONE, [0; ENTRIES]); TABLE_CACHE],
            bitmaps: [(NONE, [0; BITMAP_BYTES]); BITMAP_CACHE],
            table_next: 0,
            bitmap_next: 0,
        }
    }

    async fn read_header(
        file: &mut F,
        block_size: u32,
        blocks: u64,
        image: Identity,
    ) -> Result<Header, OpenError> {
        if file.size() < SECTOR {
            let header = Header::new(block_size, blocks, image);
            let table_end = u64::from(header.first_chunk()) * SECTOR;
            file.grow(table_end).await?;
            // A zero table, a sector at a time, then the header: an
            // interrupted creation leaves no valid header.
            let mut at = SECTOR;
            while at < table_end {
                file.write(at, &ZERO).await?;
                at += SECTOR;
            }
            file.write(0, &header.encode()).await?;
            file.flush().await?;
            return Ok(header);
        }
        let mut h = [0u8; 64];
        file.read(0, &mut h).await?;
        let header = Header::decode(&h).ok_or(OpenError::NotAnOverlay)?;
        if header.block_size != block_size || header.blocks != blocks {
            return Err(OpenError::Mismatch);
        }
        if !header.image.matches(&image) {
            return Err(OpenError::Changed);
        }
        if file.size() < u64::from(header.first_chunk()) * SECTOR {
            return Err(OpenError::NotAnOverlay);
        }
        Ok(header)
    }

    /// Reads the table once: the end of the last chunk an entry names and
    /// the blocks the overlay holds. A chunk no entry names, left by a
    /// power loss during an append, is reused (DSK-105).
    pub async fn scan(&mut self) -> Result<(), StoreError> {
        let units = self.header.chunk_units();
        let end = (self.file.size() / SECTOR) as u32;
        for chunk in 0..self.header.chunks() as u32 {
            let pos = self.entry(chunk).await?;
            if pos == 0 {
                continue;
            }
            if pos < self.header.first_chunk() || pos.saturating_add(units) > end {
                return Err(StoreError::Read);
            }
            self.next = self.next.max(pos + units);
            let len = self.header.bitmap_len();
            let bits = self.bitmap(pos).await?;
            self.held += bits[..len]
                .iter()
                .map(|b| u64::from(b.count_ones()))
                .sum::<u64>();
        }
        Ok(())
    }

    /// The header the overlay was opened with.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Blocks the overlay holds (DSK-112).
    pub fn held(&self) -> u64 {
        self.held
    }

    /// The overlay file.
    pub fn file(&mut self) -> &mut F {
        &mut self.file
    }

    /// Bytes of the file after the last chunk: room for appended chunks
    /// without growing it.
    pub fn room(&self) -> u64 {
        self.file
            .size()
            .saturating_sub(u64::from(self.next) * SECTOR)
    }

    /// Bytes a new chunk takes in the file.
    pub fn chunk_bytes(&self) -> u64 {
        u64::from(self.header.chunk_units()) * SECTOR
    }

    /// Bytes the file takes when every chunk is in it: its largest size.
    pub fn full_size(&self) -> u64 {
        u64::from(self.header.first_chunk()) * SECTOR + self.header.chunks() * self.chunk_bytes()
    }

    /// The table entry of `chunk`.
    async fn entry(&mut self, chunk: u32) -> Result<u32, StoreError> {
        let sector = chunk / ENTRIES as u32;
        let at = chunk as usize % ENTRIES;
        if let Some(t) = self.table.iter().find(|t| t.0 == sector) {
            return Ok(t.1[at]);
        }
        let slot = usize::from(self.table_next) % TABLE_CACHE;
        self.table_next = self.table_next.wrapping_add(1);
        let mut raw = [0u8; ENTRIES * 4];
        let offset = SECTOR + u64::from(sector) * SECTOR;
        let n = ((self.header.chunks() * 4).saturating_sub(u64::from(sector) * SECTOR)).min(SECTOR)
            as usize;
        self.table[slot].0 = NONE;
        self.file.read(offset, &mut raw[..n]).await?;
        let t = &mut self.table[slot];
        for (e, b) in t.1.iter_mut().zip(raw.chunks_exact(4)) {
            *e = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        }
        t.0 = sector;
        Ok(t.1[at])
    }

    /// Writes the table entry of `chunk` (one sector) and its cache.
    async fn set_entry(&mut self, chunk: u32, pos: u32) -> Result<(), StoreError> {
        self.entry(chunk).await?;
        let sector = chunk / ENTRIES as u32;
        if let Some(t) = self.table.iter_mut().find(|t| t.0 == sector) {
            t.1[chunk as usize % ENTRIES] = pos;
        }
        self.file
            .write(SECTOR + u64::from(chunk) * 4, &pos.to_le_bytes())
            .await
    }

    /// The bitmap of the chunk at `pos`.
    async fn bitmap(&mut self, pos: u32) -> Result<[u8; BITMAP_BYTES], StoreError> {
        if let Some(b) = self.bitmaps.iter().find(|b| b.0 == pos) {
            return Ok(b.1);
        }
        let slot = usize::from(self.bitmap_next) % BITMAP_CACHE;
        self.bitmap_next = self.bitmap_next.wrapping_add(1);
        let len = self.header.bitmap_len();
        let b = &mut self.bitmaps[slot];
        b.0 = NONE;
        b.1 = [0; BITMAP_BYTES];
        self.file
            .read(u64::from(pos) * SECTOR, &mut b.1[..len])
            .await?;
        b.0 = pos;
        Ok(b.1)
    }

    /// Writes the bitmap of the chunk at `pos` and its cache.
    async fn set_bitmap(&mut self, pos: u32, bits: &[u8; BITMAP_BYTES]) -> Result<(), StoreError> {
        let len = self.header.bitmap_len();
        if let Some(b) = self.bitmaps.iter_mut().find(|b| b.0 == pos) {
            b.1 = *bits;
        } else {
            let slot = usize::from(self.bitmap_next) % BITMAP_CACHE;
            self.bitmap_next = self.bitmap_next.wrapping_add(1);
            self.bitmaps[slot] = (pos, *bits);
        }
        self.file.write(u64::from(pos) * SECTOR, &bits[..len]).await
    }

    /// Where block `block` of the image is in the overlay file, if it
    /// holds it.
    pub async fn locate(&mut self, block: u64) -> Result<Option<u64>, StoreError> {
        let cb = u64::from(self.header.chunk_blocks);
        let chunk = (block / cb) as u32;
        let within = (block % cb) as usize;
        let pos = self.entry(chunk).await?;
        if pos == 0 {
            return Ok(None);
        }
        let bits = self.bitmap(pos).await?;
        Ok((bits[within / 8] & 1 << (within % 8) != 0).then(|| self.data_at(pos, within as u64)))
    }

    /// The byte offset of block `within` of the chunk at `pos`.
    fn data_at(&self, pos: u32, within: u64) -> u64 {
        (u64::from(pos) + 1) * SECTOR + within * u64::from(self.header.block_size)
    }

    /// Writes `data`, whole blocks from `block`, all in one chunk
    /// (DSK-105): a new chunk is appended, its blocks written, then its
    /// bitmap, then its table entry.
    async fn write_chunk(&mut self, block: u64, data: &[u8]) -> Result<(), StoreError> {
        let bs = u64::from(self.header.block_size);
        let cb = u64::from(self.header.chunk_blocks);
        let chunk = (block / cb) as u32;
        let first = (block % cb) as usize;
        let count = (data.len() as u64 / bs) as usize;
        let mut pos = self.entry(chunk).await?;
        let new = pos == 0;
        let mut bits = if new {
            pos = self.next;
            let end = u64::from(pos + self.header.chunk_units()) * SECTOR;
            if self.file.size() < end {
                self.file.flush().await?;
                self.file.grow(end).await?;
            }
            [0u8; BITMAP_BYTES]
        } else {
            self.bitmap(pos).await?
        };
        self.file
            .write(self.data_at(pos, first as u64), data)
            .await?;
        let before = bits;
        for b in first..first + count {
            bits[b / 8] |= 1 << (b % 8);
        }
        let added: u64 = bits
            .iter()
            .zip(before.iter())
            .map(|(a, b)| u64::from((a & !b).count_ones()))
            .sum();
        if new || added > 0 {
            self.set_bitmap(pos, &bits).await?;
        }
        if new {
            self.set_entry(chunk, pos).await?;
            self.next = pos + self.header.chunk_units();
        }
        self.held += added;
        Ok(())
    }

    /// Sets or clears the consolidation state in the header (DSK-108).
    pub async fn set_consolidating(&mut self, on: bool) -> Result<(), StoreError> {
        self.header.consolidating = on;
        self.file.write(0, &self.header.encode()).await?;
        self.file.flush().await
    }
}

/// An image seen through its overlay (DSK-104, DSK-105).
pub struct Overlay<'s, B, F> {
    base: B,
    state: &'s mut OverlayState<F>,
}

impl<'s, B: ImageStore, F: OverlayFile> Overlay<'s, B, F> {
    pub fn new(base: B, state: &'s mut OverlayState<F>) -> Self {
        Overlay { base, state }
    }

    pub fn state(&mut self) -> &mut OverlayState<F> {
        self.state
    }

    pub fn base(&mut self) -> &mut B {
        &mut self.base
    }

    /// Blocks the overlay holds (DSK-112).
    pub fn held(&self) -> u64 {
        self.state.held
    }

    pub fn into_parts(self) -> (B, &'s mut OverlayState<F>) {
        (self.base, self.state)
    }

    fn block_size(&self) -> u64 {
        u64::from(self.state.header.block_size)
    }

    /// Checks that `offset` and `len` are whole blocks inside the image.
    fn blocks(&self, offset: u64, len: usize) -> Result<u64, StoreError> {
        let bs = self.block_size();
        let end = offset.checked_add(len as u64).ok_or(StoreError::Seek)?;
        if offset % bs != 0 || len as u64 % bs != 0 || end > self.state.header.blocks * bs {
            return Err(StoreError::Seek);
        }
        Ok(offset / bs)
    }

    /// Copies every block the overlay holds into the image (DSK-107),
    /// with the consolidation state set while it runs (DSK-108), in
    /// pieces of `buf`. The caller deletes the overlay file afterwards.
    pub async fn consolidate(&mut self, buf: &mut [u8]) -> Result<(), StoreError> {
        let bs = self.block_size();
        if buf.is_empty() {
            return Err(StoreError::Read);
        }
        self.state.set_consolidating(true).await?;
        for block in 0..self.state.header.blocks {
            let Some(at) = self.state.locate(block).await? else {
                continue;
            };
            let mut done = 0;
            while done < bs {
                let n = (bs - done).min(buf.len() as u64) as usize;
                self.state.file.read(at + done, &mut buf[..n]).await?;
                self.base.write(block * bs + done, &buf[..n]).await?;
                done += n as u64;
            }
        }
        self.base.flush().await
    }
}

impl<B: ImageStore, F: OverlayFile> ImageStore for Overlay<'_, B, F> {
    fn size(&self) -> u64 {
        self.base.size()
    }

    /// The host writes into the overlay whatever the image allows
    /// (DSK-36b, DSK-100).
    fn read_only(&self) -> bool {
        false
    }

    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        let first = self.blocks(offset, buf.len())?;
        let bs = self.block_size() as usize;
        let count = buf.len() / bs;
        // Runs of blocks from the same source (DSK-104).
        let mut i = 0;
        while i < count {
            let at = self.state.locate(first + i as u64).await?;
            let mut n = 1;
            while i + n < count {
                let next = self.state.locate(first + (i + n) as u64).await?;
                let same = match (at, next) {
                    (None, None) => true,
                    (Some(a), Some(b)) => b == a + (n * bs) as u64,
                    _ => false,
                };
                if !same {
                    break;
                }
                n += 1;
            }
            let out = &mut buf[i * bs..(i + n) * bs];
            match at {
                Some(a) => self.state.file.read(a, out).await?,
                None => self.base.read((first + i as u64) * bs as u64, out).await?,
            }
            i += n;
        }
        Ok(())
    }

    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        let first = self.blocks(offset, data.len())?;
        let bs = self.block_size() as usize;
        let cb = u64::from(self.state.header.chunk_blocks);
        let mut done = 0;
        while done < data.len() {
            let block = first + (done / bs) as u64;
            let left = ((cb - block % cb) as usize * bs).min(data.len() - done);
            self.state
                .write_chunk(block, &data[done..done + left])
                .await?;
            done += left;
        }
        Ok(())
    }

    async fn flush(&mut self) -> Result<(), StoreError> {
        self.state.file.flush().await
    }
}
