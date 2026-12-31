//! What the node announces at start-up: the protocol, the RPC contract and the
//! storage schema of this source.
//!
//! Informational. It is not a protocol field, no peer reads it, and nothing is
//! negotiated from it. The node prints it and `compute_vertical` requires it,
//! from this one definition.
//!
//! # When it changes
//!
//! The announcement follows the status of two documents:
//! `docs/specs/PROTOCOL_LOCK_v0.5.md` and `docs/specs/rpc_v0.4.md`. While they
//! are drafts, the node says so. The commit that makes them `CANDIDATE` must
//! also set [`PROTOCOL_AUTHORITY`] to `PROTOCOL_LOCK_v0.5` and
//! [`RPC_AUTHORITY`] to `rpc_v0.4`: the tests below refuse one without the
//! other. The commit that is qualified then already holds the final names, and
//! the lock takes effect with its tag, with no code change in between.

/// The protocol this source implements. No lock describes it yet: RFC 0006
/// changed what `PROTOCOL_LOCK_v0.4` freezes, and v0.5 is not locked.
pub const PROTOCOL_AUTHORITY: &str = "v0.5 draft, not locked";
/// The RPC contract this source serves.
pub const RPC_AUTHORITY: &str = "rpc_v0.4 draft";
/// The on-disk schema this source writes. The storage layer is the authority
/// and stamps it itself.
pub const STORAGE_SCHEMA: u32 = 5;

/// The line every node prints at start-up, before it opens storage.
#[must_use]
pub fn banner() -> String {
    format!("  Protocol: {PROTOCOL_AUTHORITY} ({RPC_AUTHORITY}, storage schema {STORAGE_SCHEMA})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Status {
        Draft,
        /// `CANDIDATE`, the commit being qualified, or `FROZEN`.
        Named,
    }

    /// The status a document gives itself, on its one status line.
    fn status_of(document: &str) -> Result<Status, String> {
        let lines: Vec<&str> = document
            .lines()
            .filter_map(|line| {
                line.strip_prefix("| **Status** |").or_else(|| line.strip_prefix("**Status:**"))
            })
            .collect();
        let [line] = lines[..] else {
            return Err(format!("expected one status line, found {}", lines.len()));
        };
        match line.trim().split(|c: char| !c.is_ascii_alphabetic()).next() {
            Some("DRAFT") => Ok(Status::Draft),
            Some("CANDIDATE" | "FROZEN") => Ok(Status::Named),
            other => Err(format!("unexpected status {other:?}")),
        }
    }

    fn read_spec(name: &str) -> std::io::Result<String> {
        std::fs::read_to_string(format!(
            "{}/../../docs/specs/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
    }

    #[test]
    fn the_announcement_follows_the_status_of_the_lock_and_of_the_rpc_contract() {
        // Until the draft lock is on this branch, there is no lock either.
        let lock = match read_spec("PROTOCOL_LOCK_v0.5.md") {
            Ok(text) => status_of(&text).unwrap(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Status::Draft,
            Err(e) => panic!("PROTOCOL_LOCK_v0.5.md: {e}"),
        };
        let rpc = status_of(&read_spec("rpc_v0.4.md").unwrap()).unwrap();
        assert_eq!(
            lock, rpc,
            "the lock and its RPC contract change status together"
        );

        let expected = match lock {
            Status::Draft => {
                "  Protocol: v0.5 draft, not locked (rpc_v0.4 draft, storage schema 5)"
            }
            Status::Named => "  Protocol: PROTOCOL_LOCK_v0.5 (rpc_v0.4, storage schema 5)",
        };
        assert_eq!(banner(), expected, "the documents are {lock:?}");
    }

    #[test]
    fn a_status_is_read_from_exactly_one_line_and_never_guessed() {
        for (text, status) in [
            ("| **Status** | DRAFT (2026-12-30) |", Status::Draft),
            ("**Status:** DRAFT", Status::Draft),
            ("| **Status** | CANDIDATE |", Status::Named),
            ("**Status:** FROZEN", Status::Named),
        ] {
            assert_eq!(status_of(text), Ok(status), "{text}");
        }
        for text in [
            "",
            "Status: FROZEN",
            "**Status:**",
            "**Status:** SUPERSEDED by a later lock",
            "**Status:** NOT FROZEN",
            "**Status:** DRAFT\n**Status:** FROZEN",
        ] {
            assert!(status_of(text).is_err(), "{text}");
        }
    }
}
