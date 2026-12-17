//! Checks a job's evidence against the verifier's own chain, runs the job
//! again through a [`RuntimeAdapter`], and compares bytes.
//!
//! Evidence that does not hold together is refused before anything runs, with
//! the name of the check, and gets no report: there is nothing to report on.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use mbongo_core::{Address, ChainId, TransactionPayload};
use mbongo_verification::verify_receipt_signature;
use serde::{Deserialize, Serialize};

use crate::chain::ChainClient;
use crate::data_plane::LocalKey;
use crate::execution::{reference_input_commitment, reference_output_commitment};
use crate::job::{
    check_input, encode_execution_spec, job_spec_digest, verify_result, JobSource, JobSpec,
    ResolvedJob, RuntimeAdapter,
};

use super::backend::suitable;
use super::environment::{of_job, NotReplayable, ReplayEnvironment};
use super::probabilities;
use super::report::{Execution, Outcome, Report, ReportError, SignedReport, Subject};

/// What a verifier is given. The task and the receipt are only pointed at: it
/// reads them from its own node.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    /// Hex task id.
    pub task_id: String,
    /// Height of the task's block.
    pub task_height: u64,
    /// Height of the receipt's block.
    pub receipt_height: u64,
    /// Hex canonical bytes of the job spec.
    pub job_spec: String,
    /// Hex input.
    pub input: String,
    /// Hex output.
    pub output: String,
}

/// The question and the answer stay out of any log.
impl std::fmt::Debug for Evidence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Evidence({})", self.task_id)
    }
}

/// Why nothing was reported.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// The evidence does not hold together. The code names the check.
    #[error("EVIDENCE_REFUSED: {0}")]
    Evidence(&'static str),
    /// The verifier's own node did not answer.
    #[error("CHAIN_UNAVAILABLE")]
    Chain,
    /// The report could not be signed.
    #[error("{0}")]
    Report(#[from] ReportError),
}

/// An environment this verifier measured on its own files, and how to run it.
#[derive(Clone)]
pub struct Local {
    /// The environment.
    pub environment: ReplayEnvironment,
    /// What runs a job in it.
    pub adapter: Arc<dyn RuntimeAdapter>,
    /// Where `adapter` finds the bytes of the job it runs.
    pub shelf: Arc<JobShelf>,
}

/// Holds the job being verified, for an adapter that reads its bytes.
#[derive(Default)]
pub struct JobShelf(Mutex<Option<([u8; 32], Vec<u8>)>>);

impl JobShelf {
    fn put(&self, job: Option<([u8; 32], Vec<u8>)>) {
        if let Ok(mut held) = self.0.lock() {
            *held = job;
        }
    }
}

impl JobSource for JobShelf {
    fn job_spec_digests(&self) -> Vec<[u8; 32]> {
        self.0
            .lock()
            .ok()
            .and_then(|h| h.as_ref().map(|(d, _)| *d))
            .into_iter()
            .collect()
    }
    fn job_spec(&self, digest: &[u8; 32]) -> Option<Vec<u8>> {
        let held = self.0.lock().ok()?;
        held.as_ref().filter(|(d, _)| d == digest).map(|(_, bytes)| bytes.clone())
    }
    fn artifact(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
}

/// A verifier: its key, its network, and what it can run.
#[derive(Clone)]
pub struct Verifier {
    key: LocalKey,
    chain_id: ChainId,
    local: Vec<Local>,
}

/// Evidence that holds together, on the chain it was checked against.
pub struct Checked {
    /// What a report on it must name.
    pub subject: Subject,
    spec: JobSpec,
    spec_bytes: Vec<u8>,
    digest: [u8; 32],
    input: Vec<u8>,
    output: Vec<u8>,
    output_commitment: [u8; 32],
}

fn refuse(check: &'static str) -> Refusal {
    Refusal::Evidence(check)
}

/// T0 and T1, from the caller's own chain: the task, the receipt, and the bytes
/// they commit to.
pub async fn check_evidence<C: ChainClient>(
    chain: &C,
    chain_id: ChainId,
    evidence: &Evidence,
) -> Result<Checked, Refusal> {
    let bytes = |s: &str, what| hex::decode(s).map_err(|_| refuse(what));
    let task_id = <[u8; 32]>::try_from(bytes(&evidence.task_id, "TASK_ID")?)
        .map_err(|_| refuse("TASK_ID"))?;
    let spec_bytes = bytes(&evidence.job_spec, "JOB_SPEC")?;
    let input = bytes(&evidence.input, "INPUT")?;
    let output = bytes(&evidence.output, "OUTPUT")?;
    let spec = JobSpec::from_canonical_bytes(&spec_bytes).map_err(|_| refuse("JOB_SPEC"))?;
    let digest = job_spec_digest(&spec_bytes);

    let block =
        |height| async move { chain.block_by_height(height).await.map_err(|_| Refusal::Chain) };
    let task = block(evidence.task_height)
        .await?
        .and_then(|b| {
            b.body.transactions.into_iter().find_map(|tx| match tx.payload {
                TransactionPayload::ComputeTask(t) if t.task_id() == task_id => Some(t),
                _ => None,
            })
        })
        .ok_or_else(|| refuse("TASK_NOT_ON_CHAIN"))?;
    let receipt = block(evidence.receipt_height)
        .await?
        .and_then(|b| {
            b.body.transactions.into_iter().find_map(|tx| match tx.payload {
                TransactionPayload::AnchorReceipt(r) if r.task_id == task_id => Some(r),
                _ => None,
            })
        })
        .ok_or_else(|| refuse("RECEIPT_NOT_ON_CHAIN"))?;

    if task.execution_spec != encode_execution_spec(&digest) {
        return Err(refuse("JOB_SPEC_COMMITMENT"));
    }
    if reference_input_commitment(&input) != task.input_commitment {
        return Err(refuse("INPUT_COMMITMENT"));
    }
    check_input(&input, &spec.input).map_err(|_| refuse("INPUT_TYPE"))?;
    if receipt.executor != task.executor {
        return Err(refuse("RECEIPT_EXECUTOR"));
    }
    if receipt.input_commitment != task.input_commitment {
        return Err(refuse("RECEIPT_INPUT"));
    }
    if !verify_receipt_signature(&receipt) {
        return Err(refuse("RECEIPT_SIGNATURE"));
    }
    verify_result(&spec, &output, &receipt.output_commitment)
        .map_err(|_| refuse("OUTPUT_COMMITMENT"))?;
    Ok(Checked {
        subject: Subject {
            chain_id: hex::encode(chain_id.0),
            task_id: hex::encode(task_id),
            task_height: evidence.task_height,
            receipt_hash: hex::encode(receipt.receipt_hash().0),
            receipt_height: evidence.receipt_height,
            executor: hex::encode(task.executor.0),
            execution_spec: hex::encode(&task.execution_spec),
            input_commitment: hex::encode(task.input_commitment),
            output_commitment: hex::encode(receipt.output_commitment),
        },
        output_commitment: receipt.output_commitment,
        spec,
        spec_bytes,
        digest,
        input,
        output,
    })
}

impl Verifier {
    /// A verifier that signs with `key` and reads the network `chain_id`.
    pub fn new(key: LocalKey, chain_id: ChainId, local: Vec<Local>) -> Self {
        Self {
            key,
            chain_id,
            local,
        }
    }

    /// Its identity.
    pub fn address(&self) -> Address {
        self.key.address()
    }

    /// The environments it can run.
    pub fn environments(&self) -> Vec<&ReplayEnvironment> {
        self.local.iter().map(|l| &l.environment).collect()
    }

    /// The local environment equal to the job's, or why there is none.
    fn local_for(&self, spec: &JobSpec) -> Result<&Local, Vec<String>> {
        let wanted = of_job(spec).map_err(|e| {
            vec![match e {
                NotReplayable::Determinism => "JOB_NOT_REPLAYABLE".to_owned(),
                NotReplayable::Environment => "JOB_NAMES_NO_ENVIRONMENT".to_owned(),
                NotReplayable::InstructionProfile => "ENGINE_CHOSE_ITS_INSTRUCTIONS".to_owned(),
            }]
        })?;
        suitable(&wanted).map_err(|e| vec![e.to_string()])?;
        if let Some(local) = self.local.iter().find(|l| l.environment == wanted) {
            let offers = local.adapter.identity();
            let need = &spec.runtime;
            let fits = offers.family == need.family
                && offers.revision == need.revision
                && offers.accelerator_class == need.accelerator_class;
            return if fits && spec.artifacts.is_empty() {
                Ok(local)
            } else {
                Err(vec!["RUNTIME_NOT_OFFERED".to_owned()])
            };
        }
        // The nearest one says what is missing.
        let nearest = self
            .local
            .iter()
            .map(|l| wanted.differences(&l.environment))
            .min_by_key(Vec::len);
        Err(nearest.map_or_else(
            || vec!["NO_LOCAL_ENVIRONMENT".to_owned()],
            |fields| fields.iter().map(|f| format!("DIFFERENT:{f}")).collect(),
        ))
    }

    /// Verifies one job, and signs what came of it. Blocks while it computes.
    pub async fn assess<C: ChainClient>(
        &self,
        chain: &C,
        evidence: &Evidence,
        now: impl Fn() -> u64,
    ) -> Result<SignedReport, Refusal> {
        let checked = check_evidence(chain, self.chain_id, evidence).await?;
        let (outcome, reasons, run) = match self.local_for(&checked.spec) {
            Err(reasons) => (
                Outcome::IncompatibleEnvironment,
                reasons,
                Execution::default(),
            ),
            Ok(local) => {
                let local = local.clone();
                let (spec, bytes, digest) = (checked.spec, checked.spec_bytes, checked.digest);
                let (input, output) = (checked.input, checked.output);
                let expected = checked.output_commitment;
                let ran = tokio::task::spawn_blocking(move || {
                    local.shelf.put(Some((digest, bytes)));
                    let result = compute(&local, spec, digest, &input, &output, &expected);
                    local.shelf.put(None);
                    result
                });
                ran.await.unwrap_or_else(|_| unavailable("VERIFIER_FAILED", 0, 0))
            }
        };
        let report = Report::new(
            self.address(),
            now(),
            checked.subject,
            outcome,
            reasons,
            run,
        );
        Ok(report.sign(&self.key)?)
    }
}

fn unavailable(
    reason: &str,
    executions: u32,
    execution_ms: u64,
) -> (Outcome, Vec<String>, Execution) {
    let run = Execution {
        executions,
        execution_ms,
        ..Execution::default()
    };
    (Outcome::Unavailable, vec![reason.to_owned()], run)
}

/// Runs the job, and runs it again before saying that the bytes differ: a
/// verifier whose own two answers differ has shown only that it is unfit.
fn compute(
    local: &Local,
    spec: JobSpec,
    digest: [u8; 32],
    input: &[u8],
    output: &[u8],
    expected: &[u8; 32],
) -> (Outcome, Vec<String>, Execution) {
    let started = Instant::now();
    let elapsed = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let job = ResolvedJob {
        digest,
        spec,
        artifacts: BTreeMap::new(),
    };
    let declared = local.environment.probabilities.is_some();
    let once = || {
        let output = local.adapter.run(&job, input).ok()?.raw;
        crate::job::check_output(&output, &job.spec.output).ok()?;
        // An engine here that does not do what it declares accuses nobody.
        (!declared || probabilities::present(&output)).then_some(output)
    };
    let done = |executions, commitment| Execution {
        executions,
        output_commitment: Some(commitment),
        environment: Some(local.environment.digest()),
        execution_ms: elapsed(),
    };
    let Some(first) = once() else {
        return unavailable("ENGINE_FAILED", 0, elapsed());
    };
    let commitment = reference_output_commitment(&first);
    if commitment == *expected {
        return (Outcome::Reproduced, vec![], done(1, commitment));
    }
    match once() {
        None => unavailable("ENGINE_FAILED", 1, elapsed()),
        Some(second) if second != first => unavailable("VERIFIER_NOT_REPRODUCIBLE", 2, elapsed()),
        Some(_) => {
            let reasons = if declared {
                probabilities::what_differs(output, &first)
            } else {
                vec!["OUTPUT_DIFFERS"]
            };
            (
                Outcome::Mismatch,
                reasons.into_iter().map(str::to_owned).collect(),
                done(2, commitment),
            )
        }
    }
}
