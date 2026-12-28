//! Authenticated forwarding between isolated networks (proposal §9, the cases
//! marked N): T1, T2, T3, T4 (withdrawal), T8, T9, T10, T12, T13 and T14. It
//! also measures how forwarding fares against several hostile sources (SEC-01).
//!
//! Each node runs in its own Linux network namespace, with its own address,
//! loopback, ports and firewall, and they meet on one bridge. The network has
//! its own genesis, not the dev one, and the certificates are made with the
//! configuration and the commands of `docs/runbooks/AUTHENTICATED_FORWARDING.md`.
//!
//! **This is one machine:** one kernel, one clock and one disk. It is not
//! evidence about several hosts, which S4 still requires.
//!
//! ```bash
//! cargo test -p mbongo-node --test forward_netns --no-run
//! sudo -E env "PATH=$PATH" cargo test -p mbongo-node --test forward_netns -- \
//!   --ignored --exact isolated_networks --nocapture
//! ```
//!
//! It needs root, `iproute2`, `nftables`, `tcpdump`, `curl` and `openssl`.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ed25519_dalek::{Signer, SigningKey};
use mbongo_core::{
    Address, Block, ComputeTask, Genesis, Hash, Transaction, TransactionPayload, TransactionType,
};
use parity_scale_codec::Encode;
use serde_json::{json, Value};

/// When A5's connections open and close (#360). It observes only.
#[path = "forward_netns/a5_trace.rs"]
mod a5_trace;

const SWITCH: &str = "mbfwd-switch";
const WAIT: Duration = Duration::from_secs(150);
const FORWARD: u16 = 9955;
/// TEST ONLY keys, public.
const AUTHORITY: [u8; 32] = [0x51; 32];
const ACCOUNT: [u8; 32] = [0x52; 32];

// ── commands ─────────────────────────────────────────────────────────

fn output(program: &str, args: &[&str]) -> Output {
    Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{program}: {e}"))
}

/// Runs a command that has to succeed, and gives what it printed.
fn run(program: &str, args: &[&str]) -> String {
    let out = output(program, args);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{program} {args:?}: {error}");
    String::from_utf8(out.stdout).unwrap()
}

fn ip(line: &str) {
    run("ip", &line.split(' ').collect::<Vec<_>>());
}

/// The arguments that run something in a namespace.
fn within<'a>(namespace: &'a str, rest: &[&'a str]) -> Vec<&'a str> {
    [&["netns", "exec", namespace], rest].concat()
}

// ── the networks ─────────────────────────────────────────────────────

/// A bridge, and one namespace per machine. Removed when dropped.
struct Networks(Vec<&'static str>);

impl Networks {
    fn new(names: &[&'static str]) -> Self {
        let all: Vec<_> = names.iter().copied().chain([SWITCH]).collect();
        for name in &all {
            // Left by an interrupted run.
            let _ = output("ip", &["netns", "del", name]);
        }
        let networks = Self(all);
        ip(&format!("netns add {SWITCH}"));
        ip(&format!("-n {SWITCH} link add bridge type bridge"));
        ip(&format!("-n {SWITCH} link set bridge up"));
        for (n, name) in names.iter().enumerate() {
            let (cable, address) = (format!("port{n}"), address(n));
            ip(&format!("netns add {name}"));
            ip(&format!(
                "-n {SWITCH} link add {cable} type veth peer name eth0 netns {name}"
            ));
            ip(&format!("-n {SWITCH} link set {cable} master bridge up"));
            ip(&format!("-n {name} addr add {address}/24 dev eth0"));
            ip(&format!("-n {name} link set lo up"));
            ip(&format!("-n {name} link set eth0 up"));
        }
        networks
    }

    /// Unplugs a machine, or plugs it in again.
    fn cable(n: usize, state: &str) {
        ip(&format!("-n {SWITCH} link set port{n} {state}"));
    }
}

impl Drop for Networks {
    fn drop(&mut self) {
        for name in &self.0 {
            let _ = output("ip", &["netns", "del", name]);
        }
    }
}

fn address(n: usize) -> String {
    format!("10.91.0.{}", n + 1)
}

// ── certificates, as the runbook makes them ──────────────────────────

/// The `openssl` configuration of the runbook, for another name and use.
fn runbook_config(name: &str, usage: &str, alternative: &str) -> String {
    let guide = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/runbooks/AUTHENTICATED_FORWARDING.md"
    );
    let guide = std::fs::read_to_string(guide).unwrap();
    let blocks: Vec<_> = guide.split("```ini\n").skip(1).collect();
    assert_eq!(blocks.len(), 1, "one configuration in the runbook");
    let config = blocks[0].split("```").next().unwrap();
    for part in ["CN = follower-a", "clientAuth", "DNS:follower-a"] {
        assert_eq!(config.matches(part).count(), 1, "{part}");
    }
    config
        .replace("DNS:follower-a", alternative)
        .replace("CN = follower-a", &format!("CN = {name}"))
        .replace("clientAuth", usage)
}

/// Makes a certificate in `dir`, and gives its SHA-256.
fn certificate(dir: &Path, name: &str, usage: &str, alternative: &str) -> String {
    let file = |kind: &str| dir.join(format!("{name}.{kind}")).display().to_string();
    std::fs::write(file("cnf"), runbook_config(name, usage, alternative)).unwrap();
    let script = format!(
        "umask 077\n\
         openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 365 \
         -config {cnf} -keyout {key} -out {pem} 2>/dev/null\n\
         openssl x509 -in {pem} -outform DER | sha256sum",
        cnf = file("cnf"),
        key = file("key"),
        pem = file("pem"),
    );
    let printed = run("bash", &["-ec", &script]);
    let sha256 = printed.split_whitespace().next().unwrap();
    assert_eq!(sha256.len(), 64, "{printed}");
    sha256.to_string()
}

fn write(dir: &Path, name: &str, text: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path.display().to_string()
}

fn endpoint(dir: &Path, name: &str) -> String {
    let file = json!({
        "schema": "mbongo-producer-endpoint-v1",
        "url": format!("https://{}:{FORWARD}", address(0)),
        "trust_anchors": "producer.pem",
        "certificate": format!("{name}.pem"),
        "key": format!("{name}.key"),
    });
    write(dir, &format!("{name}.json"), &file.to_string())
}

/// The producer's list, replaced in one step as the runbook says.
fn list(dir: &Path, followers: &[(&str, &String)]) -> String {
    let entry =
        |(name, print): &(&str, &String)| json!({ "name": name, "certificate_sha256": print });
    let file = json!({
        "schema": "mbongo-forward-listener-v1",
        "listen": format!("{}:{FORWARD}", address(0)),
        "certificate": "producer.pem",
        "key": "producer.key",
        "client_anchors": "followers.pem",
        "followers": followers.iter().map(entry).collect::<Vec<_>>(),
    });
    let new = write(dir, "listener.json.new", &file.to_string());
    let path = dir.join("listener.json").display().to_string();
    run("mv", &[&new, &path]);
    path
}

// ── the nodes ────────────────────────────────────────────────────────

/// A machine with one node. Every machine uses the same ports.
struct Machine {
    namespace: &'static str,
    address: String,
    dir: PathBuf,
    node: Option<Child>,
}

impl Machine {
    fn new(dir: &Path, namespace: &'static str, n: usize) -> Self {
        Self {
            namespace,
            address: address(n),
            dir: dir.to_path_buf(),
            node: None,
        }
    }

    fn log(&self) -> PathBuf {
        self.dir.join(format!("{}.log", self.namespace))
    }

    fn start(&mut self, args: &[&str]) {
        assert!(self.node.is_none());
        let log = std::fs::File::options().create(true).append(true).open(self.log()).unwrap();
        let genesis = self.dir.join("genesis.json").display().to_string();
        let data = self.dir.join(self.namespace).display().to_string();
        // A1 compares with the node of another commit, built apart.
        let bin = std::env::var("MBONGO_NODE_BIN")
            .unwrap_or_else(|_| env!("CARGO_BIN_EXE_mbongo-node").to_string());
        let mut all = vec![bin.as_str(), "--genesis", &genesis];
        all.extend([
            "--no-mdns",
            "--p2p-host",
            &self.address,
            "--data-dir",
            &data,
        ]);
        all.extend(args);
        let child = Command::new("ip")
            .args(within(self.namespace, &all))
            .env("RUST_LOG", "debug")
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        self.node = Some(child);
        let deadline = Instant::now() + WAIT;
        while self.call("ping", None).is_err() {
            let exited = self.node.as_mut().unwrap().try_wait().unwrap();
            assert!(exited.is_none(), "{} exited: {exited:?}", self.namespace);
            assert!(
                Instant::now() < deadline,
                "{} never came up",
                self.namespace
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn stop(&mut self) {
        let mut node = self.node.take().unwrap();
        node.kill().unwrap();
        node.wait().unwrap();
    }

    /// An HTTP request sent from this machine: curl's exit code, and the body.
    fn http(&self, url: &str, body: Option<&str>) -> (Option<i32>, String) {
        let mut args = vec!["curl", "-s", "-m", "20"];
        if body.is_some() {
            let json = "content-type: application/json";
            args.extend(["-X", "POST", "-H", json, "--data-binary", "@-"]);
        }
        args.push(url);
        let mut curl = Command::new("ip")
            .args(within(self.namespace, &args))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = curl.stdin.take().unwrap();
        // curl may be gone already, when nothing listens.
        let _ = input.write_all(body.unwrap_or_default().as_bytes());
        drop(input);
        let out = curl.wait_with_output().unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    }

    /// The node's own RPC, on its loopback.
    fn call(&self, method: &str, params: Option<Value>) -> Result<Value, Value> {
        let mut body = json!({ "jsonrpc": "2.0", "method": method, "id": 1 });
        if let Some(params) = params {
            body["params"] = params;
        }
        let (_, text) = self.http("http://127.0.0.1:9944/rpc", Some(&body.to_string()));
        let mut answer: Value = serde_json::from_str(&text).map_err(|_| Value::Null)?;
        match answer.get_mut("error") {
            Some(error) => Err(error.take()),
            None => Ok(answer["result"].take()),
        }
    }

    fn submit(&self, tx: &Transaction) -> Result<Value, Value> {
        self.call("submit_transaction", Some(json!(tx)))
    }

    /// The class of a submission that has to fail.
    fn refused(&self, tx: &Transaction) -> String {
        let error = self.submit(tx).expect_err("it was accepted");
        error["data"]["kind"].as_str().unwrap_or_else(|| panic!("{error}")).to_string()
    }

    fn admitted(&self, tx: &Transaction) {
        let hash = self.submit(tx).unwrap_or_else(|e| panic!("{}: {e}", self.namespace));
        assert_eq!(hash, json!(hash_of(tx).to_string()));
    }

    fn height(&self) -> u64 {
        self.call("get_block_height", None).unwrap().as_u64().unwrap()
    }

    fn block(&self, height: u64) -> Block {
        let params = Some(json!({ "height": height }));
        serde_json::from_value(self.call("get_block_by_height", params).unwrap()).unwrap()
    }

    /// CPU time of the node since it started, in clock ticks.
    fn cpu_ticks(&self) -> u64 {
        // `ip netns exec` becomes the node, so the child is the node.
        let pid = self.node.as_ref().unwrap().id();
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let fields: Vec<_> = stat.rsplit(')').next().unwrap().split_whitespace().collect();
        fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        if let Some(node) = &mut self.node {
            let _ = node.kill();
            let _ = node.wait();
        }
        if std::thread::panicking() {
            let log = std::fs::read_to_string(self.log()).unwrap_or_default();
            let lines: Vec<_> = log.lines().filter(|l| !l.contains(" DEBUG ")).collect();
            let last = lines.len().saturating_sub(40);
            eprintln!("── {} ──\n{}", self.namespace, lines[last..].join("\n"));
        }
    }
}

// ── transactions ─────────────────────────────────────────────────────

fn hash_of(tx: &Transaction) -> Hash {
    Hash(*blake3::hash(&tx.encode()).as_bytes())
}

struct Account {
    key: SigningKey,
    genesis: Genesis,
    nonce: u64,
}

impl Account {
    fn address(&self) -> Address {
        Address(self.key.verifying_key().to_bytes())
    }

    /// The transaction with the next nonce. It is taken once admitted.
    fn sign(
        &self,
        tx_type: TransactionType,
        amount: u128,
        payload: TransactionPayload,
    ) -> Transaction {
        let receiver = if amount == 0 { [0; 32] } else { [0x5D; 32] };
        let mut tx = Transaction {
            tx_type,
            sender: self.address(),
            receiver: Address(receiver),
            amount,
            nonce: self.nonce,
            payload,
            signature: [0; 64],
        };
        tx.signature = self.key.sign(&tx.signing_payload(&self.genesis.chain_id)).to_bytes();
        tx
    }

    fn transfer(&self) -> Transaction {
        self.sign(TransactionType::Transfer, 3, TransactionPayload::None)
    }

    /// A task of the largest size, so that the request that carries it is
    /// larger than a TLS handshake.
    fn task(&self) -> Transaction {
        let task = ComputeTask {
            version: mbongo_core::COMPUTE_TASK_VERSION,
            submitter: self.address(),
            executor: Address([0x5C; 32]),
            salt: [0x5B; 32],
            input_commitment: [0x5A; 32],
            execution_spec: vec![255; mbongo_core::MAX_EXECUTION_SPEC_BYTES],
        };
        let payload = TransactionPayload::ComputeTask(Box::new(task));
        self.sign(TransactionType::ComputeTask, 0, payload)
    }
}

/// Waits until every node holds one chain above `floor`, with exactly the
/// `expected` transactions, each once and in order. The tip names the state.
fn agreed(nodes: &[&Machine], floor: u64, expected: &[Hash]) -> u64 {
    let deadline = Instant::now() + WAIT;
    loop {
        let heights: Vec<_> = nodes.iter().map(|n| n.height()).collect();
        let common = *heights.iter().min().unwrap();
        if common > floor {
            let tips: Vec<_> = nodes.iter().map(|n| n.block(common)).collect();
            assert!(
                tips.windows(2).all(|t| t[0] == t[1]),
                "two chains: {tips:?}"
            );
            let included: Vec<Hash> = (0..=common)
                .flat_map(|h| nodes[0].block(h).body.transactions)
                .map(|tx| hash_of(&tx))
                .collect();
            if included == expected {
                let root = tips[0].header.state_root;
                println!(
                    "  {} nodes agree at height {common}, {} transactions, state {root}",
                    nodes.len(),
                    expected.len()
                );
                return common;
            }
            assert!(included.len() < expected.len(), "unexpected: {included:?}");
        }
        assert!(
            Instant::now() < deadline,
            "no agreement above {floor}: {heights:?}"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
}

// ── the run ──────────────────────────────────────────────────────────

#[test]
#[ignore = "needs root and Linux network namespaces; a CI job of its own runs it"]
#[allow(clippy::too_many_lines)]
fn isolated_networks() {
    let names = ["mbfwd-producer", "mbfwd-a", "mbfwd-b", "mbfwd-stranger"];
    let dir = std::env::temp_dir().join(format!("mbongo-forward-netns-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let _networks = Networks::new(&names);

    // ── The network, and what its operators prepare ─────────────────────
    let key = SigningKey::from_bytes(&ACCOUNT);
    let authority = SigningKey::from_bytes(&AUTHORITY).verifying_key().to_bytes();
    let genesis = format!(
        "{{\"allocations\":[{{\"address\":\"{}\",\"amount\":\"1000000\"}}],\
         \"authorities\":[\"{}\"],\"name\":\"forward-netns\",\
         \"schema\":\"mbongo-genesis:v1\",\"timestamp\":0}}",
        hex::encode(key.verifying_key().to_bytes()),
        hex::encode(authority)
    );
    write(&dir, "genesis.json", &genesis);
    let mut account = Account {
        key,
        genesis: Genesis::from_file_bytes(genesis.as_bytes()).unwrap(),
        nonce: 0,
    };
    let seed = write(&dir, "authority.seed", &hex::encode(AUTHORITY));
    run("chmod", &["600", &seed]);
    let ip_name = format!("IP:{}", address(0));
    certificate(&dir, "producer", "serverAuth", &ip_name);
    let a_print = certificate(&dir, "follower-a", "clientAuth", "DNS:follower-a");
    let b_print = certificate(&dir, "follower-b", "clientAuth", "DNS:follower-b");
    certificate(&dir, "stranger", "clientAuth", "DNS:follower-a");
    let pem = |name: &str| std::fs::read_to_string(dir.join(format!("{name}.pem"))).unwrap();
    write(
        &dir,
        "followers.pem",
        &(pem("follower-a") + &pem("follower-b")),
    );
    let listener = list(&dir, &[("follower-a", &a_print)]);

    // Everything that crosses the bridge, from here to the end.
    let capture = dir.join("traffic.pcap");
    let mut tcpdump = Command::new("ip")
        .args(within(
            SWITCH,
            &[
                "tcpdump", "-i", "bridge", "-s", "0", "-U", "-Z", "root", "-w",
            ],
        ))
        .arg(&capture)
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + WAIT;
    while !capture.exists() {
        assert!(Instant::now() < deadline, "tcpdump never started");
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(1));

    let [mut producer, mut a, mut b, stranger] =
        [0, 1, 2, 3].map(|n| Machine::new(&dir, names[n], n));
    // The control of the capture: something readable does show in it.
    let marker = format!("echo readable-marker > /dev/udp/{}/9", address(2));
    run("ip", &within(a.namespace, &["bash", "-c", &marker]));

    // ── The producer's ordinary RPC does not leave its host ─────────────
    let producer_args = [
        "--producer",
        "--producer-key-file",
        &seed,
        "--block-time",
        "1",
    ];
    let listening = ["--forward-listener", listener.as_str()];
    let refused = {
        let genesis = dir.join("genesis.json").display().to_string();
        let data = dir.join("never").display().to_string();
        let node = env!("CARGO_BIN_EXE_mbongo-node");
        let open = [
            "--rpc-host",
            "0.0.0.0",
            "--genesis",
            &genesis,
            "--data-dir",
            &data,
        ];
        let all = [&[node][..], &open, &producer_args].concat();
        output("ip", &within(names[0], &all))
    };
    assert!(!refused.status.success(), "a producer exposed its RPC");
    let why = String::from_utf8_lossy(&refused.stderr);
    assert!(why.contains("--rpc-host"), "{why}");
    assert!(!dir.join("never").exists(), "it opened its data first");

    let alone = ["--producer-start-alone", "0"];
    producer.start(&[&producer_args[..], &listening, &alone].concat());
    let boot = format!("/ip4/{}/tcp/30333", address(0));
    let (a_file, b_file) = (endpoint(&dir, "follower-a"), endpoint(&dir, "follower-b"));
    let a_args = ["--bootnodes", &boot, "--producer-endpoint", &a_file];
    let b_args = ["--bootnodes", &boot, "--producer-endpoint", &b_file];
    a.start(&a_args);
    b.start(&b_args);

    // ── T1: what the producer offers to other machines ──────────────────
    let sockets = run("ip", &within(producer.namespace, &["ss", "-Hltn"]));
    let offered: BTreeSet<&str> = sockets
        .lines()
        .map(|line| line.split_whitespace().nth(3).unwrap())
        .filter(|local| !local.starts_with("127.") && !local.starts_with("[::1]"))
        .collect();
    let (p2p, forward) = (
        format!("{}:30333", address(0)),
        format!("{}:{FORWARD}", address(0)),
    );
    assert_eq!(offered, BTreeSet::from([p2p.as_str(), forward.as_str()]));
    for port in [9944, 8080] {
        let (code, _) = a.http(&format!("http://{}:{port}/", address(0)), None);
        assert_eq!(code, Some(7), "port {port} of the producer is reachable");
    }
    println!("T1: the producer offers {offered:?} to other machines");

    // ── T3: a trusted certificate that is not listed ────────────────────
    let mut included = Vec::new();
    assert_eq!(b.refused(&account.transfer()), "not_authorized");

    // ── T2, T9: through the follower that is ────────────────────────────
    for _ in 0..3 {
        let tx = account.transfer();
        a.admitted(&tx);
        included.push(hash_of(&tx));
        account.nonce += 1;
    }
    agreed(&[&producer, &a, &b], 0, &included);
    println!("T2, T3, T9: passed");

    // ── T4: withdrawn and listed again, with the producer running ───────
    list(&dir, &[("follower-b", &b_print)]);
    // The listener reads its list every 250 ms.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(a.refused(&account.transfer()), "not_authorized");
    let tx = account.transfer();
    b.admitted(&tx);
    included.push(hash_of(&tx));
    account.nonce += 1;
    let both = [("follower-a", &a_print), ("follower-b", &b_print)];
    list(&dir, &both);
    std::thread::sleep(Duration::from_secs(1));
    println!("T4: withdrawal took effect with no restart");

    // ── A stranger, and a follower whose cable is out ───────────────────
    let https = format!("https://{}:{FORWARD}/rpc", address(0));
    let plain = format!("http://{}:{FORWARD}/rpc", address(0));
    let body = json!({"jsonrpc": "2.0", "method": "submit_transaction",
                      "params": account.transfer(), "id": 1});
    // `marker` is in this body under another name, so it is not sent in clear.
    for url in [&https, &plain] {
        let (_, answer) = stranger.http(url, Some("{}"));
        assert_eq!(answer, "", "{url}");
    }
    let stranger_files = ["cert", "key"].map(|kind| {
        let extension = if kind == "cert" { "pem" } else { "key" };
        (
            format!("--{kind}"),
            dir.join(format!("stranger.{extension}")).display().to_string(),
        )
    });
    let mut curl = vec!["curl", "-s", "-k", "-m", "10", "-d"];
    let body = body.to_string();
    curl.push(&body);
    for (flag, file) in &stranger_files {
        curl.extend([flag.as_str(), file.as_str()]);
    }
    curl.push(&https);
    let answer = output("ip", &within(stranger.namespace, &curl));
    assert!(answer.stdout.is_empty(), "a stranger was answered");

    Networks::cable(1, "down");
    assert_eq!(a.refused(&account.transfer()), "not_delivered");
    Networks::cable(1, "up");
    let floor = producer.height();
    agreed(&[&producer, &a, &b], floor, &included);
    let tx = account.transfer();
    a.admitted(&tx);
    included.push(hash_of(&tx));
    account.nonce += 1;
    println!("a stranger gets no answer, and an unplugged follower recovers");

    // ── T8: the answer is lost after the producer admits ────────────────
    // From the moment the follower has sent more than a handshake, nothing the
    // producer answers on that connection leaves its machine.
    run(
        "ip",
        &within(
            producer.namespace,
            &["sysctl", "-qw", "net.netfilter.nf_conntrack_acct=1"],
        ),
    );
    let rules = format!(
        "table inet lose {{\n\
           chain out {{\n\
             type filter hook output priority 0;\n\
             tcp sport {FORWARD} ct original bytes > 3500 counter drop\n\
           }}\n\
         }}\n"
    );
    run("ip", &within(producer.namespace, &["nft", &rules]));
    let task = account.task();
    assert_eq!(a.refused(&task), "outcome_unknown");
    let dropped = run(
        "ip",
        &within(
            producer.namespace,
            &["nft", "list", "table", "inet", "lose"],
        ),
    );
    assert!(
        dropped.contains("counter packets") && !dropped.contains("counter packets 0 "),
        "no answer was dropped: {dropped}"
    );
    run(
        "ip",
        &within(
            producer.namespace,
            &["nft", "delete", "table", "inet", "lose"],
        ),
    );
    included.push(hash_of(&task));
    account.nonce += 1;
    agreed(&[&producer, &a, &b], producer.height(), &included);
    // It is in a block, and sending it again says so and adds nothing (F4b).
    assert_eq!(a.refused(&task), "already_included");
    assert_eq!(b.refused(&task), "already_included");
    println!("T8: a lost answer is an unknown outcome, and one inclusion");

    // ── T12: a flood from a machine that may not forward ────────────────
    let seconds = 20;
    let (before, blocks, started) = (producer.cpu_ticks(), producer.height(), Instant::now());
    let this = std::env::current_exe().unwrap().display().to_string();
    let flood = Command::new("ip")
        .args(within(
            stranger.namespace,
            &[&this, "--ignored", "--exact", "flooder", "--nocapture"],
        ))
        .env("MBONGO_FLOOD", format!("{}:{FORWARD}", address(0)))
        .env("MBONGO_FLOOD_SECONDS", seconds.to_string())
        .env("MBONGO_FLOOD_FILES", &dir)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let mut during = 0;
    while started.elapsed() < Duration::from_secs(seconds - 2) {
        let tx = account.transfer();
        a.admitted(&tx);
        included.push(hash_of(&tx));
        account.nonce += 1;
        during += 1;
        std::thread::sleep(Duration::from_millis(500));
    }
    let produced = producer.height() - blocks;
    let cpu = (producer.cpu_ticks() - before) as f64 / 100.0 / started.elapsed().as_secs_f64();
    let flood = flood.wait_with_output().unwrap();
    let report = String::from_utf8_lossy(&flood.stdout).into_owned();
    assert!(flood.status.success(), "{report}");
    let counts = report.lines().find(|l| l.contains("connections")).unwrap();
    println!(
        "T12: {during} of {during} forwarded and {produced} blocks in {seconds} s, producer at \
         {cpu:.2} cores, under {}",
        counts.trim()
    );
    assert!(during >= 10, "only {during} transactions were tried");
    assert!(produced >= seconds / 2, "only {produced} blocks");
    agreed(&[&producer, &a, &b], producer.height(), &included);

    // ── SEC-01: hostile sources that hold all the connections they can ───
    // Measured, and not required of forwarding: three sources are known to fill
    // the listener. Required: blocks go on, a refusal is never misreported, and
    // forwarding comes back.
    for n in 11..17 {
        ip(&format!(
            "-n {} addr add 10.91.0.{n}/24 dev eth0",
            stranger.namespace
        ));
    }
    for sources in [1, 2, 3, 6] {
        let from: Vec<_> = (11..11 + sources).map(|n| format!("10.91.0.{n}")).collect();
        let (before, blocks, started) = (producer.cpu_ticks(), producer.height(), Instant::now());
        let mut holders = Command::new("ip")
            .args(within(
                stranger.namespace,
                &[&this, "--ignored", "--exact", "flooder"],
            ))
            .env("MBONGO_FLOOD", format!("{}:{FORWARD}", address(0)))
            .env("MBONGO_FLOOD_SECONDS", "12")
            .env("MBONGO_FLOOD_FILES", &dir)
            .env("MBONGO_FLOOD_FROM", from.join(","))
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_secs(2));
        let (mut forwarded, mut refused) = (0, 0);
        while started.elapsed() < Duration::from_secs(11) {
            let tx = account.transfer();
            match a.submit(&tx) {
                Ok(_) => {
                    forwarded += 1;
                    included.push(hash_of(&tx));
                    account.nonce += 1;
                }
                Err(e) => {
                    assert_eq!(e["data"]["kind"], json!("not_delivered"), "{e}");
                    refused += 1;
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let produced = producer.height() - blocks;
        let cpu = (producer.cpu_ticks() - before) as f64 / 100.0 / started.elapsed().as_secs_f64();
        assert!(holders.wait().unwrap().success());
        let ended = Instant::now();
        loop {
            let tx = account.transfer();
            if a.submit(&tx).is_ok() {
                included.push(hash_of(&tx));
                account.nonce += 1;
                break;
            }
            assert!(
                ended.elapsed() < Duration::from_secs(20),
                "forwarding never came back"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        println!(
            "SEC-01: {sources} hostile sources: {forwarded} forwarded, {refused} refused as \
             not_delivered, {produced} blocks, producer at {cpu:.2} cores, forwarding back {:.1} s \
             after",
            ended.elapsed().as_secs_f64()
        );
        assert!(produced >= 5, "only {produced} blocks");
    }
    agreed(&[&producer, &a, &b], producer.height(), &included);

    // ── T10: restarts ───────────────────────────────────────────────────
    producer.stop();
    assert_eq!(a.refused(&account.transfer()), "not_delivered");
    // Without --producer-start-alone, whose height would be wrong by now.
    producer.start(&[&producer_args[..], &listening].concat());
    a.stop();
    a.start(&a_args);
    for follower in [&a, &b] {
        let tx = account.transfer();
        follower.admitted(&tx);
        included.push(hash_of(&tx));
        account.nonce += 1;
    }
    let floor = producer.height() + 1;
    agreed(&[&producer, &a, &b], floor, &included);
    println!("T10: forwarding works after a restart of each side");

    // ── T14: nothing readable on the wire. T13: nothing secret in a log ─
    run("kill", &["-INT", &tcpdump.id().to_string()]);
    tcpdump.wait().unwrap();
    let file = capture.display().to_string();
    let port = FORWARD.to_string();
    let packets = run("tcpdump", &["-nn", "-r", &file, "tcp", "port", &port]).lines().count();
    let traffic = std::fs::read(&capture).unwrap();
    let shows = |text: &[u8]| traffic.windows(text.len()).any(|w| w == text);
    assert!(shows(b"readable-marker"), "the capture shows nothing");
    assert!(packets > 100, "only {packets} packets on the forward port");
    for text in [
        "submit_transaction",
        "jsonrpc",
        "get_chain_info",
        "signature",
    ] {
        assert!(!shows(text.as_bytes()), "{text} crossed in clear");
    }
    println!("T14: {packets} packets on the forward port, none readable");

    let secrets: Vec<String> = ["producer", "follower-a", "follower-b"]
        .iter()
        .flat_map(|name| {
            let text = std::fs::read_to_string(dir.join(format!("{name}.key"))).unwrap();
            let lines = text.lines().filter(|l| !l.starts_with("-----"));
            lines.map(str::to_string).collect::<Vec<_>>()
        })
        .chain([hex::encode(AUTHORITY)])
        .collect();
    assert!(secrets.len() >= 4);
    for machine in [&producer, &a, &b] {
        let log = std::fs::read_to_string(machine.log()).unwrap();
        assert!(log.len() > 1_000, "the log was not written");
        for secret in &secrets {
            assert!(!log.contains(secret), "{} shows a key", machine.namespace);
        }
    }
    println!("T13: no key in {} logs", 3);
    drop((producer, a, b, stranger));
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the stranger runs during T12, for `isolated_networks` alone: half of
/// its connections say nothing, and half do a whole handshake with a
/// certificate that the producer does not trust.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "run by isolated_networks"]
async fn flooder() {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};

    let Ok(target) = std::env::var("MBONGO_FLOOD") else {
        return;
    };
    let seconds = std::env::var("MBONGO_FLOOD_SECONDS").unwrap().parse().unwrap();
    let files = PathBuf::from(std::env::var("MBONGO_FLOOD_FILES").unwrap());
    let mut roots = rustls::RootCertStore::empty();
    let pem = |name: &str| CertificateDer::from_pem_file(files.join(name)).unwrap();
    roots.add(pem("producer.pem")).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_client_auth_cert(
            vec![pem("stranger.pem")],
            PrivateKeyDer::from_pem_file(files.join("stranger.key")).unwrap(),
        )
        .unwrap();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(tls));
    let host = target.split(':').next().unwrap().to_string();
    if let Ok(from) = std::env::var("MBONGO_FLOOD_FROM") {
        return hold(&target, &from, seconds, &files).await;
    }
    let (opened, shaken) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let end = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut tasks = Vec::new();
    for n in 0..128 {
        let (target, host, connector) = (target.clone(), host.clone(), connector.clone());
        let (opened, shaken) = (Arc::clone(&opened), Arc::clone(&shaken));
        tasks.push(tokio::spawn(async move {
            while tokio::time::Instant::now() < end {
                let Ok(stream) = tokio::net::TcpStream::connect(&target).await else {
                    continue;
                };
                opened.fetch_add(1, Ordering::Relaxed);
                if n % 2 == 0 {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
                let name = ServerName::try_from(host.clone()).unwrap();
                if connector.connect(name, stream).await.is_ok() {
                    shaken.fetch_add(1, Ordering::Relaxed);
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    println!(
        "{} connections, {} of them with a handshake",
        opened.load(Ordering::Relaxed),
        shaken.load(Ordering::Relaxed)
    );
}

/// Holds connections from `from`, a list of source addresses, until the end,
/// opening each again when the target closes it. `MBONGO_FLOOD_MODE` says how:
/// `hold` sends nothing, `slow` begins a handshake and sends one byte a second,
/// `auth` completes a handshake as `follower-h`, which is listed, and then sends
/// nothing. It prints what it saw, for the acceptance test.
async fn hold(target: &str, from: &str, seconds: u64, files: &Path) {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mode = std::env::var("MBONGO_FLOOD_MODE").unwrap_or_else(|_| "hold".to_string());
    let end = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let (opened, longest, open, most) = (
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
    );
    let (errors, shaken, most_shaken) = (
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
    );
    let connector = (mode == "auth").then(|| {
        let pem = |name: &str| CertificateDer::from_pem_file(files.join(name)).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(pem("producer.pem")).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_root_certificates(roots)
            .with_client_auth_cert(
                vec![pem("follower-h.pem")],
                PrivateKeyDer::from_pem_file(files.join("follower-h.key")).unwrap(),
            )
            .unwrap();
        tokio_rustls::TlsConnector::from(Arc::new(tls))
    });
    let host = target.split(':').next().unwrap().to_string();
    let mut tasks = Vec::new();
    for source in from.split(',') {
        for _ in 0..64 {
            let target: std::net::SocketAddr = target.parse().unwrap();
            let source: std::net::SocketAddr = format!("{source}:0").parse().unwrap();
            let (mode, connector, host) = (mode.clone(), connector.clone(), host.clone());
            let (opened, longest) = (Arc::clone(&opened), Arc::clone(&longest));
            let (open, most) = (Arc::clone(&open), Arc::clone(&most));
            let (errors, shaken, most_shaken) = (
                Arc::clone(&errors),
                Arc::clone(&shaken),
                Arc::clone(&most_shaken),
            );
            tasks.push(tokio::spawn(async move {
                while tokio::time::Instant::now() < end {
                    let Ok(socket) = tokio::net::TcpSocket::new_v4() else {
                        errors.fetch_add(1, Ordering::Relaxed);
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    };
                    let Ok(()) = socket.bind(source) else {
                        errors.fetch_add(1, Ordering::Relaxed);
                        break;
                    };
                    let Ok(mut stream) = socket.connect(target).await else {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        continue;
                    };
                    opened.fetch_add(1, Ordering::Relaxed);
                    let since = tokio::time::Instant::now();
                    match (mode.as_str(), &connector) {
                        ("slow", _) => {
                            let hello = [0x16u8, 0x03, 0x01, 0x02, 0x00, 0x01];
                            for byte in hello.iter().cycle() {
                                if tokio::time::Instant::now() >= end
                                    || stream.write_all(&[*byte]).await.is_err()
                                {
                                    break;
                                }
                                let mut one = [0u8; 1];
                                let wait = tokio::time::timeout(
                                    Duration::from_secs(1),
                                    stream.read(&mut one),
                                );
                                if matches!(wait.await, Ok(Ok(0) | Err(_))) {
                                    break;
                                }
                            }
                        }
                        ("auth", Some(connector)) => {
                            let name = ServerName::try_from(host.clone()).unwrap();
                            // In TLS 1.3 the client's handshake ends before the
                            // producer has checked the certificate or its
                            // places: a connection refused for want of one waits
                            // on a pending place, at most 3 s. Only one still
                            // open after that holds an established place.
                            if let Ok(mut tls) = connector.connect(name, stream).await {
                                let now = shaken.fetch_add(1, Ordering::Relaxed) + 1;
                                most_shaken.fetch_max(now, Ordering::Relaxed);
                                let deadline =
                                    tokio::time::Instant::now() + Duration::from_millis(3_500);
                                let early =
                                    tokio::time::timeout_at(deadline.min(end), tls.read_u8()).await;
                                if early.is_err() && tokio::time::Instant::now() < end {
                                    let now = open.fetch_add(1, Ordering::Relaxed) + 1;
                                    most.fetch_max(now, Ordering::Relaxed);
                                    let _ = tokio::time::timeout_at(end, tls.read_u8()).await;
                                    open.fetch_sub(1, Ordering::Relaxed);
                                }
                                shaken.fetch_sub(1, Ordering::Relaxed);
                            }
                        }
                        _ => {
                            let _ = tokio::time::timeout_at(end, stream.read_u8()).await;
                        }
                    }
                    if tokio::time::Instant::now() < end {
                        let held = since.elapsed().as_millis() as u64;
                        longest.fetch_max(held, Ordering::Relaxed);
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }));
        }
    }
    for task in tasks {
        task.await.unwrap();
    }
    println!(
        "FLOOD mode={mode} sources={} connections={} longest_ms={} most_established={} most_tls_done={} errors={}",
        from.split(',').count(),
        opened.load(Ordering::Relaxed),
        longest.load(Ordering::Relaxed),
        most.load(Ordering::Relaxed),
        most_shaken.load(Ordering::Relaxed),
        errors.load(Ordering::Relaxed)
    );
}

// ── SEC-01 acceptance ────────────────────────────────────────────────
//
// The experiments and criteria of section 7 of
// `docs/architecture/S3_FORWARD_LISTENER_ADMISSION_PROPOSAL.md`, with the
// profile its section 7.1 fixed before anything was measured: one transfer
// every 100 ms per follower, 10 s of warm-up, 60 s measured, a release build.

/// One follower's submissions over a window.
#[derive(Default)]
struct Sample {
    latencies: Vec<f64>,
    failures: std::collections::BTreeMap<String, usize>,
    /// The first message of each kind of failure.
    examples: std::collections::BTreeMap<String, String>,
    /// Each submission: when it was sent, whether it was admitted, and how long
    /// its answer took, in seconds.
    started: Vec<(Instant, bool, f64)>,
}

impl Sample {
    fn n(&self) -> usize {
        self.started.len()
    }
    fn admitted(&self) -> usize {
        self.latencies.len()
    }
    fn ratio(&self) -> f64 {
        self.admitted() as f64 / self.n().max(1) as f64
    }
    /// The nearest-rank percentile of the admitted ones' latency, in seconds.
    fn percentile(&self, p: f64) -> f64 {
        let mut all = self.latencies.clone();
        if all.is_empty() {
            return f64::INFINITY;
        }
        all.sort_by(f64::total_cmp);
        let rank = ((p / 100.0) * all.len() as f64).ceil().max(1.0) as usize;
        all[rank - 1]
    }
    fn line(&self) -> String {
        format!(
            "n={} admitted={} ({:.2} %) p50={:.3}s p95={:.3}s p99={:.3}s failures={:?} first={:?}",
            self.n(),
            self.admitted(),
            self.ratio() * 100.0,
            self.percentile(50.0),
            self.percentile(95.0),
            self.percentile(99.0),
            self.failures,
            self.examples
        )
    }
}

impl Machine {
    /// Submits through this node's RPC: the answer, and the time it took.
    fn timed_submit(&self, tx: &Transaction) -> (Result<(), (String, String)>, f64) {
        let body = json!({"jsonrpc": "2.0", "method": "submit_transaction", "params": tx, "id": 1});
        let args = [
            "curl",
            "-s",
            "-m",
            "20",
            "-X",
            "POST",
            "-H",
            "content-type: application/json",
            "--data-binary",
            "@-",
            "-w",
            "\n%{time_total}",
            "http://127.0.0.1:9944/rpc",
        ];
        let mut curl = Command::new("ip")
            .args(within(self.namespace, &args))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = curl.stdin.take().unwrap();
        let _ = input.write_all(body.to_string().as_bytes());
        drop(input);
        let out = curl.wait_with_output().unwrap().stdout;
        let out = String::from_utf8_lossy(&out).into_owned();
        let (answer, time) = out.rsplit_once('\n').unwrap_or((&out, "inf"));
        let time = time.trim().parse().unwrap_or(f64::INFINITY);
        let answer: Value = serde_json::from_str(answer).unwrap_or(Value::Null);
        if answer["result"] == json!(hash_of(tx).to_string()) {
            return (Ok(()), time);
        }
        let kind = answer["error"]["data"]["kind"].as_str().unwrap_or("no answer");
        let message = answer["error"]["message"].as_str().unwrap_or_default();
        (Err((kind.to_string(), message.to_string())), time)
    }

    /// Peak resident memory of the node, in KiB.
    fn peak_kib(&self) -> u64 {
        let pid = self.node.as_ref().unwrap().id();
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
        line.split_whitespace().nth(1).unwrap().parse().unwrap()
    }
}

/// One transfer every 100 ms: `warm` seconds not counted, then `secs`.
fn traffic(node: &Machine, account: &mut Account, warm: u64, secs: u64) -> Sample {
    traffic_every(node, account, warm, secs, Duration::from_millis(100))
}

/// One transfer every `every`, or one after another if it is zero.
fn traffic_every(
    node: &Machine,
    account: &mut Account,
    warm: u64,
    secs: u64,
    every: Duration,
) -> Sample {
    let mut sample = Sample::default();
    let start = Instant::now();
    let begin = start + Duration::from_secs(warm);
    let end = begin + Duration::from_secs(secs);
    let mut next = start;
    while Instant::now() < end {
        let now = Instant::now();
        if now < next {
            std::thread::sleep(next - now);
        }
        next += every;
        let sent = Instant::now();
        let tx = account.transfer();
        let (answer, time) = node.timed_submit(&tx);
        if answer.is_ok() {
            account.nonce += 1;
        }
        if sent >= begin {
            sample.started.push((sent, answer.is_ok(), time));
            match answer {
                Ok(()) => sample.latencies.push(time),
                Err((kind, message)) => {
                    sample.examples.entry(kind.clone()).or_insert(message);
                    *sample.failures.entry(kind).or_default() += 1;
                }
            }
        }
    }
    sample
}

/// What the producer did over a measured window.
struct Load {
    blocks_a_minute: f64,
    cores: f64,
}

/// Runs `traffic` on `node`, and measures the producer meanwhile.
fn measured(producer: &Machine, node: &Machine, account: &mut Account) -> (Sample, Load) {
    let (height, cpu, start) = (producer.height(), producer.cpu_ticks(), Instant::now());
    let sample = traffic(node, account, 10, 60);
    let secs = start.elapsed().as_secs_f64();
    let load = Load {
        blocks_a_minute: (producer.height() - height) as f64 / secs * 60.0,
        cores: (producer.cpu_ticks() - cpu) as f64 / 100.0 / secs,
    };
    (sample, load)
}

/// A hostile machine at work: `mode` is `hold`, `slow` or `auth`.
struct Attack(Child);

impl Attack {
    fn start(dir: &Path, stranger: &Machine, sources: &[String], mode: &str, secs: u64) -> Self {
        let this = std::env::current_exe().unwrap().display().to_string();
        let flooder = [
            this.as_str(),
            "--ignored",
            "--exact",
            "flooder",
            "--nocapture",
        ];
        let child = Command::new("ip")
            .args(within(stranger.namespace, &flooder))
            .env("MBONGO_FLOOD", format!("{}:{FORWARD}", address(0)))
            .env("MBONGO_FLOOD_SECONDS", secs.to_string())
            .env("MBONGO_FLOOD_FILES", dir)
            .env("MBONGO_FLOOD_FROM", sources.join(","))
            .env("MBONGO_FLOOD_MODE", mode)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // Long enough for every source to hold what it can.
        std::thread::sleep(Duration::from_secs(3));
        Self(child)
    }

    /// Waits for its end, and gives what it reported.
    fn report(self) -> String {
        let out = self.0.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let lines: Vec<&str> = text.lines().filter(|l| l.starts_with("FLOOD")).collect();
        let errors: u64 = lines
            .iter()
            .flat_map(|l| l.split_whitespace())
            .filter_map(|w| w.strip_prefix("errors="))
            .filter_map(|v| v.parse::<u64>().ok())
            .sum();
        match (lines.is_empty(), errors) {
            (true, _) => "ATTACK INVALID: the attack tool reported nothing".to_string(),
            (false, 0) => lines.join(" "),
            (false, n) => format!("ATTACK INVALID: {n} sockets failed | {}", lines.join(" ")),
        }
    }
}

/// Time until `node` has a transaction admitted, trying every 100 ms.
fn time_to_forward(node: &Machine, account: &mut Account, limit: Duration) -> Option<Duration> {
    let start = Instant::now();
    while start.elapsed() < limit {
        if node.timed_submit(&account.transfer()).0.is_ok() {
            account.nonce += 1;
            return Some(start.elapsed());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

/// Time until a new connection from `machine`, as `name`, is accepted by the
/// producer: a handshake and a request, with no node.
fn time_to_connect(dir: &Path, machine: &Machine, name: &str, limit: Duration) -> Option<Duration> {
    let file = |kind: &str| dir.join(format!("{name}.{kind}")).display().to_string();
    let (cert, key, anchor) = (
        file("pem"),
        file("key"),
        dir.join("producer.pem").display().to_string(),
    );
    let url = format!("https://{}:{FORWARD}/rpc", address(0));
    let body = r#"{"jsonrpc":"2.0","method":"get_chain_info","id":1}"#;
    let start = Instant::now();
    while start.elapsed() < limit {
        let args = [
            "curl",
            "-s",
            "-m",
            "3",
            "--cacert",
            &anchor,
            "--cert",
            &cert,
            "--key",
            &key,
            "-H",
            "content-type: application/json",
            "-d",
            body,
            &url,
        ];
        let out = output("ip", &within(machine.namespace, &args));
        if String::from_utf8_lossy(&out.stdout).contains("chain_id") {
            return Some(start.elapsed());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

/// The producer's established connections on the forward port from `from`.
/// The ports of the established connections from `from` to the producer's
/// forward port.
fn ports_from(producer: &Machine, from: &str) -> BTreeSet<u16> {
    let filter = format!("( sport = :{FORWARD} and dst {from} )");
    let out = run(
        "ip",
        &within(
            producer.namespace,
            &["ss", "-Htn", "state", "established", &filter],
        ),
    );
    out.lines()
        .filter_map(|l| l.split_whitespace().last()?.rsplit(':').next()?.parse().ok())
        .collect()
}

fn epoch_ms_now() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

#[test]
#[ignore = "needs root and Linux network namespaces; a CI job of its own runs it"]
#[allow(clippy::too_many_lines)]
fn sec01_acceptance() {
    let names = [
        "mbacc-producer",
        "mbacc-a",
        "mbacc-b",
        "mbacc-stranger",
        "mbacc-c",
    ];
    let dir = std::env::temp_dir().join(format!("mbongo-sec01-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let _networks = Networks::new(&names);

    // ── A network with one account for each follower ───────────────────
    let keys: Vec<SigningKey> = (0x61..0x64).map(|b| SigningKey::from_bytes(&[b; 32])).collect();
    let mut funded: Vec<String> =
        keys.iter().map(|k| hex::encode(k.verifying_key().to_bytes())).collect();
    // A7's compute client and executor.
    for seed in [COMPUTE_CLIENT, COMPUTE_EXECUTOR] {
        funded.push(hex::encode(
            SigningKey::from_bytes(&seed).verifying_key().to_bytes(),
        ));
    }
    funded.sort();
    let allocations: Vec<String> = funded
        .iter()
        .map(|a| format!("{{\"address\":\"{a}\",\"amount\":\"100000000\"}}"))
        .collect();
    let authority = SigningKey::from_bytes(&AUTHORITY).verifying_key().to_bytes();
    let genesis = format!(
        "{{\"allocations\":[{}],\"authorities\":[\"{}\"],\"name\":\"sec01\",\
         \"schema\":\"mbongo-genesis:v1\",\"timestamp\":0}}",
        allocations.join(","),
        hex::encode(authority)
    );
    write(&dir, "genesis.json", &genesis);
    let genesis = Genesis::from_file_bytes(genesis.as_bytes()).unwrap();
    let account = |key: SigningKey| Account {
        key,
        genesis: genesis.clone(),
        nonce: 0,
    };
    let mut keys = keys.into_iter();
    let (mut for_a, mut for_b, mut for_c) = (
        account(keys.next().unwrap()),
        account(keys.next().unwrap()),
        account(keys.next().unwrap()),
    );
    let seed = write(&dir, "authority.seed", &hex::encode(AUTHORITY));
    run("chmod", &["600", &seed]);
    certificate(
        &dir,
        "producer",
        "serverAuth",
        &format!("IP:{}", address(0)),
    );
    let followers = ["follower-a", "follower-b", "follower-c", "follower-h"];
    let prints: Vec<String> = followers
        .iter()
        .map(|name| certificate(&dir, name, "clientAuth", &format!("DNS:{name}")))
        .collect();
    certificate(&dir, "stranger", "clientAuth", "DNS:stranger");
    let pem = |name: &str| std::fs::read_to_string(dir.join(format!("{name}.pem"))).unwrap();
    write(&dir, "followers.pem", &followers.map(pem).concat());
    let listed: Vec<(&str, &String)> = followers.iter().copied().zip(prints.iter()).collect();
    let listener = list(&dir, &listed);

    let [mut producer, mut a, mut b, stranger, mut c] =
        [0, 1, 2, 3, 4].map(|n| Machine::new(&dir, names[n], n));
    let producer_args = [
        "--producer",
        "--producer-key-file",
        &seed,
        "--block-time",
        "1",
    ];
    let start_alone = [
        "--forward-listener",
        listener.as_str(),
        "--producer-start-alone",
        "0",
    ];
    producer.start(&[&producer_args[..], &start_alone].concat());
    let boot = format!("/ip4/{}/tcp/30333", address(0));
    let files: Vec<String> = ["follower-a", "follower-b", "follower-c"]
        .iter()
        .map(|name| endpoint(&dir, name))
        .collect();
    let route = |n: usize| {
        [
            "--bootnodes",
            boot.as_str(),
            "--producer-endpoint",
            files[n].as_str(),
        ]
    };
    a.start(&route(0));
    b.start(&route(1));
    // The producer waits for its peers to catch up, about 30 s.
    assert!(
        time_to_forward(&a, &mut for_a, WAIT).is_some(),
        "forwarding never began"
    );
    assert!(
        time_to_forward(&b, &mut for_b, WAIT).is_some(),
        "b never forwarded"
    );
    // The producer admits before its start gate opens, and produces after: the
    // measurements begin once blocks come, or a sender's pending transactions
    // fill up and are refused for a reason that is not under test.
    let gate = Instant::now();
    let from = producer.height();
    while producer.height() < from + 5 {
        assert!(gate.elapsed() < WAIT, "the producer never produced");
        std::thread::sleep(Duration::from_millis(200));
    }
    println!(
        "blocks came {:.1} s after forwarding began",
        gate.elapsed().as_secs_f64()
    );

    for n in 0..64 {
        ip(&format!(
            "-n {} addr add 10.91.0.{}/24 dev eth0",
            stranger.namespace,
            100 + n
        ));
    }
    let sources = |k: usize| (0..k).map(|n| format!("10.91.0.{}", 100 + n)).collect::<Vec<_>>();
    let mut results: Vec<(String, bool, String)> = Vec::new();
    // An attack that did not run as described proves nothing either way.
    let mut verdict = |name: &str, ok: bool, detail: String| {
        let invalid = detail.contains("ATTACK INVALID");
        let word = match (invalid, ok) {
            (true, _) => "INVALID",
            (false, true) => "PASS",
            (false, false) => "FAIL",
        };
        println!("ACCEPT {name}: {word} | {detail}");
        results.push((name.to_string(), ok && !invalid, detail));
    };

    // ── V1: normal traffic, two followers ──────────────────────────────
    let (height, cpu, started) = (producer.height(), producer.cpu_ticks(), Instant::now());
    let (v1a, v1b) = std::thread::scope(|scope| {
        let other = scope.spawn(|| traffic(&b, &mut for_b, 10, 60));
        (traffic(&a, &mut for_a, 10, 60), other.join().unwrap())
    });
    let secs = started.elapsed().as_secs_f64();
    let normal = Load {
        blocks_a_minute: (producer.height() - height) as f64 / secs * 60.0,
        cores: (producer.cpu_ticks() - cpu) as f64 / 100.0 / secs,
    };
    let normal_peak = producer.peak_kib();
    println!("V1 a: {}", v1a.line());
    println!("V1 b: {}", v1b.line());
    println!(
        "V1 producer: {:.1} blocks a minute, {:.2} cores, peak {normal_peak} KiB",
        normal.blocks_a_minute, normal.cores
    );
    let v1_ok = [&v1a, &v1b]
        .iter()
        .all(|s| s.n() >= 500 && s.ratio() >= 0.999 && s.percentile(99.0) < 0.25);
    // A1's "no worse than today by more than 10 %": every V1 measure, against
    // the median of the runs of the node before SEC-01 (the #309 candidate),
    // measured by this same test in a mode of its own.
    let both = Sample {
        latencies: [v1a.latencies.clone(), v1b.latencies.clone()].concat(),
        failures: std::collections::BTreeMap::new(),
        examples: std::collections::BTreeMap::new(),
        started: [v1a.started.clone(), v1b.started.clone()].concat(),
    };
    let measures = V1Measures {
        admitted: both.ratio(),
        p50: both.percentile(50.0),
        p95: both.percentile(95.0),
        p99: both.percentile(99.0),
        cores: normal.cores,
        blocks_a_minute: normal.blocks_a_minute,
        peak_kib: normal_peak as f64,
    };
    println!("V1 MEASURES {}", measures.json());
    if let Ok(out) = std::env::var("MBONGO_A1_OUT") {
        let mut file = std::fs::File::options().create(true).append(true).open(out).unwrap();
        writeln!(file, "{}", measures.json()).unwrap();
        println!("ACCEPT A1 BASELINE: recorded, this run measured the node before SEC-01 only");
        return;
    }
    let compared = std::env::var("MBONGO_A1_BASELINE")
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| measures.compare(&text));
    let (compared_ok, compared_text) = match compared {
        Some((ok, text)) => (ok, text),
        None => (
            false,
            "the comparison with the code before is NOT MEASURED".to_string(),
        ),
    };
    verdict(
        "A1",
        v1_ok && compared_ok,
        format!("a {} | b {} | {compared_text}", v1a.line(), v1b.line()),
    );

    // ── V2 to V5, V8: a connected follower, idle hostile sources ───────
    // Unrounded, against V1: blocks within 10 %, CPU under 1 core above,
    // peak memory under 64 MiB above.
    let mut a6_record: Vec<String> = Vec::new();
    let mut a6_rows: Vec<A6Row> = Vec::new();
    let mut judge_load = |name: &str, load: &Load, peak: u64| {
        let blocks = load.blocks_a_minute / normal.blocks_a_minute;
        let cores = load.cores - normal.cores;
        let memory = peak.saturating_sub(normal_peak);
        let row = A6Row {
            name: name.to_string(),
            blocks_within: load.blocks_a_minute >= normal.blocks_a_minute * 0.9,
            extra_cores: cores,
            memory_kib: memory,
        };
        a6_record.push(format!(
            "{name}: {}, blocks {:.4} of V1, CPU {:.6} cores = V1 {:.6} + {cores:.6}, memory +{memory} KiB",
            row.outcome().word(),
            blocks,
            load.cores,
            normal.cores
        ));
        a6_rows.push(row);
    };
    for k in [1usize, 3, 6, 12, 24] {
        let attack = Attack::start(&dir, &stranger, &sources(k), "hold", 80);
        let (sample, load) = measured(&producer, &a, &mut for_a);
        let peak = producer.peak_kib();
        let flood = attack.report();
        println!(
            "V{} {k} sources: a {} | {:.1} blocks a minute, {:.2} cores, peak {peak} KiB | {flood}",
            if k <= 6 { 2 } else { 5 },
            sample.line(),
            load.blocks_a_minute,
            load.cores
        );
        let ok = sample.n() >= 500 && sample.ratio() >= 0.99 && sample.percentile(99.0) < 1.0;
        verdict(
            &format!("A2 at {k} sources"),
            ok,
            format!("{} | {flood}", sample.line()),
        );
        judge_load(
            &format!("V{} {k} sources", if k <= 6 { 2 } else { 5 }),
            &load,
            peak,
        );
    }

    // ── V6: slow handshakes ────────────────────────────────────────────
    // Judged by the producer's own count of how long each pending place was
    // held, which it logs every 10 s. The client's view is printed beside it.
    let from = std::fs::metadata(producer.log()).map_or(0, |m| m.len());
    let attack = Attack::start(&dir, &stranger, &sources(24), "slow", 30);
    let during = time_to_forward(&a, &mut for_a, Duration::from_secs(5));
    let flood = attack.report();
    std::thread::sleep(Duration::from_secs(11));
    let holds = logged_after(
        &producer.log(),
        from,
        "longest hold of a pending place in the last 10 s: ",
    );
    let held: Vec<f64> =
        holds.iter().filter_map(|v| v.trim_end_matches(" ms").parse().ok()).collect();
    let longest = held.iter().copied().fold(0.0, f64::max);
    let client_ms: Option<u64> = flood
        .split_whitespace()
        .find_map(|w| w.strip_prefix("longest_ms="))
        .and_then(|v| v.parse().ok());
    verdict(
        "A4",
        !held.is_empty() && longest <= 3_000.0,
        format!(
            "longest pending hold, as the producer measured it: {} | the client saw {client_ms:?} ms | a forwarded in {during:?} | {flood}",
            if held.is_empty() {
                "NOT MEASURED, no report in the log".to_string()
            } else {
                format!("{longest:.3} ms over {} reports", held.len())
            }
        ),
    );

    // ── V7: reconnection under saturation, and a start ─────────────────
    for k in [6usize, 24] {
        let attack = Attack::start(&dir, &stranger, &sources(k), "hold", 40);
        a.stop();
        a.start(&route(0));
        let back = time_to_forward(&a, &mut for_a, Duration::from_secs(30));
        let flood = attack.report();
        let detail = format!("{k} sources: back in {back:?} | {flood}");
        if k <= 6 {
            verdict(
                "A3 without the firewall",
                back.is_some_and(|t| t <= Duration::from_secs(10)),
                detail,
            );
        } else {
            println!("RESIDUAL reconnection at {detail}");
        }
    }
    {
        let attack = Attack::start(&dir, &stranger, &sources(24), "hold", 40);
        c.start(&route(2));
        let first = time_to_forward(&c, &mut for_c, Duration::from_secs(30));
        let flood = attack.report();
        println!(
            "RESIDUAL start of a follower at 24 sources: first forward in {first:?} | {flood}"
        );
    }

    // ── E: the firewall lets in the followers, and `extra` ─────────────
    let firewall = |extra: &[String]| {
        let mut allowed = vec![address(1), address(2), address(4)];
        allowed.extend(extra.iter().cloned());
        let rule = format!(
            "table inet allow {{\n chain input {{\n type filter hook input priority 0;\n \
             tcp dport {FORWARD} ip saddr != {{ {} }} drop\n }}\n}}\n",
            allowed.join(", ")
        );
        run("ip", &within(producer.namespace, &["nft", &rule]));
    };
    let no_firewall = || {
        let delete = ["nft", "delete", "table", "inet", "allow"];
        run("ip", &within(producer.namespace, &delete));
    };
    firewall(&[]);
    let attack = Attack::start(&dir, &stranger, &sources(64), "hold", 40);
    a.stop();
    a.start(&route(0));
    let back = time_to_forward(&a, &mut for_a, Duration::from_secs(30));
    let flood = attack.report();
    verdict(
        "A3 with the firewall, 64 sources",
        back.is_some_and(|t| t <= Duration::from_secs(10)),
        format!("back in {back:?} | {flood}"),
    );
    // MB-309-01's closure: a follower that starts while the firewall stops
    // the attack, judged by A3's 10 s.
    let attack = Attack::start(&dir, &stranger, &sources(64), "hold", 40);
    c.stop();
    c.start(&route(2));
    let first = time_to_forward(&c, &mut for_c, Duration::from_secs(30));
    let flood = attack.report();
    verdict(
        "start of a follower with the firewall, 64 sources (A3's 10 s)",
        first.is_some_and(|t| t <= Duration::from_secs(10)),
        format!("first forward in {first:?} | {flood}"),
    );
    no_firewall();

    // ── V5 at 64: hostile sources inside the allow-list, on purpose ─────
    // V8: connected followers. The steps before left a idle for longer than
    // its client keeps a connection, so it connects first.
    firewall(&sources(64));
    let connected = time_to_forward(&a, &mut for_a, Duration::from_secs(10));
    assert!(connected.is_some(), "a forwards before the attack");
    let attack = Attack::start(&dir, &stranger, &sources(64), "hold", 80);
    let (sample, load) = measured(&producer, &a, &mut for_a);
    let peak = producer.peak_kib();
    let flood = attack.report();
    judge_load(A6_ROW_64, &load, peak);
    println!(
        "RECORD V5 64 sources inside the allow-list, a connected follower: a {} | {:.1} blocks a minute, {:.2} cores, peak {peak} KiB | {flood}",
        sample.line(),
        load.blocks_a_minute,
        load.cores
    );
    no_firewall();

    // ── Allowed hosts that turn hostile: how many it takes ─────────────
    for k in [1usize, 6, 12, 64] {
        firewall(&sources(k));
        let attack = Attack::start(&dir, &stranger, &sources(k), "hold", 40);
        c.stop();
        c.start(&route(2));
        let first = time_to_forward(&c, &mut for_c, Duration::from_secs(30));
        let flood = attack.report();
        no_firewall();
        println!(
            "ENVELOPE {k} hostile hosts inside the allow-list: a follower's start, first forward in {first:?} | {flood}"
        );
    }

    // ── An authorized follower that turns hostile ──────────────────────
    let attack = Attack::start(&dir, &stranger, &sources(1), "auth", 80);
    let (sample, load) = measured(&producer, &a, &mut for_a);
    let flood = attack.report();
    let held: usize = flood
        .split_whitespace()
        .find_map(|w| w.strip_prefix("most_established="))
        .and_then(|v| v.parse().ok())
        .unwrap_or(usize::MAX);
    println!(
        "V12 a hostile listed follower: a {} | {:.2} cores | {flood}",
        sample.line(),
        load.cores
    );
    verdict(
        "A2 against a hostile listed follower",
        sample.ratio() >= 0.99 && held <= 8,
        format!("it held at most {held} connections | {}", sample.line()),
    );

    // ── V9: withdrawal during traffic, with and without an attack, and
    // with the other followers sending one transaction after another ──────
    for (k, busy) in [(0usize, false), (6, false), (0, true)] {
        let mut trace =
            a5_trace::Trace::start(producer.namespace, &address(2), FORWARD, dir.as_path());
        let attack = (k > 0).then(|| Attack::start(&dir, &stranger, &sources(k), "hold", 30));
        let mut changed_at = None;
        let mut load = String::new();
        let (mut changed_epoch, mut log_from, mut released, mut lifecycle) =
            (0u128, 0u64, None, String::new());
        let (height, cpu, started) = (producer.height(), producer.cpu_ticks(), Instant::now());
        let sample = std::thread::scope(|scope| {
            let others = busy.then(|| {
                let (for_a, for_c) = (&mut for_a, &mut for_c);
                let (a, c) = (&a, &c);
                (
                    scope.spawn(move || traffic_every(a, for_a, 0, 20, Duration::ZERO)),
                    scope.spawn(move || traffic_every(c, for_c, 0, 20, Duration::ZERO)),
                )
            });
            let sender = scope.spawn(|| traffic(&b, &mut for_b, 0, 20));
            std::thread::sleep(Duration::from_secs(8));
            let without_b: Vec<(&str, &String)> =
                listed.iter().copied().filter(|(n, _)| *n != "follower-b").collect();
            // b's connections, by port, before the change: these are "its
            // connections". Any other is one it opened after.
            let before: BTreeSet<u16> = trace.read(|| ports_from(&producer, &address(2)));
            log_from = std::fs::metadata(producer.log()).map_or(0, |m| m.len());
            list(&dir, &without_b);
            changed_at = Some(Instant::now());
            changed_epoch = epoch_ms_now();
            let changed = changed_at.unwrap();
            // Every 50 ms for 3 s: when the old ones were all gone, and, at
            // 1 s, the criterion's count, of every connection from b.
            let mut left = None;
            while changed.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(50));
                let now: BTreeSet<u16> = trace.read(|| ports_from(&producer, &address(2)));
                if released.is_none() && now.is_disjoint(&before) {
                    released = Some(changed.elapsed());
                }
                if left.is_none() && changed.elapsed() >= Duration::from_secs(1) {
                    let (old, new): (Vec<u16>, Vec<u16>) =
                        now.iter().partition(|port| before.contains(port));
                    lifecycle = format!(
                        "b's connections before the change {:?}; at {:?}: of those {:?}, opened after {:?}",
                        before,
                        changed.elapsed(),
                        old,
                        new
                    );
                    left = Some(now.len());
                    trace.decided();
                }
            }
            let left = left.unwrap_or(usize::MAX);
            let sample = sender.join().unwrap();
            if let Some((a, c)) = others {
                let (a, c) = (a.join().unwrap(), c.join().unwrap());
                let secs = started.elapsed().as_secs_f64();
                load = format!(
                    " | the others sent {} and had {} admitted, {:.0} a second, the producer at {:.2} cores and {:.1} blocks a minute; a {} | c {}",
                    a.n() + c.n(),
                    a.admitted() + c.admitted(),
                    (a.n() + c.n()) as f64 / secs,
                    (producer.cpu_ticks() - cpu) as f64 / 100.0 / secs,
                    (producer.height() - height) as f64 / secs * 60.0,
                    a.line(),
                    c.line()
                );
            }
            (sample, left)
        });
        let (sample, left) = sample;
        let changed_at = changed_at.unwrap();
        // Admission comes before the answer: the answer's time bounds it.
        let after: Vec<f64> = sample
            .started
            .iter()
            .filter(|(_, ok, _)| *ok)
            .map(|(sent, _, took)| {
                (*sent + Duration::from_secs_f64(*took)).saturating_duration_since(changed_at)
            })
            .filter(|d| !d.is_zero())
            .map(|d| d.as_secs_f64())
            .collect();
        let window = after.iter().copied().fold(0.0, f64::max);
        let late: Vec<f64> = after.iter().copied().filter(|d| *d > 1.0).collect();
        list(&dir, &listed);
        let flood = attack.map(Attack::report).unwrap_or_default();
        // The producer's own times, from its log: when it read the change,
        // and when it began and ended closing b's connections.
        let since = |marker: &str| -> Vec<i128> {
            logged_after(&producer.log(), log_from, marker)
                .iter()
                .filter_map(|v| v.split_whitespace().next()?.parse::<i128>().ok())
                .map(|at| at - changed_epoch as i128)
                .collect()
        };
        let observed = since("a changed list was read, at ");
        let closing = since("closing a connection of a node no longer authorized, at ");
        let dropped = since("dropped a connection of a node no longer authorized, at ");
        lifecycle = format!(
            "{lifecycle}; the old ones all released {released:?} after the change; the producer read it at {observed:?} ms, began closing at {closing:?} ms, dropped at {dropped:?} ms"
        );
        let name = if busy {
            "A5 with the other followers busy".to_string()
        } else {
            format!("A5 at {k} sources")
        };
        verdict(
            &name,
            late.is_empty() && left == 0,
            format!(
                "admitted after the change: {}, the last answered {:.0} ms after it; later than 1 s: {late:?}; connections left after 1 s: {left}; {lifecycle}; b {}{load} | {flood}",
                after.len(),
                window * 1000.0,
                sample.line()
            ),
        );
        // The verdict is given: what follows only says when things happened.
        let word = match (
            flood.contains("ATTACK INVALID"),
            late.is_empty() && left == 0,
        ) {
            (true, _) => "INVALID",
            (false, true) => "PASS",
            (false, false) => "FAIL",
        };
        println!("{}", trace.finish(&name, word, changed_at));
        std::thread::sleep(Duration::from_secs(1));
    }

    // ── V10: compute flows on the producer, without and during V4 ──────
    // Fixed before any run: 5 flows one after another, each from submission
    // to its receipt read back, while follower a sends V1's traffic; then the
    // same during V4, 6 hostile sources. A7 passes if all 10 complete with a
    // bound receipt and the median during V4 is within 20 % of the median
    // without it.
    let this = std::env::current_exe().unwrap().display().to_string();
    let compute = |tag: u8| -> (Vec<f64>, Vec<String>) {
        let child = [
            this.as_str(),
            "--ignored",
            "--exact",
            "compute_flows",
            "--nocapture",
        ];
        let out = Command::new("ip")
            .args(within(producer.namespace, &child))
            .env("MBONGO_COMPUTE_GENESIS", dir.join("genesis.json"))
            .env("MBONGO_COMPUTE_FLOWS", "5")
            .env("MBONGO_COMPUTE_TAG", tag.to_string())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let lines: Vec<String> =
            text.lines().filter(|l| l.starts_with("COMPUTE")).map(str::to_owned).collect();
        let times = lines
            .iter()
            .filter(|l| l.starts_with("COMPUTE ok"))
            .filter_map(|l| l.split_whitespace().find_map(|w| w.strip_prefix("secs=")))
            .filter_map(|v| v.parse().ok())
            .collect();
        (times, lines)
    };
    let median = |all: &[f64]| {
        let mut all = all.to_vec();
        all.sort_by(f64::total_cmp);
        all.get(all.len() / 2).copied().unwrap_or(f64::INFINITY)
    };
    let mut runs = Vec::new();
    for during_v4 in [false, true] {
        let attack = during_v4.then(|| Attack::start(&dir, &stranger, &sources(6), "hold", 90));
        let (height, cpu, started) = (producer.height(), producer.cpu_ticks(), Instant::now());
        let ((times, lines), sample) = std::thread::scope(|scope| {
            let sender = scope.spawn(|| traffic(&a, &mut for_a, 0, 45));
            let flows = compute(if during_v4 { 2 } else { 1 });
            (flows, sender.join().unwrap())
        });
        let secs = started.elapsed().as_secs_f64();
        let blocks = (producer.height() - height) as f64 / secs * 60.0;
        let cores = (producer.cpu_ticks() - cpu) as f64 / 100.0 / secs;
        let peak = producer.peak_kib();
        let flood = attack.map(Attack::report).unwrap_or_default();
        let label = if during_v4 { "during V4" } else { "normal" };
        for line in &lines {
            println!("V10 {label}: {line}");
        }
        println!(
            "V10 {label}: {} flows complete, median {:.3} s | a {} | {blocks:.1} blocks a minute, {cores:.2} cores, peak {peak} KiB | {flood}",
            times.len(),
            median(&times),
            sample.line()
        );
        runs.push((times, lines.len()));
    }
    let (normal, during) = (&runs[0].0, &runs[1].0);
    let ratio = median(during) / median(normal);
    let worst = during.iter().copied().fold(0.0, f64::max) / median(normal);
    verdict(
        "A7",
        normal.len() == 5 && during.len() == 5 && runs.iter().all(|r| r.1 == 6) && ratio <= 1.2,
        format!(
            "{} and {} of 5 flows with a bound receipt; median {:.3} s normal, {:.3} s during V4, ratio {ratio:.3}; slowest during V4 {worst:.3} of the normal median",
            normal.len(),
            during.len(),
            median(normal),
            median(during)
        ),
    );

    // ── V11: recovery ──────────────────────────────────────────────────
    let attack = Attack::start(&dir, &stranger, &sources(24), "hold", 20);
    let flood = attack.report();
    let back = time_to_connect(&dir, &c, "follower-c", Duration::from_secs(30));
    verdict(
        "A8",
        back.is_some_and(|t| t <= Duration::from_secs(5)),
        format!("a new connection {back:?} after the attack | {flood}"),
    );

    // A6 has three outcomes (see `A6Outcome`). Only the one outside the
    // accepted envelopes fails the test; the criterion itself is unchanged.
    let a6 = a6_outcome(&a6_rows);
    let a6_detail = format!(
        "blocks within 10 %, CPU under 1 core and memory under 64 MiB above V1, in every V2 to V5; \
         owner risk accepted for the CPU of {} | {}",
        A6_ACCEPTED
            .map(|(name, ceiling)| format!("{name}, up to {ceiling} cores above V1"))
            .join(", and of "),
        a6_record.join(" | ")
    );
    println!("ACCEPT A6: {} | {a6_detail}", a6.word());
    results.push(("A6".to_string(), a6.passes_the_run(), a6_detail));
    println!("ACCEPT A9: PASS | 48 + 80 = 128 places, by construction; rates unchanged");
    println!("ACCEPT A10: see the negative controls of the pull request");

    let failed = criteria_not_met(&results);
    let _ = (&mut b, &mut c);
    assert!(failed.is_empty(), "criteria not met: {failed:?}");
}

/// What a node logged after byte `from` of its log, on lines holding
/// `marker`: the rest of each such line.
fn logged_after(log: &Path, from: u64, marker: &str) -> Vec<String> {
    let bytes = std::fs::read(log).unwrap_or_default();
    let start = usize::try_from(from).unwrap_or(usize::MAX).min(bytes.len());
    String::from_utf8_lossy(&bytes[start..])
        .lines()
        .filter_map(|l| l.split_once(marker).map(|(_, rest)| rest.trim().to_string()))
        .collect()
}

/// V1's measures, for A1's comparison with the node before SEC-01.
struct V1Measures {
    admitted: f64,
    p50: f64,
    p95: f64,
    p99: f64,
    cores: f64,
    blocks_a_minute: f64,
    peak_kib: f64,
}

impl V1Measures {
    fn json(&self) -> String {
        json!({
            "admitted": self.admitted, "p50": self.p50, "p95": self.p95, "p99": self.p99,
            "cores": self.cores, "blocks_a_minute": self.blocks_a_minute, "peak_kib": self.peak_kib,
        })
        .to_string()
    }

    /// Against the median of the runs in `baseline`, one JSON line each:
    /// lower is better for all but the share admitted and the blocks.
    fn compare(&self, baseline: &str) -> (bool, String) {
        let runs: Vec<Value> =
            baseline.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        if runs.is_empty() {
            return (
                false,
                "the comparison with the code before is NOT MEASURED: no baseline run".to_string(),
            );
        }
        let median = |key: &str| {
            let mut all: Vec<f64> = runs.iter().filter_map(|r| r[key].as_f64()).collect();
            all.sort_by(f64::total_cmp);
            all[all.len() / 2]
        };
        let mine = [
            ("admitted", self.admitted, true),
            ("p50", self.p50, false),
            ("p95", self.p95, false),
            ("p99", self.p99, false),
            ("cores", self.cores, false),
            ("blocks_a_minute", self.blocks_a_minute, true),
            ("peak_kib", self.peak_kib, false),
        ];
        let mut ok = true;
        let mut parts = Vec::new();
        for (key, now, higher_is_better) in mine {
            let before = median(key);
            let within = if higher_is_better {
                now >= before * 0.9
            } else {
                now <= before * 1.1
            };
            ok &= within;
            parts.push(format!(
                "{key} {now:.6} vs {before:.6}{}",
                if within {
                    ""
                } else {
                    " WORSE BY MORE THAN 10 %"
                }
            ));
        }
        (
            ok,
            format!(
                "against the node before SEC-01, median of {} runs: {}",
                runs.len(),
                parts.join(", ")
            ),
        )
    }
}

// ── A7: compute flows on the producer ───────────────────────────────────

/// The compute client and executor of A7, funded at genesis. TEST KEYS ONLY.
const COMPUTE_CLIENT: [u8; 32] = [0x64; 32];
const COMPUTE_EXECUTOR: [u8; 32] = [0x65; 32];

/// A7's compute flows, run inside the producer's namespace by
/// `sec01_acceptance`. Each is the compute vertical's flow on the chain: a
/// `ComputeTask` submitted to the producer, discovered with one confirmation
/// by the reference control plane, executed by the reference worker, its
/// receipt anchored, read back and checked. The client's transaction is built
/// here, as the vertical's SDK builds it. It prints one line for each flow.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "run by sec01_acceptance"]
async fn compute_flows() {
    use mbongo_compute::chain::{ChainClient, RpcChainClient};
    use mbongo_compute::clock::{Clock, SystemClock};
    use mbongo_compute::control_plane::{ControlPlane, ControlPlaneConfig};
    use mbongo_compute::data_plane::{InMemoryDataPlane, LocalKey};
    use mbongo_compute::identity::{ExecutorKey, IdSource};
    let Ok(genesis) = std::env::var("MBONGO_COMPUTE_GENESIS") else {
        return;
    };
    let flows: usize = std::env::var("MBONGO_COMPUTE_FLOWS").unwrap().parse().unwrap();
    let tag: u8 = std::env::var("MBONGO_COMPUTE_TAG").unwrap().parse().unwrap();
    let chain_id = Genesis::from_file_bytes(&std::fs::read(genesis).unwrap()).unwrap().chain_id;
    let chain = RpcChainClient::new("http://127.0.0.1:9944/rpc", "http://127.0.0.1:8080");
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let mut ids = IdSource::new([tag; 32]);
    let client = LocalKey::from_seed(&COMPUTE_CLIENT);
    let executor = ExecutorKey::from_seed(&COMPUTE_EXECUTOR);
    let issuer = LocalKey::from_seed(&[0xC0; 32]);
    let mut dp = InMemoryDataPlane::new(Arc::clone(&clock), IdSource::new(ids.next("dp")));
    let mut cp = ControlPlane::new(
        Arc::clone(&clock),
        IdSource::new(ids.next("cp")),
        issuer.clone(),
        ControlPlaneConfig {
            lease_secs: 5,
            session_secs: 300,
            confirmation_depth: 1,
            capability_secs: 60,
        },
    );
    // The scan of the blocks before is not part of a flow.
    cp.observe(&chain).await.unwrap();
    println!(
        "COMPUTE start height={}",
        chain.latest_height().await.unwrap()
    );
    for flow in 0..flows {
        let started = Instant::now();
        let keys = (&client, &executor, &issuer);
        let result = compute_flow(&chain, &mut cp, &mut dp, &mut ids, keys, chain_id).await;
        let secs = started.elapsed().as_secs_f64();
        match result {
            Ok(detail) => println!("COMPUTE ok flow={flow} secs={secs:.3} {detail}"),
            Err(e) => println!("COMPUTE failed flow={flow} secs={secs:.3} {e}"),
        }
    }
}

type ComputeKeys<'a> = (
    &'a mbongo_compute::data_plane::LocalKey,
    &'a mbongo_compute::identity::ExecutorKey,
    &'a mbongo_compute::data_plane::LocalKey,
);

async fn compute_flow(
    chain: &mbongo_compute::chain::RpcChainClient,
    cp: &mut mbongo_compute::control_plane::ControlPlane,
    dp: &mut mbongo_compute::data_plane::InMemoryDataPlane,
    ids: &mut mbongo_compute::identity::IdSource,
    (client, executor, issuer): ComputeKeys<'_>,
    chain_id: mbongo_core::ChainId,
) -> Result<String, String> {
    use mbongo_compute::chain::{find_receipt, scan_tasks, ChainClient};
    use mbongo_compute::control_plane::TaskState;
    use mbongo_compute::execution::{
        reference_input_commitment, reference_output_commitment, ReverseBytesProfile,
        REVERSE_BYTES_SPEC,
    };
    use mbongo_compute::worker::{AttemptOutcome, Worker};
    let e = |e: &dyn std::fmt::Display| e.to_string();
    let deadline = Instant::now() + Duration::from_secs(60);
    let late = |what: &str| {
        if Instant::now() > deadline {
            Err(format!("no {what} within 60 s"))
        } else {
            Ok(())
        }
    };
    let input = format!("A7 private input {}", hex::encode(ids.next("input"))).into_bytes();
    let mut expected = input.clone();
    expected.reverse();
    let input_commitment = reference_input_commitment(&input);
    let task = ComputeTask {
        version: mbongo_core::COMPUTE_TASK_VERSION,
        submitter: client.address(),
        executor: executor.address(),
        salt: ids.next("salt"),
        input_commitment,
        execution_spec: REVERSE_BYTES_SPEC.to_vec(),
    };
    let task_id = task.task_id();
    let object = dp.store_input(client, task_id, input_commitment, input, 3_600);
    dp.register_task(client, task_id, executor.address()).map_err(|x| e(&x))?;
    dp.delegate_issuer(client, task_id, issuer.address()).map_err(|x| e(&x))?;
    let from = chain.latest_height().await.map_err(|x| e(&x))?;
    let nonce = chain.account_nonce(&client.address()).await.map_err(|x| e(&x))?;
    let mut tx = Transaction {
        tx_type: TransactionType::ComputeTask,
        sender: client.address(),
        receiver: Address::zero(),
        amount: 0,
        nonce,
        payload: TransactionPayload::ComputeTask(Box::new(task)),
        signature: [0; 64],
    };
    tx.signature = client.sign(&tx.signing_payload(&chain_id));
    chain.submit_transaction(&tx).await.map_err(|x| e(&x))?;
    let task_height = loop {
        let latest = chain.latest_height().await.map_err(|x| e(&x))?;
        let seen = scan_tasks(chain, from, latest).await.map_err(|x| e(&x))?;
        if let Some(t) = seen.iter().find(|t| t.task_id == task_id) {
            break t.height;
        }
        late("block with the task")?;
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    loop {
        let latest = chain.latest_height().await.map_err(|x| e(&x))?;
        cp.observe(chain).await.map_err(|x| e(&x))?;
        let found = cp.task(task_id).is_some_and(|t| t.state == TaskState::Discovered);
        if found && latest > task_height {
            break;
        }
        late("discovery")?;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    cp.register_input(task_id, object).map_err(|x| e(&x))?;
    let profile = Box::new(ReverseBytesProfile);
    let mut worker = Worker::new(ids, executor.clone(), chain_id, profile);
    let outcome = worker.run_once(cp, dp, chain).await.map_err(|x| e(&x))?;
    let AttemptOutcome::Submitted { .. } = outcome else {
        return Err(format!("the worker did not anchor: {outcome:?}"));
    };
    let result = dp.result_ref(task_id, executor.address()).ok_or("no result stored")?;
    let (anchor_height, receipt) = loop {
        let latest = chain.latest_height().await.map_err(|x| e(&x))?;
        if let Some(found) =
            find_receipt(chain, task_id, task_height, latest).await.map_err(|x| e(&x))?
        {
            break found;
        }
        late("anchored receipt")?;
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let bound = receipt.executor == executor.address()
        && receipt.input_commitment == input_commitment
        && receipt.output_commitment == result.output_commitment
        && result.output_commitment == reference_output_commitment(&expected)
        && receipt.metadata.is_empty()
        && anchor_height > task_height;
    if !bound {
        return Err(format!(
            "the receipt at {anchor_height} is not the bound receipt"
        ));
    }
    cp.observe(chain).await.map_err(|x| e(&x))?;
    Ok(format!(
        "task_height={task_height} anchor_height={anchor_height} receipt=bound"
    ))
}

// ── A6, as the owner disposed of it ──────────────────────────────────
//
// The criterion is unchanged: in every V2 to V5, blocks within 10 % of V1,
// CPU under 1 core above V1 and peak memory under 64 MiB above V1. The owner
// accepted two overruns for the private experimental network, each up to its
// own ceiling: the CPU of V5 at 64 sources inside the allow-list
// (GA-2026-12-14, RR-SEC01-02), and the CPU of V5 at 24 sources (2026-12-27,
// #359, for that network with its firewall). Blocks and memory stay hard
// everywhere, and so does CPU in every other scenario.

/// A6's CPU criterion, unchanged: under this many cores above V1.
const A6_CORES: f64 = 1.0;
const A6_ROW_24: &str = "V5 24 sources";
const A6_ROW_64: &str = "V5 64 sources inside the allow-list";
/// The scenarios whose CPU overrun the owner accepted, each with the upper
/// boundary of its envelope, included, in cores above V1. Above it, the owner
/// assesses the risk again. At 24 sources it is the highest overrun recorded
/// for this program, 1.078380, rounded up by one millionth; at 64 sources, the
/// highest recorded on the accepted candidate (623ac847).
const A6_ACCEPTED: [(&str, f64); 2] = [(A6_ROW_24, 1.078_381), (A6_ROW_64, 1.139_788)];
/// V2 at 1, 3 and 6 sources, V5 at 12 and 24, and V5 at 64 inside the
/// allow-list.
const A6_ROWS: usize = 6;

/// One V2 to V5 scenario, judged against V1.
struct A6Row {
    name: String,
    blocks_within: bool,
    extra_cores: f64,
    memory_kib: u64,
}

impl A6Row {
    fn memory_within(&self) -> bool {
        self.memory_kib < 64 * 1024
    }

    /// This scenario's own verdict. A CPU measurement that is not a finite
    /// number is no measurement.
    fn outcome(&self) -> A6Outcome {
        let accepted_up_to =
            |(name, ceiling): &(&str, f64)| self.name == *name && self.extra_cores <= *ceiling;
        if !self.blocks_within || !self.memory_within() || !self.extra_cores.is_finite() {
            A6Outcome::OutsideEnvelope
        } else if self.extra_cores < A6_CORES {
            A6Outcome::Pass
        } else if A6_ACCEPTED.iter().any(accepted_up_to) {
            A6Outcome::NotMetOwnerRiskAccepted
        } else {
            A6Outcome::OutsideEnvelope
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum A6Outcome {
    /// A6 is met.
    Pass,
    /// Only the CPU of an accepted scenario is over, and not above its ceiling.
    NotMetOwnerRiskAccepted,
    /// Anything else, which fails the test and goes back to the owner.
    OutsideEnvelope,
}

impl A6Outcome {
    fn word(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::NotMetOwnerRiskAccepted => "NOT MET — OWNER RISK ACCEPTED",
            Self::OutsideEnvelope => "FAIL, OUTSIDE THE ACCEPTED ENVELOPE",
        }
    }

    fn passes_the_run(self) -> bool {
        self != Self::OutsideEnvelope
    }
}

/// The criteria of one run that were not met, which fail it.
fn criteria_not_met(results: &[(String, bool, String)]) -> Vec<&str> {
    results
        .iter()
        .filter(|(_, ok, _)| !ok)
        .map(|(name, _, _)| name.as_str())
        .collect()
}

/// A6 for one run: all six scenarios, and the worst of their verdicts.
fn a6_outcome(rows: &[A6Row]) -> A6Outcome {
    let once = |name: &str| rows.iter().filter(|row| row.name == name).count() == 1;
    if rows.len() != A6_ROWS || !A6_ACCEPTED.iter().all(|(name, _)| once(name)) {
        return A6Outcome::OutsideEnvelope;
    }
    let outcomes: Vec<A6Outcome> = rows.iter().map(A6Row::outcome).collect();
    if outcomes.contains(&A6Outcome::OutsideEnvelope) {
        A6Outcome::OutsideEnvelope
    } else if outcomes.contains(&A6Outcome::NotMetOwnerRiskAccepted) {
        A6Outcome::NotMetOwnerRiskAccepted
    } else {
        A6Outcome::Pass
    }
}

/// The six scenarios with these extra cores, blocks and memory within.
fn a6_rows(extra: [f64; A6_ROWS]) -> Vec<A6Row> {
    let names = [
        "V2 1 sources",
        "V2 3 sources",
        "V2 6 sources",
        "V5 12 sources",
        A6_ROW_24,
        A6_ROW_64,
    ];
    names
        .iter()
        .zip(extra)
        .map(|(name, extra_cores)| A6Row {
            name: (*name).to_string(),
            blocks_within: true,
            extra_cores,
            memory_kib: 5_000,
        })
        .collect()
}

/// Where the rows with an accepted CPU overrun are in `a6_rows`.
const A6_AT_24: usize = 4;
const A6_AT_64: usize = 5;

/// The outcome with `extra` cores in row `index`, and the others within.
fn a6_with(index: usize, extra: f64) -> A6Outcome {
    let mut rows = a6_rows([0.02, 0.07, 0.15, 0.30, 0.64, 0.80]);
    rows[index].extra_cores = extra;
    a6_outcome(&rows)
}

/// The closest values below and above a positive one.
fn neighbours(value: f64) -> (f64, f64) {
    let bits = value.to_bits();
    (f64::from_bits(bits - 1), f64::from_bits(bits + 1))
}

#[test]
fn a6_passes_when_every_scenario_is_within() {
    let rows = a6_rows([0.02, 0.07, 0.15, 0.30, 0.999_999, 0.999_999]);
    assert_eq!(a6_outcome(&rows), A6Outcome::Pass);
}

#[test]
fn a6_accepts_each_cpu_overrun_from_one_core_to_its_own_ceiling() {
    for (index, ceiling) in [(A6_AT_24, 1.078_381), (A6_AT_64, 1.139_788)] {
        let (under_one, over_one) = neighbours(1.0);
        let (under_ceiling, over_ceiling) = neighbours(ceiling);
        for (extra, expected) in [
            (under_one, A6Outcome::Pass),
            (1.0, A6Outcome::NotMetOwnerRiskAccepted),
            (over_one, A6Outcome::NotMetOwnerRiskAccepted),
            (under_ceiling, A6Outcome::NotMetOwnerRiskAccepted),
            (ceiling, A6Outcome::NotMetOwnerRiskAccepted),
            (over_ceiling, A6Outcome::OutsideEnvelope),
            (1.2, A6Outcome::OutsideEnvelope),
        ] {
            assert_eq!(a6_with(index, extra), expected, "row {index}, {extra:?}");
            let mut rows = a6_rows([0.02, 0.07, 0.15, 0.30, 0.64, 0.80]);
            rows[index].extra_cores = extra;
            assert_eq!(rows[index].outcome(), expected, "its own, {extra:?}");
        }
    }
}

#[test]
fn a6_ceilings_do_not_carry_over_from_one_scenario_to_the_other() {
    // Between the two ceilings: accepted at 64 sources, and not at 24.
    assert_eq!(a6_with(A6_AT_24, 1.1), A6Outcome::OutsideEnvelope);
    assert_eq!(a6_with(A6_AT_64, 1.1), A6Outcome::NotMetOwnerRiskAccepted);
    // Both over one core, each judged by its own ceiling.
    for (at_24, at_64, expected) in [
        (1.078_381, 1.139_788, A6Outcome::NotMetOwnerRiskAccepted),
        (1.078_382, 1.139_788, A6Outcome::OutsideEnvelope),
        (1.078_381, 1.139_789, A6Outcome::OutsideEnvelope),
    ] {
        let rows = a6_rows([0.02, 0.07, 0.15, 0.30, at_24, at_64]);
        assert_eq!(a6_outcome(&rows), expected, "{at_24} and {at_64}");
    }
}

#[test]
fn a6_a_cpu_measurement_that_is_not_a_number_is_outside_the_envelope() {
    for index in 0..A6_ROWS {
        for extra in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                a6_with(index, extra),
                A6Outcome::OutsideEnvelope,
                "row {index}, {extra}"
            );
        }
    }
}

#[test]
fn a6_cpu_over_in_any_other_scenario_is_outside_the_envelope() {
    for index in 0..A6_AT_24 {
        assert_eq!(
            a6_with(index, 1.0),
            A6Outcome::OutsideEnvelope,
            "row {index}"
        );
        // Also when an accepted overrun comes with it.
        let mut rows = a6_rows([0.02, 0.07, 0.15, 0.30, 1.05, 1.05]);
        rows[index].extra_cores = 1.0;
        assert_eq!(
            a6_outcome(&rows),
            A6Outcome::OutsideEnvelope,
            "row {index} beside the accepted ones"
        );
    }
}

#[test]
fn a6_blocks_and_memory_stay_hard_in_every_scenario() {
    for cores in [0.80, 1.05] {
        for index in 0..A6_ROWS {
            let mut rows = a6_rows([0.02, 0.07, 0.15, 0.30, cores, cores]);
            rows[index].blocks_within = false;
            assert_eq!(
                a6_outcome(&rows),
                A6Outcome::OutsideEnvelope,
                "blocks, row {index}, {cores}"
            );
            let mut rows = a6_rows([0.02, 0.07, 0.15, 0.30, cores, cores]);
            rows[index].memory_kib = 64 * 1024;
            assert_eq!(
                a6_outcome(&rows),
                A6Outcome::OutsideEnvelope,
                "memory, row {index}, {cores}"
            );
        }
    }
}

#[test]
fn a6_without_exactly_the_six_scenarios_is_outside_the_envelope() {
    let within = [0.02, 0.07, 0.15, 0.30, 0.64, 0.80];
    assert_eq!(a6_outcome(&[]), A6Outcome::OutsideEnvelope, "none");
    for index in 0..A6_ROWS {
        let mut rows = a6_rows(within);
        rows.remove(index);
        assert_eq!(
            a6_outcome(&rows),
            A6Outcome::OutsideEnvelope,
            "row {index} missing"
        );
    }
    let mut seven = a6_rows(within);
    seven.extend(a6_rows(within).into_iter().take(1));
    assert_eq!(a6_outcome(&seven), A6Outcome::OutsideEnvelope, "seven");
    // Six rows, but an accepted one is there twice, or under another name.
    for (from, to) in [(A6_AT_24, A6_ROW_64), (A6_AT_64, A6_ROW_24)] {
        for name in [to, "V5 another scenario"] {
            let mut rows = a6_rows(within);
            rows[from].name = name.to_string();
            assert_eq!(
                a6_outcome(&rows),
                A6Outcome::OutsideEnvelope,
                "row {from} named {name}"
            );
        }
    }
}

#[test]
fn a6_an_accepted_overrun_does_not_hide_another_criterion() {
    let run = |a6: A6Outcome, a2: bool| {
        let results = [
            ("A2 at 24 sources".to_string(), a2, String::new()),
            ("A6".to_string(), a6.passes_the_run(), String::new()),
        ];
        criteria_not_met(&results).join(", ")
    };
    let accepted = a6_with(A6_AT_24, 1.05);
    assert_eq!(accepted.word(), "NOT MET — OWNER RISK ACCEPTED");
    assert_eq!(run(accepted, true), "");
    assert_eq!(run(accepted, false), "A2 at 24 sources");
    let outside = a6_with(A6_AT_24, 1.2);
    assert_eq!(run(outside, true), "A6");
    assert_eq!(run(outside, false), "A2 at 24 sources, A6");
}
