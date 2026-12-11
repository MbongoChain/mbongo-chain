//! `--dev` and `--genesis` as a real node process sees them (S1-4,
//! RFC 0006 §1): which genesis it starts from, that it refuses before any
//! network start, and that a data directory stays bound to its genesis
//! across restarts.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use mbongo_core::genesis::DEV_GENESIS_FILE;
use mbongo_core::{chain_id, Genesis};
use mbongo_storage::{RocksDbStorage, Storage};

// Fixed and outside the Linux ephemeral range (scripts/check-harness-ports.mjs).
// Only `starts_and_restarts_on_its_own_genesis` binds them, one node at a time.
const RPC_PORT: u16 = 24944;
const REST_PORT: u16 = 24080;
const P2P_PORT: u16 = 24333;

/// The S1-4 marker: never written since schema 4; its presence refuses a
/// directory.
const MARKER: &str = "MBONGO_GENESIS";

/// The chain id the directory records (storage schema 4), read with the node
/// stopped.
fn stored_chain(data: &Path) -> String {
    let storage = RocksDbStorage::open(data).unwrap();
    let identity = storage.chain_identity().unwrap().expect("no chain identity");
    identity.chain_id.to_string()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "mbongo-genesis-start-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn node(args: &[&str], data: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mbongo-node"));
    cmd.args(args)
        .args(["--rpc-port", &RPC_PORT.to_string()])
        .args(["--rest-port", &REST_PORT.to_string()])
        .args(["--p2p-port", &P2P_PORT.to_string()])
        .args(["--p2p-host", "127.0.0.1", "--no-mdns"])
        .arg("--data-dir")
        .arg(data)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

/// A node that must refuse to start: it has to exit on its own.
fn refused(args: &[&str], data: &Path) -> Output {
    let mut child = node(args, data).spawn().unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(30) {
            child.kill().unwrap();
            let output = child.wait_with_output().unwrap();
            panic!(
                "the node kept running: {args:?}\n{}",
                String::from_utf8_lossy(&output.stdout)
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success(), "{args:?} succeeded");
    let stdout = String::from_utf8_lossy(&output.stdout);
    // Refused before the network: no P2P identity was ever created.
    assert!(
        !stdout.contains("PeerId:"),
        "{args:?} reached the network:\n{stdout}"
    );
    output
}

/// A node that must start: returns its banner, up to the P2P line, then
/// stops it.
fn started(args: &[&str], data: &Path) -> String {
    let (mut child, banner) = running(args, data);
    child.kill().unwrap();
    child.wait().unwrap();
    banner
}

/// A node that must start, left running, with its banner up to the P2P line.
fn running(args: &[&str], data: &Path) -> (Child, String) {
    let mut child = node(args, data).spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            // Read on when nobody listens any more: a node whose stdout is
            // closed panics at its next line, and gives its directory up.
            let _ = tx.send(line);
        }
    });
    let mut banner = String::new();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                banner.push_str(&line);
                banner.push('\n');
                if line.contains("PeerId:") {
                    break;
                }
            }
            Err(_) => {
                let _ = child.kill();
                let output = child.wait_with_output().unwrap();
                panic!(
                    "{args:?} did not start:\n{banner}\nstderr:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    }
    (child, banner)
}

/// Starts two nodes on one new directory at the same moment. Exactly one
/// may start; the other must refuse before the network. Returns which one
/// started, after stopping it.
fn race(contenders: [&[&str]; 2], data: &Path) -> usize {
    let mut children: Vec<Child> =
        contenders.iter().map(|a| node(a, data).spawn().unwrap()).collect();
    let (tx, rx) = mpsc::channel::<(usize, String)>();
    for (i, child) in children.iter_mut().enumerate() {
        let stdout = child.stdout.take().unwrap();
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send((i, line)).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    let stop_all = |children: &mut Vec<Child>| {
        for c in children.iter_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    };
    let mut lines: Vec<(usize, String)> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(60);
    let winner = loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok((i, line)) => {
                let started = line.contains("PeerId:");
                lines.push((i, line));
                if started {
                    break i;
                }
            }
            Err(_) => {
                stop_all(&mut children);
                panic!("neither node started: {lines:?}");
            }
        }
    };
    let loser = 1 - winner;
    let waited = Instant::now();
    let status = loop {
        if let Some(status) = children[loser].try_wait().unwrap() {
            break status;
        }
        if waited.elapsed() > Duration::from_secs(30) {
            stop_all(&mut children);
            panic!("both nodes ran on one directory: {lines:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(!status.success(), "the second node exited successfully");
    let mut stderr = String::new();
    children[loser].stderr.take().unwrap().read_to_string(&mut stderr).unwrap();
    stop_all(&mut children);
    // Both pipes are closed now: collect what is left.
    while let Ok(line) = rx.recv_timeout(Duration::from_secs(10)) {
        lines.push(line);
    }
    assert!(
        !lines.iter().any(|(i, l)| *i == loser && l.contains("PeerId:")),
        "the second node reached the network: {lines:?}"
    );
    assert!(stderr.contains("data directory"), "{stderr}");
    winner
}

fn line<'a>(banner: &'a str, label: &str) -> &'a str {
    banner
        .lines()
        .find_map(|l| l.trim_start().strip_prefix(label))
        .unwrap_or_else(|| panic!("no {label} line in:\n{banner}"))
        .trim()
}

/// A private network: the dev authority, one funded account, timestamp 7.
const PRIVATE_GENESIS: &str = "{\"allocations\":[{\"address\":\"7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e\",\"amount\":\"5\"}],\"authorities\":[\"b1c2c08e2e372f831ca40e2a6e442ddc18f1dc1b6e0b39a0a32b41d6e5541c15\"],\"name\":\"private-1\",\"schema\":\"mbongo-genesis:v1\",\"timestamp\":7}";

#[test]
fn starts_and_restarts_on_its_own_genesis() {
    let dir = scratch("start");
    let net = dir.join("private.json");
    std::fs::write(&net, PRIVATE_GENESIS).unwrap();
    let net_arg = net.to_str().unwrap();
    let dev_id = chain_id(DEV_GENESIS_FILE).to_string();
    let net_id = chain_id(PRIVATE_GENESIS.as_bytes()).to_string();
    assert_ne!(dev_id, net_id);

    // --dev on a new directory, then twice again on the same one.
    let dev_data = dir.join("dev");
    let banner = started(&["--dev"], &dev_data);
    assert_eq!(line(&banner, "Chain id:"), dev_id);
    assert!(
        line(&banner, "Data dir:").ends_with("(new chain)"),
        "{banner}"
    );
    assert_eq!(stored_chain(&dev_data), dev_id);
    assert!(!dev_data.join(MARKER).exists(), "no marker is written");
    for _ in 0..2 {
        let banner = started(&["--dev"], &dev_data);
        assert_eq!(line(&banner, "Chain id:"), dev_id);
        assert!(
            line(&banner, "Data dir:").ends_with("(existing chain)"),
            "{banner}"
        );
        assert_eq!(stored_chain(&dev_data), dev_id);
    }

    // --genesis on a new directory, and again.
    let net_data = dir.join("private");
    let banner = started(&["--genesis", net_arg], &net_data);
    assert_eq!(line(&banner, "Chain id:"), net_id);
    assert!(
        line(&banner, "Data dir:").ends_with("(new chain)"),
        "{banner}"
    );
    let banner = started(&["--genesis", net_arg], &net_data);
    assert!(
        line(&banner, "Data dir:").ends_with("(existing chain)"),
        "{banner}"
    );

    // The state each one was initialized with: the private network has its
    // allocation and none of the dev accounts.
    {
        let storage = RocksDbStorage::open(&net_data).unwrap();
        let private = Genesis::from_file_bytes(PRIVATE_GENESIS.as_bytes()).unwrap();
        let (address, amount) = private.allocations[0];
        assert_eq!(
            storage.get_account(&address).unwrap().unwrap().balance,
            amount
        );
        for (dev_address, _) in Genesis::dev().allocations {
            assert!(storage.get_account(&dev_address).unwrap().is_none());
        }
        assert_eq!(storage.get_latest_height().unwrap(), 0);
        let storage = RocksDbStorage::open(&dev_data).unwrap();
        for (address, amount) in Genesis::dev().allocations {
            assert_eq!(
                storage.get_account(&address).unwrap().unwrap().balance,
                amount
            );
        }
    }

    // A producer of the private network needs its authority key, from a
    // file (RFC 0006 §3, S1-7). Its genesis names the dev authority, so the
    // dev seed in a file is that key here.
    let key = dir.join("authority.key");
    std::fs::write(
        &key,
        hex::encode(mbongo_core::genesis::dev_authority_seed()),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let banner = started(
        &[
            "--genesis",
            net_arg,
            "--producer",
            "--producer-key-file",
            key.to_str().unwrap(),
        ],
        &net_data,
    );
    assert!(
        line(&banner, "Data dir:").ends_with("(existing chain)"),
        "{banner}"
    );

    // Each directory refuses the other genesis, and is left as it was.
    let out = refused(&["--genesis", net_arg], &dev_data);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&format!("belongs to chain {dev_id}")),
        "{stderr}"
    );
    let out = refused(&["--dev"], &net_data);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&format!("belongs to chain {net_id}")),
        "{stderr}"
    );
    assert_eq!(stored_chain(&dev_data), dev_id);
    // Still usable with the right one.
    let banner = started(&["--dev"], &dev_data);
    assert!(
        line(&banner, "Data dir:").ends_with("(existing chain)"),
        "{banner}"
    );

    // While a node runs on a directory, RocksDB's lock refuses a second
    // node on it, before the network, even with the same genesis.
    // The first node is stopped before any assertion, so a failure here
    // cannot leave it running.
    let (mut first, _) = running(&["--dev"], &dev_data);
    let out = refused(&["--dev"], &dev_data);
    let ended = first.try_wait().unwrap();
    first.kill().unwrap();
    first.wait().unwrap();
    assert!(ended.is_none(), "the first node ended by itself: {ended:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("storage error"), "{stderr}");
    // An engine failure (the lock), not a refusal of the directory's content.
    assert!(stderr.contains("Database error"), "{stderr}");
    assert!(!stderr.contains("Schema error"), "{stderr}");
    assert_eq!(stored_chain(&dev_data), dev_id);
    // The lock was the only obstacle: once released, the same start opens it.
    let banner = started(&["--dev"], &dev_data);
    assert!(
        line(&banner, "Data dir:").ends_with("(existing chain)"),
        "{banner}"
    );

    // Two nodes with different genesis files started at once on one new
    // directory: one chain, the winner's, and the other genesis refused
    // afterwards. Both launch orders.
    let dev_args: &[&str] = &["--dev"];
    let net_args: &[&str] = &["--genesis", net_arg];
    for round in 0..4 {
        let data = dir.join(format!("race-{round}"));
        let order = if round % 2 == 0 {
            [dev_args, net_args]
        } else {
            [net_args, dev_args]
        };
        let winner = race(order, &data);
        let (won, lost) = (order[winner], order[1 - winner]);
        let won_id = if won == dev_args { &dev_id } else { &net_id };
        eprintln!("race round {round}: {:?} started, {:?} refused", won, lost);
        assert_eq!(&stored_chain(&data), won_id, "round {round}");
        let out = refused(lost, &data);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(&format!("belongs to chain {won_id}")),
            "round {round}: {stderr}"
        );
        let banner = started(won, &data);
        assert!(
            line(&banner, "Data dir:").ends_with("(existing chain)"),
            "{banner}"
        );
    }

    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_genesis_source_is_required_and_exclusive() {
    let dir = scratch("flags");
    let data = dir.join("data");
    for args in [&[][..], &["--dev", "--genesis", "x.json"][..]] {
        let out = refused(args, &data);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(!data.exists(), "{args:?} created the data directory");
    }
    let out = refused(&["--chain", "dev"], &data);
    assert!(String::from_utf8_lossy(&out.stderr).contains("--chain"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_invalid_or_missing_genesis_file_stops_the_node_first() {
    let dir = scratch("invalid");
    let data = dir.join("data");
    let cases = [
        ("missing.json", None, "cannot read genesis file"),
        ("newline.json", Some(format!("{PRIVATE_GENESIS}\n")), "invalid genesis file"),
        ("spaces.json", Some(PRIVATE_GENESIS.replace("\":", "\": ")), "invalid genesis file"),
        ("two-authorities.json", Some(PRIVATE_GENESIS.replace(
            "[\"b1c2c08e2e372f831ca40e2a6e442ddc18f1dc1b6e0b39a0a32b41d6e5541c15\"]",
            "[\"b1c2c08e2e372f831ca40e2a6e442ddc18f1dc1b6e0b39a0a32b41d6e5541c15\",\"b1c2c08e2e372f831ca40e2a6e442ddc18f1dc1b6e0b39a0a32b41d6e5541c15\"]",
        )), "invalid genesis file"),
        ("empty.json", Some(String::new()), "invalid genesis file"),
    ];
    assert_eq!(cases.len(), 5);
    for (name, content, expected) in cases {
        let path = dir.join(name);
        if let Some(content) = content {
            std::fs::write(&path, content).unwrap();
        }
        let out = refused(&["--genesis", path.to_str().unwrap()], &data);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(expected), "{name}: {stderr}");
        assert!(!data.exists(), "{name}: the data directory was created");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn earlier_directories_are_refused_unchanged() {
    // Storage schema 4 (S1-8): a directory of an earlier version is refused,
    // never migrated. Every file but RocksDB's info logs stays byte for byte.
    let snapshot = |d: &Path| -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file())
            .filter(|p| !p.file_name().unwrap().to_string_lossy().starts_with("LOG"))
            .map(|p| {
                (
                    p.file_name().unwrap().to_string_lossy().into_owned(),
                    std::fs::read(&p).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    };
    let dir = scratch("earlier");

    // Schema 3, as a v0.4 node or this node before S1-8 left it: a chain,
    // stamp 3, no identity.
    let data = dir.join("schema3");
    {
        let storage = RocksDbStorage::open(&data).unwrap();
        storage.put_block_height_index(0, mbongo_core::Hash([1u8; 32])).unwrap();
    }
    {
        let names = rocksdb::DB::list_cf(&rocksdb::Options::default(), &data).unwrap();
        let db = rocksdb::DB::open_cf(&rocksdb::Options::default(), &data, &names).unwrap();
        let meta = db.cf_handle("meta").unwrap();
        db.put_cf(&meta, b"schema_version", 3u32.to_be_bytes()).unwrap();
    }
    let before = snapshot(&data);
    let out = refused(&["--dev"], &data);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("storage schema 3"), "{stderr}");
    assert!(stderr.contains("not migrated"), "{stderr}");
    assert_eq!(snapshot(&data), before);

    // The same directory with the S1-4 marker beside it: refused before the
    // database is opened, whatever the marker says.
    std::fs::write(
        data.join(MARKER),
        b"mbongo-genesis-marker:v1
",
    )
    .unwrap();
    let before = snapshot(&data);
    let out = refused(&["--dev"], &data);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("MBONGO_GENESIS"), "{stderr}");
    assert!(stderr.contains("storage schema 3"), "{stderr}");
    assert_eq!(snapshot(&data), before);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_producer_key_is_checked_against_the_genesis_before_anything_starts() {
    // RFC 0006 §3 (S1-7): outside --dev, --producer needs the authority key
    // from --producer-key-file; --dev takes the public dev key and refuses a
    // file. Every refusal comes before the data directory is created.
    let dir = scratch("producer-key");
    let data = dir.join("data");
    let net = dir.join("private.json");
    std::fs::write(&net, PRIVATE_GENESIS).unwrap();
    let net = net.to_str().unwrap().to_string();
    // Every key file is written with mode 600, as the node requires on Unix,
    // so that each case reaches the check it is about. The mode check itself
    // is the last case, Unix only.
    let write_key = |name: &str, contents: &str| {
        let path = dir.join(name);
        std::fs::write(&path, contents).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        path.to_str().unwrap().to_string()
    };
    let authority = write_key(
        "authority.key",
        &hex::encode(mbongo_core::genesis::dev_authority_seed()),
    );
    let intruder = write_key("intruder.key", &hex::encode([0x11u8; 32]));
    let malformed = write_key("malformed.key", "not a key");

    let cases: [(&[&str], &str); 6] = [
        (
            &["--genesis", &net, "--producer"],
            "--producer needs --producer-key-file",
        ),
        (
            &[
                "--genesis",
                &net,
                "--producer",
                "--producer-key-file",
                &intruder,
            ],
            "is not the authority",
        ),
        (
            &[
                "--genesis",
                &net,
                "--producer",
                "--producer-key-file",
                &malformed,
            ],
            "expected 64 hex characters",
        ),
        (
            &["--genesis", &net, "--producer-key-file", &authority],
            "only used with --producer",
        ),
        (
            &["--dev", "--producer", "--producer-key-file", &authority],
            "cannot be used with --dev",
        ),
        (
            &["--dev", "--producer-key-file", &authority],
            "cannot be used with --dev",
        ),
    ];
    for (args, expected) in cases {
        let out = refused(args, &data);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
        assert!(!data.exists(), "{args:?} created the data directory");
    }

    // The mode check (Unix): the authority's own, well-formed key in a file
    // others can read is refused, before its contents are read.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let readable = write_key(
            "readable.key",
            &hex::encode(mbongo_core::genesis::dev_authority_seed()),
        );
        std::fs::set_permissions(&readable, std::fs::Permissions::from_mode(0o644)).unwrap();
        let args: [&str; 5] = [
            "--genesis",
            &net,
            "--producer",
            "--producer-key-file",
            &readable,
        ];
        let out = refused(&args, &data);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("readable by others, expected mode 600"),
            "{args:?}: {stderr}"
        );
        assert!(!data.exists(), "{args:?} created the data directory");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn producer_start_alone_is_refused_unless_an_authority_names_its_local_height() {
    // RFC 0006 §3 (S1-10): --producer-start-alone is refused with --dev,
    // without --producer, and with a value other than the local height. The
    // first two are refused before the data directory is created; all of
    // them before the network.
    let dir = scratch("start-alone");
    let data = dir.join("data");
    let net = dir.join("private.json");
    std::fs::write(&net, PRIVATE_GENESIS).unwrap();
    let net = net.to_str().unwrap().to_string();
    let key = dir.join("authority.key");
    std::fs::write(
        &key,
        hex::encode(mbongo_core::genesis::dev_authority_seed()),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let key = key.to_str().unwrap().to_string();

    let flags: [(&[&str], &str); 2] = [
        (
            &["--dev", "--producer", "--producer-start-alone", "0"],
            "--producer-start-alone cannot be used with --dev",
        ),
        (
            &["--genesis", &net, "--producer-start-alone", "0"],
            "--producer-start-alone is only used with --producer",
        ),
    ];
    for (args, expected) in flags {
        let out = refused(args, &data);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
        assert!(!data.exists(), "{args:?} created the data directory");
    }

    // A new directory is at height 0: any other value is refused, and the
    // genesis is not written.
    for value in ["5", "1"] {
        let args = [
            "--genesis",
            &net,
            "--producer",
            "--producer-key-file",
            &key,
            "--producer-start-alone",
            value,
        ];
        let out = refused(&args, &data);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(&format!(
                "--producer-start-alone {value} does not match the local height 0"
            )),
            "{args:?}: {stderr}"
        );
        let storage = RocksDbStorage::open(&data).unwrap();
        assert!(
            storage.get_block_by_height(0).unwrap().is_none(),
            "the genesis was written"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
