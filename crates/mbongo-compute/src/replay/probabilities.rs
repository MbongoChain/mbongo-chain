//! `mbongo-token-probabilities:v1`, as a verifier reads it in an answer.
//!
//! An answer often has the same text in another computation: another
//! instruction set, or another precision of the model. The numbers behind the
//! text then differ, so their digest, which is part of the signed answer,
//! shows it. The runner makes the digest (`mbongo-chat/probabilities.mjs` has
//! the encoding). A verifier compares whole answers, and this module only says
//! which part of them differs.
//!
//! **It shows no more than the answer itself does**: whoever has the numbers
//! can sign them, wherever they come from.

use serde::Deserialize;
use serde_json::{Map, Value};

/// The only format known here: equal numbers, or different ones.
pub const FORMAT: &str = "mbongo-token-probabilities:v1";
/// The member of an answer that holds it.
const MEMBER: &str = "probabilities";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    format: String,
    sha256: String,
}

impl Claim {
    fn read(value: &Value) -> Option<Self> {
        Self::deserialize(value).ok().filter(|c| {
            let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
            c.format == FORMAT && c.sha256.len() == 64 && c.sha256.bytes().all(hex)
        })
    }
}

/// An answer, and its probabilities apart.
fn split(output: &[u8]) -> Option<(Map<String, Value>, Option<Value>)> {
    let mut answer: Map<String, Value> = serde_json::from_slice(output).ok()?;
    let claim = answer.remove(MEMBER);
    Some((answer, claim))
}

/// Whether an answer holds a digest in this format.
pub fn present(output: &[u8]) -> bool {
    split(output)
        .and_then(|(_, claim)| claim)
        .as_ref()
        .and_then(Claim::read)
        .is_some()
}

/// What differs between an answer and the one computed again, as codes, when
/// the environment declares probabilities and the bytes are not the same.
pub fn what_differs(theirs: &[u8], ours: &[u8]) -> Vec<&'static str> {
    let (Some((answer, claim)), Some((again, _))) = (split(theirs), split(ours)) else {
        return vec!["OUTPUT_DIFFERS"];
    };
    let same_answer = answer == again;
    let claim = match claim {
        None => Some("PROBABILITIES_MISSING"),
        Some(c) if Claim::read(&c).is_none() => Some("PROBABILITIES_MALFORMED"),
        // The digest covers the text: with another text, it says nothing more.
        Some(_) => same_answer.then_some("PROBABILITIES_DIFFER"),
    };
    (!same_answer).then_some("OUTPUT_DIFFERS").into_iter().chain(claim).collect()
}
