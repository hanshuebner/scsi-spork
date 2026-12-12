//! The fixed-disk VHD footer appended to an image (INI-075, INI-076).

/// Footer length.
pub const FOOTER_LEN: usize = 512;

/// Cylinders, heads and sectors per track for `sectors` 512-byte
/// sectors, by the geometry algorithm of the Microsoft VHD
/// specification (appendix "CHS Calculation").
pub fn geometry(sectors: u64) -> (u16, u8, u8) {
    let mut total = sectors.min(65535 * 16 * 255);
    let (spt, heads, cyl_x_heads);
    if total >= 65535 * 16 * 63 {
        spt = 255u64;
        heads = 16u64;
        cyl_x_heads = total / spt;
    } else {
        let mut s = 17u64;
        let mut cxh = total / s;
        let mut h = cxh.div_ceil(1024).max(4);
        if cxh >= h * 1024 || h > 16 {
            s = 31;
            h = 16;
            cxh = total / s;
        }
        if cxh >= h * 1024 {
            s = 63;
            h = 16;
            cxh = total / s;
        }
        spt = s;
        heads = h;
        cyl_x_heads = cxh;
    }
    total = cyl_x_heads / heads;
    (total as u16, heads as u8, spt as u8)
}

/// The footer for an image of `bytes` bytes from SCSI ID `id`
/// (INI-076). The unique ID is derived from the ID and the size, so the
/// same drive gives the same footer.
pub fn footer(bytes: u64, id: u8) -> [u8; FOOTER_LEN] {
    let mut f = [0u8; FOOTER_LEN];
    f[0..8].copy_from_slice(b"conectix");
    f[8..12].copy_from_slice(&2u32.to_be_bytes());
    f[12..16].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    f[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
    // Timestamp 0 (bytes 24..28).
    f[28..32].copy_from_slice(b"bsci");
    f[32..36].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    f[36..40].copy_from_slice(b"Wi2k");
    f[40..48].copy_from_slice(&bytes.to_be_bytes());
    f[48..56].copy_from_slice(&bytes.to_be_bytes());
    let (c, h, s) = geometry(bytes / 512);
    f[56..58].copy_from_slice(&c.to_be_bytes());
    f[58] = h;
    f[59] = s;
    f[60..64].copy_from_slice(&2u32.to_be_bytes());
    f[68..84].copy_from_slice(&unique_id(bytes, id));
    // Saved state 0 and the rest zero; then the checksum over it all.
    let sum: u32 = f.iter().map(|&b| u32::from(b)).sum();
    f[64..68].copy_from_slice(&(!sum).to_be_bytes());
    f
}

/// 16 bytes from the ID and the size, spread by a fixed mixing function.
fn unique_id(bytes: u64, id: u8) -> [u8; 16] {
    let mut x = bytes ^ (u64::from(id) << 56) ^ 0x9E37_79B9_7F4A_7C15;
    let mut out = [0u8; 16];
    for chunk in out.chunks_mut(8) {
        // splitmix64
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        chunk.copy_from_slice(&z.to_be_bytes());
    }
    out
}
