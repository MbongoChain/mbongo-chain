//! G3: what a verifier says, about honest answers and dishonest ones, and what
//! it refuses to say. No model here: an "engine" is a function of the job, so
//! that each case is exact. The real engine runs in
//! `scripts/verification/acceptance.mjs`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use mbongo_compute::chain::testing::FakeChain;
use mbongo_compute::chain::{find_receipt, ChainClient};
use mbongo_compute::data_plane::LocalKey;
use mbongo_compute::execution::{reference_input_commitment, reference_output_commitment};
use mbongo_compute::inference::canonical::canonicalize;
use mbongo_compute::job::{
    encode_execution_spec, job_spec_digest, ResolvedJob, RunOutput, RuntimeAdapter, RuntimeFailed,
    RuntimeIdentity, UntrustedMetering,
};
use mbongo_compute::mvp::client::{find_task, random_bytes, submit_task};
use mbongo_compute::provider::access::Consumers;
use mbongo_compute::replay::assess::{Evidence, JobShelf, Local, Refusal, Verifier};
use mbongo_compute::replay::environment::ReplayEnvironment;
use mbongo_compute::replay::report::{Outcome, Report, ReportError};
use mbongo_compute::replay::service::{request_report, RequestError, VerifierService};
use mbongo_core::{
    ChainId, ComputeTask, Genesis, Receipt, Transaction, TransactionPayload, TransactionType,
    COMPUTE_TASK_VERSION,
};
use mbongo_verification::RECEIPT_VERSION;
use serde_json::{json, Value};

const INPUT: &[u8] = br#"{"messages":[],"salt":"CANARY-QUESTION"}"#;

fn key(b: u8) -> LocalKey {
    LocalKey::from_seed(&[b; 32])
}
fn chain_id() -> ChainId {
    Genesis::dev().chain_id
}

fn environment() -> Value {
    json!({
        "schema": "mbongo-replay-environment:v1",
        "engine": {"family": "llama.cpp", "revision": "b11669", "files_sha256": "ab".repeat(32), "instruction_profile": "x86-64-avx2"},
        "model": {"format": "gguf", "sha256": "cd".repeat(32)},
        "tokenizer": {"source": "model-file"},
        "chat_template": {"source": "model-file"},
        "arguments": ["--ctx-size", "8192", "--parallel", "1", "--n-gpu-layers", "0", "--no-cache-prompt"],
        "variables": {},
        "runner": {"contract": "mbongo-runner:v1", "files_sha256": "ef".repeat(32)},
        "request": {"with_schema": {"reasoning_format": "none"}},
    })
}

fn job(environment: &Value, determinism: &str, seed: u64) -> Vec<u8> {
    let spec = json!({
        "workload": "fixture-chat",
        "runtime": {"family": "openai-chat-completions", "revision": "replayable-1", "accelerator_class": "cpu"},
        "artifacts": [],
        "input": {"type": "canonical-json", "max_bytes": 4096},
        "output": {"type": "canonical-json", "max_bytes": 4096},
        "limits": {"max_wall_ms": 60000, "max_memory_mib": 256},
        "determinism": determinism,
        "confidentiality": ["PUBLIC"],
        "params": {"environment": environment, "seed": seed},
    });
    canonicalize(&spec.to_string(), 1 << 16).unwrap()
}

/// The honest answer: everything in it follows from the job and the input.
fn honest(digest: &[u8; 32], input: &[u8]) -> Vec<u8> {
    let text = hex::encode(reference_input_commitment(
        &[digest.as_slice(), input].concat(),
    ));
    format!(r#"{{"answer":"{text}"}}"#).into_bytes()
}

/// How the verifier's own engine behaves.
#[derive(Clone, Copy, PartialEq)]
enum EngineIs {
    Sound,
    Broken,
    /// Another answer each time.
    Unstable,
}

struct Own {
    is: EngineIs,
    runs: AtomicUsize,
}

impl RuntimeAdapter for Own {
    fn identity(&self) -> RuntimeIdentity {
        RuntimeIdentity {
            family: "openai-chat-completions".to_owned(),
            revision: "replayable-1".to_owned(),
            binary_sha256: None,
            accelerator_class: "cpu".to_owned(),
        }
    }
    fn run(&self, job: &ResolvedJob, input: &[u8]) -> Result<RunOutput, RuntimeFailed> {
        let n = self.runs.fetch_add(1, Ordering::SeqCst);
        let raw = match self.is {
            EngineIs::Sound => honest(&job.digest, input),
            EngineIs::Broken => return Err(RuntimeFailed),
            EngineIs::Unstable => format!(r#"{{"answer":"{n}"}}"#).into_bytes(),
        };
        Ok(RunOutput {
            raw,
            metering: UntrustedMetering::default(),
        })
    }
}

struct Bench {
    chain: FakeChain,
    verifier: Verifier,
    own: Arc<Own>,
}

fn bench(is: EngineIs) -> Bench {
    let own = Arc::new(Own {
        is,
        runs: AtomicUsize::new(0),
    });
    let local = Local {
        environment: ReplayEnvironment::parse(&environment().to_string()).unwrap(),
        adapter: Arc::clone(&own) as Arc<dyn RuntimeAdapter>,
        shelf: Arc::new(JobShelf::default()),
    };
    Bench {
        chain: FakeChain::new(),
        verifier: Verifier::new(key(0x71), chain_id(), vec![local]),
        own,
    }
}

impl Bench {
    /// A provider answers `output` to a job, and anchors its receipt.
    async fn answered(&self, spec: &[u8], output: &[u8]) -> Evidence {
        let provider = key(0xE1);
        let task = ComputeTask {
            version: COMPUTE_TASK_VERSION,
            submitter: key(0xAA).address(),
            executor: provider.address(),
            salt: random_bytes::<32>(),
            input_commitment: reference_input_commitment(INPUT),
            execution_spec: encode_execution_spec(&job_spec_digest(spec)),
        };
        submit_task(&self.chain, &key(0xAA), &chain_id(), &task).await.unwrap();
        let task_height = self.chain.produce_block();
        let mut receipt = Receipt {
            version: RECEIPT_VERSION,
            task_id: task.task_id(),
            input_commitment: task.input_commitment,
            output_commitment: reference_output_commitment(output),
            executor: provider.address(),
            metadata: vec![],
            signature: [0u8; 64],
        };
        receipt.signature = provider.sign(&receipt.receipt_hash().0);
        let receipt_height = self.anchor(receipt).await;
        Evidence {
            task_id: hex::encode(task.task_id()),
            task_height,
            receipt_height,
            job_spec: hex::encode(spec),
            input: hex::encode(INPUT),
            output: hex::encode(output),
        }
    }

    async fn anchor(&self, receipt: Receipt) -> u64 {
        let tx = Transaction {
            tx_type: TransactionType::AnchorReceipt,
            sender: receipt.executor,
            receiver: mbongo_core::Address::zero(),
            amount: 0,
            nonce: 0,
            payload: TransactionPayload::AnchorReceipt(Box::new(receipt)),
            signature: [0u8; 64],
        };
        self.chain.submit_transaction(&tx).await.unwrap();
        self.chain.produce_block()
    }

    async fn report(&self, evidence: &Evidence) -> Report {
        let signed = self.verifier.assess(&self.chain, evidence, || 42).await.unwrap();
        let report: Report = serde_json::from_str(&signed.report).unwrap();
        assert_eq!(report.verifier, hex::encode(self.verifier.address().0));
        assert_eq!(report.subject.task_id, evidence.task_id);
        assert!(
            !signed.report.contains("CANARY"),
            "a report holds the question"
        );
        report
    }

    fn runs(&self) -> usize {
        self.own.runs.load(Ordering::SeqCst)
    }
}

const PINNED: &str = "BIT_EXACT_PINNED";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_honest_answer_is_reproduced_and_reaches_t2() {
    let b = bench(EngineIs::Sound);
    let spec = job(&environment(), PINNED, 1);
    let e = b.answered(&spec, &honest(&job_spec_digest(&spec), INPUT)).await;
    let r = b.report(&e).await;
    assert_eq!(
        (r.outcome, r.technical_level.as_str(), r.executions),
        (Outcome::Reproduced, "T2", 1)
    );
    assert_eq!(
        r.reproduced_output_commitment.as_ref(),
        Some(&r.subject.output_commitment)
    );
    assert_eq!(b.runs(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_answer_is_a_mismatch_seen_twice() {
    let b = bench(EngineIs::Sound);
    let spec = job(&environment(), PINNED, 1);
    let other = job(&environment(), PINNED, 2);
    let cases = [
        ("invented", br#"{"answer":"Toronto"}"#.to_vec()),
        (
            "made with another seed",
            honest(&job_spec_digest(&other), INPUT),
        ),
        (
            "made for another question",
            honest(&job_spec_digest(&spec), b"{}"),
        ),
    ];
    for (i, (what, output)) in cases.iter().enumerate() {
        let e = b.answered(&spec, output).await;
        let r = b.report(&e).await;
        assert_eq!(
            (r.outcome, r.technical_level.as_str()),
            (Outcome::Mismatch, "T1"),
            "{what}"
        );
        assert_eq!((r.executions, b.runs()), (2, 2 * (i + 1)), "{what}");
        assert_eq!(r.semantics.independently_reproduced_output, "NO");
    }
}

/// The provider computed nothing: it had the same bytes from elsewhere. T2
/// holds, because the answer is the right one. The report must not turn that
/// into a statement about who computed it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copied_right_answer_is_reproduced_and_never_called_an_original_execution() {
    let b = bench(EngineIs::Sound);
    let spec = job(&environment(), PINNED, 1);
    let copied = honest(&job_spec_digest(&spec), INPUT);
    let honest_run = b.report(&b.answered(&spec, &copied).await).await;
    let copier = b.report(&b.answered(&spec, &copied).await).await;
    for r in [&honest_run, &copier] {
        assert_eq!(r.outcome, Outcome::Reproduced);
        assert_eq!(r.semantics.original_execution, "NOT_ESTABLISHED");
        assert_eq!(r.semantics.cryptographic_proof_of_execution, "NONE");
        assert_eq!(r.semantics.attested_execution, "NOT_ASSESSED");
    }
    // Nothing in the report tells the two apart.
    assert_eq!(honest_run.semantics, copier.semantics);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_environment_is_named_and_accuses_nobody() {
    let b = bench(EngineIs::Sound);
    let edit = |path: &str, value: Value| {
        let mut e = environment();
        *e.pointer_mut(path).unwrap() = value;
        e
    };
    let without = |name: &str| {
        let mut e = environment();
        e.as_object_mut().unwrap().remove(name).unwrap();
        e
    };
    let cases: Vec<(Vec<u8>, &str)> = vec![
        // The same engine, asked by another program, or for something else.
        (
            job(
                &edit("/runner/files_sha256", json!("00".repeat(32))),
                PINNED,
                1,
            ),
            "DIFFERENT:runner.files_sha256",
        ),
        (
            job(
                &edit("/runner/contract", json!("mbongo-runner:v2")),
                PINNED,
                1,
            ),
            "DIFFERENT:runner.contract",
        ),
        (
            job(&edit("/request/with_schema", json!({})), PINNED, 1),
            "DIFFERENT:request",
        ),
        (
            job(&without("runner"), PINNED, 1),
            "JOB_NAMES_NO_ENVIRONMENT",
        ),
        (
            job(&without("request"), PINNED, 1),
            "JOB_NAMES_NO_ENVIRONMENT",
        ),
        (
            job(&edit("/model/sha256", json!("00".repeat(32))), PINNED, 1),
            "DIFFERENT:model",
        ),
        (
            job(
                &edit("/engine/files_sha256", json!("00".repeat(32))),
                PINNED,
                1,
            ),
            "DIFFERENT:engine.files_sha256",
        ),
        (
            job(&edit("/engine/revision", json!("b1")), PINNED, 1),
            "DIFFERENT:engine.revision",
        ),
        (
            job(
                &edit("/engine/instruction_profile", json!("x86-64-avx512")),
                PINNED,
                1,
            ),
            "INSTRUCTION_PROFILE_NOT_DEMONSTRATED",
        ),
        (
            job(
                &edit("/engine/instruction_profile", json!("engine-chosen")),
                PINNED,
                1,
            ),
            "ENGINE_CHOSE_ITS_INSTRUCTIONS",
        ),
        (
            job(&edit("/engine/family", json!("deepinfer")), PINNED, 1),
            "BACKEND_NOT_DEMONSTRATED",
        ),
        (
            job(&edit("/engine/family", json!("vllm")), PINNED, 1),
            "BACKEND_UNKNOWN",
        ),
        (
            job(&edit("/arguments", json!(["--parallel", "4"])), PINNED, 1),
            "DETERMINISTIC_SETTING_MISSING",
        ),
        (
            job(&environment(), "NON_DETERMINISTIC", 1),
            "JOB_NOT_REPLAYABLE",
        ),
        (job(&json!("none"), PINNED, 1), "JOB_NAMES_NO_ENVIRONMENT"),
    ];
    assert_eq!(cases.len(), 15);
    for (spec, reason) in cases {
        // Even a false answer: without the environment, nothing is known.
        let r = b.report(&b.answered(&spec, br#"{"answer":"x"}"#).await).await;
        assert_eq!(r.outcome, Outcome::IncompatibleEnvironment, "{reason}");
        assert_eq!(r.reasons, [reason]);
        assert_eq!((r.executions, r.technical_level.as_str()), (0, "T1"));
        assert_eq!(r.semantics.independently_reproduced_output, "NOT_ASSESSED");
    }
    assert_eq!(b.runs(), 0, "something was computed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_engine_that_fails_or_varies_is_unavailable_and_never_a_verdict() {
    let spec = job(&environment(), PINNED, 1);
    let right = honest(&job_spec_digest(&spec), INPUT);
    for (is, reason) in [
        (EngineIs::Broken, "ENGINE_FAILED"),
        (EngineIs::Unstable, "VERIFIER_NOT_REPRODUCIBLE"),
    ] {
        let b = bench(is);
        let r = b.report(&b.answered(&spec, &right).await).await;
        assert_eq!(
            (r.outcome, r.reasons.as_slice()),
            (Outcome::Unavailable, &[reason.to_owned()][..])
        );
        assert_eq!(r.reproduced_output_commitment, None);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evidence_that_does_not_hold_is_refused_before_anything_runs() {
    let b = bench(EngineIs::Sound);
    let spec = job(&environment(), PINNED, 1);
    let right = honest(&job_spec_digest(&spec), INPUT);
    let good = b.answered(&spec, &right).await;
    let stale = b.answered(&job(&environment(), PINNED, 9), &right).await;
    let flip = |h: &str| {
        let mut bytes = hex::decode(h).unwrap();
        let at = bytes.len() - 3;
        bytes[at] ^= 1;
        hex::encode(bytes)
    };
    // A receipt with one byte changed, anchored by a chain that checks nothing.
    let id: [u8; 32] = hex::decode(&good.task_id).unwrap().try_into().unwrap();
    let (_, mut altered) = find_receipt(&b.chain, id, good.receipt_height, good.receipt_height)
        .await
        .unwrap()
        .unwrap();
    altered.metadata = vec![1];
    let altered_height = b.anchor(altered).await;
    assert!(find_task(&b.chain, id, 1).await.unwrap().is_some());

    let with = |f: &dyn Fn(&mut Evidence)| {
        let mut e = good.clone();
        f(&mut e);
        e
    };
    let cases = [
        ("OUTPUT_COMMITMENT", with(&|e| e.output = flip(&e.output))),
        ("INPUT_COMMITMENT", with(&|e| e.input = flip(&e.input))),
        (
            "JOB_SPEC_COMMITMENT",
            with(&|e| e.job_spec = hex::encode(job(&environment(), PINNED, 2))),
        ),
        (
            "JOB_SPEC_COMMITMENT",
            with(&|e| e.job_spec = flip(&e.job_spec)),
        ),
        ("JOB_SPEC", with(&|e| e.job_spec = "00".to_owned())),
        ("TASK_NOT_ON_CHAIN", with(&|e| e.task_id = flip(&e.task_id))),
        ("TASK_NOT_ON_CHAIN", with(&|e| e.task_height += 1)),
        // An older receipt, of another task.
        (
            "RECEIPT_NOT_ON_CHAIN",
            with(&|e| e.receipt_height = stale.receipt_height),
        ),
        (
            "RECEIPT_SIGNATURE",
            with(&|e| e.receipt_height = altered_height),
        ),
        ("OUTPUT", with(&|e| e.output = "zz".to_owned())),
    ];
    assert_eq!(cases.len(), 10);
    for (check, e) in cases {
        let refused = b.verifier.assess(&b.chain, &e, || 1).await.unwrap_err();
        assert_eq!(refused, Refusal::Evidence(check));
    }
    assert_eq!(b.runs(), 0, "something was computed");
    // The control.
    assert_eq!(b.report(&good).await.outcome, Outcome::Reproduced);
}

struct Served {
    url: String,
    server: tokio::task::JoinHandle<()>,
}

async fn serve(b: &Bench, callers: &[u8]) -> Served {
    let callers: Vec<_> = callers.iter().map(|k| key(*k).address()).collect();
    let service = VerifierService::new(
        b.verifier.clone(),
        b.chain.clone(),
        Consumers::accounts(&callers),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server =
        tokio::spawn(async move { axum::serve(listener, service.router()).await.unwrap() });
    Served { url, server }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_listed_callers_are_served_and_only_the_expected_verifier_is_believed() {
    let b = bench(EngineIs::Sound);
    let s = serve(&b, &[0xAA]).await;
    let spec = job(&environment(), PINNED, 1);
    let e = b.answered(&spec, &honest(&job_spec_digest(&spec), INPUT)).await;
    let ask = |caller: u8, verifier: u8| {
        let (chain, url, e) = (b.chain.clone(), s.url.clone(), e.clone());
        async move {
            request_report(
                &url,
                key(verifier).address(),
                &key(caller),
                &chain,
                chain_id(),
                &e,
            )
            .await
        }
    };
    let (_, report) = ask(0xAA, 0x71).await.unwrap();
    assert_eq!(report.outcome, Outcome::Reproduced);
    let refused = |code: &str| RequestError::Refused(code.to_owned());
    assert_eq!(
        ask(0xBB, 0x71).await.unwrap_err(),
        refused("CALLER_NOT_AUTHORIZED")
    );
    // The request names its verifier: another does not answer it.
    assert_eq!(
        ask(0xAA, 0x72).await.unwrap_err(),
        refused("AUTH_WRONG_RECIPIENT")
    );
    assert_eq!(b.runs(), 1);

    // A verifier nobody chose signs a report of its own: it is not believed.
    let impostor = Verifier::new(key(0x72), chain_id(), vec![]);
    let signed = impostor.assess(&b.chain, &e, || 1).await.unwrap();
    assert_eq!(
        signed.verify(b.verifier.address(), &report.subject).unwrap_err(),
        ReportError::BadSignature
    );
    // And a genuine report about another task does not serve for this one.
    let other = b.answered(&spec, &honest(&job_spec_digest(&spec), INPUT)).await;
    let signed = b.verifier.assess(&b.chain, &other, || 1).await.unwrap();
    assert_eq!(
        signed.verify(b.verifier.address(), &report.subject).unwrap_err(),
        ReportError::OtherSubject
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_verifier_that_is_away_or_stops_gives_no_report() {
    let b = bench(EngineIs::Sound);
    let spec = job(&environment(), PINNED, 1);
    let e = b.answered(&spec, &honest(&job_spec_digest(&spec), INPUT)).await;
    let s = serve(&b, &[0xAA]).await;
    s.server.abort();
    let _ = s.server.await;
    let got = request_report(
        &s.url,
        key(0x71).address(),
        &key(0xAA),
        &b.chain,
        chain_id(),
        &e,
    )
    .await;
    assert_eq!(got.unwrap_err(), RequestError::Unreachable);
    let asker = key(0xAA);
    let far = request_report(
        "http://192.0.2.1:1",
        key(0x71).address(),
        &asker,
        &b.chain,
        chain_id(),
        &e,
    );
    assert_eq!(far.await.unwrap_err(), RequestError::InsecureUrl);
}

/// The digest of an environment, for an independent implementation
/// (`scripts/verification/environment.test.mjs`).
#[test]
fn the_shared_vector_holds() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../test-vectors/job/replay-environment-v1.json"
    );
    let v: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let cases = v["environments"].as_array().unwrap();
    assert_eq!(cases.len(), 2);
    for case in cases {
        let canonical = case["canonical"].as_str().unwrap();
        let env = ReplayEnvironment::parse(canonical).unwrap();
        assert_eq!(env.canonical(), canonical.as_bytes());
        assert_eq!(env.digest(), case["digest"].as_str().unwrap());
    }
}
