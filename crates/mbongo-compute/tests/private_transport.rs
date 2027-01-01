//! The private channel through a gateway, against a gateway that attacks it.
//!
//! `consumer ══TLS 1.3══> gateway (this file: it records, changes, swaps and
//! replays) ══> provider or verifier`
//!
//! Every refusal is checked at both ends: the consumer says why, and the
//! service counts the requests that reached it. The search for plaintext has a
//! control, over a connection that is not private, where it must find it.

use std::net::SocketAddr;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::Request;
use axum::middleware::Next;
use axum::Router;
use mbongo_compute::chain::testing::FakeChain;
use mbongo_compute::chain::{scan_tasks, ChainClient};
use mbongo_compute::clock::{Clock, SystemClock};
use mbongo_compute::data_plane::LocalKey;
use mbongo_compute::inference::canonical;
use mbongo_compute::job::{JobSource, MeteringSink, RuntimeAdapter, RuntimeIdentity};
use mbongo_compute::private_transport::{
    client_tls, server_name, Gateway, PrivateChannel, PrivateError, Role, GROUP, IDENTITY_TTL_SECS,
};
use mbongo_compute::provider::access::Consumers;
use mbongo_compute::provider::client::{
    run_job, JobClientError, JobReport, ProviderClient, WaitPolicy,
};
use mbongo_compute::provider::durable::{DurableStore, RetentionPolicy};
use mbongo_compute::provider::runner::{RunnerConfig, SubprocessRuntime};
use mbongo_compute::provider::service::{
    MeteringLog, ProviderConfig, ProviderParts, ProviderService, ProviderStore,
};
use mbongo_compute::replay::assess::{Evidence, Verifier};
use mbongo_compute::replay::service::{request_report_at, RequestError, VerifierService};
use mbongo_core::{Address, ChainId};
use rcgen::{BasicConstraints, Certificate, CertificateParams, IsCa};
use rustls::crypto::ring::default_provider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const CONSUMER: [u8; 32] = [0xAA; 32];
const PROVIDER: [u8; 32] = [0xC5; 32];
const VERIFIER: [u8; 32] = [0xD5; 32];
const ATTACKER: [u8; 32] = [0xE5; 32];
const ACCESS_KEY: &str = "an-access-key-of-the-gateway";
/// The question, and what its answer holds. Long enough to be found by no accident.
const INPUT: &[u8] = b"[918273645546,102938475665]";
const ANSWER: &str = "1021212121211";
const WAIT: WaitPolicy = WaitPolicy {
    timeout: Duration::from_secs(40),
    poll: Duration::from_millis(20),
};

fn network() -> ChainId {
    mbongo_core::Genesis::dev().chain_id
}

fn address(seed: [u8; 32]) -> Address {
    LocalKey::from_seed(&seed).address()
}

fn job_spec() -> Vec<u8> {
    let text = std::fs::read_to_string(format!("{ROOT}/test-vectors/job/job-contract-v1.json"));
    let vectors: Value = serde_json::from_str(&text.unwrap()).unwrap();
    let specs = vectors["specs"].as_array().unwrap();
    let mut spec = specs.iter().find(|s| s["name"] == "fixture-sum").unwrap()["spec"].clone();
    spec["limits"]["max_wall_ms"] = json!(30_000);
    canonical::canonicalize(&spec.to_string(), 1 << 20).unwrap()
}

fn node() -> String {
    let name = format!("node{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join(&name))
        .find(|p| p.is_file())
        .expect("node on PATH")
        .display()
        .to_string()
}

// ── a gateway that attacks ───────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq)]
enum Attack {
    /// Does its work, and keeps every byte.
    None,
    /// Changes one bit of this byte of what the consumer sends, or receives,
    /// in each tunnel.
    ChangeSent(usize),
    ChangeReceived(usize),
    /// Gives its own identity, rightly signed by its own key, and answers.
    OwnIdentity,
    /// The real statement, with its own certificate put in.
    OwnCertificate,
    /// The real statement, from long ago.
    OldIdentity,
    /// The real identity, then ends TLS itself with a certificate of the same
    /// name, to read and pass on.
    Intercept,
    /// The same, speaking TLS 1.2 only.
    Downgrade,
    /// Leads to the service's plain port.
    Plain,
    /// Leads to another private service.
    OtherService,
    /// Gives the other service's identity.
    OtherIdentity,
}

struct Evil {
    attack: Mutex<Attack>,
    /// `(name, plain port, private port)` of each service.
    services: Vec<(String, SocketAddr, SocketAddr)>,
    /// What went up and down, for each tunnel.
    up: Mutex<Vec<Vec<u8>>>,
    down: Mutex<Vec<Vec<u8>>>,
    own: Arc<PrivateChannel>,
    provider: LocalKey,
    /// Requests it could read.
    read: AtomicUsize,
}

async fn head(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut one = [0u8; 1];
    while !bytes.ends_with(b"\r\n\r\n") {
        if stream.read(&mut one).await.unwrap_or(0) == 0 {
            break;
        }
        bytes.push(one[0]);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

async fn pump(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    change_after: Option<usize>,
    mut keep: impl FnMut(&[u8]),
) {
    let mut buffer = vec![0u8; 16 * 1024];
    let mut seen = 0usize;
    while let Ok(n) = from.read(&mut buffer).await {
        if n == 0 {
            break;
        }
        keep(&buffer[..n]);
        if let Some(at) = change_after.and_then(|at| at.checked_sub(seen)).filter(|at| *at < n) {
            buffer[at] ^= 1;
        }
        seen += n;
        if to.write_all(&buffer[..n]).await.is_err() {
            break;
        }
    }
    let _ = to.shutdown().await;
}

/// A relay to a plain port, where nothing protects the bytes. It keeps them
/// all, and changes one bit of the byte it is told, in each new connection.
async fn plain_relay(
    to: SocketAddr,
    change: Arc<Mutex<Option<usize>>>,
    kept: Arc<Mutex<Vec<u8>>>,
) -> String {
    let relay = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", relay.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((c, _)) = relay.accept().await {
            let u = TcpStream::connect(to).await.unwrap();
            let ((cr, cw), (ur, uw)) = (c.into_split(), u.into_split());
            let (a, b) = (Arc::clone(&kept), Arc::clone(&kept));
            let at = *change.lock().unwrap();
            tokio::spawn(pump(cr, uw, at, move |x| {
                a.lock().unwrap().extend_from_slice(x)
            }));
            tokio::spawn(pump(ur, cw, None, move |x| {
                b.lock().unwrap().extend_from_slice(x)
            }));
        }
    });
    url
}

/// Where the first request is, in what a consumer sent through a tunnel: its
/// second encrypted TLS record. The first one ends the handshake. After it may
/// come another request, or the goodbye of a connection that closes.
fn first_request(sent: &[u8]) -> Range<usize> {
    const ENCRYPTED: u8 = 23;
    let (mut at, mut encrypted) = (0, Vec::new());
    while let Some(head) = sent.get(at..at + 5) {
        let end = at + 5 + usize::from(u16::from_be_bytes([head[3], head[4]]));
        if head[0] == ENCRYPTED && end <= sent.len() {
            encrypted.push(at..end);
        }
        at = end;
    }
    assert!(encrypted.len() > 1, "no request in {} bytes", sent.len());
    encrypted.swap_remove(1)
}

impl Evil {
    async fn identity(&self, name: &str) -> String {
        let attack = *self.attack.lock().unwrap();
        let real = |plain: SocketAddr| async move {
            let url = format!("http://{plain}/v1/encryption-identity");
            let http = reqwest::Client::builder().no_proxy().build().unwrap();
            http.get(url).send().await.unwrap().text().await.unwrap()
        };
        let asked = self.services.iter().find(|s| s.0 == name).unwrap();
        let own = || serde_json::to_string(&self.own.identity(SystemClock.now())).unwrap();
        match attack {
            Attack::OwnIdentity => own(),
            Attack::OwnCertificate => {
                let anchor = |text: &str| {
                    let signed: Value = serde_json::from_str(text).unwrap();
                    let d: Value =
                        serde_json::from_str(signed["identity"].as_str().unwrap()).unwrap();
                    d["trust_anchor"].as_str().unwrap().to_owned()
                };
                let text = real(asked.1).await;
                text.replace(&anchor(&text), &anchor(&own()))
            }
            Attack::OldIdentity => {
                // It kept one. Here it is made with the provider's key, at a
                // date past.
                let old = PrivateChannel::new(self.provider.clone(), Role::Provider, network());
                let then = SystemClock.now() - IDENTITY_TTL_SECS - 5;
                serde_json::to_string(&old.unwrap().identity(then)).unwrap()
            }
            Attack::OtherIdentity => {
                real(self.services.iter().find(|s| s.0 != name).unwrap().1).await
            }
            _ => real(asked.1).await,
        }
    }

    async fn intercept(
        self: Arc<Self>,
        stream: TcpStream,
        name: &str,
        version: &'static rustls::SupportedProtocolVersion,
    ) {
        let mut authority = CertificateParams::new(Vec::new());
        authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let authority = Certificate::from_params(authority).unwrap();
        let leaf = Certificate::from_params(CertificateParams::new(vec![name.to_owned()])).unwrap();
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf.serialize_private_key_der()));
        let der = CertificateDer::from(leaf.serialize_der_with_signer(&authority).unwrap());
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(default_provider()))
            .with_protocol_versions(&[version])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![der], key)
            .unwrap();
        if let Ok(mut tls) = TlsAcceptor::from(Arc::new(config)).accept(stream).await {
            let mut first = [0u8; 1];
            if tls.read(&mut first).await.unwrap_or(0) > 0 {
                self.read.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    async fn serve(self: Arc<Self>, mut stream: TcpStream) {
        let request = head(&mut stream).await;
        let mut words = request.split_whitespace();
        let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
        assert!(request.contains(ACCESS_KEY), "the gateway is shown its key");
        if method == "GET" {
            let name = target.rsplit('/').next().unwrap();
            let body = self.identity(name).await;
            let answer = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(answer.as_bytes()).await;
            return;
        }
        assert_eq!(method, "CONNECT");
        let name = target.split(':').next().unwrap();
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
        let attack = *self.attack.lock().unwrap();
        let asked = self.services.iter().find(|s| s.0 == name).unwrap();
        let other = self.services.iter().find(|s| s.0 != name).unwrap();
        let to = match attack {
            Attack::Intercept => {
                return Arc::clone(&self).intercept(stream, name, &rustls::version::TLS13).await
            }
            Attack::Downgrade => {
                return Arc::clone(&self).intercept(stream, name, &rustls::version::TLS12).await
            }
            Attack::Plain => asked.1,
            Attack::OtherService => other.2,
            _ => asked.2,
        };
        let upstream = TcpStream::connect(to).await.unwrap();
        let ((cr, cw), (ur, uw)) = (stream.into_split(), upstream.into_split());
        let tunnel = {
            let (mut up, mut down) = (self.up.lock().unwrap(), self.down.lock().unwrap());
            up.push(Vec::new());
            down.push(Vec::new());
            up.len() - 1
        };
        let (sent, received) = match attack {
            Attack::ChangeSent(at) => (Some(at), None),
            Attack::ChangeReceived(at) => (None, Some(at)),
            _ => (None, None),
        };
        let (me, also) = (Arc::clone(&self), Arc::clone(&self));
        tokio::join!(
            pump(cr, uw, sent, move |b| {
                me.up.lock().unwrap()[tunnel].extend_from_slice(b);
            }),
            pump(ur, cw, received, move |b| {
                also.down.lock().unwrap()[tunnel].extend_from_slice(b);
            }),
        );
    }

    fn seen(&self) -> Vec<u8> {
        let (up, down) = (self.up.lock().unwrap(), self.down.lock().unwrap());
        up.iter().chain(down.iter()).flatten().copied().collect()
    }
}

// ── the services ─────────────────────────────────────────────────────

struct Stack {
    dir: PathBuf,
    chain: FakeChain,
    evil: Arc<Evil>,
    gateway: Gateway,
    provider_plain: SocketAddr,
    provider_private: SocketAddr,
    /// Requests that reached each service, through either port.
    provider_requests: Arc<AtomicUsize>,
    verifier_requests: Arc<AtomicUsize>,
}

/// Serves `router` on two ports, as the programs do, and counts its requests.
async fn offer(
    router: Router,
    seed: [u8; 32],
    role: Role,
) -> (SocketAddr, SocketAddr, Arc<AtomicUsize>) {
    let requests = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&requests);
    let router = router.layer(axum::middleware::from_fn(move |r: Request, next: Next| {
        counter.fetch_add(1, Ordering::SeqCst);
        next.run(r)
    }));
    let private = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let private_address = private.local_addr().unwrap();
    let key = LocalKey::from_seed(&seed);
    let channel = PrivateChannel::new(key, role, network()).unwrap();
    let channel = Arc::new(channel);
    let plain = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let plain_address = plain.local_addr().unwrap();
    let public = router.clone().merge(channel.identity_router());
    tokio::spawn(async move { axum::serve(plain, public).await.unwrap() });
    tokio::spawn(channel.serve(private, router));
    (plain_address, private_address, requests)
}

async fn start(attack: Attack) -> Stack {
    let run = hex::encode(mbongo_compute::mvp::client::random_bytes::<8>());
    let dir = std::env::temp_dir().join(format!("mbongo-private-transport-{run}"));
    std::fs::create_dir_all(dir.join("artifacts")).unwrap();
    std::fs::create_dir_all(dir.join("work")).unwrap();
    let chain = FakeChain::new();
    let store = Arc::new(ProviderStore::new(dir.join("artifacts")));
    let runtime = SubprocessRuntime::new(
        RunnerConfig {
            identity: RuntimeIdentity {
                family: "test-fixture".to_owned(),
                revision: "1".to_owned(),
                binary_sha256: None,
                accelerator_class: "cpu".to_owned(),
            },
            command: vec![
                node(),
                format!("{ROOT}/scripts/fixtures/mbongo-runner-fixture.mjs"),
            ],
            pass_env: vec!["SystemRoot".to_owned()],
            work_dir: dir.join("work"),
            model_socket: None,
        },
        Arc::clone(&store) as Arc<dyn JobSource>,
    );
    let durable =
        DurableStore::open(&dir.join("state"), &[7u8; 32], RetentionPolicy::default()).unwrap();
    let service = ProviderService::open(
        chain.clone(),
        Arc::new(SystemClock),
        [1; 32],
        LocalKey::from_seed(&PROVIDER),
        network(),
        ProviderParts {
            store,
            runtimes: vec![Arc::new(runtime) as Arc<dyn RuntimeAdapter>],
            metering: Arc::new(MeteringLog::default()) as Arc<dyn MeteringSink>,
        },
        Arc::new(durable),
        ProviderConfig {
            consumers: Consumers::accounts(&[address(CONSUMER)]),
            ..ProviderConfig::default()
        },
    )
    .await
    .unwrap();
    let (provider_plain, provider_private, provider_requests) =
        offer(service.router(), PROVIDER, Role::Provider).await;
    let (c, s) = (chain.clone(), service);
    tokio::spawn(async move {
        loop {
            c.produce_block();
            let _ = s.tick().await;
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    });
    let verifier = VerifierService::new(
        Verifier::new(LocalKey::from_seed(&VERIFIER), network(), Vec::new()),
        chain.clone(),
        Consumers::accounts(&[address(CONSUMER)]),
    );
    let (verifier_plain, verifier_private, verifier_requests) =
        offer(verifier.router(), VERIFIER, Role::Verifier).await;

    let own = PrivateChannel::new(LocalKey::from_seed(&ATTACKER), Role::Provider, network());
    let evil = Arc::new(Evil {
        attack: Mutex::new(attack),
        services: vec![
            (
                server_name(Role::Provider, address(PROVIDER)),
                provider_plain,
                provider_private,
            ),
            (
                server_name(Role::Verifier, address(VERIFIER)),
                verifier_plain,
                verifier_private,
            ),
        ],
        up: Mutex::default(),
        down: Mutex::default(),
        own: Arc::new(own.unwrap()),
        provider: LocalKey::from_seed(&PROVIDER),
        read: AtomicUsize::new(0),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let front = Arc::clone(&evil);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(Arc::clone(&front).serve(stream));
        }
    });
    std::fs::write(dir.join("gateway.key"), ACCESS_KEY).unwrap();
    let gateway = Gateway::new(&url, &dir.join("gateway.key")).unwrap();
    Stack {
        dir,
        chain,
        evil,
        gateway,
        provider_plain,
        provider_private,
        provider_requests,
        verifier_requests,
    }
}

impl Stack {
    async fn client(&self) -> Result<ProviderClient, PrivateError> {
        self.client_for(Duration::from_secs(60)).await
    }

    async fn client_for(&self, longest: Duration) -> Result<ProviderClient, PrivateError> {
        let way = self
            .gateway
            .reach(Role::Provider, address(PROVIDER), network(), longest)
            .await?;
        Ok(ProviderClient::through(way, LocalKey::from_seed(&CONSUMER)))
    }

    async fn job(&self, client: &ProviderClient) -> Result<JobReport, JobClientError> {
        let key = LocalKey::from_seed(&CONSUMER);
        run_job(
            client,
            &self.chain,
            &key,
            &network(),
            &job_spec(),
            INPUT,
            WAIT,
        )
        .await
    }

    fn served(&self) -> usize {
        self.provider_requests.load(Ordering::SeqCst)
            + self.verifier_requests.load(Ordering::SeqCst)
    }

    async fn tasks_on_chain(&self) -> usize {
        let latest = self.chain.latest_height().await.unwrap();
        scan_tasks(&self.chain, 0, latest).await.unwrap().len()
    }

    async fn evidence(&self, report: &JobReport) -> Evidence {
        let latest = self.chain.latest_height().await.unwrap();
        let task = scan_tasks(&self.chain, 0, latest).await.unwrap().pop().unwrap();
        serde_json::from_value(json!({
            "task_id": report.task_id,
            "task_height": task.height,
            "receipt_height": report.receipt_height,
            "job_spec": hex::encode(job_spec()),
            "input": hex::encode(INPUT),
            "output": report.output,
        }))
        .unwrap()
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What a reader would look for: the question, the answer, the job, and the
/// names that tie them to the chain. As text, as hex, and as base64 would show
/// it.
fn marks(report: &JobReport) -> Vec<(&'static str, Vec<u8>)> {
    let base64 = |bytes: &[u8]| {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        bytes
            .chunks_exact(3)
            .flat_map(|c| {
                let n = u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]);
                [18, 12, 6, 0].map(|s| A[(n >> s & 63) as usize])
            })
            .collect::<Vec<u8>>()
    };
    vec![
        ("the question", INPUT.to_vec()),
        ("the question, hex", hex::encode(INPUT).into_bytes()),
        ("the question, base64", base64(INPUT)),
        ("the answer", ANSWER.as_bytes().to_vec()),
        ("the job", b"fixture".to_vec()),
        ("the job, hex", hex::encode(job_spec()).into_bytes()),
        ("the task", report.task_id.clone().into_bytes()),
        ("the route", b"/v1/tasks/".to_vec()),
        (
            "the consumer's account",
            hex::encode(address(CONSUMER).0).into_bytes(),
        ),
    ]
}

fn found(bytes: &[u8], marks: &[(&'static str, Vec<u8>)]) -> Vec<&'static str> {
    marks
        .iter()
        .filter(|(_, m)| bytes.windows(m.len()).any(|w| w == m.as_slice()))
        .map(|(name, _)| *name)
        .collect()
}

// ── it works, and the gateway learns nothing ─────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_job_and_its_verification_pass_through_a_gateway_that_reads_nothing() {
    let s = start(Attack::None).await;
    let client = s.client().await.unwrap();
    let report = s.job(&client).await.unwrap();
    assert_eq!(report.technical_level, "T1");
    assert!(report.output.contains(&hex::encode(ANSWER)));

    let way = s
        .gateway
        .reach(
            Role::Verifier,
            address(VERIFIER),
            network(),
            Duration::from_secs(60),
        )
        .await
        .unwrap();
    let key = LocalKey::from_seed(&CONSUMER);
    let evidence = s.evidence(&report).await;
    let (_, verdict) = request_report_at(&way, &key, &s.chain, network(), &evidence).await.unwrap();
    // This verifier has no engine: what matters here is that its signed report came.
    let verdict = serde_json::to_value(&verdict).unwrap();
    assert_eq!(verdict["outcome"], "INCOMPATIBLE_ENVIRONMENT");
    assert_eq!(s.verifier_requests.load(Ordering::SeqCst), 1);

    let seen = s.evil.seen();
    assert!(seen.len() > 10_000, "{} bytes were recorded", seen.len());
    let marks = marks(&report);
    assert_eq!(found(&seen, &marks), Vec::<&str>::new());

    // The control: the same search, over the plain port, finds what there is.
    let plain: Arc<Mutex<Vec<u8>>> = Arc::default();
    let url = plain_relay(s.provider_plain, Arc::default(), Arc::clone(&plain)).await;
    let open = ProviderClient::new(&url, LocalKey::from_seed(&CONSUMER), address(PROVIDER));
    let report = s.job(&open.unwrap()).await.unwrap();
    let there = found(&plain.lock().unwrap(), &self::marks(&report));
    for expected in [
        "the question, hex",
        "the answer",
        "the job",
        "the task",
        "the route",
        "the consumer's account",
    ] {
        assert!(
            there.contains(&expected),
            "the control missed {expected}: {there:?}"
        );
    }
}

// ── attacks on the bytes ─────────────────────────────────────────────

/// One small exchange, with one bit changed at a time, all along it and both
/// ways. Either it fails, or the bit carried nothing: what is read is never
/// something else than what was sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_changed_bit_is_never_read_as_something_else() {
    const STEP: usize = 23;
    let s = start(Attack::None).await;
    let set = |attack| *s.evil.attack.lock().unwrap() = attack;
    let real = s.client().await.unwrap().capabilities().await.unwrap();
    let length = |kept: &Mutex<Vec<Vec<u8>>>| kept.lock().unwrap()[0].len();
    let (sent, received) = (length(&s.evil.up), length(&s.evil.down));
    assert!(
        sent > 400 && received > 1_000,
        "{sent} and {received} bytes"
    );
    let attacks = (0..sent)
        .step_by(STEP)
        .map(Attack::ChangeSent)
        .chain((0..received).step_by(STEP).map(Attack::ChangeReceived));
    let (mut tried, mut refused) = (0, 0);
    for attack in attacks {
        set(attack);
        tried += 1;
        // A changed length makes the reader wait for what never comes.
        let client = s.client_for(Duration::from_secs(2)).await.unwrap();
        match client.capabilities().await {
            Err(_) => refused += 1,
            Ok(read) => assert_eq!(read, real, "{attack:?}"),
        }
    }
    assert!(tried > 60, "{tried} places were tried");
    // Not all: the last record only says goodbye, for instance.
    assert!(
        refused * 100 >= tried * 90,
        "{refused} of {tried} were refused"
    );

    // A whole job, changed within its first request: nothing is submitted. The
    // place is that of the request itself. The end of what was sent is not: the
    // goodbye of the closed connection is there or not yet, and as far into a
    // job comes its second request, when the first was rightly served.
    let place = first_request(&s.evil.up.lock().unwrap()[0]).end - 10;
    let (served, tunnels) = (s.served(), s.evil.up.lock().unwrap().len());
    set(Attack::ChangeSent(place));
    let job = s.job(&s.client().await.unwrap()).await;
    assert!(job.is_err(), "{job:?}");
    assert_eq!((s.served(), s.tasks_on_chain().await), (served, 0));
    // The change was made, once, and in that request.
    let changed = s.evil.up.lock().unwrap()[tunnels..].to_vec();
    assert_eq!(changed.len(), 1);
    assert!(first_request(&changed[0]).contains(&place));

    // The control: where nothing protects the bytes, a request with a bit
    // changed is served, and the same count shows it.
    let change: Arc<Mutex<Option<usize>>> = Arc::default();
    let kept: Arc<Mutex<Vec<u8>>> = Arc::default();
    let url = plain_relay(s.provider_plain, Arc::clone(&change), Arc::clone(&kept)).await;
    let open = || ProviderClient::new(&url, LocalKey::from_seed(&CONSUMER), address(PROVIDER));
    assert_eq!(open().unwrap().capabilities().await.unwrap(), real);
    let end = kept.lock().unwrap().windows(4).position(|w| w == b"\r\n\r\n");
    // The last character of its last header.
    *change.lock().unwrap() = Some(end.unwrap() - 1);
    let served = s.served();
    assert_eq!(open().unwrap().capabilities().await.unwrap(), real);
    assert_eq!(s.served(), served + 1, "a changed request that was served");

    // Without the change, the same gateway lets the same consumer through.
    set(Attack::None);
    assert_eq!(
        s.job(&s.client().await.unwrap()).await.unwrap().technical_level,
        "T1"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recorded_connection_replayed_does_nothing() {
    let s = start(Attack::None).await;
    let client = s.client().await.unwrap();
    s.job(&client).await.unwrap();
    drop(client);
    let (served, tasks) = (s.served(), s.tasks_on_chain().await);
    let recorded = s.evil.up.lock().unwrap().clone();
    // How much depends on how often the job was polled. Its first requests are there.
    let longest = recorded.iter().map(Vec::len).max().unwrap_or(0);
    assert!(longest > 2_000, "{longest} bytes to replay");
    for tunnel in recorded {
        let mut again = TcpStream::connect(s.provider_private).await.unwrap();
        let _ = again.write_all(&tunnel).await;
        let mut answer = Vec::new();
        let read = tokio::time::timeout(Duration::from_secs(15), again.read_to_end(&mut answer));
        let _ = read.await.expect("the provider closed the connection");
    }
    assert_eq!(s.served(), served, "a replayed request was served");
    assert_eq!(s.tasks_on_chain().await, tasks);
}

// ── attacks on the recipient ─────────────────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_recipient_is_refused_before_anything_is_sent() {
    for (attack, expected) in [
        (Attack::OwnIdentity, PrivateError::BadSignature),
        (Attack::OwnCertificate, PrivateError::BadSignature),
        (Attack::OldIdentity, PrivateError::Expired),
        (Attack::OtherIdentity, PrivateError::BadSignature),
    ] {
        let s = start(attack).await;
        assert_eq!(s.client().await.err(), Some(expected), "{attack:?}");
        assert!(s.evil.up.lock().unwrap().is_empty(), "{attack:?}");
        assert_eq!(s.served(), 0, "{attack:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_channel_ends_at_the_signed_certificate_or_not_at_all() {
    for attack in [
        Attack::Intercept,
        Attack::Downgrade,
        Attack::Plain,
        Attack::OtherService,
    ] {
        let s = start(attack).await;
        let client = s.client().await.unwrap();
        // At the handshake, and not by any other failure.
        let refused = s.job(&client).await;
        assert_eq!(refused, Err(JobClientError::TlsRefused), "{attack:?}");
        assert_eq!(
            s.evil.read.load(Ordering::SeqCst),
            0,
            "{attack:?}: it read a request"
        );
        assert_eq!(s.served(), 0, "{attack:?}");
        assert_eq!(s.tasks_on_chain().await, 0, "{attack:?}");
    }
}

// ── the verifier ─────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_verifier_is_refused_and_so_is_a_caller_it_does_not_know() {
    let s = start(Attack::None).await;
    let client = s.client().await.unwrap();
    let report = s.job(&client).await.unwrap();
    let evidence = s.evidence(&report).await;
    let minute = Duration::from_secs(60);

    // The gateway offers another service in place of the pinned verifier.
    for attack in [
        Attack::OwnIdentity,
        Attack::OtherIdentity,
        Attack::OwnCertificate,
    ] {
        *s.evil.attack.lock().unwrap() = attack;
        let refused = s.gateway.reach(Role::Verifier, address(VERIFIER), network(), minute).await;
        assert_eq!(
            refused.err(),
            Some(PrivateError::BadSignature),
            "{attack:?}"
        );
    }
    assert_eq!(s.verifier_requests.load(Ordering::SeqCst), 0);

    // A caller that the verifier's operator did not accept.
    *s.evil.attack.lock().unwrap() = Attack::None;
    let way = s
        .gateway
        .reach(Role::Verifier, address(VERIFIER), network(), minute)
        .await
        .unwrap();
    let stranger = LocalKey::from_seed(&ATTACKER);
    let refused = request_report_at(&way, &stranger, &s.chain, network(), &evidence).await;
    let expected = RequestError::Refused("CALLER_NOT_AUTHORIZED".to_owned());
    assert_eq!(refused.err(), Some(expected));
}

// ── the hybrid key exchange ──────────────────────────────────────────

/// A certificate authority and a leaf for `name`, as a classical server of
/// its own would have.
fn authority_and_leaf(name: &str) -> (CertificateDer<'static>, rustls::ServerConfig) {
    let mut params = CertificateParams::new(Vec::new());
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let authority = Certificate::from_params(params).unwrap();
    let leaf = Certificate::from_params(CertificateParams::new(vec![name.to_owned()])).unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf.serialize_private_key_der()));
    let der = CertificateDer::from(leaf.serialize_der_with_signer(&authority).unwrap());
    // `ring`, X25519 and the other classical groups: what the first version offered.
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![der], key)
        .unwrap();
    (
        CertificateDer::from(authority.serialize_der().unwrap()),
        config,
    )
}

/// The anchor that a service's own statement names.
fn anchor_of(channel: &PrivateChannel) -> CertificateDer<'static> {
    let signed = channel.identity(SystemClock.now());
    let d: Value = serde_json::from_str(&signed.identity).unwrap();
    CertificateDer::from(hex::decode(d["trust_anchor"].as_str().unwrap()).unwrap())
}

async fn served_channel() -> (Arc<PrivateChannel>, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let channel = PrivateChannel::new(LocalKey::from_seed(&PROVIDER), Role::Provider, network());
    let channel = Arc::new(channel.unwrap());
    let router = Router::new().route("/", axum::routing::get(|| async { "inside" }));
    tokio::spawn(Arc::clone(&channel).serve(listener, router));
    (channel, at)
}

fn connector(config: rustls::ClientConfig) -> tokio_rustls::TlsConnector {
    tokio_rustls::TlsConnector::from(Arc::new(config))
}

fn name() -> rustls::pki_types::ServerName<'static> {
    rustls::pki_types::ServerName::try_from(server_name(Role::Provider, address(PROVIDER))).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_honest_handshake_is_hybrid_at_both_ends() {
    let (channel, at) = served_channel().await;
    let tls = client_tls(anchor_of(&channel)).unwrap();
    let mut stream = connector(tls)
        .connect(name(), TcpStream::connect(at).await.unwrap())
        .await
        .unwrap();
    let group = stream.get_ref().1.negotiated_key_exchange_group().map(|g| g.name());
    assert_eq!(group, Some(GROUP), "at the client");
    stream
        .write_all(b"GET / HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    assert!(String::from_utf8_lossy(&answer).ends_with("inside"));
    // At the service: counted as hybrid, which it checks before reading.
    assert_eq!(channel.hybrid.load(Ordering::SeqCst), 1);
    assert_eq!(channel.refused.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_classical_client_is_refused_by_the_service() {
    let (channel, at) = served_channel().await;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(anchor_of(&channel)).unwrap();
    // The same certificate trusted, and only classical groups offered.
    let classical = rustls::ClientConfig::builder_with_provider(Arc::new(default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let refused = connector(classical)
        .connect(name(), TcpStream::connect(at).await.unwrap())
        .await;
    assert!(refused.is_err(), "a classical client got through");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(channel.hybrid.load(Ordering::SeqCst), 0);
    assert_eq!(channel.refused.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_classical_service_is_refused_by_the_client() {
    let (anchor, config) = authority_and_leaf(&server_name(Role::Provider, address(PROVIDER)));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let read = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&read);
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        if let Ok(mut tls) = TlsAcceptor::from(Arc::new(config)).accept(stream).await {
            let mut first = [0u8; 1];
            if tls.read(&mut first).await.unwrap_or(0) > 0 {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    // A certificate that the client trusts, and no group in common.
    let refused = connector(client_tls(anchor).unwrap())
        .connect(name(), TcpStream::connect(at).await.unwrap())
        .await;
    let Err(error) = refused else {
        panic!("the client accepted a classical service");
    };
    let error = error.to_string();
    // No group in common: the service ends the handshake.
    assert!(error.contains("HandshakeFailure"), "{error}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        read.load(Ordering::SeqCst),
        0,
        "a byte of a request was sent"
    );
}
