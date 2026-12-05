//! The page as the board serves it (WEB-10): the source of
//! `firmware/src/web/index.html` without what only its readers need.

use core::fmt::{self, Write};

/// Writes `page` without its whole-line `//` comments and without the
/// indentation of its lines. The firmware build stores this form
/// gzipped, and the web simulator serves it, so the browser tests run
/// the page the board serves.
pub fn compact(page: &str, out: &mut impl Write) -> fmt::Result {
    for line in page.split('\n') {
        let l = line.trim_start();
        if l.starts_with("//") {
            continue;
        }
        out.write_str(l)?;
        out.write_char('\n')?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::string::String;

    use super::*;

    #[test]
    fn web_10_compact_page_drops_comment_lines_and_indentation() {
        let mut out = String::new();
        compact(
            "<script>\n  // a note\n  const a = 1; // kept\n    f(`x\n  y`);\n</script>",
            &mut out,
        )
        .unwrap();
        assert_eq!(
            out,
            "<script>\nconst a = 1; // kept\nf(`x\ny`);\n</script>\n"
        );
    }
}
