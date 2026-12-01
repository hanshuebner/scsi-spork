//! An independent check of a card's volume after changes: FAT copies
//! agree, every cluster in use belongs to exactly one file, directory or
//! exFAT system file and no other cluster is marked, file chains match
//! their sizes, the FSInfo free count and exFAT PercentInUse match, and
//! exFAT entry sets carry valid checksums and name hashes.

use spork_fs::{Dir, DirEntry, NAME_BUF_LEN, Volume};

use super::{Card, block_on};

fn le16(b: &[u8], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn le64(b: &[u8], at: usize) -> u64 {
    u64::from(le32(b, at)) | u64::from(le32(b, at + 4)) << 32
}

/// Volume geometry read from the boot sector.
pub struct Geo {
    pub exfat: bool,
    /// Bits per FAT entry.
    pub bits: u32,
    /// Byte offsets of the FATs.
    pub fats: Vec<usize>,
    pub fat_bytes: usize,
    pub heap: usize,
    pub cluster_bytes: usize,
    pub clusters: u32,
    /// Root directory cluster; 0 for a fixed FAT12/16 root.
    pub root_cluster: u32,
    pub fsinfo: Option<usize>,
    pub boot: usize,
}

impl Geo {
    pub fn read(card: &Card, vol: &Volume) -> Geo {
        let boot = vol.partition().start as usize * 512;
        let b = &card.data[boot..boot + 512];
        if &b[3..11] == b"EXFAT   " {
            let fat_off = le32(b, 80) as usize * 512;
            let fat_len = le32(b, 84) as usize * 512;
            Geo {
                exfat: true,
                bits: 32,
                fats: (0..b[110] as usize)
                    .map(|i| boot + fat_off + i * fat_len)
                    .collect(),
                fat_bytes: fat_len,
                heap: boot + le32(b, 88) as usize * 512,
                cluster_bytes: 512 << b[109],
                clusters: le32(b, 92),
                root_cluster: le32(b, 96),
                fsinfo: None,
                boot,
            }
        } else {
            let spc = b[13] as usize;
            let reserved = le16(b, 14) as usize;
            let nfats = b[16] as usize;
            let root_entries = le16(b, 17) as usize;
            let total = if le16(b, 19) != 0 {
                le16(b, 19)
            } else {
                le32(b, 32)
            } as usize;
            let fat_size = if le16(b, 22) != 0 {
                le16(b, 22)
            } else {
                le32(b, 36)
            } as usize;
            let root_sectors = (root_entries * 32).div_ceil(512);
            let first_data = reserved + nfats * fat_size + root_sectors;
            let clusters = ((total - first_data) / spc) as u32;
            let bits = if clusters < 4085 {
                12
            } else if clusters < 65525 {
                16
            } else {
                32
            };
            Geo {
                exfat: false,
                bits,
                fats: (0..nfats)
                    .map(|i| boot + (reserved + i * fat_size) * 512)
                    .collect(),
                fat_bytes: fat_size * 512,
                heap: boot + first_data * 512,
                cluster_bytes: spc * 512,
                clusters,
                root_cluster: if bits == 32 { le32(b, 44) } else { 0 },
                fsinfo: (bits == 32).then(|| boot + le16(b, 48) as usize * 512),
                boot,
            }
        }
    }

    pub fn fat(&self, card: &Card, c: u32) -> u32 {
        let f = self.fats[0];
        let c = c as usize;
        match self.bits {
            12 => {
                let v = le16(&card.data, f + c + c / 2);
                if c & 1 != 0 { v >> 4 } else { v & 0xFFF }
            }
            16 => le16(&card.data, f + c * 2),
            _ if self.exfat => le32(&card.data, f + c * 4),
            _ => le32(&card.data, f + c * 4) & 0x0FFF_FFFF,
        }
    }

    fn end(&self, v: u32) -> bool {
        match (self.exfat, self.bits) {
            (true, _) => v >= 0xFFFF_FFF8,
            (_, 12) => v >= 0xFF8,
            (_, 16) => v >= 0xFFF8,
            _ => v >= 0x0FFF_FFF8,
        }
    }

    /// The FAT chain from `first`.
    pub fn chain(&self, card: &Card, first: u32) -> Vec<u32> {
        let mut out = vec![first];
        let mut c = first;
        loop {
            let v = self.fat(card, c);
            if self.end(v) {
                return out;
            }
            assert!(
                (2..self.clusters + 2).contains(&v),
                "chain from {first}: entry {v:#x} at {c}"
            );
            assert!(out.len() <= self.clusters as usize, "chain loop");
            out.push(v);
            c = v;
        }
    }

    /// Clusters of an entry: NoFatChain runs or the FAT chain.
    pub fn clusters_of(&self, card: &Card, e: &DirEntry) -> Vec<u32> {
        if e.first_cluster == 0 {
            return Vec::new();
        }
        if e.contiguous {
            let n = e.size.div_ceil(self.cluster_bytes as u64) as u32;
            (e.first_cluster..e.first_cluster + n).collect()
        } else {
            self.chain(card, e.first_cluster)
        }
    }

    pub fn cluster_data<'a>(&self, card: &'a Card, c: u32) -> &'a [u8] {
        let at = self.heap + (c as usize - 2) * self.cluster_bytes;
        &card.data[at..at + self.cluster_bytes]
    }
}

/// What [`check`] found.
pub struct Stats {
    pub free: u32,
    pub files: usize,
}

/// Checks the volume of `card` and returns its free cluster count.
pub fn check(card: &mut Card) -> Stats {
    let vol = block_on(Volume::mount(card)).unwrap();
    let g = Geo::read(card, &vol);
    for f in &g.fats[1..] {
        if !g.exfat {
            assert!(
                card.data[g.fats[0]..g.fats[0] + g.fat_bytes] == card.data[*f..*f + g.fat_bytes],
                "FAT copies differ"
            );
        }
    }
    let mut used = vec![false; g.clusters as usize + 2];
    let mut mark = |cs: &[u32], what: &str| {
        for &c in cs {
            assert!((2..g.clusters + 2).contains(&c), "{what}: cluster {c}");
            assert!(!used[c as usize], "{what}: cluster {c} used twice");
            used[c as usize] = true;
        }
    };
    let mut bitmap_at = 0;
    if g.root_cluster != 0 {
        let root = g.chain(card, g.root_cluster);
        mark(&root, "root");
        if g.exfat {
            // System files and entry sets of the root.
            let data: Vec<u8> = root
                .iter()
                .flat_map(|&c| g.cluster_data(card, c).to_vec())
                .collect();
            for e in data.chunks(32) {
                if e[0] == 0x81 || e[0] == 0x82 {
                    let n = le64(e, 24).div_ceil(g.cluster_bytes as u64) as usize;
                    let cs = g.chain(card, le32(e, 20));
                    assert_eq!(cs.len(), n);
                    if e[0] == 0x81 {
                        bitmap_at = g.heap + (cs[0] as usize - 2) * g.cluster_bytes;
                    }
                    mark(&cs, "system file");
                }
            }
            check_sets(&data);
        }
    }
    let mut files = 0;
    let mut stack = vec![(vol.root(), String::from("/"))];
    while let Some((dir, path)) = stack.pop() {
        let mut it = dir.iter();
        let mut name = [0u8; NAME_BUF_LEN];
        while let Some(e) = block_on(it.next(&vol, card, &mut name)).unwrap() {
            let n = String::from_utf8(name[..e.name_len].to_vec()).unwrap();
            let cs = g.clusters_of(card, &e);
            mark(&cs, &format!("{path}{n}"));
            if e.attributes.is_dir() {
                if g.exfat {
                    assert_eq!(e.size, (cs.len() * g.cluster_bytes) as u64, "{path}{n}");
                    let data: Vec<u8> = cs
                        .iter()
                        .flat_map(|&c| g.cluster_data(card, c).to_vec())
                        .collect();
                    check_sets(&data);
                }
                stack.push((Dir::of::<()>(&vol, &e).unwrap(), format!("{path}{n}/")));
            } else {
                files += 1;
                assert_eq!(
                    cs.len() as u64,
                    e.size.div_ceil(g.cluster_bytes as u64),
                    "{path}{n}: clusters for size {}",
                    e.size
                );
            }
        }
    }
    let mut free = 0;
    for c in 2..g.clusters + 2 {
        let allocated = if g.exfat {
            let bit = (c - 2) as usize;
            card.data[bitmap_at + bit / 8] & (1 << (bit % 8)) != 0
        } else {
            g.fat(card, c) != 0
        };
        assert_eq!(allocated, used[c as usize], "cluster {c}");
        if !allocated {
            free += 1;
        }
    }
    if let Some(at) = g.fsinfo {
        let count = le32(&card.data, at + 488);
        assert!(
            count == 0xFFFF_FFFF || count == free,
            "FSInfo {count} != {free}"
        );
    }
    if g.exfat {
        let percent = card.data[g.boot + 112];
        let expect = (u64::from(g.clusters - free) * 100 / u64::from(g.clusters)) as u8;
        assert!(
            percent == 0xFF || percent == expect,
            "PercentInUse {percent} != {expect}"
        );
    }
    assert_eq!(block_on(vol.free_clusters(card)).unwrap(), free);
    Stats { free, files }
}

/// The checksum and name hash of every file entry set in exFAT directory
/// data. The hash up-cases through Unicode simple upper-case mappings,
/// which the standard up-case table follows.
fn check_sets(data: &[u8]) {
    let entries: Vec<&[u8]> = data.chunks(32).collect();
    let mut i = 0;
    while i < entries.len() {
        let e = entries[i];
        if e[0] == 0x00 {
            break;
        }
        if e[0] != 0x85 {
            i += 1;
            continue;
        }
        let n = e[1] as usize + 1;
        let set = &entries[i..i + n];
        let mut sum = 0u16;
        for (k, s) in set.iter().enumerate() {
            for (j, &b) in s.iter().enumerate() {
                if k != 0 || (j != 2 && j != 3) {
                    sum = sum.rotate_right(1).wrapping_add(u16::from(b));
                }
            }
        }
        assert_eq!(sum, le16(e, 2) as u16, "set checksum at entry {i}");
        let name_len = set[1][3] as usize;
        let units: Vec<u16> = set[2..]
            .iter()
            .flat_map(|s| (0..15).map(move |k| le16(s, 2 + 2 * k) as u16))
            .take(name_len)
            .collect();
        let mut hash = 0u16;
        for u in &units {
            let up = char::from_u32(u32::from(*u))
                .map(|c| {
                    let mut up = c.to_uppercase();
                    match (up.next(), up.next()) {
                        (Some(x), None) if (x as u32) < 0x1_0000 => x as u16,
                        _ => *u,
                    }
                })
                .unwrap_or(*u);
            for b in up.to_le_bytes() {
                hash = hash.rotate_right(1).wrapping_add(u16::from(b));
            }
        }
        assert_eq!(
            hash,
            le16(set[1], 4) as u16,
            "name hash of {}",
            String::from_utf16_lossy(&units)
        );
        i += n;
    }
}
