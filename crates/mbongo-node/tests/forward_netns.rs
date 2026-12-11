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
        let mut all = vec![env!("CARGO_BIN_EXE_mbongo-node"), "--genesis", &genesis];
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
    assert_eq!(a.refused(&account.transfer()), "not_authorized");
    let tx = account.transfer();
    b.admitted(&tx);
    included.push(hash_of(&tx));
    account.nonce += 1;
    let both = [("follower-a", &a_print), ("follower-b", &b_print)];
    list(&dir, &both);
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
        return hold(&target, &from, seconds).await;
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

/// Holds as many connections as the target allows from each source, sending
/// nothing, and opens each again when the target closes it.
async fn hold(target: &str, from: &str, seconds: u64) {
    use tokio::io::AsyncReadExt;
    let end = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut tasks = Vec::new();
    for source in from.split(',') {
        for _ in 0..64 {
            let target: std::net::SocketAddr = target.parse().unwrap();
            let source: std::net::SocketAddr = format!("{source}:0").parse().unwrap();
            tasks.push(tokio::spawn(async move {
                while tokio::time::Instant::now() < end {
                    let socket = tokio::net::TcpSocket::new_v4().unwrap();
                    if socket.bind(source).is_ok() {
                        if let Ok(mut stream) = socket.connect(target).await {
                            let _ = tokio::time::timeout_at(end, stream.read_u8()).await;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }));
        }
    }
    for task in tasks {
        task.await.unwrap();
    }
}
