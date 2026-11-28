//! An authority outside `--dev` restarting among its followers (RFC 0006
//! §3, plan S1-10).
//!
//! One authority and two followers on a private genesis, over loopback:
//!
//! 1. the authority starts alone (`--producer-start-alone 0`) and the
//!    followers join it, one by an address without `/p2p/`, the other by its
//!    stable peer id (`--node-key-file`);
//! 2. it restarts: the followers redial, it waits for the catch-up period,
//!    then resumes with no operator action;
//! 3. it restarts from an older copy of its directory, behind its followers:
//!    it syncs the blocks it lost from them before producing above them.
//!
//! Throughout, no height ever holds two blocks: every node holds the same
//! block at every height.
//!
//! Node output goes to files in the scratch directory, never to an unread
//! pipe, and every node is killed when the test ends, passing or not.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use reqwest::Client;
use serde_json::{json, Value};
use tokio::process::{Child, Command};
use tokio::time::{sleep, Instant};

/// The genesis of `genesis_startup`: its authority is the dev authority key.
const PRIVATE_GENESIS: &str = "{\"allocations\":[{\"address\":\"7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e\",\"amount\":\"5\"}],\"authorities\":[\"b1c2c08e2e372f831ca40e2a6e442ddc18f1dc1b6e0b39a0a32b41d6e5541c15\"],\"name\":\"private-1\",\"schema\":\"mbongo-genesis:v1\",\"timestamp\":7}";

/// Ports of this test only.
const AUTHORITY: Ports = Ports {
    rpc: 27944,
    rest: 27080,
    p2p: 27333,
};
const FOLLOWER_A: Ports = Ports {
    rpc: 27945,
    rest: 27081,
    p2p: 27334,
};
const FOLLOWER_B: Ports = Ports {
    rpc: 27946,
    rest: 27082,
    p2p: 27335,
};

/// The catch-up period, and less than it: a node that waits produces
/// nothing for at least this long after a start.
const QUIET: Duration = Duration::from_secs(25);

#[derive(Clone, Copy)]
struct Ports {
    rpc: u16,
    rest: u16,
    p2p: u16,
}

struct Setup {
    dir: PathBuf,
    genesis: String,
    authority_key: String,
    node_key: String,
}

fn secret_file(path: &Path, seed: [u8; 32]) -> String {
    std::fs::write(path, hex::encode(seed)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    path.to_str().unwrap().to_string()
}

impl Setup {
    fn new() -> Self {
        let dir =
            std::env::temp_dir().join(format!("mbongo-producer-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let genesis = dir.join("private.json");
        std::fs::write(&genesis, PRIVATE_GENESIS).unwrap();
        Self {
            genesis: genesis.to_str().unwrap().to_string(),
            authority_key: secret_file(
                &dir.join("authority.key"),
                mbongo_core::genesis::dev_authority_seed(),
            ),
            node_key: secret_file(&dir.join("node.key"), [0x42u8; 32]),
            dir,
        }
    }

    /// Starts a node; `run` names its output file, so each start keeps its own.
    fn start(&self, name: &str, run: u32, ports: Ports, extra: &[&str]) -> Child {
        let out = File::create(self.dir.join(format!("{name}-{run}.out"))).unwrap();
        let err = File::create(self.dir.join(format!("{name}-{run}.err"))).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mbongo-node"));
        cmd.args(["--genesis", &self.genesis])
            .args(["--rpc-port", &ports.rpc.to_string()])
            .args(["--rest-port", &ports.rest.to_string()])
            .args(["--p2p-port", &ports.p2p.to_string()])
            .args(["--p2p-host", "127.0.0.1", "--no-mdns"])
            .arg("--data-dir")
            .arg(self.dir.join(name))
            .args(extra)
            .stdout(Stdio::from(out))
            .stderr(Stdio::from(err))
            .kill_on_drop(true);
        cmd.spawn().unwrap()
    }

    fn start_authority(&self, run: u32, extra: &[&str]) -> Child {
        let mut args = vec![
            "--producer",
            "--producer-key-file",
            &self.authority_key,
            "--node-key-file",
            &self.node_key,
            "--block-time",
            "1",
        ];
        args.extend_from_slice(extra);
        self.start("authority", run, AUTHORITY, &args)
    }

    /// The authority's peer id, from its banner.
    async fn authority_peer_id(&self) -> String {
        let path = self.dir.join("authority-1.out");
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            if let Some(line) = text.lines().find(|l| l.trim_start().starts_with("PeerId:")) {
                return line.split(':').nth(1).unwrap().trim().to_string();
            }
            sleep(Duration::from_millis(100)).await;
        }
        panic!("the authority printed no peer id");
    }

    fn copy_authority_dir(&self, to: &str) {
        copy_dir(&self.dir.join("authority"), &self.dir.join(to));
    }

    fn restore_authority_dir(&self, from: &str) {
        std::fs::remove_dir_all(self.dir.join("authority")).unwrap();
        copy_dir(&self.dir.join(from), &self.dir.join("authority"));
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

async fn rpc(client: &Client, port: u16, method: &str, params: Option<Value>) -> Option<Value> {
    let mut body = json!({"jsonrpc": "2.0", "method": method, "id": 1});
    if let Some(params) = params {
        body["params"] = params;
    }
    let resp = client
        .post(format!("http://127.0.0.1:{port}/rpc"))
        .json(&body)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .ok()?;
    let value: Value = resp.json().await.ok()?;
    value.get("result").cloned()
}

async fn height(client: &Client, ports: Ports) -> Option<u64> {
    rpc(client, ports.rpc, "get_block_height", None).await?.as_u64()
}

async fn block(client: &Client, ports: Ports, h: u64) -> Option<Value> {
    rpc(
        client,
        ports.rpc,
        "get_block_by_height",
        Some(json!({"height": h})),
    )
    .await
}

/// Waits until every node is at `at_least` or above with the same tip, and
/// returns that height.
async fn converged(client: &Client, at_least: u64, within: Duration) -> u64 {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        let heights = [
            height(client, AUTHORITY).await,
            height(client, FOLLOWER_A).await,
            height(client, FOLLOWER_B).await,
        ];
        if let [Some(a), Some(b), Some(c)] = heights {
            if a >= at_least && a == b && b == c {
                let tips = [
                    block(client, AUTHORITY, a).await,
                    block(client, FOLLOWER_A, a).await,
                    block(client, FOLLOWER_B, a).await,
                ];
                if tips[0].is_some() && tips[0] == tips[1] && tips[1] == tips[2] {
                    return a;
                }
            }
        }
        sleep(Duration::from_millis(250)).await;
    }
    panic!("the nodes did not converge at {at_least} or above within {within:?}");
}

/// After a start, the authority's height stays what it reopened at for
/// `QUIET`: it produces nothing while it waits to catch up. Returns that
/// height.
async fn produces_nothing_while_waiting(client: &Client) -> u64 {
    let started = Instant::now();
    let reopened = loop {
        if let Some(h) = height(client, AUTHORITY).await {
            break h;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the authority's RPC never came up"
        );
        sleep(Duration::from_millis(100)).await;
    };
    while started.elapsed() < QUIET {
        if let Some(h) = height(client, AUTHORITY).await {
            assert!(
                h <= reopened,
                "the authority produced while it had to wait: {h} > {reopened}"
            );
        }
        sleep(Duration::from_millis(500)).await;
    }
    reopened
}

/// Every node holds the same block at every height up to `to`.
async fn one_block_per_height(client: &Client, to: u64) {
    for h in 1..=to {
        let blocks = [
            block(client, AUTHORITY, h).await,
            block(client, FOLLOWER_A, h).await,
            block(client, FOLLOWER_B, h).await,
        ];
        assert!(blocks[0].is_some(), "no block at height {h}");
        assert!(
            blocks[0] == blocks[1] && blocks[1] == blocks[2],
            "two blocks at height {h}"
        );
    }
}

async fn stop(mut child: Child) {
    child.kill().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_authority_restarts_among_its_followers_with_one_block_per_height() {
    let setup = Setup::new();
    let client = Client::new();

    // 1. The authority starts alone, then its followers join it.
    let authority = setup.start_authority(1, &["--producer-start-alone", "0"]);
    let peer_id = setup.authority_peer_id().await;
    let plain = format!("/ip4/127.0.0.1/tcp/{}", AUTHORITY.p2p);
    let with_id = format!("{plain}/p2p/{peer_id}");
    let follower_a = setup.start("follower-a", 1, FOLLOWER_A, &["--bootnodes", &plain]);
    let follower_b = setup.start("follower-b", 1, FOLLOWER_B, &["--bootnodes", &with_id]);
    converged(&client, 3, Duration::from_secs(120)).await;

    // 2. A restart: the followers redial, the authority waits, then resumes.
    stop(authority).await;
    setup.copy_authority_dir("authority-copy");
    let authority = setup.start_authority(2, &[]);
    let reopened = produces_nothing_while_waiting(&client).await;
    let second = converged(&client, reopened + 2, Duration::from_secs(120)).await;

    // 3. A restart from the older copy, behind its followers: it catches up
    // from them before producing above them.
    stop(authority).await;
    setup.restore_authority_dir("authority-copy");
    let authority = setup.start_authority(3, &[]);
    let last = converged(&client, second + 2, Duration::from_secs(150)).await;
    one_block_per_height(&client, last).await;

    stop(authority).await;
    stop(follower_a).await;
    stop(follower_b).await;
    let _ = std::fs::remove_dir_all(&setup.dir);
}
