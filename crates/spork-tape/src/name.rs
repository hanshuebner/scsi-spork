//! Tape image names: the record format a file name allows (TAP-40) and the
//! name of the next tape file of a folder tape (TAP-36).

use crate::store::NAME_MAX;

/// What the name of a single tape image file says about its format
/// (TAP-40).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Extension {
    /// `*.tap`: an empty file is a blank SIMH TAP tape.
    Tap,
    /// `*.tpc`: TPC is recognized, an empty file is a blank TPC tape.
    Tpc,
    Other,
}

impl Extension {
    pub fn of(name: &[u8]) -> Extension {
        let ends = |suffix: &[u8]| {
            name.len() >= suffix.len()
                && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
        };
        if ends(b".tap") {
            Extension::Tap
        } else if ends(b".tpc") {
            Extension::Tpc
        } else {
            Extension::Other
        }
    }
}

/// Increments the decimal digits of `digits` in place within their width;
/// `false` when they are all nines.
fn increment(digits: &mut [u8]) -> bool {
    for d in digits.iter_mut().rev() {
        if *d == b'9' {
            *d = b'0';
        } else {
            *d += 1;
            return true;
        }
    }
    false
}

/// Writes the name of the tape file following `name` into `out` and
/// returns its length, or `None` when it would be longer than
/// [`NAME_MAX`] (TAP-36).
pub fn next_name(name: &[u8], out: &mut [u8; NAME_MAX]) -> Option<usize> {
    if name.len() > NAME_MAX {
        return None;
    }
    let mut n = [0u8; NAME_MAX];
    n[..name.len()].copy_from_slice(name);
    let n = &mut n[..name.len()];
    let dot = name.iter().rposition(|&b| b == b'.');
    let base_end = dot.unwrap_or(name.len());

    let ext_start = dot.map_or(name.len(), |d| d + 1);
    let numeric_ext = ext_start < name.len() && name[ext_start..].iter().all(u8::is_ascii_digit);
    if numeric_ext && increment(&mut n[ext_start..]) {
        out[..name.len()].copy_from_slice(n);
        return Some(name.len());
    }
    if !numeric_ext {
        let run = n[..base_end]
            .iter()
            .rev()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if run > 0 && run < 16 && increment(&mut n[base_end - run..base_end]) {
            out[..name.len()].copy_from_slice(n);
            return Some(name.len());
        }
    }

    // Insert `_001` before the extension, from the original name.
    let len = name.len() + 4;
    if len > NAME_MAX {
        return None;
    }
    out[..base_end].copy_from_slice(&name[..base_end]);
    out[base_end..base_end + 4].copy_from_slice(b"_001");
    out[base_end + 4..len].copy_from_slice(&name[base_end..]);
    Some(len)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    fn next(name: &str) -> Option<Vec<u8>> {
        let mut out = [0u8; NAME_MAX];
        next_name(name.as_bytes(), &mut out).map(|n| out[..n].to_vec())
    }

    #[test]
    fn tap_36_numeric_extension() {
        assert_eq!(next("tape.000").unwrap(), b"tape.001");
        assert_eq!(next("tape.009").unwrap(), b"tape.010");
    }

    #[test]
    fn tap_36_digit_run_in_base_name() {
        assert_eq!(next("tape_001.tap").unwrap(), b"tape_002.tap");
        assert_eq!(next("vol19").unwrap(), b"vol20");
    }

    #[test]
    fn tap_36_insert_suffix() {
        assert_eq!(next("backup.tap").unwrap(), b"backup_001.tap");
        assert_eq!(next("backup").unwrap(), b"backup_001");
        assert_eq!(next("tape_99.tar").unwrap(), b"tape_99_001.tar");
        assert_eq!(next("tape.999").unwrap(), b"tape_001.999");
        // A run of 16 digits does not count as a counter.
        assert_eq!(
            next("t1234567890123456.x").unwrap(),
            b"t1234567890123456_001.x"
        );
    }

    #[test]
    fn tap_36_too_long() {
        let long = "a".repeat(NAME_MAX - 2);
        assert!(next(&long).is_none());
        let long9 = "a".repeat(NAME_MAX - 1) + "8";
        assert_eq!(next(&long9).unwrap().last(), Some(&b'9'));
    }

    #[test]
    fn tap_40_extension() {
        assert_eq!(Extension::of(b"TP0.TAP"), Extension::Tap);
        assert_eq!(Extension::of(b"backup.tpc"), Extension::Tpc);
        assert_eq!(Extension::of(b"TP0.img"), Extension::Other);
        assert_eq!(Extension::of(b"tap"), Extension::Other);
    }
}
