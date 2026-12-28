//! `mbongo-verification-report:v1`: a verifier's verdict, signed.
//!
//! It holds identifiers, hashes, codes and times, and never the question, the
//! answer or anything derived from them but the commitments that the chain
//! already shows. It is kept off-chain, and changes no receipt.

use mbongo_core::Address;
use serde::{Deserialize, Serialize};

use crate::data_plane::LocalKey;
use crate::identity::verify_signature;

/// The schema of a report.
pub const REPORT_SCHEMA: &str = "mbongo-verification-report:v1";
/// The domain of its signature.
pub const REPORT_DOMAIN: &str = "mbongo-verification-report:v1";

/// What came of it. Four outcomes, and only one of them is a success.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    /// Computed again, and the bytes are the same: T2.
    Reproduced,
    /// Computed again in the same environment, twice, and the bytes are
    /// others. A difference, not an accusation: the environment of the first
    /// run is the provider's word.
    Mismatch,
    /// This verifier does not have the job's environment, or the job has none.
    /// Nothing was computed, and nothing follows about the answer.
    IncompatibleEnvironment,
    /// It could have been computed, and was not, or not reliably.
    Unavailable,
}

/// What the report says about each kind of proof. Fixed by the outcome, so
/// that no reader has to infer it, and no verifier can claim more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Semantics {
    /// The receipt is on the verifier's own chain, signed by the executor.
    pub receipt_authenticity: String,
    /// The answer's bytes are those of the receipt, and fit the job's type.
    pub result_integrity: String,
    /// T2.
    pub independently_reproduced_output: String,
    /// T4. This verifier never assesses it.
    pub attested_execution: String,
    /// T4. This verifier never assesses it.
    pub hardware_attestation: String,
    /// T5. There is none.
    pub cryptographic_proof_of_execution: String,
    /// Whether the provider itself did the work. Same bytes do not say.
    pub original_execution: String,
    /// Whether the answer is true or useful. Computing it again repeats its
    /// mistakes.
    pub business_correctness: String,
}

impl Semantics {
    fn of(outcome: Outcome) -> Self {
        let reproduced = match outcome {
            Outcome::Reproduced => "YES",
            Outcome::Mismatch => "NO",
            Outcome::IncompatibleEnvironment | Outcome::Unavailable => "NOT_ASSESSED",
        };
        Self {
            receipt_authenticity: "VERIFIED".to_owned(),
            result_integrity: "VERIFIED".to_owned(),
            independently_reproduced_output: reproduced.to_owned(),
            attested_execution: "NOT_ASSESSED".to_owned(),
            hardware_attestation: "NOT_ASSESSED".to_owned(),
            cryptographic_proof_of_execution: "NONE".to_owned(),
            original_execution: "NOT_ESTABLISHED".to_owned(),
            business_correctness: "NOT_ASSESSED".to_owned(),
        }
    }
}

/// The task and receipt a report is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subject {
    /// Hex chain id of the network the verifier reads.
    pub chain_id: String,
    /// Hex task id.
    pub task_id: String,
    /// Height of the task.
    pub task_height: u64,
    /// Hex hash of the receipt (its signature is checked, not included).
    pub receipt_hash: String,
    /// Height of the receipt.
    pub receipt_height: u64,
    /// Hex address of the provider that signed it.
    pub executor: String,
    /// Hex `execution_spec` of the task: the order.
    pub execution_spec: String,
    /// Hex commitment to the question, from the task.
    pub input_commitment: String,
    /// Hex commitment to the answer, from the receipt.
    pub output_commitment: String,
}

/// The signed content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// [`REPORT_SCHEMA`].
    pub schema: String,
    /// Hex address of the verifier.
    pub verifier: String,
    /// When it was signed.
    pub issued_at: u64,
    /// What it is about.
    pub subject: Subject,
    /// What came of it.
    pub outcome: Outcome,
    /// Why, as codes. Empty for `REPRODUCED`.
    pub reasons: Vec<String>,
    /// The highest level of the T scale it reached: `T1` or `T2`.
    pub technical_level: String,
    /// How many times this verifier ran the job to its end.
    pub executions: u32,
    /// Hex commitment to what it computed. Only if it did.
    pub reproduced_output_commitment: Option<String>,
    /// Digest of the environment it computed in. Only if it did.
    pub environment: Option<String>,
    /// How long its runs took, in milliseconds. Its own word.
    pub execution_ms: u64,
    /// What this says, and what it does not.
    pub semantics: Semantics,
}

/// A report, as it travels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedReport {
    /// The [`Report`], as the exact text that was signed.
    pub report: String,
    /// Hex signature of the verifier.
    pub signature: String,
}

/// What a run established, before it is signed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Execution {
    /// Runs to the end.
    pub executions: u32,
    /// Commitment to the answer computed.
    pub output_commitment: Option<[u8; 32]>,
    /// The environment's digest.
    pub environment: Option<String>,
    /// Time taken.
    pub execution_ms: u64,
}

/// Why a report was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReportError {
    /// Not this format.
    #[error("REPORT_MALFORMED")]
    Malformed,
    /// Not signed by the verifier expected.
    #[error("REPORT_BAD_SIGNATURE")]
    BadSignature,
    /// Signed, and about another task, receipt, order or answer.
    #[error("REPORT_OTHER_SUBJECT")]
    OtherSubject,
    /// Signed, and contradicting itself: a success with nothing computed, for
    /// instance.
    #[error("REPORT_INCONSISTENT")]
    Inconsistent,
}

fn signed_bytes(text: &str) -> Vec<u8> {
    format!("{REPORT_DOMAIN}\n{text}").into_bytes()
}

impl Report {
    /// A report. The level and the semantics follow from the outcome.
    pub fn new(
        verifier: Address,
        issued_at: u64,
        subject: Subject,
        outcome: Outcome,
        reasons: Vec<String>,
        run: Execution,
    ) -> Self {
        let level = if outcome == Outcome::Reproduced {
            "T2"
        } else {
            "T1"
        };
        Self {
            schema: REPORT_SCHEMA.to_owned(),
            verifier: hex::encode(verifier.0),
            issued_at,
            subject,
            outcome,
            reasons,
            technical_level: level.to_owned(),
            executions: run.executions,
            reproduced_output_commitment: run.output_commitment.map(hex::encode),
            environment: run.environment,
            execution_ms: run.execution_ms,
            semantics: Semantics::of(outcome),
        }
    }

    /// Whether the report agrees with itself. A success needs a run, and the
    /// same commitment. A mismatch needs two runs, and another one.
    pub fn is_consistent(&self) -> bool {
        let same =
            self.reproduced_output_commitment.as_ref() == Some(&self.subject.output_commitment);
        let ran = self.executions > 0
            && self.environment.is_some()
            && self.reproduced_output_commitment.is_some();
        let (fits, level) = match self.outcome {
            Outcome::Reproduced => (ran && same && self.reasons.is_empty(), "T2"),
            Outcome::Mismatch => (ran && self.executions >= 2 && !same, "T1"),
            Outcome::IncompatibleEnvironment => (
                self.executions == 0
                    && self.reproduced_output_commitment.is_none()
                    && !self.reasons.is_empty(),
                "T1",
            ),
            Outcome::Unavailable => (
                self.reproduced_output_commitment.is_none() && !self.reasons.is_empty(),
                "T1",
            ),
        };
        fits && self.technical_level == level && self.semantics == Semantics::of(self.outcome)
    }

    /// Signs it. One that contradicts itself is never signed.
    pub fn sign(&self, key: &LocalKey) -> Result<SignedReport, ReportError> {
        if !self.is_consistent() || self.verifier != hex::encode(key.address().0) {
            return Err(ReportError::Inconsistent);
        }
        let report = serde_json::to_string(self).map_err(|_| ReportError::Malformed)?;
        let signature = hex::encode(key.sign(&signed_bytes(&report)));
        Ok(SignedReport { report, signature })
    }
}

impl SignedReport {
    /// The report, if `verifier` signed it, it agrees with itself, and it is
    /// about exactly `subject`.
    pub fn verify(&self, verifier: Address, subject: &Subject) -> Result<Report, ReportError> {
        let signature = hex::decode(&self.signature)
            .ok()
            .and_then(|s| <[u8; 64]>::try_from(s).ok())
            .ok_or(ReportError::Malformed)?;
        if !verify_signature(&verifier, &signed_bytes(&self.report), &signature) {
            return Err(ReportError::BadSignature);
        }
        let report: Report =
            serde_json::from_str(&self.report).map_err(|_| ReportError::Malformed)?;
        if report.schema != REPORT_SCHEMA || report.verifier != hex::encode(verifier.0) {
            return Err(ReportError::Malformed);
        }
        if report.subject != *subject {
            return Err(ReportError::OtherSubject);
        }
        if !report.is_consistent() {
            return Err(ReportError::Inconsistent);
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> LocalKey {
        LocalKey::from_seed(&[0x71; 32])
    }

    fn subject() -> Subject {
        let h = |b: &str| b.repeat(32);
        Subject {
            chain_id: h("01"),
            task_id: h("02"),
            task_height: 5,
            receipt_hash: h("03"),
            receipt_height: 9,
            executor: h("04"),
            execution_spec: h("05"),
            input_commitment: h("06"),
            output_commitment: h("07"),
        }
    }

    fn report(outcome: Outcome, commitment: Option<u8>, executions: u32) -> Report {
        let reasons = if outcome == Outcome::Reproduced {
            vec![]
        } else {
            vec!["R".to_owned()]
        };
        let run = Execution {
            executions,
            output_commitment: commitment.map(|b| [b; 32]),
            environment: (executions > 0).then(|| "e".to_owned()),
            execution_ms: 1,
        };
        Report::new(key().address(), 1, subject(), outcome, reasons, run)
    }

    #[test]
    fn only_a_run_with_the_same_bytes_can_be_a_success() {
        assert!(report(Outcome::Reproduced, Some(7), 1).is_consistent());
        for (what, bad) in [
            ("nothing computed", report(Outcome::Reproduced, None, 0)),
            (
                "a commitment without a run",
                report(Outcome::Reproduced, Some(7), 0),
            ),
            ("other bytes", report(Outcome::Reproduced, Some(8), 1)),
            (
                "a mismatch seen once",
                report(Outcome::Mismatch, Some(8), 1),
            ),
            (
                "a mismatch of equal bytes",
                report(Outcome::Mismatch, Some(7), 2),
            ),
            (
                "incompatible, yet computed",
                report(Outcome::IncompatibleEnvironment, Some(8), 1),
            ),
            (
                "unavailable, yet a result",
                report(Outcome::Unavailable, Some(7), 1),
            ),
        ] {
            assert_eq!(bad.sign(&key()), Err(ReportError::Inconsistent), "{what}");
        }
        let mut raised = report(Outcome::Unavailable, None, 0);
        raised.technical_level = "T2".to_owned();
        assert!(!raised.is_consistent());
    }

    #[test]
    fn no_outcome_claims_who_computed_first_or_on_what() {
        for (outcome, commitment, executions) in [
            (Outcome::Reproduced, Some(7), 1),
            (Outcome::Mismatch, Some(8), 2),
            (Outcome::IncompatibleEnvironment, None, 0),
            (Outcome::Unavailable, None, 0),
        ] {
            let mut r = report(outcome, commitment, executions);
            assert!(r.is_consistent());
            assert_eq!(r.semantics.original_execution, "NOT_ESTABLISHED");
            assert_eq!(r.semantics.attested_execution, "NOT_ASSESSED");
            assert_eq!(r.semantics.hardware_attestation, "NOT_ASSESSED");
            assert_eq!(r.semantics.cryptographic_proof_of_execution, "NONE");
            assert_eq!(r.semantics.business_correctness, "NOT_ASSESSED");
            // Even a verifier that wants to cannot say more.
            r.semantics.original_execution = "VERIFIED".to_owned();
            assert_eq!(r.sign(&key()), Err(ReportError::Inconsistent));
        }
    }

    #[test]
    fn a_report_serves_one_verifier_and_one_subject() {
        let signed = report(Outcome::Reproduced, Some(7), 1).sign(&key()).unwrap();
        assert!(signed.verify(key().address(), &subject()).is_ok());
        let stranger = LocalKey::from_seed(&[0x72; 32]).address();
        assert_eq!(
            signed.verify(stranger, &subject()),
            Err(ReportError::BadSignature)
        );
        let mut changed = signed.clone();
        changed.report = changed.report.replace("\"T2\"", "\"T5\"");
        assert_eq!(
            changed.verify(key().address(), &subject()),
            Err(ReportError::BadSignature)
        );
        let edits: [fn(&mut Subject); 9] = [
            |s| s.chain_id.clear(),
            |s| s.task_id.clear(),
            |s| s.task_height += 1,
            |s| s.receipt_hash.clear(),
            |s| s.receipt_height += 1,
            |s| s.executor.clear(),
            |s| s.execution_spec.clear(),
            |s| s.input_commitment.clear(),
            |s| s.output_commitment.clear(),
        ];
        for edit in edits {
            let mut other = subject();
            edit(&mut other);
            assert_eq!(
                signed.verify(key().address(), &other),
                Err(ReportError::OtherSubject)
            );
        }
    }
}
