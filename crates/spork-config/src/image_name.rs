//! What an entry name in a scanned directory means (CFG-070 to CFG-079,
//! CFG-100).

/// Device types, numbered as the `Type` key (CFG-030, DSK-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum DeviceType {
    Fixed = 0,
    Removable = 1,
    Optical = 2,
    Floppy = 3,
    MagnetoOptical = 4,
    Tape = 5,
    Network = 6,
    Zip100 = 7,
    AmigaNetwork = 8,
    Printer = 9,
}

impl DeviceType {
    /// The device type for a `Type` key value.
    pub fn from_key(v: i64) -> Option<Self> {
        use DeviceType::*;
        Some(match v {
            0 => Fixed,
            1 => Removable,
            2 => Optical,
            3 => Floppy,
            4 => MagnetoOptical,
            5 => Tape,
            6 => Network,
            7 => Zip100,
            8 => AmigaNetwork,
            9 => Printer,
            _ => return None,
        })
    }

    /// The device type of an image name prefix (CFG-072), case-insensitive.
    pub fn from_prefix(prefix: [u8; 2]) -> Option<Self> {
        use DeviceType::*;
        Some(match prefix.map(|b| b.to_ascii_uppercase()) {
            [b'H', b'D'] => Fixed,
            [b'C', b'D'] => Optical,
            [b'F', b'D'] => Floppy,
            [b'M', b'O'] => MagnetoOptical,
            [b'R', b'E'] => Removable,
            [b'T', b'P'] => Tape,
            [b'Z', b'P'] => Zip100,
            [b'P', b'R'] => Printer,
            [b'N', b'E'] => Network,
            [b'A', b'M'] => AmigaNetwork,
            _ => return None,
        })
    }

    /// Default block size (CFG-012).
    pub fn default_block_size(self) -> u32 {
        if self == DeviceType::Optical {
            2048
        } else {
            512
        }
    }

    /// Tape, network and printer devices may have empty image files
    /// (CFG-079).
    pub fn allows_empty_image(self) -> bool {
        matches!(
            self,
            DeviceType::Tape | DeviceType::Network | DeviceType::AmigaNetwork | DeviceType::Printer
        )
    }
}

/// Supported block sizes (OQ-DSK-1: one range for file names, `BlockSize`
/// and MODE SELECT).
pub const BLOCK_SIZES: core::ops::RangeInclusive<u32> = 64..=8192;

/// The meaning of a name in a scanned directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameKind<'a> {
    /// An image name with a device prefix.
    Image(ImageName),
    /// `CLEAR_ROM`: erase the ROM drive header (CFG-071).
    ClearRom,
    /// `create…`: create an empty image (CFG-100).
    Create(Result<CreateCommand<'a>, CreateError>),
    /// An archive, ignored with a log line (CFG-076).
    Compressed,
    /// Ignored without a log line: not starting with a letter or digit, an
    /// ignored extension, or no device prefix.
    Ignored,
}

/// What an image name encodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ImageName {
    pub device_type: DeviceType,
    /// `None`: the name has no valid ID character and the ID is assigned
    /// (CFG-073, OQ-PLT-1).
    pub id: Option<u8>,
    /// The LUN digit after the ID, when present (CFG-074).
    pub lun: Option<u8>,
    /// Block size after the first `_` (CFG-075).
    pub block_size: Option<u32>,
    /// `.rom`: program into the ROM drive (CFG-077).
    pub rom: bool,
    /// `.vhd` (CFG-078).
    pub vhd: bool,
}

const SILENT: &[&[u8]] = &[
    b"rom_loaded",
    b"cue",
    b"txt",
    b"rtf",
    b"md",
    b"nfo",
    b"pdf",
    b"doc",
    b"ini",
    b"mid",
    b"midi",
    b"aiff",
    b"mp3",
    b"m4a",
    b"ori",
    b"ovl",
];

const ARCHIVES: &[&[u8]] = &[
    b"tar", b"tgz", b"gz", b"bz2", b"tbz2", b"xz", b"zst", b"z", b"zip", b"zipx", b"rar", b"lzh",
    b"lha", b"lzo", b"lz4", b"arj", b"dmg", b"hqx", b"cpt", b"7z", b"s7z", b"wav", b"mar",
];

/// The extension after the last `.`, if any.
pub fn extension(name: &[u8]) -> Option<&[u8]> {
    let dot = name.iter().rposition(|&b| b == b'.')?;
    Some(&name[dot + 1..])
}

fn has_extension(name: &[u8], list: &[&[u8]]) -> bool {
    extension(name).is_some_and(|e| list.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Names that are never images (CFG-076): not starting with a
/// letter or digit, or with an ignored or archive extension.
pub fn excluded(name: &[u8]) -> bool {
    !name.first().is_some_and(u8::is_ascii_alphanumeric)
        || has_extension(name, SILENT)
        || has_extension(name, ARCHIVES)
}

/// Classifies `name`. `wide` selects the Ultra Wide ID range 0–15.
pub fn classify(name: &[u8], wide: bool) -> NameKind<'_> {
    if name.eq_ignore_ascii_case(b"CLEAR_ROM") {
        return NameKind::ClearRom;
    }
    if name.len() >= 6 && name[..6].eq_ignore_ascii_case(b"create") {
        return NameKind::Create(parse_create(&name[6..]));
    }
    if !name.first().is_some_and(u8::is_ascii_alphanumeric) || has_extension(name, SILENT) {
        return NameKind::Ignored;
    }
    if has_extension(name, ARCHIVES) {
        return NameKind::Compressed;
    }
    match image_name(name, wide) {
        Some(n) => NameKind::Image(n),
        None => NameKind::Ignored,
    }
}

/// The image meaning of a name with a device prefix (CFG-072 to CFG-078).
pub fn image_name(name: &[u8], wide: bool) -> Option<ImageName> {
    let device_type = DeviceType::from_prefix([*name.first()?, *name.get(1)?])?;
    let id = if name.len() == 2 {
        Some(1)
    } else {
        id_char(name, wide)
    };
    let lun = id
        .filter(|_| name.len() > 2)
        .and_then(|_| name.get(3))
        .filter(|b| b.is_ascii_digit())
        .map(|b| b - b'0');
    let ext = |e: &[u8]| extension(name).is_some_and(|x| x.eq_ignore_ascii_case(e));
    Some(ImageName {
        device_type,
        id,
        lun,
        block_size: block_size(name),
        rom: ext(b"rom"),
        vhd: ext(b"vhd"),
    })
}

/// The SCSI ID from the third character (CFG-073).
fn id_char(name: &[u8], wide: bool) -> Option<u8> {
    let c = *name.get(2)?;
    let max = if wide { 15 } else { 7 };
    let id = match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' | b'A'..=b'F' => {
            // A letter is an ID only when followed by a digit, a
            // non-alphanumeric character or the end of the name.
            let next_ok = name
                .get(3)
                .is_none_or(|n| n.is_ascii_digit() || !n.is_ascii_alphanumeric());
            if !next_ok {
                return None;
            }
            c.to_ascii_uppercase() - b'A' + 10
        }
        _ => return None,
    };
    (id <= max).then_some(id)
}

/// The block size after the first `_` (CFG-075), within [`BLOCK_SIZES`].
fn block_size(name: &[u8]) -> Option<u32> {
    let us = name.iter().position(|&b| b == b'_')?;
    let digits = &name[us + 1..];
    let n = digits
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .try_fold(0u32, |n, &b| {
            n.checked_mul(10)?.checked_add(u32::from(b - b'0'))
        })?;
    let has_digits = digits.first().is_some_and(u8::is_ascii_digit);
    (has_digits && BLOCK_SIZES.contains(&n)).then_some(n)
}

/// A usual block size (256 to 4096) after a `_` anywhere in `name`, when
/// none there is `used` (SCF-61a); the last of several.
pub fn other_block_size(name: &[u8], used: u32) -> Option<u32> {
    let mut found = None;
    for part in name.split(|&b| b == b'_').skip(1) {
        let end = part
            .iter()
            .position(|b| !b.is_ascii_alphanumeric())
            .unwrap_or(part.len());
        let n = match &part[..end] {
            b"256" => 256,
            b"512" => 512,
            b"1024" => 1024,
            b"2048" => 2048,
            b"4096" => 4096,
            _ => continue,
        };
        if n == used {
            return None;
        }
        found = Some(n);
    }
    found
}

/// An image creation command (CFG-100).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreateCommand<'a> {
    pub size: u64,
    /// Target file name with a trailing `.txt` removed.
    pub name: &'a [u8],
    /// The target name is `name` plus `.bin`, because `name` has no
    /// extension.
    pub add_bin: bool,
}

impl CreateCommand<'_> {
    /// Length of the target file name.
    pub fn target_len(&self) -> usize {
        self.name.len() + if self.add_bin { 4 } else { 0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum CreateError {
    /// The size is missing, malformed or too large.
    Size,
    /// The target name is 5 characters or fewer.
    NameTooShort,
}

fn is_separator(b: &u8) -> bool {
    matches!(b, b' ' | b'-' | b'_')
}

/// Parses what follows `create`.
fn parse_create(rest: &[u8]) -> Result<CreateCommand<'_>, CreateError> {
    let start = rest
        .iter()
        .position(|b| !is_separator(b))
        .unwrap_or(rest.len());
    let rest = &rest[start..];
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 {
        return Err(CreateError::Size);
    }
    let number = rest[..digits].iter().try_fold(0u64, |n, &b| {
        n.checked_mul(10)?.checked_add(u64::from(b - b'0'))
    });
    let number = number.ok_or(CreateError::Size)?;
    let mut rest = &rest[digits..];
    let shift = match rest.first().map(u8::to_ascii_lowercase) {
        Some(b'k') => 10,
        Some(b'm') => 20,
        Some(b'g') => 30,
        _ => 0,
    };
    let unit_shift = if shift == 0 {
        20
    } else {
        rest = &rest[1..];
        for suffix in *b"ib" {
            if rest
                .first()
                .is_some_and(|b| b.to_ascii_lowercase() == suffix)
            {
                rest = &rest[1..];
            }
        }
        shift
    };
    let size = number
        .checked_mul(1u64 << unit_shift)
        .ok_or(CreateError::Size)?;
    let start = rest
        .iter()
        .position(|b| !is_separator(b))
        .unwrap_or(rest.len());
    let mut name = &rest[start..];
    if extension(name).is_some_and(|e| e.eq_ignore_ascii_case(b"txt")) {
        name = &name[..name.len() - 4];
    }
    let command = CreateCommand {
        size,
        name,
        add_bin: extension(name).is_none(),
    };
    if command.target_len() <= 5 {
        return Err(CreateError::NameTooShort);
    }
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use DeviceType::*;

    fn img(name: &str) -> ImageName {
        match classify(name.as_bytes(), false) {
            NameKind::Image(i) => i,
            other => panic!("{name}: {other:?}"),
        }
    }

    fn img_wide(name: &str) -> ImageName {
        match classify(name.as_bytes(), true) {
            NameKind::Image(i) => i,
            other => panic!("{name}: {other:?}"),
        }
    }

    #[test]
    fn cfg_072_prefixes_select_the_device_type() {
        for (name, t) in [
            ("HD1.img", Fixed),
            ("cd2.iso", Optical),
            ("Fd3.img", Floppy),
            ("MO4.img", MagnetoOptical),
            ("RE5.img", Removable),
            ("TP6", Tape),
            ("ZP0.img", Zip100),
            ("PR1", Printer),
            ("NE4.hda", Network),
            ("AM4.hda", AmigaNetwork),
        ] {
            assert_eq!(img(name).device_type, t, "{name}");
        }
        assert_eq!(classify(b"XX1.img", false), NameKind::Ignored);
        assert_eq!(classify(b"notes", false), NameKind::Ignored);
        // Any name with a prefix counts, also one meant as prose.
        assert_eq!(img("readme").device_type, Removable);
    }

    #[test]
    fn cfg_073_id_character() {
        assert_eq!(img("HD3.img").id, Some(3));
        assert_eq!(img("HD10_512.hda").id, Some(1));
        assert_eq!(img("HD.img").id, None, "third character is not an ID");
        assert_eq!(img("HD8.img").id, None, "8 is outside the narrow range");
        assert_eq!(img("HD").id, Some(1), "two-character name");
        assert_eq!(img("HDfoo.img").id, None);
        assert_eq!(img("CDaudio.iso").id, None);
    }

    #[test]
    fn cfg_073_wide_ids() {
        assert_eq!(img_wide("HD9.img").id, Some(9));
        assert_eq!(img_wide("HDA0").id, Some(10));
        assert_eq!(img_wide("HDA").id, Some(10));
        assert_eq!(img_wide("HDA_512.img").id, Some(10));
        assert_eq!(img_wide("CDb.iso").id, Some(11));
        assert_eq!(img_wide("HDfoo.img").id, None, "f followed by a letter");
        assert_eq!(img_wide("CDaudio.iso").id, None);
        assert_eq!(img("HDA0").id, None, "letters are no IDs on narrow boards");
    }

    #[test]
    fn cfg_074_lun_digit() {
        assert_eq!(img("HD10.img").lun, Some(0));
        assert_eq!(img("HD13.img").lun, Some(3));
        assert_eq!(img("HD1.img").lun, None);
        assert_eq!(img("HD1x.img").lun, None);
    }

    #[test]
    fn cfg_075_block_size_after_first_underscore() {
        assert_eq!(img("HD10_512.hda").block_size, Some(512));
        assert_eq!(img("CD3_2048.iso").block_size, Some(2048));
        assert_eq!(img("HD1_4096_x_512.img").block_size, Some(4096));
        assert_eq!(img("HD1.img").block_size, None);
        assert_eq!(img("HD1_abc.img").block_size, None);
        // OQ-DSK-1: 64–8192.
        assert_eq!(img("HD1_32.img").block_size, None);
        assert_eq!(img("HD1_64.img").block_size, Some(64));
        assert_eq!(img("HD1_8192.img").block_size, Some(8192));
        assert_eq!(img("HD1_16384.img").block_size, None);
        assert_eq!(img("HD1_99999999999.img").block_size, None);
    }

    #[test]
    fn cfg_076_ignored_names_and_extensions() {
        for name in [
            ".HD1.img",
            "_HD1.img",
            "HD1.cue",
            "HD1.TXT",
            "HD1.rom_loaded",
            "HD1.ori",
        ] {
            assert_eq!(
                classify(name.as_bytes(), false),
                NameKind::Ignored,
                "{name}"
            );
        }
        for name in ["HD1.zip", "HD1.img.gz", "CD1.7Z", "HD1.dmg"] {
            assert_eq!(
                classify(name.as_bytes(), false),
                NameKind::Compressed,
                "{name}"
            );
        }
    }

    #[test]
    fn cfg_077_cfg_078_rom_and_vhd() {
        assert!(img("HD5.rom").rom);
        assert!(img("HD5.VHD").vhd);
        assert!(!img("HD5.img").rom);
    }

    #[test]
    fn cfg_071_special_names() {
        assert_eq!(classify(b"clear_rom", false), NameKind::ClearRom);
        assert!(matches!(
            classify(b"CREATE 1G HD1.img", false),
            NameKind::Create(_)
        ));
    }

    fn create(name: &str) -> Result<(u64, std::string::String), CreateError> {
        match classify(name.as_bytes(), false) {
            NameKind::Create(r) => r.map(|c| {
                let mut t = std::string::String::from_utf8(c.name.to_vec()).unwrap();
                if c.add_bin {
                    t.push_str(".bin");
                }
                (c.size, t)
            }),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn cfg_100_create_commands() {
        assert_eq!(
            create("Create_1024M_HD40.txt"),
            Ok((1 << 30, "HD40.bin".into()))
        );
        assert_eq!(create("create 2G HD1.hda"), Ok((2 << 30, "HD1.hda".into())));
        assert_eq!(
            create("create-512kib-HD2_512.img"),
            Ok((512 << 10, "HD2_512.img".into()))
        );
        assert_eq!(
            create("create 100MB HD3x"),
            Ok((100 << 20, "HD3x.bin".into()))
        );
        assert_eq!(
            create("create 10 CD3 game.iso"),
            Ok((10 << 20, "CD3 game.iso".into()))
        );
        assert_eq!(create("createGiB HD1.img"), Err(CreateError::Size));
        assert_eq!(
            create("create 1G A"),
            Err(CreateError::NameTooShort),
            "A.bin"
        );
        assert_eq!(create("create 1G AB"), Ok((1 << 30, "AB.bin".into())));
        assert_eq!(create("create 1G .img"), Err(CreateError::NameTooShort));
        assert_eq!(create("create 1G HD.txt"), Ok((1 << 30, "HD.bin".into())));
        assert_eq!(create("create 1G HD"), Ok((1 << 30, "HD.bin".into())));
        assert_eq!(
            create("create 1G H"),
            Err(CreateError::NameTooShort),
            "H.bin"
        );
        assert_eq!(
            create("create 99999999999999999999G x.img"),
            Err(CreateError::Size)
        );
    }

    #[test]
    fn cfg_079_empty_image_exemptions() {
        assert!(Tape.allows_empty_image());
        assert!(Printer.allows_empty_image());
        assert!(!Fixed.allows_empty_image());
    }
}
