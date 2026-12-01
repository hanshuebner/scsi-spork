//! Card registers: CID, CSD, SCR, SD Status and the CMD6 switch status.

/// Bits `hi..=lo` of a big-endian register of `N` bytes, numbered as in the
/// register tables (bit 0 is the LSB of the last byte).
pub fn bits<const N: usize>(reg: &[u8; N], hi: usize, lo: usize) -> u32 {
    let mut v = 0u32;
    for bit in (lo..=hi).rev() {
        let byte = reg[N - 1 - bit / 8];
        v = (v << 1) | u32::from((byte >> (bit % 8)) & 1);
    }
    v
}

/// Card identification (CID).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Cid {
    pub manufacturer: u8,
    /// OEM/application ID, two ASCII characters.
    pub oem: [u8; 2],
    /// Product name, five ASCII characters.
    pub name: [u8; 5],
    /// Product revision, BCD n.m.
    pub revision: u8,
    pub serial: u32,
    pub year: u16,
    pub month: u8,
}

impl Cid {
    pub fn parse(r: &[u8; 16]) -> Cid {
        let date = bits(r, 19, 8);
        Cid {
            manufacturer: r[0],
            oem: [r[1], r[2]],
            name: [r[3], r[4], r[5], r[6], r[7]],
            revision: r[8],
            serial: u32::from_be_bytes([r[9], r[10], r[11], r[12]]),
            year: 2000 + (date >> 4) as u16,
            month: (date & 0xF) as u8,
        }
    }
}

/// Manufacturer names of PLT-056.
pub fn manufacturer_name(id: u8) -> Option<&'static str> {
    Some(match id {
        0x01 => "Panasonic",
        0x02 => "Kioxia/Toshiba",
        0x03 => "SanDisk",
        0x09 => "ATP",
        0x1B => "Samsung",
        0x1D => "ADATA",
        0x27 => "Phison",
        0x28 => "Lexar",
        0x30 => "SanDisk",
        0x31 => "Silicon Power",
        0x33 => "Toshiba",
        0x41 => "Kingston",
        0x6F => "STMicroelectronics",
        0x74 => "Transcend",
        0x76 => "Patriot",
        0x82 => "Sony",
        0x9C => "Angelbird",
        0xAD => "Lexar/Raspberry Pi",
        _ => return None,
    })
}

/// Card-specific data (CSD): capacity in 512-byte sectors.
pub fn csd_sectors(r: &[u8; 16]) -> Option<u64> {
    match bits(r, 127, 126) {
        0 => {
            let read_bl_len = bits(r, 83, 80);
            let c_size = u64::from(bits(r, 73, 62));
            let mult = bits(r, 49, 47);
            let bytes = (c_size + 1) << (mult + 2 + read_bl_len);
            Some(bytes / 512)
        }
        1 => Some((u64::from(bits(r, 69, 48)) + 1) * 1024),
        2 => Some((u64::from(bits(r, 75, 48)) + 1) * 1024),
        _ => None,
    }
}

/// SD Status (ACMD13): the speed class, 0, 2, 4, 6 or 10.
pub fn ssr_speed_class(ssr: &[u8; 64]) -> u8 {
    match ssr[8] {
        0 => 0,
        1 => 2,
        2 => 4,
        3 => 6,
        4 => 10,
        _ => 0,
    }
}

/// SD Status: the UHS speed grade, 0, 1 or 3.
pub fn ssr_uhs_grade(ssr: &[u8; 64]) -> u8 {
    ssr[14] >> 4
}

/// CMD6 switch status: function group 1 (access mode) supports high speed.
pub fn switch_supports_high_speed(status: &[u8; 64]) -> bool {
    bits(status, 401, 401) != 0
}

/// CMD6 switch status: the function selected in group 1 (0xF: refused).
pub fn switch_group1(status: &[u8; 64]) -> u8 {
    bits(status, 379, 376) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plt_056_cid_fields() {
        let cid = [
            0x03, b'S', b'D', b'S', b'C', b'6', b'4', b'G', 0x80, 0x12, 0x34, 0x56, 0x78, 0x01,
            0x7A, 0x01,
        ];
        let c = Cid::parse(&cid);
        assert_eq!(c.manufacturer, 3);
        assert_eq!(&c.oem, b"SD");
        assert_eq!(&c.name, b"SC64G");
        assert_eq!(c.revision, 0x80);
        assert_eq!(c.serial, 0x1234_5678);
        assert_eq!((c.year, c.month), (2023, 10));
        assert_eq!(manufacturer_name(3), Some("SanDisk"));
    }

    #[test]
    fn plt_051_csd_v2_capacity() {
        // C_SIZE = 0x00EDC7 (bits 69..48): (0xEDC7 + 1) * 512 KiB.
        let mut csd = [0u8; 16];
        csd[0] = 0x40;
        csd[7] = 0x00;
        csd[8] = 0xED;
        csd[9] = 0xC7;
        assert_eq!(csd_sectors(&csd), Some(0xEDC8 * 1024));
    }

    #[test]
    fn plt_051_csd_v1_capacity() {
        // READ_BL_LEN 9, C_SIZE 4095, C_SIZE_MULT 7: 2 GB at 512 bytes.
        let mut csd = [0u8; 16];
        csd[5] = 0x09; // bits 83..80
        // C_SIZE bits 73..62 all ones
        csd[6] = 0x03;
        csd[7] = 0xFF;
        csd[8] = 0xC0;
        // C_SIZE_MULT bits 49..47 = 7
        csd[9] = 0x03;
        csd[10] = 0x80;
        assert_eq!(csd_sectors(&csd), Some(4096 * 512 * 512 / 512));
    }
}
