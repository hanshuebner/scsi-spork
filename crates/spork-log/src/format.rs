//! Number formats of the log (PLT-071) and byte strings as text.

use core::fmt;

/// An unsigned 8-bit value: `0x` and two upper-case hex digits.
#[derive(Clone, Copy)]
pub struct Hex8(pub u8);

/// An unsigned 32-bit value: `0x` and eight upper-case hex digits.
#[derive(Clone, Copy)]
pub struct Hex32(pub u32);

/// A byte array: hex bytes separated by spaces, cut after 33 bytes with
/// `... (total <n>)`.
#[derive(Clone, Copy)]
pub struct Bytes<'a>(pub &'a [u8]);

/// A byte string (a file name, an INQUIRY field) as text: UTF-8, with
/// `?` for invalid sequences and control characters.
#[derive(Clone, Copy)]
pub struct Text<'a>(pub &'a [u8]);

/// Bytes of an array [`Bytes`] shows.
const BYTES_SHOWN: usize = 33;

impl fmt::Display for Hex8 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{:02X}", self.0)
    }
}

impl fmt::Display for Hex32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{:08X}", self.0)
    }
}

impl fmt::Display for Bytes<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, b) in self.0.iter().take(BYTES_SHOWN).enumerate() {
            if i > 0 {
                f.write_str(" ")?;
            }
            write!(f, "{b:02X}")?;
        }
        if self.0.len() > BYTES_SHOWN {
            write!(f, " ... (total {})", self.0.len())?;
        }
        Ok(())
    }
}

impl fmt::Display for Text<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for chunk in self.0.utf8_chunks() {
            for c in chunk.valid().chars() {
                if c.is_control() {
                    f.write_str("?")?;
                } else {
                    fmt::Write::write_char(f, c)?;
                }
            }
            if !chunk.invalid().is_empty() {
                f.write_str("?")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::format;
    use std::vec::Vec;

    #[test]
    fn plt_071_unsigned_values_are_upper_case_hex() {
        assert_eq!(format!("{}", Hex8(0x0a)), "0x0A");
        assert_eq!(format!("{}", Hex32(0xbeef)), "0x0000BEEF");
    }

    #[test]
    fn plt_071_byte_arrays_are_cut_after_33_bytes() {
        assert_eq!(format!("{}", Bytes(&[0x12, 0, 0xab])), "12 00 AB");
        assert_eq!(format!("{}", Bytes(&[])), "");
        let long: Vec<u8> = (0..40).collect();
        let s = format!("{}", Bytes(&long));
        assert!(s.starts_with("00 01 02"));
        assert!(s.ends_with("1F 20 ... (total 40)"), "{s}");
        let exact: Vec<u8> = (0..33).collect();
        assert!(format!("{}", Bytes(&exact)).ends_with("1F 20"));
    }

    #[test]
    fn text_replaces_control_characters_and_invalid_utf8() {
        assert_eq!(format!("{}", Text(b"HD40_512.hda")), "HD40_512.hda");
        assert_eq!(format!("{}", Text("Größe\n".as_bytes())), "Größe?");
        assert_eq!(format!("{}", Text(b"a\xffb")), "a?b");
    }
}
