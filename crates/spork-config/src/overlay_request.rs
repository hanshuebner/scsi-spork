//! The request of an overlay action across the restart that runs it
//! (DSK-107, DSK-109, DSK-110, DSK-111, PLT-057b): the web interface
//! writes it to the card, and the next start-up carries it out before
//! the card is loaded, so no target has the image or its overlay open.
//!
//! One line, the action and the image's path, and for a copy a second
//! line with the new file's path:
//!
//! ```text
//! discard <image>
//! consolidate <image>
//! copy <image>
//! <new file>
//! ```

/// The request on the card.
pub const REQUEST: &[u8] = b"/spork-overlay.req";
/// Longest path a request names.
pub const PATH_BYTES: usize = 255;
/// Longest request text.
pub const REQUEST_BYTES: usize = 16 + 2 * (PATH_BYTES + 1);

/// What happens to the overlay of an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// DSK-110: the overlay is deleted.
    Discard,
    /// DSK-107: the overlay's blocks go into the image, then the overlay
    /// is deleted.
    Consolidate,
    /// DSK-109: the image as the host sees it goes into a new file.
    Copy,
}

impl Action {
    fn word(self) -> &'static [u8] {
        match self {
            Action::Discard => b"discard",
            Action::Consolidate => b"consolidate",
            Action::Copy => b"copy",
        }
    }

    /// The action of a query word (`discard`, `consolidate`, `copy`).
    pub fn from_word(w: &[u8]) -> Option<Self> {
        [Action::Discard, Action::Consolidate, Action::Copy]
            .into_iter()
            .find(|a| a.word() == w)
    }
}

/// An overlay request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request<'a> {
    pub action: Action,
    /// The image, from the card's root.
    pub image: &'a [u8],
    /// The new file of a copy.
    pub to: Option<&'a [u8]>,
}

fn path_ok(p: &[u8]) -> bool {
    !p.is_empty() && p.len() <= PATH_BYTES && !p.iter().any(|&b| b == b'\n' || b == b'\r')
}

impl<'a> Request<'a> {
    /// Writes the request text into `out`; its length, or `None` when a
    /// path is empty, too long or holds a line break, or a copy has no
    /// new file.
    pub fn write(&self, out: &mut [u8]) -> Option<usize> {
        if !path_ok(self.image) || (self.action == Action::Copy) != self.to.is_some() {
            return None;
        }
        let mut len = 0;
        let mut put = |b: &[u8]| -> Option<()> {
            out.get_mut(len..len + b.len())?.copy_from_slice(b);
            len += b.len();
            Some(())
        };
        put(self.action.word())?;
        put(b" ")?;
        put(self.image)?;
        put(b"\n")?;
        if let Some(t) = self.to {
            if !path_ok(t) {
                return None;
            }
            put(t)?;
            put(b"\n")?;
        }
        Some(len)
    }

    /// The request in `text`; `None` when it is not one.
    pub fn parse(text: &'a [u8]) -> Option<Self> {
        let mut lines = text
            .split(|&b| b == b'\n')
            .map(|l| l.strip_suffix(b"\r").unwrap_or(l));
        let first = lines.next()?;
        let sp = first.iter().position(|&b| b == b' ')?;
        let action = Action::from_word(&first[..sp])?;
        let image = &first[sp + 1..];
        if !path_ok(image) {
            return None;
        }
        let to = if action == Action::Copy {
            let t = lines.next()?;
            if !path_ok(t) {
                return None;
            }
            Some(t)
        } else {
            None
        };
        Some(Request { action, image, to })
    }
}
