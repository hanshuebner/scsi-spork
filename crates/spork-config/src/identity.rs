//! INQUIRY identity strings: defaults per device type and quirks
//! (CFG-050, DSK-4), configured values (CFG-010, CFG-013), names from the
//! image (DSK-8) and field formatting (CFG-031, DSK-5, DSK-7).

use crate::image_name::DeviceType;
use crate::settings::{DeviceSettings, Quirks};

/// The formatted identity of one device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub vendor: [u8; 8],
    pub product: [u8; 16],
    pub version: [u8; 4],
    /// `None`: use the SD card serial number ([`sd_serial`], CFG-032).
    pub serial: Option<[u8; 16]>,
}

/// Board-dependent parts of the default identity (CFG-050).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Platform<'a> {
    /// Product of the Apple fixed-disk identity, e.g. `BlueSCSI Pico`.
    pub apple_disk_product: &'a [u8],
    /// The platform revision string (PLT-001).
    pub revision: &'a [u8],
}

struct Defaults<'a> {
    vendor: &'a [u8],
    product: &'a [u8],
    version: &'a [u8],
    serial: Option<&'a [u8]>,
}

fn defaults<'a>(t: DeviceType, quirks: Quirks, p: Platform<'a>) -> Defaults<'a> {
    use DeviceType::*;
    let apple = quirks == Quirks::Apple;
    let rev = p.revision;
    let d = |vendor: &'a [u8], product: &'a [u8], version: &'a [u8], serial: Option<&'a [u8]>| {
        Defaults {
            vendor,
            product,
            version,
            serial,
        }
    };
    match (t, apple) {
        (Fixed, true) => d(b"QUANTUM", p.apple_disk_product, rev, Some(b"1.0")),
        (Fixed, false) => d(b"BLUESCSI", b"HARDDRIVE", rev, None),
        (Removable, true) => d(b"IOMEGA", b"BETA230", rev, Some(b"2.02")),
        (Removable, false) => d(b"BLUESCSI", b"REMOVABLE", rev, None),
        (Optical, true) => d(b"BlueSCSI", b"CD-ROM CDU-55S", b"1.9a", None),
        (Optical, false) => d(b"BLUESCSI", b"CDROM", rev, None),
        (Floppy, true) => d(b"IOMEGA", b"Io20S         *F", b"PP33", None),
        (Floppy, false) => d(b"BLUESCSI", b"FLOPPY", rev, None),
        (MagnetoOptical, true) => d(b"MOST", b"RMD-5200", rev, Some(b"1.0")),
        (MagnetoOptical, false) => d(b"BLUESCSI", b"MO_DRIVE", rev, None),
        (Network, _) => d(b"Dayna", b"SCSI/Link", b"2.0f", None),
        (AmigaNetwork, _) => d(b"AmigaNET", b"SCSI/Link", b"1.0f", None),
        (Tape, true) => d(b"BlueSCSI", b"APPLE_TAPE", rev, None),
        (Tape, false) => d(b"BLUESCSI", b"TAPE", rev, None),
        (Zip100, _) => d(b"IOMEGA", b"ZIP 100", b"D.13", None),
        (Printer, _) => d(b"APPLE", b"PERSONAL LASER", b"1.00", None),
    }
}

/// The identity of a device of type `t`. `image_name` is the image file
/// name without directory, used with `NameFromImage`.
pub fn identity(
    d: &DeviceSettings<'_>,
    t: DeviceType,
    quirks: Quirks,
    platform: Platform<'_>,
    image_name: &[u8],
) -> Identity {
    let def = defaults(t, quirks, platform);
    let right = d.right_align_strings;
    let (vendor, product) = if d.name_from_image {
        let base = match image_name.iter().rposition(|&b| b == b'.') {
            Some(dot) => &image_name[..dot],
            None => image_name,
        };
        let (v, p) = base.split_at(base.len().min(8));
        (field(v, right), field(&p[..p.len().min(16)], right))
    } else {
        (
            field(d.vendor.resolve(t).unwrap_or(def.vendor), right),
            field(d.product.resolve(t).unwrap_or(def.product), right),
        )
    };
    let serial = d.serial.resolve(t).or(def.serial).map(serial_field);
    Identity {
        vendor,
        product,
        version: field(d.version.resolve(t).unwrap_or(def.version), right),
        serial,
    }
}

/// A fixed-width field: bytes outside 0x20–0x7E become spaces, the value is
/// truncated to the width and padded with spaces, left-aligned or, with
/// surrounding spaces trimmed, right-aligned (CFG-031, DSK-5, DSK-7).
pub fn field<const N: usize>(value: &[u8], right: bool) -> [u8; N] {
    let mut out = [b' '; N];
    let printable = |b: u8| if (0x20..=0x7E).contains(&b) { b } else { b' ' };
    if right {
        let v = trim_spaces(value);
        let v = &v[..v.len().min(N)];
        for (o, &b) in out[N - v.len()..].iter_mut().zip(v) {
            *o = printable(b);
        }
    } else {
        for (o, &b) in out.iter_mut().zip(value) {
            *o = printable(b);
        }
    }
    out
}

fn trim_spaces(v: &[u8]) -> &[u8] {
    let start = v.iter().position(|&b| b != b' ').unwrap_or(v.len());
    let end = v.iter().rposition(|&b| b != b' ').map_or(start, |e| e + 1);
    &v[start..end]
}

/// The serial field: always right-aligned (CFG-031).
fn serial_field(v: &[u8]) -> [u8; 16] {
    field(v, true)
}

/// The serial from the SD card CID product serial number: eight upper-case
/// hex digits, right-aligned in the field (CFG-032, DSK-6).
pub fn sd_serial(psn: u32) -> [u8; 16] {
    let mut hex = [0u8; 8];
    for (i, h) in hex.iter_mut().enumerate() {
        let nibble = (psn >> (28 - 4 * i)) & 0xF;
        *h = b"0123456789ABCDEF"[nibble as usize];
    }
    serial_field(&hex)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Board, Ini, Settings};

    const PICO: Platform<'static> = Platform {
        apple_disk_product: b"BlueSCSI Pico",
        revision: b"2026",
    };

    fn devices(text: &'static str) -> Settings<'static> {
        let board = Board {
            ids: 8,
            max_width: 0,
            cd_audio_default: false,
        };
        Settings::from_ini(&Ini::new(text.as_bytes()), board, |_| {})
    }

    fn id(s: &Settings<'_>, n: usize, t: DeviceType, q: Quirks, image: &str) -> Identity {
        identity(&s.devices[n], t, q, PICO, image.as_bytes())
    }

    #[test]
    fn cfg_050_apple_and_generic_defaults() {
        let s = devices("");
        let a = id(&s, 0, DeviceType::Fixed, Quirks::Apple, "HD0.img");
        assert_eq!(&a.vendor, b"QUANTUM ");
        assert_eq!(&a.product, b"BlueSCSI Pico   ");
        assert_eq!(&a.version, b"2026");
        assert_eq!(a.serial, Some(*b"             1.0"));
        let g = id(&s, 0, DeviceType::Fixed, Quirks::None, "HD0.img");
        assert_eq!(&g.vendor, b"BLUESCSI");
        assert_eq!(&g.product, b"HARDDRIVE       ");
        assert_eq!(g.serial, None);
        let f = id(&s, 0, DeviceType::Floppy, Quirks::Apple, "FD0.img");
        assert_eq!(&f.product, b"Io20S         *F");
        let n = id(&s, 0, DeviceType::Network, Quirks::Apple, "NE0");
        assert_eq!((&n.vendor, &n.version), (b"Dayna   ", b"2.0f"));
    }

    #[test]
    fn cfg_031_dsk_5_formatting() {
        let s = devices(
            "[SCSI1]\nVendor=TOOLONGVENDOR\nProduct=caf\u{e9}\n\
             [SCSI2]\nVendor=  AB  \nRightAlignStrings=1\nSerial= 42 \n",
        );
        let a = id(&s, 1, DeviceType::Fixed, Quirks::None, "HD1.img");
        assert_eq!(&a.vendor, b"TOOLONGV");
        // é is two UTF-8 bytes outside 0x20–0x7E.
        assert_eq!(&a.product, b"caf             ");
        let b = id(&s, 2, DeviceType::Fixed, Quirks::None, "HD2.img");
        assert_eq!(&b.vendor, b"      AB");
        assert_eq!(&b.version, b"2026");
        assert_eq!(b.serial, Some(*b"              42"));
    }

    #[test]
    fn dsk_8_name_from_image() {
        let s = devices("[SCSI3]\nNameFromImage=1\nVendor=IGNORED\n");
        let i = id(
            &s,
            3,
            DeviceType::Fixed,
            Quirks::None,
            "HD3_QUANTUMFireball1080.hda",
        );
        assert_eq!(&i.vendor, b"HD3_QUAN");
        assert_eq!(&i.product, b"TUMFireball1080 ");
        let short = id(&s, 3, DeviceType::Fixed, Quirks::None, "HD3.img");
        assert_eq!(&short.vendor, b"HD3     ");
        assert_eq!(&short.product, b"                ");
    }

    #[test]
    fn cfg_032_sd_serial() {
        assert_eq!(&sd_serial(0x0012_ABCD), b"        0012ABCD");
    }
}
