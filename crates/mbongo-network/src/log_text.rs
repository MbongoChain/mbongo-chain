//! Text that a peer chose, made safe to write to a log.
//!
//! A peer can put anything in a string it sends: line breaks that start a
//! line of its own making, terminal escape sequences, characters that reverse
//! the direction of the text around them, or megabytes. [`Untrusted`] writes
//! such text on one line, with every such character escaped, and no more than
//! [`MAX_LOGGED_CHARS`] of it. It allocates nothing: it writes straight to the
//! formatter.

use std::fmt;

use crate::p2p_protocol::SyncResponse;

/// Most characters of a peer's text written to a log.
pub const MAX_LOGGED_CHARS: usize = 200;

/// A peer's text, for a log line. See the module.
pub struct Untrusted<'a>(pub &'a str);

/// Characters that are not control characters, and still change how the
/// text around them reads: directional marks, embeddings, overrides and
/// isolates, and the line and paragraph separators.
fn reorders(c: char) -> bool {
    matches!(
        c,
        '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
            | '\u{2028}' | '\u{2029}'
    )
}

impl fmt::Display for Untrusted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        let mut chars = self.0.chars();
        for c in chars.by_ref().take(MAX_LOGGED_CHARS) {
            if c.is_control() || reorders(c) || c == '"' || c == '\\' {
                for e in c.escape_default() {
                    fmt::Write::write_char(f, e)?;
                }
            } else {
                fmt::Write::write_char(f, c)?;
            }
        }
        f.write_str("\"")?;
        if chars.next().is_some() {
            write!(f, " (cut, {} bytes in all)", self.0.len())?;
        }
        Ok(())
    }
}

/// What a sync answer holds, for a log line: its kind and size, never its
/// content. A peer's error text goes through [`Untrusted`].
pub struct Summary<'a>(pub &'a SyncResponse);

impl fmt::Display for Summary<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            SyncResponse::Height(h) => write!(f, "Height({h})"),
            SyncResponse::Blocks(blocks) => {
                let first = blocks.first().map(|(_, b)| b.header.height);
                let last = blocks.last().map(|(_, b)| b.header.height);
                match (first, last) {
                    (Some(first), Some(last)) => {
                        write!(f, "Blocks({} from {first} to {last})", blocks.len())
                    }
                    _ => f.write_str("Blocks(none)"),
                }
            }
            SyncResponse::Error(e) => write!(f, "Error({})", Untrusted(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> String {
        Untrusted(text).to_string()
    }

    #[test]
    fn ordinary_text_is_kept_as_it_is() {
        assert_eq!(
            shown("storage error: not found"),
            "\"storage error: not found\""
        );
        assert_eq!(shown(""), "\"\"");
        assert_eq!(shown("hauteur réclamée: 7 ✓"), "\"hauteur réclamée: 7 ✓\"");
    }

    #[test]
    fn nothing_a_peer_sends_starts_a_line_of_its_own() {
        let forged = "x\n[2026-12-11T00:00:00Z INFO  mbongo_node] Applied block\r\u{1b}[2K";
        let line = shown(forged);
        assert!(!line.contains(['\n', '\r', '\u{1b}']), "{line}");
        assert_eq!(
            line,
            "\"x\\n[2026-12-11T00:00:00Z INFO  mbongo_node] Applied block\\r\\u{1b}[2K\""
        );
        // A quote cannot close the text early, and a backslash cannot fake an
        // escape.
        assert_eq!(shown("a\" b\\n"), "\"a\\\" b\\\\n\"");
    }

    #[test]
    fn every_control_and_reordering_character_is_escaped() {
        let all: String = (0u32..0x3000).filter_map(char::from_u32).collect();
        let line = shown(&all[..all.len().min(MAX_LOGGED_CHARS)]);
        let dangerous = all.chars().filter(|&c| c.is_control() || reorders(c));
        assert!(
            dangerous.clone().count() > 60,
            "the test covers few characters"
        );
        for c in dangerous {
            assert!(!line.contains(c), "{c:?} is shown as it is");
        }
        for c in ['\u{202E}', '\u{2066}', '\u{200F}', '\u{2028}', '\u{85}'] {
            assert!(!shown(&format!("a{c}b")).contains(c), "{c:?}");
        }
    }

    #[test]
    fn a_long_text_is_cut_and_says_how_long_it_was() {
        let long = "é".repeat(5_000);
        let line = shown(&long);
        assert_eq!(line.matches('é').count(), MAX_LOGGED_CHARS);
        assert!(line.ends_with(" (cut, 10000 bytes in all)"), "{line}");
        let exact = "a".repeat(MAX_LOGGED_CHARS);
        assert_eq!(shown(&exact), format!("\"{exact}\""));
        // A 16 MiB text costs a few hundred bytes of log, whatever it holds.
        let huge = "\n".repeat(16 << 20);
        assert!(shown(&huge).len() < 1_000);
    }

    #[test]
    fn a_summary_never_shows_a_block() {
        use mbongo_core::{Block, BlockBody, BlockHeader, Hash};
        let block = |height| Block {
            header: BlockHeader {
                parent_hash: Hash([0; 32]),
                state_root: Hash([0; 32]),
                transactions_root: Hash([0; 32]),
                timestamp: 0,
                height,
                producer: mbongo_core::Address([0x5A; 32]),
            },
            body: BlockBody::default(),
            producer_signature: [0x5B; 64],
        };
        let blocks = (3..9).map(|h| (Hash([0; 32]), block(h))).collect();
        let summary = Summary(&SyncResponse::Blocks(blocks)).to_string();
        assert_eq!(summary, "Blocks(6 from 3 to 8)");
        assert_eq!(
            Summary(&SyncResponse::Blocks(vec![])).to_string(),
            "Blocks(none)"
        );
        assert_eq!(Summary(&SyncResponse::Height(7)).to_string(), "Height(7)");
        let error = SyncResponse::Error("a\nb".to_string());
        assert_eq!(Summary(&error).to_string(), "Error(\"a\\nb\")");
    }
}
