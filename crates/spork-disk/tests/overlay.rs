//! Copy-on-write overlays (DSK-100 to DSK-112) on memory stores.

use embassy_futures::block_on;
use spork_disk::overlay::{Header, Identity, OpenError, Overlay, OverlayFile, OverlayState};
use spork_disk::{ImageStore, StoreError};

/// A store in memory. `writes_left` ends writing after that many writes,
/// as a power loss would.
#[derive(Clone, Default)]
struct Mem {
    data: Vec<u8>,
    writes_left: Option<usize>,
    writes: usize,
}

impl Mem {
    fn new(data: Vec<u8>) -> Self {
        Mem {
            data,
            ..Mem::default()
        }
    }
}

impl ImageStore for Mem {
    fn size(&self) -> u64 {
        self.data.len() as u64
    }
    fn read_only(&self) -> bool {
        false
    }
    async fn read(&mut self, offset: u64, buf: &mut [u8]) -> Result<(), StoreError> {
        let o = offset as usize;
        let s = self.data.get(o..o + buf.len()).ok_or(StoreError::Seek)?;
        buf.copy_from_slice(s);
        Ok(())
    }
    async fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StoreError> {
        if let Some(n) = self.writes_left.as_mut() {
            if *n == 0 {
                return Err(StoreError::Write);
            }
            *n -= 1;
        }
        self.writes += 1;
        let o = offset as usize;
        self.data
            .get_mut(o..o + data.len())
            .ok_or(StoreError::Seek)?
            .copy_from_slice(data);
        Ok(())
    }
}

impl OverlayFile for Mem {
    async fn grow(&mut self, size: u64) -> Result<(), StoreError> {
        if self.data.len() < size as usize {
            // The card's old contents: not zero.
            self.data.resize(size as usize, 0xA5);
        }
        Ok(())
    }
}

const ID: Identity = Identity {
    size: 1 << 20,
    cluster: 77,
    modified: 0x5a21_6000,
};

fn image(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i / 512 * 7 + i) as u8).collect()
}

fn open(file: Mem, bs: u32, blocks: u64) -> OverlayState<Mem> {
    block_on(OverlayState::open(file, bs, blocks, ID))
        .map_err(|(_, e)| e)
        .unwrap()
}

#[test]
fn dsk_102_a_new_overlay_has_a_header_and_an_empty_table() {
    let st = open(Mem::default(), 512, 2048);
    let mut f = st_file(st);
    assert_eq!(&f.data[..8], b"SPORKOVL");
    let mut h = [0u8; 64];
    h.copy_from_slice(&f.data[..64]);
    let header = Header::decode(&h).unwrap();
    assert_eq!(
        (header.block_size, header.blocks, header.chunk_blocks),
        (512, 2048, 128)
    );
    assert_eq!(header.image, ID);
    assert!(!header.consolidating);
    // 16 chunks: one table sector, all zero.
    assert_eq!(f.data.len(), 1024);
    assert!(f.data[512..].iter().all(|&b| b == 0));
    // A damaged header is not an overlay.
    f.data[20] ^= 1;
    let e = block_on(OverlayState::open(f, 512, 2048, ID))
        .err()
        .unwrap()
        .1;
    assert_eq!(e, OpenError::NotAnOverlay);
}

fn st_file(st: OverlayState<Mem>) -> Mem {
    let mut st = st;
    std::mem::take(st.file())
}

#[test]
fn dsk_104_dsk_105_writes_go_to_the_overlay_and_reads_merge() {
    let base = image(1 << 20);
    let mut st = open(Mem::default(), 512, 2048);
    let mut ov = Overlay::new(Mem::new(base.clone()), &mut st);
    let mut expect = base.clone();
    // Writes across a chunk boundary, into a chunk twice, and the last block.
    for (block, n, fill) in [(120u64, 16usize, 1u8), (130, 2, 2), (2047, 1, 3), (5, 1, 4)] {
        let data = vec![fill; n * 512];
        block_on(ov.write(block * 512, &data)).unwrap();
        expect[block as usize * 512..][..n * 512].copy_from_slice(&data);
    }
    let mut got = vec![0u8; 1 << 20];
    block_on(ov.read(0, &mut got)).unwrap();
    assert!(got == expect, "the image as the host sees it");
    // Reads of a few blocks across sources.
    let mut part = vec![0u8; 8 * 512];
    block_on(ov.read(117 * 512, &mut part)).unwrap();
    assert!(part[..] == expect[117 * 512..125 * 512]);
    let (base_after, st) = ov.into_parts();
    assert!(base_after.data == base, "the image is never written");
    assert_eq!(st.held(), 16 + 1 + 1);
    // Reopened: the same blocks, the same count.
    let file = std::mem::take(st.file());
    let mut st = open(file, 512, 2048);
    assert_eq!(st.held(), 18);
    let mut ov = Overlay::new(Mem::new(base), &mut st);
    block_on(ov.read(0, &mut got)).unwrap();
    assert!(got == expect);
}

#[test]
fn dsk_102_an_overlay_holds_the_image_plus_under_one_percent() {
    let base = image(1 << 20);
    let mut st = open(Mem::default(), 512, 2048);
    let mut ov = Overlay::new(Mem::new(base), &mut st);
    let data = vec![9u8; 1 << 20];
    block_on(ov.write(0, &data)).unwrap();
    let (_, st) = ov.into_parts();
    let len = st.file().data.len();
    assert!(len > 1 << 20 && len < (1 << 20) + (1 << 20) / 100, "{len}");
}

#[test]
fn dsk_103_a_changed_image_makes_the_overlay_unusable() {
    let st = open(Mem::default(), 512, 2048);
    let file = st_file(st);
    let changed = Identity { cluster: 78, ..ID };
    let e = block_on(OverlayState::open(file.clone(), 512, 2048, changed))
        .err()
        .unwrap()
        .1;
    assert_eq!(e, OpenError::Changed);
    // A time not known on one side counts as the same.
    let no_time = Identity { modified: 0, ..ID };
    assert!(block_on(OverlayState::open(file.clone(), 512, 2048, no_time)).is_ok());
    let e = block_on(OverlayState::open(file, 1024, 1024, ID))
        .err()
        .unwrap()
        .1;
    assert_eq!(e, OpenError::Mismatch);
}

#[test]
fn dsk_105_a_power_loss_at_any_write_loses_no_acknowledged_block() {
    let base = image(1 << 20);
    // Count the writes of one write into a new chunk.
    let mut st = open(Mem::default(), 512, 2048);
    let before = st.file().writes;
    let mut ov = Overlay::new(Mem::new(base.clone()), &mut st);
    block_on(ov.write(300 * 512, &[1u8; 1024])).unwrap();
    block_on(ov.write(301 * 512, &[2u8; 512])).unwrap();
    let (_, st) = ov.into_parts();
    let total = st.file().writes - before;
    for cut in 0..total {
        let mut st = open(Mem::default(), 512, 2048);
        st.file().writes_left = Some(cut);
        let mut ov = Overlay::new(Mem::new(base.clone()), &mut st);
        let first = block_on(ov.write(300 * 512, &[1u8; 1024])).is_ok();
        let second = first && block_on(ov.write(301 * 512, &[2u8; 512])).is_ok();
        let (_, st) = ov.into_parts();
        let mut file = std::mem::take(st.file());
        file.writes_left = None;
        // The next load: each block is the old or the written data, and a
        // write that returned is there.
        let mut st = open(file, 512, 2048);
        let mut ov = Overlay::new(Mem::new(base.clone()), &mut st);
        let mut got = vec![0u8; 1024];
        block_on(ov.read(300 * 512, &mut got)).unwrap();
        let (b300, b301) = (&got[..512], &got[512..]);
        assert!(
            b300 == &base[300 * 512..301 * 512] || b300.iter().all(|&b| b == 1),
            "cut {cut}"
        );
        assert!(
            b301 == &base[301 * 512..302 * 512]
                || b301.iter().all(|&b| b == 1)
                || b301.iter().all(|&b| b == 2),
            "cut {cut}"
        );
        if first {
            assert!(
                b300.iter().all(|&b| b == 1),
                "cut {cut}: an acknowledged write is kept"
            );
        }
        if second {
            assert!(b301.iter().all(|&b| b == 2), "cut {cut}");
        }
        // Writing on after the load works and keeps the rest.
        block_on(ov.write(1000 * 512, &[7u8; 512])).unwrap();
        let mut b = vec![0u8; 512];
        block_on(ov.read(1000 * 512, &mut b)).unwrap();
        assert!(b.iter().all(|&x| x == 7));
    }
}

#[test]
fn dsk_107_dsk_108_consolidation_copies_the_blocks_into_the_image() {
    let base = image(1 << 20);
    let mut st = open(Mem::default(), 512, 2048);
    let mut ov = Overlay::new(Mem::new(base.clone()), &mut st);
    block_on(ov.write(10 * 512, &[3u8; 4096])).unwrap();
    block_on(ov.write(2000 * 512, &[4u8; 512])).unwrap();
    let mut seen = vec![0u8; 1 << 20];
    block_on(ov.read(0, &mut seen)).unwrap();
    // In pieces smaller than a block.
    let mut buf = [0u8; 200];
    block_on(ov.consolidate(&mut buf)).unwrap();
    let (img, st) = ov.into_parts();
    assert!(img.data == seen);
    assert!(
        st.header().consolidating,
        "set until the overlay is deleted"
    );
    // Found in that state at load, it is consolidated again: same image.
    let file = std::mem::take(st.file());
    let mut st = open(file, 512, 2048);
    assert!(st.header().consolidating);
    let mut ov = Overlay::new(img, &mut st);
    block_on(ov.consolidate(&mut buf)).unwrap();
    assert!(ov.into_parts().0.data == seen);
}

#[test]
fn dsk_102_block_sizes_from_64_to_8192() {
    for bs in [64u32, 256, 520, 2048, 8192] {
        let blocks = 300u64;
        let base = image(bs as usize * blocks as usize);
        let mut st = open(Mem::default(), bs, blocks);
        let mut ov = Overlay::new(Mem::new(base.clone()), &mut st);
        let mut expect = base.clone();
        for (b, n) in [(0u64, 1usize), (7, 3), (299, 1), (150, 40)] {
            let data: Vec<u8> = (0..n * bs as usize)
                .map(|i| (i as u8) ^ (b as u8))
                .collect();
            block_on(ov.write(b * u64::from(bs), &data)).unwrap();
            expect[(b * u64::from(bs)) as usize..][..data.len()].copy_from_slice(&data);
        }
        let mut got = vec![0u8; base.len()];
        block_on(ov.read(0, &mut got)).unwrap();
        assert!(got == expect, "block size {bs}");
        // Not whole blocks: refused.
        assert_eq!(block_on(ov.read(1, &mut got[..1])), Err(StoreError::Seek));
    }
}
