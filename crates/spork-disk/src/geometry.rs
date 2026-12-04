//! Disk geometry (DSK-48 to DSK-51).

/// Heads and sectors per track of a disk; cylinders follow from the
/// capacity (DSK-51).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Geometry {
    pub heads: u32,
    pub sectors_per_track: u32,
}

impl Geometry {
    /// Cylinders for a capacity of `blocks`, rounded down (DSK-51).
    pub fn cylinders(&self, blocks: u64) -> u64 {
        let per_cylinder = u64::from(self.heads) * u64::from(self.sectors_per_track);
        blocks.checked_div(per_cylinder).unwrap_or(0)
    }

    /// The capacity is a whole number of cylinders; capacities above
    /// 8 GiB are exempt from the DSK-52 warning.
    pub fn fits(&self, blocks: u64, block_size: u32) -> bool {
        let per_cylinder = u64::from(self.heads) * u64::from(self.sectors_per_track);
        blocks * u64::from(block_size) > 8 << 30
            || (per_cylinder != 0 && blocks % per_cylinder == 0)
    }

    /// `SectorsPerTrack` and `HeadsPerCylinder` when both are set and
    /// non-zero (DSK-48).
    pub fn configured(sectors_per_track: Option<u32>, heads: Option<u32>) -> Option<Geometry> {
        match (sectors_per_track, heads) {
            (Some(s), Some(h)) if s != 0 && h != 0 => Some(Geometry {
                heads: h,
                sectors_per_track: s,
            }),
            _ => None,
        }
    }

    /// Geometry derived from a capacity of `blocks` (DSK-49). In each step
    /// the head counts are tried from the largest down, and for each head
    /// count the sectors per track from 63 down; the first pair whose
    /// product divides the capacity within the cylinder limit is used.
    pub fn derive(blocks: u64) -> Geometry {
        let search = |heads: core::ops::RangeInclusive<u32>, max_cylinders: u64| {
            heads.rev().find_map(|h| {
                (1..=63u32).rev().find_map(|s| {
                    let per_cylinder = u64::from(h * s);
                    (blocks % per_cylinder == 0 && blocks / per_cylinder <= max_cylinders)
                        .then_some(Geometry {
                            heads: h,
                            sectors_per_track: s,
                        })
                })
            })
        };
        let found = if blocks <= 1_032_192 {
            search(1..=16, 1024)
        } else if blocks <= 16_514_064 {
            search(9..=16, 16383)
                .or_else(|| search(5..=16, 32767))
                .or_else(|| search(1..=16, 65535))
        } else {
            None
        };
        found.unwrap_or(Geometry {
            heads: 255,
            sectors_per_track: 63,
        })
    }
}

/// A standard flexible disk format (DSK-50).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct FloppyFormat {
    pub geometry: Geometry,
    /// Transfer rate in kbit/s for page 05h.
    pub rate_kbit: u16,
    /// Medium type for the mode parameter header.
    pub medium_type: u8,
    /// The image matched an entry of the DSK-50 table.
    pub standard: bool,
}

/// (blocks, block size, cylinders, heads, sectors, rate, medium type).
/// Medium types are those of SCSI-2 Table 153: 1Eh for the 3.5"
/// double-density disk, 02h (double-sided, unspecified) for the formats
/// the table has no code for.
const FLOPPY_FORMATS: [(u64, u32, u32, u32, u32, u16, u8); 9] = [
    (800, 512, 80, 1, 10, 250, 0x01),
    (720, 512, 40, 2, 9, 250, 0x12),
    (1280, 512, 80, 2, 8, 250, 0x1E),
    (1440, 512, 80, 2, 9, 250, 0x1E),
    (1600, 512, 80, 2, 10, 250, 0x1E),
    (2400, 512, 80, 2, 15, 500, 0x1A),
    (2880, 512, 80, 2, 18, 500, 0x02),
    (5760, 512, 80, 2, 36, 1000, 0x02),
    (1232, 1024, 77, 2, 8, 500, 0x02),
];

impl FloppyFormat {
    /// The format of a floppy image of `blocks` blocks of `block_size`
    /// bytes. `configured` geometry takes precedence over the table; an
    /// unmatched size uses DSK-49, 500 kbit/s and medium type 02h (more
    /// than one head) or 01h (DSK-50).
    pub fn of(blocks: u64, block_size: u32, configured: Option<Geometry>) -> FloppyFormat {
        let entry = FLOPPY_FORMATS
            .iter()
            .find(|e| e.0 == blocks && e.1 == block_size);
        match entry {
            Some(&(_, _, _, heads, sectors, rate, medium)) => FloppyFormat {
                geometry: configured.unwrap_or(Geometry {
                    heads,
                    sectors_per_track: sectors,
                }),
                rate_kbit: rate,
                medium_type: medium,
                standard: true,
            },
            None => {
                let geometry = configured.unwrap_or_else(|| Geometry::derive(blocks));
                FloppyFormat {
                    geometry,
                    rate_kbit: 500,
                    medium_type: if geometry.heads > 1 { 0x02 } else { 0x01 },
                    standard: false,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(heads: u32, sectors_per_track: u32) -> Geometry {
        Geometry {
            heads,
            sectors_per_track,
        }
    }

    #[test]
    fn dsk_49_small_disk() {
        // 20 MB disk: 40960 blocks = 16 × 40 × 64; 63 to 41 do not divide.
        assert_eq!(Geometry::derive(40960), g(16, 40));
        // 1 032 192 = 16 × 63 × 1024.
        assert_eq!(Geometry::derive(1_032_192), g(16, 63));
    }

    #[test]
    fn dsk_49_medium_disk_cylinder_limits() {
        // 2 GB: 4 194 304 blocks = 16 × 32 × 8192 cylinders (≤ 16383).
        assert_eq!(Geometry::derive(4_194_304), g(16, 32));
        // 16 514 064 = 16 × 63 × 16383.
        assert_eq!(Geometry::derive(16_514_064), g(16, 63));
    }

    #[test]
    fn dsk_49_no_fit_or_large() {
        // A prime capacity has no geometry within 1024 cylinders.
        assert_eq!(Geometry::derive(1_031_999), g(255, 63));
        assert_eq!(Geometry::derive(16_514_065), g(255, 63));
    }

    #[test]
    fn dsk_48_configured_needs_both() {
        assert_eq!(Geometry::configured(Some(25), Some(8)), Some(g(8, 25)));
        assert_eq!(Geometry::configured(Some(25), None), None);
        assert_eq!(Geometry::configured(Some(0), Some(8)), None);
    }

    #[test]
    fn dsk_50_floppy_table() {
        let f = FloppyFormat::of(2880, 512, None);
        assert_eq!(
            (f.geometry, f.rate_kbit, f.medium_type),
            (g(2, 18), 500, 0x02)
        );
        assert_eq!(FloppyFormat::of(1440, 512, None).medium_type, 0x1E);
        assert_eq!(FloppyFormat::of(5760, 512, None).medium_type, 0x02);
        assert_eq!(FloppyFormat::of(1232, 1024, None).medium_type, 0x02);
        let f = FloppyFormat::of(1232, 1024, None);
        assert_eq!(f.geometry.cylinders(1232), 77);
        let f = FloppyFormat::of(800, 512, None);
        assert_eq!((f.geometry, f.medium_type), (g(1, 10), 0x01));
        // Configured geometry wins; rate and medium stay from the table.
        let f = FloppyFormat::of(1440, 512, Some(g(1, 18)));
        assert_eq!((f.geometry, f.rate_kbit), (g(1, 18), 250));
    }

    #[test]
    fn dsk_50_unmatched_floppy() {
        let f = FloppyFormat::of(1000, 512, None);
        assert!(!f.standard);
        assert_eq!(f.rate_kbit, 500);
        assert_eq!(f.medium_type, if f.geometry.heads > 1 { 2 } else { 1 });
        let f = FloppyFormat::of(1440, 256, None);
        assert!(!f.standard);
    }

    #[test]
    fn dsk_51_dsk_52_cylinders_and_fit() {
        assert_eq!(g(4, 17).cylinders(1000), 14);
        assert!(!g(4, 17).fits(1000, 512));
        assert!(g(4, 17).fits(4 * 17 * 3, 512));
        assert!(g(4, 17).fits(17_000_001, 1024));
    }
}
