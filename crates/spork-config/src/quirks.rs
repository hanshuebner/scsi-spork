//! Named host quirks and quirk profiles (SCF-20 to SCF-25, CFG-130).
//!
//! A quirk is one host-compatibility behavior of TGT-, DSK-, CDR- or TAP-;
//! the profiles of CFG-130 are named sets of quirks.

use core::fmt;

use crate::settings::Quirks;

/// One quirk (SCF-20).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Quirk {
    /// TGT-114.
    AppleIdentity,
    /// TGT-115.
    AppleModePage,
    /// TGT-116.
    AppleCdAudio,
    /// DSK-47.
    AppleImageCheck,
    /// TGT-117.
    OmtiStatusId,
    /// TGT-118.
    OmtiLink,
    /// TGT-119.
    OmtiSense,
    /// TGT-120; acts on the bus.
    XebecSelection,
    /// TGT-121.
    XebecStatus,
    /// TGT-122.
    XebecSense,
    /// TGT-123.
    Inquiry254,
    /// TGT-124.
    X68000Tur,
    /// TGT-125; acts on the bus.
    EwsdStatusDelay,
    /// TGT-126.
    EwsdUnitAttention,
    /// TGT-127.
    Sense22,
    /// TGT-128.
    Pc98ModePages,
    /// TGT-129.
    Pc98BlockCount,
    /// TGT-130.
    Pc98FormatPage,
    /// TGT- Section 16.
    As400,
    /// QRK-701: filemarks a raw tape cannot hold end GOOD unstored.
    TapeRawFilemarks,
    /// QRK-501: a short eject-button press ejects a locked medium.
    EjectOverridesLock,
    /// QRK-502: a stopped unit serves medium access.
    StoppedUnitServesMedia,
    /// QRK-503: page 03h with PS and C0h, CD-ROM pages 01h and 07h of
    /// length 0Ah.
    OriginalModePages,
    /// QRK-201: a selection aborted before BSY is completed (TGT-12);
    /// acts on the bus.
    LateSelection,
    /// QRK-202: the automatic selection delay is 1 ms for SCSI-1 hosts
    /// (TGT-13); acts on the bus.
    Scsi1SelectionDelay,
    /// QRK-203: SCSI-1 mode INQUIRY reports SCSI-2 version and features
    /// (TGT-97).
    InquiryScsi2Features,
    /// QRK-301: unit attention is never reported (TGT-18, TGT-87).
    NoUnitAttention,
    /// QRK-302: reset unit attentions carry 29/01, 29/02, 29/03 (TGT-86).
    ResetAscq,
    /// QRK-401: MODE SELECT accepts and ignores what it cannot change
    /// (TGT-140, TGT-143).
    LenientModeSelect,
    /// QRK-402: MODE SENSE PC = 2 and 3 return the current values
    /// (TGT-135).
    ModeSavedCurrent,
    /// QRK-801: a first CDB byte 1Fh is the ICD prefix (TGT-63).
    IcdPrefix,
    /// QRK-802: OMTI C0h and C2h on every device (TGT-111).
    OmtiCommands,
    /// QRK-204: a WDTR that keeps the width at 8 bits after an SDTR in
    /// the same connection keeps the synchronous agreement (TGT-44); on
    /// by default (QRK-1b).
    WdtrKeepsSync,
    /// TGT-122a: ATN is ignored.
    XebecNoAtn,
}

/// Every quirk with its name, in bit order of [`QuirkSet`].
pub static QUIRKS: [(Quirk, &str); 34] = [
    (Quirk::AppleIdentity, "apple-identity"),
    (Quirk::AppleModePage, "apple-mode-page"),
    (Quirk::AppleCdAudio, "apple-cd-audio"),
    (Quirk::AppleImageCheck, "apple-image-check"),
    (Quirk::OmtiStatusId, "omti-status-id"),
    (Quirk::OmtiLink, "omti-link"),
    (Quirk::OmtiSense, "omti-sense"),
    (Quirk::XebecSelection, "xebec-selection"),
    (Quirk::XebecStatus, "xebec-status"),
    (Quirk::XebecSense, "xebec-sense"),
    (Quirk::Inquiry254, "inquiry-254"),
    (Quirk::X68000Tur, "x68000-tur"),
    (Quirk::EwsdStatusDelay, "ewsd-status-delay"),
    (Quirk::EwsdUnitAttention, "ewsd-unit-attention"),
    (Quirk::Sense22, "sense-22"),
    (Quirk::Pc98ModePages, "pc98-mode-pages"),
    (Quirk::Pc98BlockCount, "pc98-block-count"),
    (Quirk::Pc98FormatPage, "pc98-format-page"),
    (Quirk::As400, "as400"),
    (Quirk::TapeRawFilemarks, "tape-raw-filemarks"),
    (Quirk::EjectOverridesLock, "eject-overrides-lock"),
    (Quirk::StoppedUnitServesMedia, "stopped-unit-serves-media"),
    (Quirk::OriginalModePages, "original-mode-pages"),
    (Quirk::LateSelection, "late-selection"),
    (Quirk::Scsi1SelectionDelay, "scsi1-selection-delay"),
    (Quirk::InquiryScsi2Features, "inquiry-scsi2-features"),
    (Quirk::NoUnitAttention, "no-unit-attention"),
    (Quirk::ResetAscq, "reset-ascq"),
    (Quirk::LenientModeSelect, "lenient-mode-select"),
    (Quirk::ModeSavedCurrent, "mode-saved-current"),
    (Quirk::IcdPrefix, "icd-prefix"),
    (Quirk::OmtiCommands, "omti-commands"),
    (Quirk::WdtrKeepsSync, "wdtr-keeps-sync"),
    (Quirk::XebecNoAtn, "xebec-no-atn"),
];

/// A set of quirks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct QuirkSet(pub u64);

const fn bits(quirks: &[Quirk]) -> QuirkSet {
    let mut b = 0u64;
    let mut i = 0;
    while i < quirks.len() {
        b |= 1 << quirks[i] as u64;
        i += 1;
    }
    QuirkSet(b)
}

/// The profiles of CFG-130 by name, with the `Quirks` value each stands
/// for (SCF-20).
pub static PROFILES: [(&str, QuirkSet, Quirks); 8] = [
    (
        "apple",
        bits(&[
            Quirk::AppleIdentity,
            Quirk::AppleModePage,
            Quirk::AppleCdAudio,
            Quirk::AppleImageCheck,
        ]),
        Quirks::Apple,
    ),
    (
        "omti",
        bits(&[
            Quirk::OmtiStatusId,
            Quirk::OmtiLink,
            Quirk::OmtiSense,
            Quirk::OmtiCommands,
        ]),
        Quirks::Omti,
    ),
    (
        "xebec",
        bits(&[
            Quirk::XebecSelection,
            Quirk::XebecStatus,
            Quirk::XebecSense,
            Quirk::XebecNoAtn,
        ]),
        Quirks::Xebec,
    ),
    ("vms", bits(&[Quirk::Inquiry254]), Quirks::Vms),
    ("x68000", bits(&[Quirk::X68000Tur]), Quirks::X68000),
    (
        "ewsd",
        bits(&[
            Quirk::EwsdStatusDelay,
            Quirk::EwsdUnitAttention,
            Quirk::Sense22,
        ]),
        Quirks::Ewsd,
    ),
    (
        "pc-9801-55",
        bits(&[
            Quirk::Pc98ModePages,
            Quirk::Pc98BlockCount,
            Quirk::Pc98FormatPage,
        ]),
        Quirks::Pc9801,
    ),
    ("as400", bits(&[Quirk::As400]), Quirks::As400),
];

/// Quirks that act on the bus, accepted only in `[system]` (SCF-22).
pub const BUS: QuirkSet = bits(&[
    Quirk::XebecSelection,
    Quirk::EwsdStatusDelay,
    Quirk::LateSelection,
    Quirk::Scsi1SelectionDelay,
]);

/// Name of [`ORIGINAL_DEFAULTS`] in `quirks` (QRK-1a).
pub const ORIGINAL_DEFAULTS_NAME: &str = "original-defaults";

/// The quirks of `original-defaults` (QRK-1a) that compatible card mode
/// applies to every ID (SCF-54), besides the Apple quirk mode, which
/// applies when no quirk mode is selected (SCF-24).
pub const ORIGINAL_DEFAULTS: QuirkSet = bits(&[
    Quirk::LateSelection,
    Quirk::Scsi1SelectionDelay,
    Quirk::InquiryScsi2Features,
    Quirk::NoUnitAttention,
    Quirk::ResetAscq,
    Quirk::LenientModeSelect,
    Quirk::ModeSavedCurrent,
    Quirk::IcdPrefix,
    Quirk::OmtiCommands,
    Quirk::EjectOverridesLock,
    Quirk::StoppedUnitServesMedia,
    Quirk::OriginalModePages,
    Quirk::TapeRawFilemarks,
]);

/// The quirks on by default in both card modes (QRK-1b); not members of
/// [`ORIGINAL_DEFAULTS`], so only a removal by name turns them off.
pub const DEFAULT_ON: QuirkSet = bits(&[Quirk::WdtrKeepsSync]);

/// Quirks that answer the same question differently and exclude each
/// other in one scope (SCF-23): status byte format, sense format.
pub const EXCLUSIVE: [QuirkSet; 2] = [
    bits(&[Quirk::OmtiStatusId, Quirk::XebecStatus]),
    bits(&[Quirk::OmtiSense, Quirk::XebecSense, Quirk::Sense22]),
];

/// The order in which [`QuirkSet::profile`] picks the profile that stands
/// for a set.
const PROFILE_ORDER: [Quirks; 8] = [
    Quirks::As400,
    Quirks::Pc9801,
    Quirks::Ewsd,
    Quirks::X68000,
    Quirks::Xebec,
    Quirks::Omti,
    Quirks::Apple,
    Quirks::Vms,
];

impl QuirkSet {
    pub const EMPTY: QuirkSet = QuirkSet(0);

    pub fn contains(self, q: Quirk) -> bool {
        self.0 & 1 << q as u64 != 0
    }

    /// The set with `q` added (`on`) or removed.
    pub fn with(self, q: Quirk, on: bool) -> QuirkSet {
        if on {
            self.union(bits(&[q]))
        } else {
            self.minus(bits(&[q]))
        }
    }

    pub fn intersects(self, other: QuirkSet) -> bool {
        self.0 & other.0 != 0
    }

    pub fn union(self, other: QuirkSet) -> QuirkSet {
        QuirkSet(self.0 | other.0)
    }

    pub fn minus(self, other: QuirkSet) -> QuirkSet {
        QuirkSet(self.0 & !other.0)
    }

    pub fn and(self, other: QuirkSet) -> QuirkSet {
        QuirkSet(self.0 & other.0)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The quirks of a `Quirks` profile.
    pub fn of(profile: Quirks) -> QuirkSet {
        PROFILES
            .iter()
            .find(|p| p.2 == profile)
            .map_or(QuirkSet::EMPTY, |p| p.1)
    }

    /// The profile that stands for this set where a single profile
    /// decides: the first of AS/400, PC-9801-55, EWSD, X68000, Xebec,
    /// OMTI, Apple and VMS with a quirk in the set, not counting the
    /// members of `original-defaults`. `Quirks::of(p)` gives back `p` for
    /// every profile.
    pub fn profile(self) -> Quirks {
        let own = self.minus(ORIGINAL_DEFAULTS);
        PROFILE_ORDER
            .iter()
            .copied()
            .find(|&p| own.intersects(QuirkSet::of(p)))
            .unwrap_or(Quirks::None)
    }

    /// The set named by a profile or quirk name, or `original-defaults`.
    pub fn named(name: &[u8]) -> Option<QuirkSet> {
        if name.eq_ignore_ascii_case(ORIGINAL_DEFAULTS_NAME.as_bytes()) {
            return Some(ORIGINAL_DEFAULTS);
        }
        PROFILES
            .iter()
            .find(|p| name.eq_ignore_ascii_case(p.0.as_bytes()))
            .map(|p| p.1)
            .or_else(|| {
                QUIRKS
                    .iter()
                    .find(|q| name.eq_ignore_ascii_case(q.1.as_bytes()))
                    .map(|q| bits(&[q.0]))
            })
    }

    /// The name of the first quirk in the set.
    pub fn first_name(self) -> &'static str {
        QUIRKS
            .iter()
            .find(|q| self.contains(q.0))
            .map_or("", |q| q.1)
    }

    /// Every profile and quirk name, for suggestions.
    pub fn names() -> impl Iterator<Item = &'static str> {
        PROFILES
            .iter()
            .map(|p| p.0)
            .chain(core::iter::once(ORIGINAL_DEFAULTS_NAME))
            .chain(QUIRKS.iter().map(|q| q.1))
    }
}

/// Profile names where the set is a union of whole profiles, else quirk
/// names; `none` for the empty set (SCF-25).
impl fmt::Display for QuirkSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("none");
        }
        let mut rest = *self;
        let mut first = true;
        let mut sep = |f: &mut fmt::Formatter<'_>| {
            let s = if first { "" } else { ", " };
            first = false;
            f.write_str(s)
        };
        let named = core::iter::once((ORIGINAL_DEFAULTS_NAME, ORIGINAL_DEFAULTS))
            .chain(PROFILES.iter().map(|p| (p.0, p.1)));
        for (name, set) in named {
            if self.and(set) == set {
                sep(f)?;
                f.write_str(name)?;
                rest = rest.minus(set);
            }
        }
        for (q, name) in QUIRKS {
            if rest.contains(q) {
                sep(f)?;
                f.write_str(name)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scf_20_profiles_round_trip_through_quirks_values() {
        for (_, set, q) in PROFILES {
            assert_eq!(set.profile(), q);
            assert_eq!(QuirkSet::of(q), set);
        }
        assert_eq!(QuirkSet::EMPTY.profile(), Quirks::None);
    }

    #[test]
    fn scf_25_display() {
        let apple = QuirkSet::of(Quirks::Apple);
        assert_eq!(format!("{apple}"), "apple");
        let trimmed = apple.minus(QuirkSet::named(b"apple-cd-audio").unwrap());
        assert_eq!(
            format!("{trimmed}"),
            "apple-identity, apple-mode-page, apple-image-check"
        );
        let mixed = apple.union(QuirkSet::of(Quirks::Vms));
        assert_eq!(format!("{mixed}"), "apple, vms");
        assert_eq!(format!("{}", QuirkSet::EMPTY), "none");
        let compatible = ORIGINAL_DEFAULTS.union(apple);
        assert_eq!(format!("{compatible}"), "original-defaults, apple");
        let trimmed = compatible.minus(QuirkSet::named(b"reset-ascq").unwrap());
        assert!(format!("{trimmed}").starts_with("apple, "));
    }

    #[test]
    fn qrk_1a_original_defaults_leave_the_profile_alone() {
        assert_eq!(ORIGINAL_DEFAULTS.profile(), Quirks::None);
        let apple = QuirkSet::of(Quirks::Apple);
        assert_eq!(ORIGINAL_DEFAULTS.union(apple).profile(), Quirks::Apple);
        assert_eq!(
            QuirkSet::named(b"Original-Defaults"),
            Some(ORIGINAL_DEFAULTS)
        );
    }
}
