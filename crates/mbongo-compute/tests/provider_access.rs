//! Who may use a provider: the list of accepted accounts, its limits, and
//! every way around it that the service offers. And the signed declaration.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use mbongo_compute::chain::testing::FakeChain;
use mbongo_compute::clock::SystemClock;
use mbongo_compute::data_plane::LocalKey;
use mbongo_compute::execution::reference_input_commitment;
use mbongo_compute::inference::canonical;
use mbongo_compute::job::{
    MeteringSink, ResolvedJob, RunOutput, RuntimeAdapter, RuntimeFailed, RuntimeIdentity,
    UntrustedMetering,
};
use mbongo_compute::mvp::client::{random_bytes, submit_task};
use mbongo_compute::provider::access::Consumers;
use mbongo_compute::provider::auth::{sign_request, SignedRequest};
use mbongo_compute::provider::client::{JobClientError, ProviderClient};
use mbongo_compute::provider::declaration::ClaimValue;
use mbongo_compute::provider::durable::{DurableStore, RetentionPolicy};
use mbongo_compute::provider::service::{
    MeteringLog, ProviderConfig, ProviderParts, ProviderService, ProviderStore, ServedModel,
};
use mbongo_core::{ComputeTask, Genesis, COMPUTE_TASK_VERSION};
use serde_json::{json, Value};

const ALICE: [u8; 32] = [0xA1; 32];
const BOB: [u8; 32] = [0xB0; 32];
const INPUT: &[u8] = b"CANARY-INPUT";
/// Never listed.
const MALLORY: [u8; 32] = [0x66; 32];

fn key(seed: [u8; 32]) -> LocalKey {
    LocalKey::from_seed(&seed)
}

fn spec(seed: u64, max_wall_ms: u64) -> Vec<u8> {
    let v = json!({
        "workload": "fixture-echo",
        "runtime": {"family": "test-fixture", "revision": "1", "accelerator_class": "cpu"},
        "artifacts": [],
        "input": {"type": "bytes", "max_bytes": 64},
        "output": {"type": "bytes", "max_bytes": 64},
        "limits": {"max_wall_ms": max_wall_ms, "max_memory_mib": 16},
        "determinism": "BIT_EXACT",
        "confidentiality": ["PUBLIC"],
        "params": {"seed": seed},
    });
    canonical::canonicalize(&v.to_string(), 1 << 16).unwrap()
}

#[derive(Default)]
struct Echo(AtomicUsize);

impl RuntimeAdapter for Echo {
    fn identity(&self) -> RuntimeIdentity {
        RuntimeIdentity {
            family: "test-fixture".to_owned(),
            revision: "1".to_owned(),
            binary_sha256: None,
            accelerator_class: "cpu".to_owned(),
        }
    }
    fn run(&self, _: &ResolvedJob, input: &[u8]) -> Result<RunOutput, RuntimeFailed> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(RunOutput {
            raw: input.to_vec(),
            metering: UntrustedMetering::default(),
        })
    }
}

struct Stack {
    dir: PathBuf,
    chain: FakeChain,
    service: ProviderService<FakeChain>,
    durable: Arc<DurableStore>,
    runs: Arc<Echo>,
    base: String,
    http: reqwest::Client,
    server: tokio::task::JoinHandle<()>,
}

/// Lists accounts, each with further limits.
fn list(dir: &std::path::Path, consumers: &[([u8; 32], Value)]) {
    let entries: Vec<Value> = consumers
        .iter()
        .map(|(seed, limits)| {
            let mut entry = json!({"name": hex::encode(&seed[..1]), "account": hex::encode(key(*seed).address().0)});
            entry.as_object_mut().unwrap().extend(limits.as_object().unwrap().clone());
            entry
        })
        .collect();
    std::fs::write(
        dir.join("consumers.json"),
        json!({ "consumers": entries }).to_string(),
    )
    .unwrap();
}

async fn start(dir: PathBuf, chain: FakeChain) -> Stack {
    let mut opened = None;
    for _ in 0..200 {
        match DurableStore::open(&dir.join("state"), &[7; 32], RetentionPolicy::default()) {
            Ok(store) => {
                opened = Some(store);
                break;
            }
            Err(_) => tokio::time::sleep(std::time::Duration::from_millis(25)).await,
        }
    }
    let durable = Arc::new(opened.expect("state"));
    let runs = Arc::new(Echo::default());
    let service = ProviderService::open(
        chain.clone(),
        Arc::new(SystemClock),
        random_bytes::<32>(),
        key([0xE1; 32]),
        Genesis::dev().chain_id,
        ProviderParts {
            store: Arc::new(ProviderStore::new(dir.join("artifacts"))),
            runtimes: vec![Arc::clone(&runs) as Arc<dyn RuntimeAdapter>],
            metering: Arc::new(MeteringLog::default()) as Arc<dyn MeteringSink>,
        },
        Arc::clone(&durable),
        ProviderConfig {
            consumers: Consumers::File(dir.join("consumers.json")),
            claims_files: vec![dir.join("host.json")],
            models: vec![ServedModel {
                id: "m".to_owned(),
                sha256: "ab".repeat(32),
                socket: None,
            }],
            ..ProviderConfig::default()
        },
    )
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = service.router();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Stack {
        dir,
        chain,
        service,
        durable,
        runs,
        base,
        http: reqwest::Client::builder().no_proxy().build().unwrap(),
        server,
    }
}

async fn fresh(consumers: &[([u8; 32], Value)]) -> Stack {
    let dir = std::env::temp_dir().join(format!(
        "mbongo-access-test-{}",
        hex::encode(random_bytes::<8>())
    ));
    std::fs::create_dir_all(&dir).unwrap();
    list(&dir, consumers);
    start(dir, FakeChain::new()).await
}

impl Stack {
    fn client(&self, who: [u8; 32]) -> ProviderClient {
        ProviderClient::new(&self.base, key(who), self.service.executor()).unwrap()
    }

    /// A correctly signed request. Gives the status and the code.
    async fn signed(&self, who: [u8; 32], method: &str, path: &str, body: &[u8]) -> (u16, String) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let headers = sign_request(
            &key(who),
            &SignedRequest {
                recipient: self.service.executor(),
                method,
                path,
                body,
                issued_at: now,
                expires_at: now + 60,
                request_id: random_bytes::<16>(),
            },
        );
        let mut req = self.http.request(method.parse().unwrap(), format!("{}{path}", self.base));
        for (name, value) in headers {
            req = req.header(name, value);
        }
        let resp = req.body(body.to_vec()).send().await.unwrap();
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_default();
        (status, body["error"].as_str().unwrap_or("").to_owned())
    }

    /// Puts a task by `who`, for this provider, on the chain.
    async fn on_chain(&self, who: [u8; 32], job_spec: &[u8], input: &[u8]) -> ComputeTask {
        let digest = mbongo_compute::job::job_spec_digest(job_spec);
        let task = ComputeTask {
            version: COMPUTE_TASK_VERSION,
            submitter: key(who).address(),
            executor: self.service.executor(),
            salt: random_bytes::<32>(),
            input_commitment: reference_input_commitment(input),
            execution_spec: mbongo_compute::job::encode_execution_spec(&digest),
        };
        submit_task(&self.chain, &key(who), &Genesis::dev().chain_id, &task)
            .await
            .unwrap();
        self.chain.produce_block();
        self.chain.produce_block();
        task
    }

    /// Everything up to a registered task.
    async fn submit(&self, who: [u8; 32], job_spec: &[u8]) -> Result<[u8; 32], JobClientError> {
        let client = self.client(who);
        client.put_job_spec(job_spec).await?;
        let task = self.on_chain(who, job_spec, INPUT).await;
        let upload = client.upload(task.task_id(), INPUT).await?;
        client.register(task.task_id(), &upload.object_ref).await?;
        Ok(task.task_id())
    }

    async fn ticks(&self, n: usize) {
        for _ in 0..n {
            self.chain.produce_block();
            self.service.tick().await.unwrap();
        }
    }

    fn runs(&self) -> usize {
        self.runs.0.load(Ordering::SeqCst)
    }

    fn report(&self) -> Value {
        serde_json::to_value(self.service.report().unwrap()).unwrap()
    }
}

fn code(r: Result<[u8; 32], JobClientError>) -> (u16, String) {
    match r {
        Err(JobClientError::Rejected { status, code }) => (status, code),
        other => panic!("{other:?}"),
    }
}

fn refused(status: u16, code: &str) -> (u16, String) {
    (status, code.to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_that_is_not_listed_is_refused_on_every_signed_route() {
    let s = fresh(&[(ALICE, json!({}))]).await;
    let job = spec(1, 5000);
    // Its own task, on the chain and for this provider.
    let task = s.on_chain(MALLORY, &job, INPUT).await;
    let id = hex::encode(task.task_id());
    let upload = json!({"task_id": id, "input": hex::encode(INPUT)}).to_string();
    let register = json!({"object_ref": "00".repeat(32)}).to_string();
    let routes: [(&str, String, &[u8]); 6] = [
        ("GET", "/v1/declaration".to_owned(), b""),
        ("PUT", "/v1/job-specs".to_owned(), &job),
        ("PUT", "/v1/inputs".to_owned(), upload.as_bytes()),
        (
            "POST",
            format!("/v1/tasks/{id}/register"),
            register.as_bytes(),
        ),
        ("GET", format!("/v1/tasks/{id}"), b""),
        ("GET", format!("/v1/tasks/{id}/result"), b""),
    ];
    for (method, path, body) in &routes {
        let got = s.signed(MALLORY, method, path, body).await;
        assert_eq!(
            got,
            refused(403, "CONSUMER_NOT_AUTHORIZED"),
            "{method} {path}"
        );
        // The control: the same request from a listed account gets further.
        let (_, code) = s.signed(ALICE, method, path, body).await;
        assert_ne!(code, "CONSUMER_NOT_AUTHORIZED", "{method} {path}");
    }
    s.ticks(5).await;
    assert_eq!(s.runs(), 0, "a task that was only put on the chain ran");
    let kept = s.durable.read(|d| d.replay.keys().any(|(a, _)| *a == key(MALLORY).address()));
    assert!(
        !kept.unwrap(),
        "a refused account left something in the state"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_listed_account_cannot_carry_in_the_task_of_another() {
    let s = fresh(&[(ALICE, json!({}))]).await;
    let job = spec(1, 5000);
    let alice = s.client(ALICE);
    alice.put_job_spec(&job).await.unwrap();
    let task = s.on_chain(MALLORY, &job, INPUT).await;
    let upload = alice.upload(task.task_id(), INPUT).await.unwrap();
    let got = alice.register(task.task_id(), &upload.object_ref).await;
    assert_eq!(
        got.unwrap_err().to_string(),
        "refused (403): NOT_TASK_SUBMITTER"
    );
    s.ticks(3).await;
    assert_eq!(s.runs(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revocation_takes_effect_at_once_for_requests_and_waiting_tasks() {
    let s = fresh(&[(ALICE, json!({})), (BOB, json!({}))]).await;
    let first = s.submit(ALICE, &spec(1, 5000)).await.unwrap();
    let second = s.submit(ALICE, &spec(2, 5000)).await.unwrap();
    let bobs = s.submit(BOB, &spec(3, 5000)).await.unwrap();
    list(&s.dir, &[(BOB, json!({}))]);
    assert_eq!(
        code(s.client(ALICE).status(first).await.map(|_| first)),
        refused(403, "CONSUMER_NOT_AUTHORIZED")
    );
    s.ticks(6).await;
    assert_eq!(
        s.runs(),
        1,
        "only the account that is still listed is served"
    );
    assert_eq!(s.client(BOB).status(bobs).await.unwrap().state, "completed");
    let report = s.report();
    for id in [first, second] {
        let tasks = report["tasks"].as_array().unwrap();
        let task = tasks.iter().find(|t| t["task_id"] == hex::encode(id)).unwrap();
        assert_eq!(task["failure_code"], "PROVIDER_CONSUMER_REVOKED");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoked_account_is_not_served_by_a_restart() {
    let s = fresh(&[(ALICE, json!({}))]).await;
    s.submit(ALICE, &spec(1, 5000)).await.unwrap();
    list(&s.dir, &[]);
    s.server.abort();
    let (dir, chain) = (s.dir.clone(), s.chain.clone());
    drop(s);
    let s = start(dir, chain).await;
    s.ticks(4).await;
    assert_eq!(s.runs(), 0);
    assert_eq!(
        s.report()["tasks"][0]["failure_code"],
        "PROVIDER_CONSUMER_REVOKED"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_that_cannot_be_read_accepts_nobody_and_runs_nothing() {
    let s = fresh(&[(ALICE, json!({}))]).await;
    let id = s.submit(ALICE, &spec(1, 5000)).await.unwrap();
    std::fs::write(s.dir.join("consumers.json"), "{").unwrap();
    assert_eq!(
        code(s.client(ALICE).status(id).await.map(|_| id)),
        refused(503, "CONSUMERS_UNAVAILABLE")
    );
    s.ticks(4).await;
    assert_eq!(s.runs(), 0);
    assert!(s.report()["consumers"].is_null());
    // Repaired: the task was kept, not lost.
    list(&s.dir, &[(ALICE, json!({}))]);
    s.ticks(4).await;
    assert_eq!(s.client(ALICE).status(id).await.unwrap().state, "completed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_account_has_its_own_limits() {
    let s = fresh(&[
        (
            ALICE,
            json!({"max_open_tasks": 1, "max_wall_ms": 5000, "max_memory_mib": 16}),
        ),
        (BOB, json!({"max_open_tasks": 3})),
    ])
    .await;
    // Waiting tasks, counted per account.
    let first = s.submit(ALICE, &spec(1, 5000)).await.unwrap();
    let second = s.submit(ALICE, &spec(2, 5000)).await;
    assert_eq!(code(second), refused(429, "CONSUMER_TOO_MANY_TASKS"));
    for n in 10..13 {
        s.submit(BOB, &spec(n, 9000)).await.unwrap();
    }
    let fourth = s.submit(BOB, &spec(13, 9000)).await;
    assert_eq!(code(fourth), refused(429, "CONSUMER_TOO_MANY_TASKS"));

    // The job's size. Alice cannot use the longer job that Bob sent either.
    s.ticks(6).await;
    assert_eq!(
        s.client(ALICE).status(first).await.unwrap().state,
        "completed"
    );
    let long = spec(10, 9000);
    let direct = s.submit(ALICE, &long).await;
    assert_eq!(code(direct), refused(422, "CONSUMER_LIMIT_EXCEEDED"));
    let alice = s.client(ALICE);
    let task = s.on_chain(ALICE, &long, INPUT).await;
    let upload = alice.upload(task.task_id(), INPUT).await.unwrap();
    let around = alice.register(task.task_id(), &upload.object_ref).await;
    assert_eq!(
        code(around.map(|_| task.task_id())),
        refused(422, "CONSUMER_LIMIT_EXCEEDED")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abandoned_uploads_block_neither_their_account_nor_another() {
    let s = fresh(&[(ALICE, json!({"max_open_tasks": 2})), (BOB, json!({}))]).await;
    s.client(BOB).upload([0xBB; 32], b"bob").await.unwrap();
    for n in 0..20u8 {
        s.client(ALICE).upload([n; 32], INPUT).await.unwrap();
    }
    let uploads = s.durable.read(|d| d.uploads.keys().copied().collect::<Vec<_>>()).unwrap();
    let of = |who| uploads.iter().filter(|(_, a)| *a == key(who).address()).count();
    assert_eq!((of(ALICE), of(BOB)), (2, 1));
    s.submit(ALICE, &spec(1, 5000)).await.unwrap();
}

/// Each chat request is a job of its own. The service used to keep 256 job
/// specs for ever, and to refuse the next.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn job_specs_do_not_fill_the_service() {
    let s = fresh(&[(ALICE, json!({})), (BOB, json!({}))]).await;
    let bobs = spec(999, 5000);
    s.client(BOB).put_job_spec(&bobs).await.unwrap();
    let waiting = s.submit(ALICE, &spec(0, 5000)).await.unwrap();
    let alice = s.client(ALICE);
    for n in 1..300 {
        alice.put_job_spec(&spec(n, 5000)).await.unwrap();
    }
    let held = s.durable.read(|d| d.specs.clone()).unwrap();
    assert_eq!(held.len(), 33, "32 of one account, and the other's");
    assert!(held.contains(&bobs), "one account dropped another's job");
    assert!(
        held.contains(&spec(0, 5000)),
        "the job of a waiting task was dropped"
    );
    s.ticks(4).await;
    assert_eq!(
        s.client(ALICE).status(waiting).await.unwrap().state,
        "completed"
    );
    s.submit(ALICE, &spec(1_000, 5000)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_declaration_is_signed_and_says_what_the_service_is() {
    let s = fresh(&[(ALICE, json!({}))]).await;
    let host = json!({"claims": {"hardware.memory_bytes": 34, "x.mbongo.isolation": "ENFORCED"}});
    std::fs::write(s.dir.join("host.json"), host.to_string()).unwrap();
    let (d, _) = s.client(ALICE).declaration().await.unwrap();
    let token = |t: &str| Some(ClaimValue::Token(t.to_owned()));
    assert_eq!(
        d.claims.get("hardware.memory_bytes"),
        Some(&ClaimValue::Number(34))
    );
    assert_eq!(d.claims.get("availability.state").cloned(), token("READY"));
    // The file cannot claim an isolation that this service does not have.
    assert_eq!(d.claims.get("x.mbongo.isolation").cloned(), token("NONE"));
    assert_eq!(d.claims.get("egress.mode").cloned(), token("UNRESTRICTED"));
    let model = format!("m@{}", "ab".repeat(32));
    assert!(d.assess(s.service.executor(), &[model], d.issued_at).eligible);
    // A client that expects another provider does not take it.
    let other = ProviderClient::new(&s.base, key(ALICE), key([0xE2; 32]).address()).unwrap();
    assert!(other.declaration().await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_status_report_shows_tasks_and_no_content() {
    let s = fresh(&[(ALICE, json!({"max_open_tasks": 5}))]).await;
    let id = s.submit(ALICE, &spec(1, 5000)).await.unwrap();
    let report = s.report();
    assert_eq!(report["tasks"][0]["state"], "waiting");
    assert_eq!(report["consumers"][0]["open_tasks"], 1);
    s.ticks(4).await;
    let report = s.report();
    let task = &report["tasks"][0];
    assert_eq!(task["task_id"], hex::encode(id));
    assert_eq!(task["state"], "completed");
    assert_eq!(task["submitter"], hex::encode(key(ALICE).address().0));
    let receipt = s.client(ALICE).status(id).await.unwrap().receipt_height;
    assert_eq!(task["receipt_height"].as_u64(), receipt);
    assert!(task["run_ms"].is_u64() && task["finished_at"].is_u64());
    assert_eq!(report["state"], "READY");
    assert_eq!(report["node_answers"], true);
    assert!(!report.to_string().contains(&hex::encode(INPUT)));
}
