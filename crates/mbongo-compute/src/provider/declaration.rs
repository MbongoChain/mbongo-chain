//! What a provider says about itself, signed: `capability-advertisement-v1`.
//!
//! The claims use the dimension keys of `provider-policy-v1`
//! ([`crate::policy`]), and `x.mbongo.*` for what that vocabulary has no key
//! for. The executor key signs the exact text sent, so a claim cannot be
//! changed or attributed to another provider, and it expires.
//!
//! **A signature says who made a claim, not that it is true.** Every claim
//! here is at evidence level `CLAIM`, the provider's own measurements
//! included. What a consumer measured for itself is kept apart, by the
//! consumer.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use mbongo_core::Address;
use serde::{Deserialize, Serialize};

use crate::data_plane::LocalKey;
use crate::identity::{verify_signature, SessionId};
use crate::policy::{
    compose, dimension, eligible, Advertisement, Claim, Constraint, Decision, DerivedFacts, Input,
    PolicyFragment, Requirement, Scope, SessionFacts, Source, TaskFacts, Value,
    ADVERTISEMENT_SCHEMA,
};

/// Domain of the signed bytes.
pub const DECLARATION_DOMAIN: &str = "mbongo-capability-declaration:v1";
/// How long a declaration holds.
pub const DECLARATION_TTL_SECS: u64 = 120;
/// Clock difference tolerated before a declaration starts.
const MAX_CLOCK_SKEW_SECS: u64 = 30;
/// The only evidence level a provider can give its own words.
pub const EVIDENCE: &str = "CLAIM";
/// How a job's input is encoded.
pub const REPRESENTATION: &str = "mbongo:compute-input:v1";
/// The models it serves now, each `<id>@<SHA-256 of its file>`.
pub const MODELS: &str = "x.mbongo.models";
/// Largest claims file read.
const MAX_FILE_BYTES: u64 = 64 * 1024;
/// Most claims taken from one file.
const MAX_FILE_CLAIMS: usize = 64;

/// What a claim can hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ClaimValue {
    /// A number, in the dimension's base unit.
    Number(u64),
    /// A word.
    Token(String),
    /// Several words.
    Set(BTreeSet<String>),
}

/// Claims by dimension key.
pub type Claims = BTreeMap<String, ClaimValue>;

/// The signed content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Declaration {
    /// `capability-advertisement-v1`.
    pub schema: String,
    /// Always `CLAIM`.
    pub evidence: String,
    /// The executor that declares.
    pub executor: String,
    /// When it was signed.
    pub issued_at: u64,
    /// When it stops holding.
    pub expires_at: u64,
    /// The claims.
    pub claims: Claims,
}

/// `GET /v1/declaration` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedDeclaration {
    /// The [`Declaration`], as the exact text that was signed.
    pub declaration: String,
    /// The executor's signature.
    pub signature: String,
}

/// Why a declaration was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DeclarationError {
    /// Not this format.
    #[error("DECLARATION_MALFORMED")]
    Malformed,
    /// Another executor's.
    #[error("DECLARATION_WRONG_PROVIDER")]
    WrongProvider,
    /// The signature does not verify.
    #[error("DECLARATION_BAD_SIGNATURE")]
    BadSignature,
    /// Expired, not started, or valid for too long.
    #[error("DECLARATION_EXPIRED")]
    Expired,
}

fn signed_bytes(text: &str) -> Vec<u8> {
    format!("{DECLARATION_DOMAIN}\n{text}").into_bytes()
}

impl Declaration {
    /// This executor's claims, from now on.
    pub fn new(executor: Address, claims: Claims, now: u64) -> Self {
        Self {
            schema: ADVERTISEMENT_SCHEMA.to_owned(),
            evidence: EVIDENCE.to_owned(),
            executor: hex::encode(executor.0),
            issued_at: now,
            expires_at: now + DECLARATION_TTL_SECS,
            claims,
        }
    }

    /// Signs it.
    pub fn sign(&self, key: &LocalKey) -> Result<SignedDeclaration, serde_json::Error> {
        let declaration = serde_json::to_string(self)?;
        let signature = hex::encode(key.sign(&signed_bytes(&declaration)));
        Ok(SignedDeclaration {
            declaration,
            signature,
        })
    }

    /// Whether this provider can take a job of this kind now: the decision of
    /// `provider-policy-v1` over these claims. `models` are the acceptable
    /// ones; none means any. It rests on the provider's word.
    pub fn assess(&self, executor: Address, models: &[String], now: u64) -> Decision {
        let tokens = |tags: &[&str]| Value::Set(tags.iter().map(|t| (*t).to_owned()).collect());
        let mut session = BTreeMap::new();
        for (key, value) in [
            (
                dimension::CONTRACT_VERSION,
                Value::Token("provider-v1".to_owned()),
            ),
            (dimension::REPRESENTATION_TAGS, tokens(&[REPRESENTATION])),
            (dimension::PROFILE_TAGS, tokens(&["mbongo-job:v1"])),
        ] {
            session.insert(key.to_owned(), Claim::plain(value, Scope::Session));
        }
        for (key, value) in &self.claims {
            let value = match value {
                ClaimValue::Number(n) => Value::Number(*n),
                ClaimValue::Token(t) => Value::Token(t.clone()),
                ClaimValue::Set(s) => Value::Set(s.clone()),
            };
            session.entry(key.clone()).or_insert(Claim::plain(value, Scope::Session));
        }
        let ready = ["READY", "BUSY"].map(str::to_owned).into();
        let mut requirements = vec![Requirement::hard(
            "availability",
            Source::DataOwner,
            dimension::AVAILABILITY_STATE,
            Constraint::OneOf(ready),
        )];
        if !models.is_empty() {
            requirements.push(Requirement::hard(
                "model",
                Source::DataOwner,
                MODELS,
                Constraint::OneOf(models.iter().cloned().collect()),
            ));
        }
        let policy = compose(&[PolicyFragment {
            source: Source::DataOwner,
            requirements,
        }])
        .expect("a fixed policy composes");
        let declared = hex::decode(&self.executor).ok().and_then(|b| b.try_into().ok());
        eligible(
            &Input {
                task: &TaskFacts {
                    executor,
                    profile_tag: "mbongo-job:v1".to_owned(),
                    representation_tag: REPRESENTATION.to_owned(),
                },
                session: &SessionFacts {
                    session_id: SessionId([0; 32]),
                    proved_executor: executor,
                    worker_class: None,
                    claims: session,
                },
                advertisement: &Advertisement {
                    provider_id: self.executor.clone(),
                    executors: declared.map(Address).into_iter().collect(),
                    issued_at: self.issued_at.saturating_sub(MAX_CLOCK_SKEW_SECS),
                    expires_at: self.expires_at,
                    revoked: false,
                    claims: BTreeMap::new(),
                    worker_classes: BTreeMap::new(),
                },
                derived: &DerivedFacts::default(),
                now,
            },
            &policy,
        )
    }
}

impl SignedDeclaration {
    /// The declaration, if `executor` signed it and it holds now.
    pub fn verify(&self, executor: Address, now: u64) -> Result<Declaration, DeclarationError> {
        let signature = hex::decode(&self.signature)
            .ok()
            .and_then(|s| <[u8; 64]>::try_from(s).ok())
            .ok_or(DeclarationError::Malformed)?;
        if !verify_signature(&executor, &signed_bytes(&self.declaration), &signature) {
            return Err(DeclarationError::BadSignature);
        }
        let d: Declaration =
            serde_json::from_str(&self.declaration).map_err(|_| DeclarationError::Malformed)?;
        if d.schema != ADVERTISEMENT_SCHEMA || d.evidence != EVIDENCE {
            return Err(DeclarationError::Malformed);
        }
        if d.executor != hex::encode(executor.0) {
            return Err(DeclarationError::WrongProvider);
        }
        let held = d.expires_at.checked_sub(d.issued_at);
        if d.issued_at > now + MAX_CLOCK_SKEW_SECS
            || now > d.expires_at
            || held.is_none_or(|held| held > DECLARATION_TTL_SECS)
        {
            return Err(DeclarationError::Expired);
        }
        Ok(d)
    }
}

/// The claims of files that the operator's tools write: `{"claims": {...}}`.
/// Only hardware and `x.mbongo.*` keys are taken: a file cannot speak for the
/// service, on its isolation or its state. A file that is absent or unreadable
/// claims nothing.
pub fn claims_of(files: &[PathBuf]) -> Claims {
    #[derive(Deserialize)]
    struct ClaimsFile {
        claims: Claims,
    }
    let mut claims = Claims::new();
    for path in files {
        let small = std::fs::metadata(path).is_ok_and(|m| m.len() <= MAX_FILE_BYTES);
        let parsed = std::fs::read(path)
            .ok()
            .filter(|_| small)
            .and_then(|bytes| serde_json::from_slice::<ClaimsFile>(&bytes).ok());
        let Some(file) = parsed else {
            log::warn!("provider: a claims file is absent or unreadable");
            continue;
        };
        let allowed = |key: &String| key.starts_with("hardware.") || key.starts_with("x.mbongo.");
        claims.extend(file.claims.into_iter().filter(|(k, _)| allowed(k)).take(MAX_FILE_CLAIMS));
    }
    claims
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_000_000;

    fn key() -> LocalKey {
        LocalKey::from_seed(&[9; 32])
    }

    fn claims(state: &str) -> Claims {
        let models = BTreeSet::from(["qwen@ab".to_owned()]);
        [
            ("availability.state", ClaimValue::Token(state.to_owned())),
            ("hardware.memory_bytes", ClaimValue::Number(32)),
            (MODELS, ClaimValue::Set(models)),
        ]
        .map(|(k, v)| (k.to_owned(), v))
        .into()
    }

    fn signed(state: &str) -> SignedDeclaration {
        Declaration::new(key().address(), claims(state), NOW).sign(&key()).unwrap()
    }

    #[test]
    fn a_declaration_verifies_for_its_executor_only_and_only_for_a_while() {
        let s = signed("READY");
        let d = s.verify(key().address(), NOW).unwrap();
        assert_eq!(d.claims, claims("READY"));
        let other = LocalKey::from_seed(&[8; 32]);
        let refused = |r: Result<Declaration, _>| r.unwrap_err();
        assert_eq!(
            refused(s.verify(other.address(), NOW)),
            DeclarationError::BadSignature
        );
        for now in [
            NOW + DECLARATION_TTL_SECS + 1,
            NOW - MAX_CLOCK_SKEW_SECS - 1,
        ] {
            assert_eq!(
                refused(s.verify(key().address(), now)),
                DeclarationError::Expired
            );
        }
    }

    #[test]
    fn a_changed_copied_or_endless_declaration_is_refused() {
        let at = |s: &SignedDeclaration| s.verify(key().address(), NOW).unwrap_err();
        let mut changed = signed("READY");
        changed.declaration = changed.declaration.replace(":32", ":64");
        assert_eq!(at(&changed), DeclarationError::BadSignature);

        // Signed by this key, about another executor.
        let other = Declaration::new(Address([1; 32]), claims("READY"), NOW);
        assert_eq!(
            at(&other.sign(&key()).unwrap()),
            DeclarationError::WrongProvider
        );

        let mut endless = Declaration::new(key().address(), claims("READY"), NOW);
        endless.expires_at = u64::MAX;
        assert_eq!(
            at(&endless.sign(&key()).unwrap()),
            DeclarationError::Expired
        );

        // A provider cannot raise its own words to a higher level.
        let mut proven = Declaration::new(key().address(), claims("READY"), NOW);
        proven.evidence = "CONTROL_PLANE_VERIFIED".to_owned();
        assert_eq!(
            at(&proven.sign(&key()).unwrap()),
            DeclarationError::Malformed
        );
    }

    #[test]
    fn eligibility_follows_the_state_and_the_model() {
        let assess = |state: &str, model: &str, now| {
            Declaration::new(key().address(), claims(state), NOW).assess(
                key().address(),
                &[model.to_owned()],
                now,
            )
        };
        assert!(assess("READY", "qwen@ab", NOW).eligible);
        assert!(assess("BUSY", "qwen@ab", NOW).eligible);
        assert!(!assess("MODEL_UNAVAILABLE", "qwen@ab", NOW).eligible);
        assert!(!assess("READY", "qwen@cd", NOW).eligible);
        assert!(!assess("READY", "qwen@ab", NOW + DECLARATION_TTL_SECS + 1).eligible);
        let d = Declaration::new(key().address(), claims("READY"), NOW);
        assert!(!d.assess(Address([1; 32]), &[], NOW).eligible);
    }

    #[test]
    fn a_claims_file_cannot_speak_for_the_service() {
        let path = std::env::temp_dir().join(format!("mbongo-claims-{}", std::process::id()));
        let text = r#"{"measured":1,"claims":{"hardware.memory_bytes":5,"egress.mode":"NONE",
            "availability.state":"READY","x.mbongo.cpu":"c"}}"#;
        std::fs::write(&path, text).unwrap();
        let claims = claims_of(&[path, PathBuf::from("no-such-file")]);
        let keys: Vec<&str> = claims.keys().map(String::as_str).collect();
        assert_eq!(keys, ["hardware.memory_bytes", "x.mbongo.cpu"]);
    }
}
