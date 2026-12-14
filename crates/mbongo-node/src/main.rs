//! Mbongo Chain full node binary.
//!
//! This is the main entry point for running a Mbongo Chain node.
//! Supports multiple modes:
//! - Full node (sync entire blockchain)
//! - Validator node (participate in consensus)
//! - Compute provider node (execute AI/ML workloads)
//!
//! # Usage
//!
//! ```bash
//! # Run a development node, on the built-in dev genesis
//! mbongo-node --dev
//!
//! # Run a node of another network, defined by its genesis file
//! mbongo-node --genesis network.json --bootnodes /ip4/.../p2p/...
//! ```
//!
//! Exactly one of `--dev` and `--genesis` is required (RFC 0006 §1). The
//! genesis is validated, and the data directory checked against it
//! (`genesis_dir`), before storage, P2P or RPC start.

#[cfg(feature = "alloc-stats")]
mod alloc_stats;
mod backend;
mod forward_config;
#[cfg(test)]
mod forward_fixtures;
mod forward_listener;
mod genesis_dir;
mod mempool;
mod producer_key;
mod sync_service;
mod sync_tracker;

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use clap::Parser;

use backend::forwarder::Forwarder;
use backend::NodeBackend;
use forward_config::{ListenerConfig, ProducerEndpoint};
use mbongo_network::{
    InboundBlock, P2PNode, RpcBackend, SyncCommand, SyncEvent, SyncResponse, MAX_RANGE,
};
use sync_tracker::{BatchOutcome, SyncTracker};

#[derive(Parser, Debug)]
#[command(name = "mbongo-node")]
#[command(author = "Mbongo Chain Contributors")]
#[command(version = env!("CARGO_PKG_VERSION"))]
#[command(about = "Mbongo Chain full node", long_about = None)]
struct Args {
    #[command(flatten)]
    genesis: GenesisSource,

    /// Enable validator mode
    #[arg(long)]
    validator: bool,

    /// Enable compute provider mode
    #[arg(long)]
    provider: bool,

    /// Validator name (if running as validator)
    #[arg(long)]
    name: Option<String>,

    /// RPC port
    #[arg(long, default_value = "9944")]
    rpc_port: u16,

    /// RPC bind host (IP literal; 0.0.0.0 exposes it on all interfaces)
    #[arg(long, default_value = "127.0.0.1")]
    rpc_host: String,

    /// REST API port
    #[arg(long, default_value = "8080")]
    rest_port: u16,

    /// REST bind host (IP literal; 0.0.0.0 exposes it on all interfaces)
    #[arg(long, default_value = "127.0.0.1")]
    rest_host: String,

    /// P2P port
    #[arg(long, default_value = "30333")]
    p2p_port: u16,

    /// P2P bind host (IPv4 literal). The default listens on all interfaces,
    /// as multi-host and container devnets need; a single-host deployment
    /// passes 127.0.0.1 so no other host can reach the P2P port.
    #[arg(long, default_value = "0.0.0.0")]
    p2p_host: std::net::Ipv4Addr,

    /// Disable mDNS local peer discovery. By default the node advertises
    /// itself and auto-dials peers found by mDNS on every interface, whatever
    /// --p2p-host says; a loopback-only deployment passes this flag and
    /// reaches its peers through --bootnodes only.
    #[arg(long)]
    no_mdns: bool,

    /// Most transactions this node holds pending (1 to 65536)
    #[arg(long, default_value_t = mempool::DEFAULT_MAX_PENDING)]
    mempool_max_pending: usize,

    /// Seconds a transaction may stay pending before it is evicted
    #[arg(long, default_value_t = mempool::DEFAULT_TTL_SECS)]
    mempool_ttl_secs: u64,

    /// File holding this node's P2P identity: a 32-byte seed as 64 hex
    /// characters. Without it, the peer id changes at each start. Not an
    /// authority or account key.
    #[arg(long)]
    node_key_file: Option<std::path::PathBuf>,

    /// Bootnodes (multiaddr format). They are redialed whenever they are not
    /// connected, with a bounded backoff
    #[arg(long)]
    bootnodes: Vec<String>,

    /// Enable automatic block production. Outside --dev it needs
    /// --producer-key-file, and the key must be the genesis authority
    #[arg(long)]
    producer: bool,

    /// File holding the authority's block-signing key: a 32-byte Ed25519
    /// seed as 64 hex characters. Only with --producer, never with --dev,
    /// which signs with the public dev authority key
    #[arg(long, value_name = "FILE")]
    producer_key_file: Option<std::path::PathBuf>,

    /// Start producing without waiting for a peer to answer (RFC 0006 §3).
    /// The value must equal the local height, or the node refuses to start.
    /// Only with --producer, never with --dev. It belongs on a command line,
    /// never in a configuration
    #[arg(long, value_name = "HEIGHT")]
    producer_start_alone: Option<u64>,

    /// The producer's JSON-RPC, where this node sends the transactions it is
    /// given: http://<loopback address>:<port>/rpc. Without it, a node that is
    /// not the producer refuses submissions. Never with --producer. Loopback
    /// only: the producer's RPC has no authentication
    #[arg(long, value_name = "URL", group = "route")]
    producer_rpc_url: Option<String>,

    /// The producer on another host: a mbongo-producer-endpoint-v1 file, with
    /// its address and the certificates of both sides. Instead of
    /// --producer-rpc-url, and never with --producer
    #[arg(long, value_name = "FILE", group = "route")]
    producer_endpoint: Option<std::path::PathBuf>,

    /// Take transactions from the nodes that a mbongo-forward-listener-v1 file
    /// lists, over TLS with a certificate on each side. Only with --producer
    #[arg(long, value_name = "FILE")]
    forward_listener: Option<std::path::PathBuf>,

    /// Longest time one forwarded transaction may take, in milliseconds
    /// (100 to 60000)
    #[arg(
        long,
        value_name = "MS",
        default_value_t = 5000,
        requires = "route",
        value_parser = clap::value_parser!(u64).range(100..=60_000)
    )]
    forward_timeout_ms: u64,

    /// Block production interval in seconds (only used with --producer)
    #[arg(long, default_value = "5")]
    block_time: u64,

    /// Data directory for storage (default: "data")
    #[arg(long, default_value = "data")]
    data_dir: String,
}

/// Which genesis the node runs: exactly one of the two (RFC 0006 §1). There
/// is no default, so a node never falls back to the dev genesis.
#[derive(clap::Args, Debug)]
#[group(required = true, multiple = false)]
struct GenesisSource {
    /// Run on the built-in dev genesis: public test keys only
    #[arg(long)]
    dev: bool,

    /// Run on the network defined by this genesis file (mbongo-genesis:v1)
    #[arg(long, value_name = "FILE")]
    genesis: Option<std::path::PathBuf>,
}

impl GenesisSource {
    fn load(&self) -> Result<genesis_dir::SelectedGenesis, String> {
        match (&self.genesis, self.dev) {
            (Some(path), false) => genesis_dir::SelectedGenesis::from_file(path),
            (None, true) => Ok(genesis_dir::SelectedGenesis::dev()),
            // clap enforces the group; this keeps the code total.
            _ => Err("exactly one of --dev and --genesis is required".to_string()),
        }
    }
}

/// Resolves a bind address from a host string and a port.
///
/// The host must be a literal IP address: `127.0.0.1` keeps the service
/// loopback-only (the default, unchanged behaviour), `0.0.0.0` accepts
/// connections from other hosts, which is what running inside a container
/// requires. Names are deliberately not resolved: a bind address must be
/// unambiguous.
fn resolve_bind_addr(host: &str, port: u16, flag: &str) -> Result<SocketAddr, String> {
    let ip: IpAddr = host.parse().map_err(|_| {
        format!("invalid {flag} value {host:?}: expected an IP literal, e.g. 127.0.0.1 or 0.0.0.0")
    })?;
    Ok(SocketAddr::new(ip, port))
}

/// Outside --dev, a producer keeps its ordinary RPC on this host: that RPC has
/// no authentication, and serves `produce_block`.
fn check_producer_rpc(args: &Args, rpc: SocketAddr) -> Result<(), String> {
    if args.producer && !args.genesis.dev && !rpc.ip().is_loopback() {
        return Err(
            "--producer needs a loopback --rpc-host outside --dev: its RPC has no authentication \
             and can produce blocks. Followers use --forward-listener"
                .to_string(),
        );
    }
    Ok(())
}

/// The route to the producer that the flags name, for a node of `chain_id`,
/// and what its operator should know. Its TLS key may be none of `chain_keys`.
fn producer_route(
    args: &Args,
    chain_id: mbongo_core::ChainId,
    chain_keys: &[[u8; 32]],
) -> Result<Option<(Forwarder, Vec<String>)>, String> {
    if args.producer && (args.producer_rpc_url.is_some() || args.producer_endpoint.is_some()) {
        return Err(
            "--producer-rpc-url and --producer-endpoint cannot be used with --producer, which \
             admits transactions itself"
                .to_string(),
        );
    }
    let timeout = std::time::Duration::from_millis(args.forward_timeout_ms);
    match (&args.producer_rpc_url, &args.producer_endpoint) {
        (None, None) => Ok(None),
        (Some(url), None) => {
            Forwarder::loopback(url, timeout, chain_id).map(|route| Some((route, Vec::new())))
        }
        (None, Some(file)) => {
            let endpoint = ProducerEndpoint::load(file, chain_keys)
                .map_err(|e| format!("--producer-endpoint {e}"))?;
            let mut notes = vec![
                format!("with certificate {}", endpoint.fingerprint),
                format!(
                    "over at most {} kept connections",
                    backend::forwarder::MAX_SECURE_CONNECTIONS
                ),
            ];
            notes.extend(endpoint.notice.clone());
            Forwarder::secure(endpoint.url, endpoint.tls, timeout, chain_id)
                .map(|route| Some((route, notes)))
        }
        // clap enforces the group; this keeps the code total.
        (Some(_), Some(_)) => {
            Err("--producer-rpc-url and --producer-endpoint exclude each other".to_string())
        }
    }
}

/// The producer's forward listener, if the flags ask for one.
fn forward_listener_config(
    args: &Args,
    chain_keys: &[[u8; 32]],
) -> Result<Option<ListenerConfig>, String> {
    let Some(file) = &args.forward_listener else {
        return Ok(None);
    };
    if !args.producer {
        return Err("--forward-listener is only used with --producer".to_string());
    }
    ListenerConfig::load(file, chain_keys)
        .map(Some)
        .map_err(|e| format!("--forward-listener {e}"))
}

/// The protocol lock this binary implements (informational; see the lock).
const PROTOCOL_AUTHORITY: &str = "PROTOCOL_LOCK_v0.4";

/// How often expired transactions are swept when no block commits.
const MEMPOOL_SWEEP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);
/// The RPC contract this binary serves (informational).
const RPC_AUTHORITY: &str = "rpc_v0.3";
/// The on-disk schema this binary writes (informational; the storage layer
/// is the authority and stamps it itself).
const STORAGE_SCHEMA: u32 = 4;

/// Diagnostic builds count every heap allocation (S3 A2.2a, `alloc-stats`).
#[cfg(feature = "alloc-stats")]
#[global_allocator]
static ALLOCATOR: alloc_stats::Counting = alloc_stats::Counting;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The same RUST_LOG configuration as `env_logger::init()`, wrapped so that
    // libp2p's per-stream capacity warning is counted instead of written once
    // per refused stream (S3 A2.5). Every other record is unchanged.
    let logger = env_logger::Builder::from_default_env().build();
    let max = logger.filter();
    mbongo_network::capacity_log::install(logger, max)?;

    // Diagnostic builds only (S3 A2.2a): live heap bytes next to the kernel's
    // view of this process, every few seconds.
    #[cfg(feature = "alloc-stats")]
    tokio::spawn(async {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            tick.tick().await;
            let memory = mbongo_network::proc_memory::ProcessMemory::read().unwrap_or_default();
            log::info!("alloc-stats: {} {memory}", alloc_stats::snapshot());
        }
    });

    // Diagnostic builds on Linux GNU only (S3 A2.2c attribution): on SIGUSR1,
    // report memory as Rust, glibc and the kernel see it, trim glibc once, and
    // report again. Sent once by the test harness, never periodic.
    #[cfg(all(feature = "alloc-stats", target_os = "linux", target_env = "gnu"))]
    tokio::spawn(async {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::user_defined1()) {
            Ok(mut usr1) => {
                while usr1.recv().await.is_some() {
                    alloc_stats::glibc::trim_and_report();
                }
            }
            Err(e) => log::warn!("malloc-diag: no SIGUSR1 handler: {e}"),
        }
    });

    let args = Args::parse();

    // Resolve bind addresses up front so an invalid host fails before any
    // storage or network side effect happens.
    let rpc_addr = resolve_bind_addr(&args.rpc_host, args.rpc_port, "--rpc-host")?;
    let rest_addr = resolve_bind_addr(&args.rest_host, args.rest_port, "--rest-host")?;
    // The genesis is read and validated before anything else happens: an
    // invalid or missing file stops the node with no side effect.
    let selected = args.genesis.load()?;
    // The producer key is checked against the genesis authority before
    // anything is opened (RFC 0006 §3): a node that may not sign never starts.
    let producer_seed = producer_key::producer_seed(
        &producer_key::ProducerFlags {
            producer: args.producer,
            dev: args.genesis.dev,
            key_file: args.producer_key_file.as_deref(),
        },
        &selected.genesis,
    )?;
    // Refused before anything is opened; its height is checked once the
    // directory is (RFC 0006 §3).
    if args.producer_start_alone.is_some() {
        if args.genesis.dev {
            return Err(
                "--producer-start-alone cannot be used with --dev, which does not wait \
                        for peers"
                    .into(),
            );
        }
        if !args.producer {
            return Err("--producer-start-alone is only used with --producer".into());
        }
    }

    check_producer_rpc(&args, rpc_addr)?;

    let node_identity =
        args.node_key_file.as_deref().map(mbongo_network::load_node_key).transpose()?;

    // The TLS key of forwarding is for that alone: it may be neither the
    // network's authority nor this node's P2P identity.
    let mut chain_keys = vec![selected.genesis.authority().0];
    if let Some(key) = node_identity.as_ref().and_then(|k| k.public().try_into_ed25519().ok()) {
        chain_keys.push(key.to_bytes());
    }
    // A wrong route to the producer, or a wrong listener, stops the node before
    // any data is opened.
    let route = producer_route(&args, selected.genesis.chain_id, &chain_keys)?;
    let forward_listener = match forward_listener_config(&args, &chain_keys)? {
        Some(config) => {
            let socket = tokio::net::TcpListener::bind(config.listen)
                .await
                .map_err(|e| format!("--forward-listener: cannot use {}: {e}", config.listen))?;
            Some((socket, config))
        }
        None => None,
    };

    println!("Starting Mbongo Chain node...");
    // Operator version visibility (not a protocol field, not negotiated):
    // the authority this binary implements. See
    // docs/specs/PROTOCOL_LOCK_v0.4.md and docs/runbooks/DEVNET_V0.4_OPERATIONS.md.
    println!("  Protocol: {PROTOCOL_AUTHORITY} ({RPC_AUTHORITY}, storage schema {STORAGE_SCHEMA})");
    println!("  Genesis:  {}", selected.source);
    println!("  Chain id: {}", selected.genesis.chain_id);
    println!("  RPC:      http://{rpc_addr}");
    println!("  REST:     http://{rest_addr}");
    println!("  P2P:      0.0.0.0:{}", args.p2p_port);
    match &route {
        Some((route, notes)) => {
            println!("  Forward:  transactions go to {}", route.target());
            for note in notes {
                println!("            {note}");
            }
        }
        None if args.producer => {}
        None => println!("  Forward:  none, submitted transactions are refused"),
    }

    if let Some((_, config)) = &forward_listener {
        println!(
            "  Forward:  from {} listed nodes, on {}",
            config.followers, config.listen
        );
        println!("            with certificate {}", config.fingerprint);
        let limits = forward_listener::Limits::default();
        println!(
            "            at most {} connections: {} before authorization, {} after",
            limits.connections(),
            limits.pending,
            limits.established
        );
        if let Some(notice) = &config.notice {
            println!("            {notice}");
        }
    }

    if let Some(name) = &args.name {
        println!("  Name:     {name}");
    }

    let mempool_config =
        mempool::MempoolConfig::new(args.mempool_max_pending, args.mempool_ttl_secs)?;

    // The data directory must be new, an interrupted initialization of this
    // genesis, or this chain; anything else is refused unopened.
    let (storage, opened) = genesis_dir::open(std::path::Path::new(&args.data_dir), &selected)
        .map_err(|e| format!("data directory {}: {e}", args.data_dir))?;

    // The local height before the genesis is written: 0 for a new or resumed
    // directory. `--producer-start-alone` must name it, so a value left in a
    // configuration stops matching once the chain advances (RFC 0006 §3).
    if let Some(alone) = args.producer_start_alone {
        let local = match opened {
            genesis_dir::Opened::Reopened => {
                mbongo_storage::Storage::get_latest_height(&storage)
                    .map_err(|e| format!("data directory {}: {e}", args.data_dir))?
            }
            genesis_dir::Opened::Created | genesis_dir::Opened::Resumed => 0,
        };
        if alone != local {
            return Err(format!(
                "--producer-start-alone {alone} does not match the local height {local}: \
                 refusing to start"
            )
            .into());
        }
    }

    let mut backend = NodeBackend::with_mempool_config(storage, args.producer, mempool_config);
    if let Some(seed) = &producer_seed {
        backend.set_producer_key(seed);
    }
    if let Some((route, _)) = route {
        backend.set_forwarder(route);
    }
    // An authority outside --dev waits to catch up, and stops on a signed
    // block above its tip (RFC 0006 §3). --dev does neither.
    if args.producer && !args.genesis.dev {
        let alone_since = args.producer_start_alone.map(|_| tokio::time::Instant::now());
        backend.set_producer_gate(backend::producer_gate::ProducerGate::waiting(alone_since));
    }

    // Writes the genesis block and allocations in one batch, or checks the
    // stored genesis block.
    backend
        .ensure_genesis(&selected.genesis)
        .map_err(|e| format!("failed to create genesis block: {e}"))?;

    println!(
        "  Data dir: {} ({})",
        args.data_dir,
        match opened {
            genesis_dir::Opened::Created => "new chain",
            genesis_dir::Opened::Resumed => "interrupted initialization completed",
            genesis_dir::Opened::Reopened => "existing chain",
        }
    );
    println!("  Genesis:  OK");

    // ── P2P ────────────────────────────────────────────────────────────
    // The sync and block-notify identifiers are bound to this chain (RFC 0006
    // §7): a peer of another network fails negotiation on both.
    let mut p2p = P2PNode::with_identity(&selected.genesis.chain_id, !args.no_mdns, node_identity)?;
    println!("  PeerId:   {}", p2p.peer_id);
    // Printed only with --no-mdns: the default node's output is unchanged.
    if !p2p.mdns_enabled() {
        println!("  mDNS:     disabled (--no-mdns)");
    }

    p2p.listen_on_host(args.p2p_host, args.p2p_port)?;

    for addr in &args.bootnodes {
        if let Err(e) = p2p.add_bootnode(addr) {
            eprintln!("  Invalid bootnode {addr}: {e}");
        }
    }

    // Inject block broadcaster into backend so produce_block can push to peers.
    backend.set_broadcaster(Arc::new(p2p.broadcaster()));

    // Take channels before moving p2p into its event loop.
    let sync_rx = p2p.take_sync_rx().expect("sync_rx should be available exactly once");
    let block_rx = p2p.take_block_rx().expect("block_rx should be available exactly once");
    let sync_event_rx = p2p
        .take_sync_event_rx()
        .expect("sync_event_rx should be available exactly once");
    let sync_cmd_tx = p2p.sync_commander();

    // Spawn the sync service (reads inbound requests, queries storage,
    // sends responses back via SyncCommand::SendResponse).
    let sync_storage = Arc::clone(&backend.storage);
    let sync_respond_tx = sync_cmd_tx.clone();
    let sync_handle = tokio::spawn(async move {
        sync_service::run_sync_service(sync_storage, sync_rx, sync_respond_tx).await;
    });

    // Spawn the sync orchestrator (handles block announcements, peer
    // connect events, sync responses, and drives catch-up).
    let orch_backend = backend.clone();
    let orch_cmd_tx = sync_cmd_tx;
    let orchestrator_handle = tokio::spawn(async move {
        run_sync_orchestrator(orch_backend, block_rx, sync_event_rx, orch_cmd_tx).await;
    });

    // Spawn the P2P event loop (swarm + broadcast + sync command drain).
    let p2p_handle = tokio::spawn(async move {
        p2p.run().await;
    });

    // ── RPC ────────────────────────────────────────────────────────────
    let rpc_backend = backend.clone();
    let rpc_handle = tokio::spawn(async move {
        if let Err(e) = mbongo_network::serve_on_addr(rpc_addr, rpc_backend).await {
            eprintln!("RPC server error: {e}");
        }
    });

    // ── Forward listener ───────────────────────────────────────────────
    let forward_backend = backend.clone();
    let forward_handle = tokio::spawn(async move {
        match forward_listener {
            Some((socket, config)) => {
                let limits = forward_listener::Limits::default();
                forward_listener::run(socket, config, limits, forward_backend).await;
            }
            None => std::future::pending().await,
        }
    });

    // ── REST ───────────────────────────────────────────────────────────
    let rest_backend = backend.clone();
    let rest_handle = tokio::spawn(async move {
        if let Err(e) = mbongo_api::rest::serve_on_addr(rest_addr, rest_backend).await {
            eprintln!("REST server error: {e}");
        }
    });

    // ── Timed block production ──────────────────────────────────────────
    let producer_handle = if args.producer {
        let block_time = args.block_time;
        println!(
            "  Producer: ON (block time: {block_time}s, authority {})",
            selected.genesis.authority()
        );
        log::info!("Timed block production enabled. Block time: {block_time} seconds.");
        let producer_backend = backend.clone();
        Some(tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(block_time));
            // A refusal that repeats every tick (waiting to catch up, stopped)
            // is logged when it changes, not at each tick.
            let mut last_refusal: Option<String> = None;
            loop {
                interval.tick().await;
                match producer_backend.produce_block().await {
                    Ok(hash) => {
                        last_refusal = None;
                        let height = producer_backend.get_block_height().await.unwrap_or(0);
                        log::info!("Produced block at height {height} ({hash})");
                    }
                    Err(e) => {
                        let e = e.to_string();
                        if last_refusal.as_deref() != Some(e.as_str()) {
                            log::warn!("Block production failed: {e}");
                        }
                        last_refusal = Some(e);
                    }
                }
            }
        }))
    } else {
        None
    };

    // Expiry also runs after each commit. This covers a node with no blocks.
    let sweep_backend = backend.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(MEMPOOL_SWEEP_INTERVAL);
        loop {
            interval.tick().await;
            sweep_backend.sweep_mempool().await;
        }
    });

    println!("Node started.");

    // Wait for any task to finish (normally they run forever).
    tokio::select! {
        _ = rpc_handle => eprintln!("RPC server exited"),
        _ = forward_handle => eprintln!("Forward listener exited"),
        _ = rest_handle => eprintln!("REST server exited"),
        _ = p2p_handle => eprintln!("P2P event loop exited"),
        _ = sync_handle => eprintln!("Sync service exited"),
        _ = orchestrator_handle => eprintln!("Sync orchestrator exited"),
        _ = async { if let Some(h) = producer_handle { h.await.ok(); } else { std::future::pending::<()>().await; } } => {
            eprintln!("Producer loop exited");
        },
    }

    Ok(())
}

// ── Sync orchestrator ─────────────────────────────────────────────────
//
// Unified task that drives auto-sync on peer connect and gap recovery
// on NewBlock announcements.  Listens on three sources:
//   1. `block_rx`      – inbound block announcements (SyncNotification::NewBlock)
//   2. `sync_event_rx` – PeerConnected + sync responses from the P2P layer
//   3. Internal state  – tracks which peer we are syncing from
//
// Strategy, with the per-peer rules in `sync_tracker`:
//   - On PeerConnected → send GetHeight
//   - On Height(h) response → record it for that peer only
//   - On Blocks([..]) response → apply each block sequentially
//   - On NewBlock at height > local+1 → ask that peer its height
//   - Every HEIGHT_POLL_INTERVAL → ask every connected peer its height again,
//     so a lost announcement (the last one in particular) cannot stall sync
//   - On a failed request, an error or a refused block → back that peer off,
//     and move to another
//   - After every event, and when a backoff ends → send what is now due

/// Request the next batch of blocks from `peer`, starting at
/// `local_height + 1` up to `remote_height`. Returns `true` only when the
/// command was accepted by the P2P event loop's channel.
fn request_next_batch(
    cmd_tx: &tokio::sync::mpsc::UnboundedSender<SyncCommand>,
    peer: libp2p::PeerId,
    local_height: u64,
    remote_height: u64,
) -> bool {
    if local_height >= remote_height {
        return false;
    }
    let start = local_height.saturating_add(1);
    let end = std::cmp::min(
        remote_height.saturating_add(1),
        start.saturating_add(MAX_RANGE),
    );
    log::info!("Requesting blocks [{start}..{end}) from {peer}");
    cmd_tx
        .send(SyncCommand::GetBlocks {
            peer_id: peer,
            start_height: start,
            end_height: end,
        })
        .is_ok()
}

/// Runs the sync orchestrator loop.  Never returns under normal operation.
#[allow(clippy::too_many_lines)]
async fn run_sync_orchestrator<S: mbongo_storage::Storage + Send + Sync + 'static>(
    backend: NodeBackend<S>,
    mut block_rx: tokio::sync::mpsc::Receiver<InboundBlock>,
    mut sync_event_rx: tokio::sync::mpsc::UnboundedReceiver<SyncEvent>,
    cmd_tx: tokio::sync::mpsc::UnboundedSender<SyncCommand>,
) {
    let mut tracker = SyncTracker::default();

    loop {
        // One reading of the clock: a retry is either sent now or waited for,
        // and cannot fall between the two.
        let now = tokio::time::Instant::now();
        tracker.release_expired(now);
        tracker.poll_heights(now);
        send_due_requests(&backend, &mut tracker, &cmd_tx, now);
        let (connected, highest) = tracker.summary();
        backend.report_peers(connected, highest);
        let wake = tracker.next_wake(now);
        tokio::select! {
            // ── Inbound block announcements (push) ──────────
            // The announcement keeps its queue slot until this branch ends.
            Some(inbound) = block_rx.recv() => {
                let peer_id = inbound.peer;
                let block = inbound.block;
                let incoming_height = block.header.height;
                // The tip is read, and the block applied if it is the next
                // one, with the backend's writer held (plan D-6).
                match backend.receive_block(&block).await {
                    backend::Received::Applied(hash) => {
                        log::info!("Applied incoming block: height={incoming_height}, hash={hash}");
                        tracker.peer_progressed(peer_id);
                    }
                    backend::Received::Refused(e) => {
                        log::warn!("Rejected incoming block at height {incoming_height}: {e}");
                        tracker.peer_failed(peer_id, tokio::time::Instant::now());
                    }
                    backend::Received::Ahead => {
                        // Gap: the peer may be ahead, so ask it. The announced
                        // height itself proves nothing.
                        // Logged at INFO only when it changes what is wanted of
                        // the peer; further gaps while a request is already
                        // wanted add nothing (S3 A2.5). Sync failures keep their
                        // own WARN lines.
                        if tracker.ask_height(peer_id) {
                            log::info!(
                                "Gap detected: incoming={incoming_height}; asking {peer_id}"
                            );
                        } else {
                            log::debug!(
                                "Gap detected: incoming={incoming_height}; \
                                 {peer_id} already being asked"
                            );
                        }
                    }
                    // At or below the tip: already held, ignore.
                    backend::Received::Held => {}
                }
            }
            // ── Sync events from P2P layer ──────────────
            Some(event) = sync_event_rx.recv() => {
                let now = tokio::time::Instant::now();
                match event {
                    SyncEvent::PeerConnected { peer_id } => {
                        log::info!("Peer connected: {peer_id}");
                        tracker.peer_connected(peer_id);
                    }
                    SyncEvent::PeerDisconnected { peer_id, abnormal } => {
                        tracker.peer_disconnected(peer_id, abnormal, now);
                    }
                    SyncEvent::RequestFailed { peer_id, kind } => {
                        log::warn!("Sync request to {peer_id} failed: {kind:?}");
                        tracker.request_failed(peer_id, kind, now);
                    }
                    SyncEvent::ResponseReceived { peer_id, response } => match response {
                        SyncResponse::Height(remote_h) => {
                            log::info!("Peer {peer_id} height={remote_h}");
                            // Catch-up timing only: a reported height never
                            // stops production (RFC 0006 §3).
                            backend.peer_answered(remote_h);
                            tracker.height_answered(peer_id, remote_h);
                        }
                        SyncResponse::Blocks(blocks) => {
                            if let Some(start) = tracker.expected_start(&peer_id) {
                                log::info!("Received {} blocks from {peer_id}", blocks.len());
                                let outcome = apply_synced_blocks(&backend, blocks, start).await;
                                tracker.blocks_answered(peer_id, outcome, now);
                            } else {
                                log::warn!("Ignoring blocks from {peer_id}: none were asked");
                            }
                        }
                        SyncResponse::Error(e) => {
                            log::warn!(
                                "Sync error from {peer_id}: {}",
                                mbongo_network::log_text::Untrusted(&e)
                            );
                            tracker.error_answered(peer_id, now);
                        }
                    },
                }
            }
            // ── A backoff ended, with nothing else to wake us ──────
            () = tokio::time::sleep_until(wake.unwrap_or_else(tokio::time::Instant::now)),
                if wake.is_some() => {}
            else => break,
        }
    }
}

/// Applies a block answer in order, and says what it amounted to. Blocks at or
/// below the local height are skipped: a pushed block may have arrived first.
/// That also moves the local height to `start` or past it, so an answer that
/// applies nothing and leaves the node below `start` did not answer the request.
async fn apply_synced_blocks<S: mbongo_storage::Storage + Send + Sync + 'static>(
    backend: &NodeBackend<S>,
    blocks: Vec<(mbongo_core::Hash, mbongo_core::Block)>,
    start: u64,
) -> BatchOutcome {
    if blocks.is_empty() {
        return BatchOutcome::Empty;
    }
    let mut applied = 0usize;
    for (_hash, block) in blocks {
        let h = block.header.height;
        // Each block is decided with the backend's writer held: a block
        // produced or pushed meanwhile moves the tip, and this one is then
        // held already, or no longer the next (plan D-6).
        match backend.receive_block(&block).await {
            backend::Received::Applied(bh) => {
                log::info!("Applied synced block: height={h}, hash={bh}");
                applied += 1;
            }
            backend::Received::Held => {}
            backend::Received::Ahead => {
                log::warn!("Synced block at height {h} is not the next one");
                return BatchOutcome::Refused;
            }
            backend::Received::Refused(e) => {
                log::warn!("Failed to apply synced block at height {h}: {e}");
                // Stop this batch — blocks are sequential.
                return BatchOutcome::Refused;
            }
        }
    }
    if applied > 0 {
        return BatchOutcome::Progress;
    }
    match backend.latest_height() {
        Ok(local) if local >= start => BatchOutcome::AlreadyHeld,
        _ => BatchOutcome::Refused,
    }
}

/// Sends what is due now: height requests, and at most one block request.
fn send_due_requests<S: mbongo_storage::Storage + Send + Sync + 'static>(
    backend: &NodeBackend<S>,
    tracker: &mut SyncTracker,
    cmd_tx: &tokio::sync::mpsc::UnboundedSender<SyncCommand>,
    now: tokio::time::Instant,
) {
    for peer_id in tracker.heights_due(now) {
        if cmd_tx.send(SyncCommand::GetHeight { peer_id }).is_ok() {
            tracker.height_requested(peer_id);
        }
    }
    let local_height = match backend.latest_height() {
        Ok(h) => h,
        Err(e) => {
            log::warn!("Failed to read local height: {e}");
            return;
        }
    };
    if let Some((peer, remote_height)) = tracker.block_source(local_height, now) {
        if request_next_batch(cmd_tx, peer, local_height, remote_height) {
            tracker.blocks_requested(peer, local_height.saturating_add(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mbongo_storage::InMemoryStorage;

    // ── RFC 0006 §1: exactly one of --dev and --genesis (S1-4) ─────────

    fn parse(args: &[&str]) -> Result<Args, clap::Error> {
        Args::try_parse_from(std::iter::once("mbongo-node").chain(args.iter().copied()))
    }

    #[test]
    fn dev_selects_the_built_in_genesis() {
        let args = parse(&["--dev"]).unwrap();
        let selected = args.genesis.load().unwrap();
        assert_eq!(selected.source, "dev (built in)");
        assert_eq!(
            selected.genesis.chain_id,
            mbongo_core::Genesis::dev().chain_id
        );
    }

    #[test]
    fn genesis_selects_a_file() {
        let args = parse(&["--genesis", "net.json"]).unwrap();
        assert_eq!(
            args.genesis.genesis.as_deref(),
            Some(std::path::Path::new("net.json"))
        );
        assert!(!args.genesis.dev);
    }

    #[test]
    fn a_genesis_source_is_required_and_there_is_no_default() {
        let err = parse(&[]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
        let err = parse(&["--producer", "--data-dir", "x"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn dev_and_genesis_are_exclusive() {
        let err = parse(&["--dev", "--genesis", "net.json"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn chain_is_removed() {
        let err = parse(&["--dev", "--chain", "dev"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::UnknownArgument);
    }

    #[test]
    fn it_works() {
        assert_eq!(2 + 2, 4);
    }

    #[test]
    fn rpc_and_rest_bind_to_loopback_by_default() {
        // Backward compatibility: with no new flags the node must bind
        // exactly where it always has.
        let args = Args::parse_from(["mbongo-node", "--dev"]);
        assert_eq!(args.rpc_host, "127.0.0.1");
        assert_eq!(args.rest_host, "127.0.0.1");
        assert_eq!(
            resolve_bind_addr(&args.rpc_host, args.rpc_port, "--rpc-host").unwrap(),
            "127.0.0.1:9944".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            resolve_bind_addr(&args.rest_host, args.rest_port, "--rest-host").unwrap(),
            "127.0.0.1:8080".parse::<SocketAddr>().unwrap()
        );
    }

    #[test]
    fn explicit_wildcard_host_is_accepted() {
        let args = Args::parse_from([
            "mbongo-node",
            "--dev",
            "--rpc-host",
            "0.0.0.0",
            "--rest-host",
            "0.0.0.0",
        ]);
        assert_eq!(
            resolve_bind_addr(&args.rpc_host, args.rpc_port, "--rpc-host").unwrap(),
            "0.0.0.0:9944".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            resolve_bind_addr(&args.rest_host, args.rest_port, "--rest-host").unwrap(),
            "0.0.0.0:8080".parse::<SocketAddr>().unwrap()
        );
    }

    #[test]
    fn invalid_host_is_rejected_with_an_actionable_error() {
        let err = resolve_bind_addr("not-an-ip", 9944, "--rpc-host").unwrap_err();
        assert!(err.contains("--rpc-host"), "error names the flag: {err}");
        assert!(err.contains("not-an-ip"), "error quotes the value: {err}");
        assert!(resolve_bind_addr("", 9944, "--rpc-host").is_err());
        assert!(resolve_bind_addr("127.0.0.1:9944", 9944, "--rpc-host").is_err());
    }

    #[test]
    fn hosts_and_ports_stay_independent() {
        let args = Args::parse_from([
            "mbongo-node",
            "--dev",
            "--rpc-host",
            "0.0.0.0",
            "--rpc-port",
            "19944",
        ]);
        assert_eq!(args.rpc_port, 19944);
        assert_eq!(args.rpc_host, "0.0.0.0");
        // --rpc-host must not leak into the REST side.
        assert_eq!(args.rest_host, "127.0.0.1");
        assert_eq!(args.rest_port, 8080);
    }

    #[test]
    fn p2p_behaviour_is_untouched() {
        // P2P has no host flag: it keeps its own listen semantics.
        let args = Args::parse_from(["mbongo-node", "--dev"]);
        assert_eq!(args.p2p_port, 30333);
    }

    #[test]
    fn mdns_stays_enabled_by_default() {
        // F-N2: the default node keeps mDNS discovery exactly as before.
        let args = Args::parse_from(["mbongo-node", "--dev"]);
        assert!(!args.no_mdns);
        assert_eq!(args.p2p_host, std::net::Ipv4Addr::UNSPECIFIED);
    }

    #[test]
    fn no_mdns_flag_disables_mdns() {
        let args = Args::parse_from([
            "mbongo-node",
            "--dev",
            "--p2p-host",
            "127.0.0.1",
            "--no-mdns",
        ]);
        assert!(args.no_mdns);
        assert_eq!(args.p2p_host, std::net::Ipv4Addr::LOCALHOST);
        // The flag takes no value.
        assert!(Args::try_parse_from(["mbongo-node", "--dev", "--no-mdns", "true"]).is_err());
    }

    /// F12: every wrong route is refused before the node opens anything, and
    /// the message names no credentials.
    #[test]
    fn a_producer_route_is_loopback_http_and_never_with_producer() {
        let chain_id = mbongo_core::Genesis::dev().chain_id;
        let route = |extra: &[&str]| {
            let args = ["mbongo-node", "--dev"].iter().chain(extra).copied();
            producer_route(&Args::try_parse_from(args).unwrap(), chain_id, &[])
                .map(|f| f.map(|(route, _)| route.target().to_string()))
        };
        assert_eq!(route(&[]), Ok(None));
        for url in ["http://127.0.0.1:9944/rpc", "http://[::1]:9944/rpc"] {
            assert_eq!(
                route(&["--producer-rpc-url", url]),
                Ok(Some(url.to_string()))
            );
        }
        let refused = [
            ("not a url", "not a URL"),
            ("https://127.0.0.1:9944/rpc", "expected http://"),
            ("http://127.0.0.1:9944/", "the path must be /rpc"),
            ("http://127.0.0.1:9944/rpc?x=1", "the path must be /rpc"),
            ("http://user:secret@127.0.0.1:9944/rpc", "credentials"),
            ("http://10.0.0.5:9944/rpc", "loopback"),
            ("http://0.0.0.0:9944/rpc", "loopback"),
            ("http://producer:9944/rpc", "loopback"),
            ("http://localhost:9944/rpc", "loopback"),
        ];
        assert_eq!(refused.len(), 9, "cases stated before they run");
        for (url, why) in refused {
            let err = route(&["--producer-rpc-url", url]).unwrap_err();
            assert!(err.contains(why), "{url}: {err}");
            assert!(!err.contains("secret"), "{err}");
        }
        let err = route(&[
            "--producer",
            "--producer-rpc-url",
            "http://127.0.0.1:9944/rpc",
        ])
        .unwrap_err();
        assert!(err.contains("--producer"), "{err}");
    }

    #[test]
    fn the_forward_timeout_is_bounded_and_needs_a_route() {
        let parse = |extra: &[&str]| {
            Args::try_parse_from(["mbongo-node", "--dev"].iter().chain(extra).copied())
        };
        assert_eq!(parse(&[]).unwrap().forward_timeout_ms, 5000);
        assert!(parse(&["--forward-timeout-ms", "1000"]).is_err());
        let url = "http://127.0.0.1:9944/rpc";
        for (ms, ok) in [
            ("99", false),
            ("100", true),
            ("60000", true),
            ("60001", false),
        ] {
            let args = ["--producer-rpc-url", url, "--forward-timeout-ms", ms];
            assert_eq!(parse(&args).is_ok(), ok, "{ms}");
        }
    }

    /// T14: the producer's ordinary RPC stays on its host, outside --dev.
    #[test]
    fn a_producer_keeps_its_rpc_on_loopback_outside_dev() {
        let check = |flags: &[&str]| {
            let args = parse(flags).unwrap();
            let rpc = resolve_bind_addr(&args.rpc_host, args.rpc_port, "--rpc-host").unwrap();
            check_producer_rpc(&args, rpc)
        };
        let net = ["--genesis", "net.json"];
        let with = |extra: &[&'static str]| [&net[..], extra].concat();
        for host in ["0.0.0.0", "10.0.0.5", "::", "fe80::1"] {
            let err = check(&with(&["--producer", "--rpc-host", host])).unwrap_err();
            assert!(err.contains("--forward-listener"), "{err}");
            // A follower may serve its clients, and --dev is unchanged.
            assert_eq!(check(&with(&["--rpc-host", host])), Ok(()));
            assert_eq!(check(&["--dev", "--producer", "--rpc-host", host]), Ok(()));
        }
        assert_eq!(check(&with(&["--producer"])), Ok(()));
        assert_eq!(check(&with(&["--producer", "--rpc-host", "::1"])), Ok(()));
    }

    /// T6, T14: one route, and one side of it, per node.
    #[test]
    fn the_secure_route_and_the_listener_each_have_their_node() {
        let files = forward_fixtures::Files::new();
        let write = |name: &str, file: &serde_json::Value| {
            files.write(name, &file.to_string()).to_str().unwrap().to_string()
        };
        let endpoint = write("endpoint.json", &files.endpoint("follower-a", 9955));
        let listener = write("listener.json", &files.listener(&["follower-a"]));
        let chain_id = mbongo_core::Genesis::dev().chain_id;
        let route = |args: &Args| {
            producer_route(args, chain_id, &[]).map(|r| r.map(|(f, n)| (f.target().to_string(), n)))
        };

        let args = parse(&["--dev", "--producer-endpoint", &endpoint]).unwrap();
        let (target, notes) = route(&args).unwrap().unwrap();
        assert_eq!(target, "https://localhost:9955/rpc");
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(forward_listener_config(&args, &[]).unwrap().is_none());
        let timeout = ["--forward-timeout-ms", "900"];
        assert!(parse(&[&["--dev", "--producer-endpoint", "x"], &timeout[..]].concat()).is_ok());

        // Two routes are never both set, so neither can stand in for the other.
        let url = "http://127.0.0.1:9944/rpc";
        let both = [
            "--dev",
            "--producer-endpoint",
            "x",
            "--producer-rpc-url",
            url,
        ];
        let err = parse(&both).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
        let args = parse(&["--dev", "--producer", "--producer-endpoint", &endpoint]).unwrap();
        assert!(route(&args).unwrap_err().contains("--producer"));

        let args = parse(&["--dev", "--producer", "--forward-listener", &listener]).unwrap();
        assert!(forward_listener_config(&args, &[]).unwrap().is_some());
        let args = parse(&["--dev", "--forward-listener", &listener]).unwrap();
        let Err(err) = forward_listener_config(&args, &[]) else {
            panic!("a follower may not listen");
        };
        assert!(err.contains("only used with --producer"), "{err}");
    }

    #[test]
    fn mempool_flags_default_to_the_stated_bounds() {
        let args = Args::parse_from(["mbongo-node", "--dev"]);
        assert_eq!(args.mempool_max_pending, 8192);
        assert_eq!(args.mempool_ttl_secs, 3600);
    }

    /// A node holding one pending transaction, and a block built on a second
    /// node, which the first has to import. With `pending_amount` 5 the block
    /// includes that transaction. With another amount it takes its nonce.
    async fn node_with_a_pending_transaction_and_a_block(
        pending_amount: u128,
    ) -> (
        NodeBackend<mbongo_storage::InMemoryStorage>,
        mbongo_core::Hash,
        mbongo_core::Block,
    ) {
        use ed25519_dalek::{Signer, SigningKey};
        use mbongo_core::{Account, Address, Transaction, TransactionPayload, TransactionType};
        use mbongo_storage::Storage;

        let sk = SigningKey::from_bytes(&[0x71u8; 32]);
        let sender = Address(sk.verifying_key().to_bytes());
        let transfer = |amount| {
            let mut tx = Transaction {
                tx_type: TransactionType::Transfer,
                sender,
                receiver: Address([1u8; 32]),
                amount,
                nonce: 0,
                payload: TransactionPayload::None,
                signature: [0u8; 64],
            };
            tx.signature =
                sk.sign(&tx.signing_payload(&mbongo_core::Genesis::dev().chain_id)).to_bytes();
            tx
        };
        let mut account = Account::new(sender);
        account.balance = 100;

        let build = || {
            let mut node = NodeBackend::new(mbongo_storage::InMemoryStorage::new(), true);
            node.set_producer_key(&mbongo_core::genesis::dev_authority_seed());
            node.ensure_genesis(&mbongo_core::Genesis::dev()).unwrap();
            node.storage.put_account(&sender, &account).unwrap();
            node
        };
        let producer = build();
        producer.submit_transaction(transfer(5)).await.unwrap();
        producer.produce_block().await.unwrap();
        let block = producer.storage.get_block_by_height(1).unwrap().unwrap();

        let follower = build();
        let tx = transfer(pending_amount);
        follower.submit_transaction(tx.clone()).await.unwrap();
        let hash = backend::compute_tx_hash(&tx);
        assert!(follower.is_pending(&hash).await);
        (follower, hash, block)
    }

    async fn wait_until_not_pending(
        node: &NodeBackend<mbongo_storage::InMemoryStorage>,
        hash: &mbongo_core::Hash,
    ) {
        for _ in 0..500 {
            if !node.is_pending(hash).await {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("the transaction stayed pending");
    }

    async fn pushed_block_clears(pending_amount: u128) {
        let (node, hash, block) = node_with_a_pending_transaction_and_a_block(pending_amount).await;
        let (block_tx, block_rx) = tokio::sync::mpsc::channel(1);
        let (_event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel();
        let (cmd_tx, _cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(run_sync_orchestrator(
            node.clone(),
            block_rx,
            event_rx,
            cmd_tx,
        ));
        block_tx
            .try_send(InboundBlock::without_permit(
                libp2p::PeerId::random(),
                block,
            ))
            .unwrap();
        wait_until_not_pending(&node, &hash).await;
        assert_eq!(node.latest_height().unwrap(), 1);
        task.abort();
    }

    async fn synced_block_clears(pending_amount: u128) {
        let (node, hash, block) = node_with_a_pending_transaction_and_a_block(pending_amount).await;
        let (_block_tx, block_rx) = tokio::sync::mpsc::channel(1);
        let (event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel();
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(run_sync_orchestrator(
            node.clone(),
            block_rx,
            event_rx,
            cmd_tx,
        ));
        let peer_id = libp2p::PeerId::random();
        event_tx.send(SyncEvent::PeerConnected { peer_id }).unwrap();
        next_command(&mut cmd_rx).await;
        event_tx
            .send(SyncEvent::ResponseReceived {
                peer_id,
                response: SyncResponse::Height(1),
            })
            .unwrap();
        next_command(&mut cmd_rx).await;
        let block_hash = backend::compute_block_hash(&block);
        event_tx
            .send(SyncEvent::ResponseReceived {
                peer_id,
                response: mbongo_network::SyncResponse::Blocks(vec![(block_hash, block)]),
            })
            .unwrap();
        wait_until_not_pending(&node, &hash).await;
        assert_eq!(node.latest_height().unwrap(), 1);
        task.abort();
    }

    #[tokio::test]
    async fn the_orchestrator_removes_an_included_transaction_on_a_pushed_block() {
        pushed_block_clears(5).await;
    }

    #[tokio::test]
    async fn the_orchestrator_removes_a_stale_transaction_on_a_pushed_block() {
        pushed_block_clears(6).await;
    }

    #[tokio::test]
    async fn the_orchestrator_removes_an_included_transaction_on_a_synced_block() {
        synced_block_clears(5).await;
    }

    #[tokio::test]
    async fn the_orchestrator_removes_a_stale_transaction_on_a_synced_block() {
        synced_block_clears(6).await;
    }

    #[test]
    fn next_batch_is_not_in_flight_when_command_channel_is_closed() {
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        drop(cmd_rx);

        assert!(!request_next_batch(&cmd_tx, libp2p::PeerId::random(), 0, 1));
    }

    type Commands = tokio::sync::mpsc::UnboundedReceiver<SyncCommand>;

    async fn next_command(commands: &mut Commands) -> SyncCommand {
        tokio::time::timeout(std::time::Duration::from_secs(1), commands.recv())
            .await
            .expect("no command in time")
            .expect("channel open")
    }

    /// The next command, allowing for one height-poll interval.
    async fn next_poll(commands: &mut Commands) -> SyncCommand {
        let wait = sync_tracker::HEIGHT_POLL_INTERVAL + std::time::Duration::from_secs(1);
        tokio::time::timeout(wait, commands.recv())
            .await
            .expect("no poll in time")
            .expect("channel open")
    }

    /// Lets the orchestrator run, then proves it sent nothing.
    async fn assert_silent(commands: &mut Commands, wait: std::time::Duration) {
        assert!(
            tokio::time::timeout(wait, commands.recv()).await.is_err(),
            "unexpected command"
        );
    }

    struct Harness {
        events: tokio::sync::mpsc::UnboundedSender<SyncEvent>,
        blocks: tokio::sync::mpsc::Sender<InboundBlock>,
        commands: Commands,
        task: tokio::task::JoinHandle<()>,
        node: NodeBackend<InMemoryStorage>,
    }

    fn harness() -> Harness {
        let node = NodeBackend::new(InMemoryStorage::new(), false);
        node.ensure_genesis(&mbongo_core::Genesis::dev()).unwrap();
        let (blocks, block_rx) = tokio::sync::mpsc::channel(8);
        let (events, event_rx) = tokio::sync::mpsc::unbounded_channel();
        let (cmd_tx, commands) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(run_sync_orchestrator(
            node.clone(),
            block_rx,
            event_rx,
            cmd_tx,
        ));
        Harness {
            events,
            blocks,
            commands,
            task,
            node,
        }
    }

    impl Harness {
        /// A peer connects, is asked its height, and answers.
        async fn report(&mut self, peer_id: libp2p::PeerId, height: u64) {
            self.events.send(SyncEvent::PeerConnected { peer_id }).unwrap();
            assert!(is_height_to(
                &next_command(&mut self.commands).await,
                peer_id
            ));
            self.answer(peer_id, SyncResponse::Height(height));
        }

        /// Waits for a pushed block: the two channels have no order between them.
        async fn applied(&self, height: u64) {
            for _ in 0..1000 {
                if self.node.latest_height().unwrap() == height {
                    return;
                }
                tokio::task::yield_now().await;
            }
            panic!("height {height} was not reached");
        }

        fn answer(&self, peer_id: libp2p::PeerId, response: SyncResponse) {
            self.events.send(SyncEvent::ResponseReceived { peer_id, response }).unwrap();
        }

        fn failed(&self, peer_id: libp2p::PeerId, kind: mbongo_network::SyncRequestKind) {
            self.events.send(SyncEvent::RequestFailed { peer_id, kind }).unwrap();
        }
    }

    /// Every log record of this test process, from the first call on.
    fn captured() -> &'static std::sync::Mutex<Vec<String>> {
        struct Capture;
        static LINES: std::sync::OnceLock<std::sync::Mutex<Vec<String>>> =
            std::sync::OnceLock::new();
        impl log::Log for Capture {
            fn enabled(&self, _: &log::Metadata<'_>) -> bool {
                true
            }
            fn log(&self, record: &log::Record<'_>) {
                let line = format!("{} {}", record.level(), record.args());
                captured().lock().unwrap().push(line);
            }
            fn flush(&self) {}
        }
        LINES.get_or_init(|| {
            let _ = log::set_boxed_logger(Box::new(Capture));
            log::set_max_level(log::LevelFilter::Trace);
            std::sync::Mutex::default()
        })
    }

    /// A peer's error text is written on one line, escaped and bounded, so the
    /// peer cannot write lines of its own into this node's log.
    #[tokio::test(start_paused = true)]
    async fn a_peers_error_text_cannot_forge_a_log_line() {
        captured();
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        h.report(peer, 0).await;
        let forged = format!(
            "nothing\nWARN Applied incoming block: height=9\r\u{1b}[2K{}",
            "x".repeat(20_000)
        );
        h.answer(peer, SyncResponse::Error(forged));
        let mut line = None;
        for _ in 0..1000 {
            let lines = captured().lock().unwrap().clone();
            line = lines
                .into_iter()
                .find(|l| l.contains(&peer.to_string()) && l.contains("Sync error"));
            if line.is_some() {
                break;
            }
            tokio::task::yield_now().await;
        }
        let line = line.expect("the error was not logged");
        assert!(line.starts_with("WARN Sync error from"), "{line}");
        assert!(!line.contains(['\n', '\r', '\u{1b}']), "{line}");
        assert!(line.contains("nothing\\nWARN Applied"), "{line}");
        assert!(line.len() < 1_000, "{} bytes", line.len());
        assert!(line.ends_with("bytes in all)"), "{line}");
        h.task.abort();
    }

    fn is_blocks_to(command: &SyncCommand, peer: libp2p::PeerId) -> bool {
        matches!(command, SyncCommand::GetBlocks { peer_id, .. } if *peer_id == peer)
    }

    fn is_height_to(command: &SyncCommand, peer: libp2p::PeerId) -> bool {
        matches!(command, SyncCommand::GetHeight { peer_id } if *peer_id == peer)
    }

    /// A single peer, whose request fails, is asked again with no other event.
    #[tokio::test(start_paused = true)]
    async fn a_failed_block_request_is_retried_on_its_own_after_the_backoff() {
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        h.report(peer, 1).await;
        assert!(is_blocks_to(&next_command(&mut h.commands).await, peer));

        h.failed(peer, mbongo_network::SyncRequestKind::Blocks);
        assert_silent(&mut h.commands, std::time::Duration::from_millis(900)).await;
        assert!(is_blocks_to(&next_command(&mut h.commands).await, peer));
        h.task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_height_request_is_retried_on_its_own_after_the_backoff() {
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        h.events.send(SyncEvent::PeerConnected { peer_id: peer }).unwrap();
        assert!(is_height_to(&next_command(&mut h.commands).await, peer));

        h.failed(peer, mbongo_network::SyncRequestKind::Height);
        assert_silent(&mut h.commands, std::time::Duration::from_millis(900)).await;
        assert!(is_height_to(&next_command(&mut h.commands).await, peer));
        h.task.abort();
    }

    /// Repeated failures slow down, up to the cap, and never spin. The height
    /// poll adds height requests, and never more than one per backoff end.
    #[tokio::test(start_paused = true)]
    async fn repeated_failures_do_not_hot_loop() {
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        h.report(peer, 1).await;
        let (mut requests, mut polls) = (0u32, 0u32);
        let start = tokio::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_secs(300) {
            // A poll goes out at the same instant as the block request it
            // precedes, so it is answered within the same iteration.
            let command = loop {
                let Ok(Some(command)) =
                    tokio::time::timeout(std::time::Duration::from_secs(70), h.commands.recv())
                        .await
                else {
                    panic!("the retries stopped");
                };
                if !is_height_to(&command, peer) {
                    break command;
                }
                polls += 1;
                h.answer(peer, SyncResponse::Height(1));
            };
            assert!(is_blocks_to(&command, peer));
            requests += 1;
            assert!(requests <= 11, "too many requests");
            h.answer(peer, SyncResponse::Blocks(Vec::new()));
        }
        // At 0, 1, 3, 7, 15, 31, 63, then every 60 seconds: the last at 303.
        assert_eq!(requests, 11);
        // A poll falls due every 15 s but waits for the backoff to end, so
        // it goes out with a block request: at most one per block request.
        assert!(polls >= 1 && polls <= requests, "{polls} polls");
        h.task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_peer_releases_the_request_and_another_takes_over() {
        let mut h = harness();
        let (gone, stays) = (libp2p::PeerId::random(), libp2p::PeerId::random());
        h.report(gone, 5).await;
        assert!(is_blocks_to(&next_command(&mut h.commands).await, gone));
        h.report(stays, 4).await;
        assert_silent(&mut h.commands, std::time::Duration::from_millis(50)).await;

        h.events
            .send(SyncEvent::PeerDisconnected {
                peer_id: gone,
                abnormal: true,
            })
            .unwrap();
        assert!(is_height_to(&next_command(&mut h.commands).await, stays));
        assert!(is_blocks_to(&next_command(&mut h.commands).await, stays));
        h.task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn blocks_from_a_peer_not_asked_change_nothing() {
        let mut h = harness();
        let (asked, other) = (libp2p::PeerId::random(), libp2p::PeerId::random());
        h.report(asked, 1).await;
        assert!(is_blocks_to(&next_command(&mut h.commands).await, asked));

        h.answer(other, SyncResponse::Blocks(Vec::new()));
        assert_silent(&mut h.commands, std::time::Duration::from_secs(5)).await;
        h.failed(asked, mbongo_network::SyncRequestKind::Blocks);
        assert_silent(&mut h.commands, std::time::Duration::from_millis(900)).await;
        assert!(is_blocks_to(&next_command(&mut h.commands).await, asked));
        h.task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_gap_asks_the_announcing_peer_and_does_not_believe_it() {
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        h.report(peer, 0).await;
        h.blocks.try_send(InboundBlock::without_permit(peer, sample_block(50))).unwrap();
        assert!(is_height_to(&next_command(&mut h.commands).await, peer));
        assert_silent(&mut h.commands, std::time::Duration::from_secs(5)).await;
        assert_eq!(h.node.latest_height().unwrap(), 0);
        h.task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_refused_block_backs_off_instead_of_asking_again_at_once() {
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        h.report(peer, 1).await;
        assert!(is_blocks_to(&next_command(&mut h.commands).await, peer));

        let bad = sample_block(1);
        let hash = backend::compute_block_hash(&bad);
        h.answer(peer, SyncResponse::Blocks(vec![(hash, bad)]));
        assert_silent(&mut h.commands, std::time::Duration::from_millis(900)).await;
        assert!(is_blocks_to(&next_command(&mut h.commands).await, peer));
        assert_eq!(h.node.latest_height().unwrap(), 0);
        h.task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn the_largest_possible_height_does_not_panic() {
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        h.report(peer, u64::MAX).await;
        let SyncCommand::GetBlocks {
            start_height,
            end_height,
            ..
        } = next_command(&mut h.commands).await
        else {
            panic!("expected a block request");
        };
        assert_eq!(start_height, 1);
        assert_eq!(end_height, 1 + MAX_RANGE);
        assert!(!h.task.is_finished());
        h.task.abort();
    }

    /// Valid empty blocks 1 to `count`, from a chain with the same genesis.
    async fn chain(count: u64) -> Vec<(mbongo_core::Hash, mbongo_core::Block)> {
        use mbongo_storage::Storage;
        let mut producer = NodeBackend::new(InMemoryStorage::new(), true);
        producer.set_producer_key(&mbongo_core::genesis::dev_authority_seed());
        producer.ensure_genesis(&mbongo_core::Genesis::dev()).unwrap();
        let mut blocks = Vec::new();
        for height in 1..=count {
            producer.produce_block().await.unwrap();
            let block = producer.storage.get_block_by_height(height).unwrap().unwrap();
            blocks.push((backend::compute_block_hash(&block), block));
        }
        blocks
    }

    #[tokio::test(start_paused = true)]
    async fn the_next_batch_is_asked_after_progress() {
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        let mut blocks = chain(2).await;
        let second = blocks.pop().unwrap();
        h.report(peer, 2).await;
        assert!(is_blocks_to(&next_command(&mut h.commands).await, peer));

        h.answer(peer, SyncResponse::Blocks(blocks));
        let SyncCommand::GetBlocks { start_height, .. } = next_command(&mut h.commands).await
        else {
            panic!("expected a block request");
        };
        assert_eq!(start_height, 2);
        h.answer(peer, SyncResponse::Blocks(vec![second]));
        assert_silent(&mut h.commands, std::time::Duration::from_secs(5)).await;
        assert_eq!(h.node.latest_height().unwrap(), 2);
        h.task.abort();
    }

    /// The peer's last announcement never arrives, and nothing else happens:
    /// the height poll alone finds the block and applies it (S3 A1).
    #[tokio::test(start_paused = true)]
    async fn a_lost_final_announcement_is_recovered_by_the_height_poll() {
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        let blocks = chain(1).await;
        h.report(peer, 0).await;
        // The peer produces block 1; its announcement is lost.
        assert_silent(
            &mut h.commands,
            sync_tracker::HEIGHT_POLL_INTERVAL - std::time::Duration::from_millis(100),
        )
        .await;
        assert_eq!(h.node.latest_height().unwrap(), 0, "nothing told it yet");

        assert!(is_height_to(&next_command(&mut h.commands).await, peer));
        h.answer(peer, SyncResponse::Height(1));
        let SyncCommand::GetBlocks { start_height, .. } = next_command(&mut h.commands).await
        else {
            panic!("expected a block request");
        };
        assert_eq!(start_height, 1);
        h.answer(peer, SyncResponse::Blocks(blocks));
        h.applied(1).await;
        h.task.abort();
    }

    /// Announcements refused by a full queue cost nothing but time: the height
    /// poll brings the node to the peer's height all the same.
    #[tokio::test(start_paused = true)]
    async fn a_node_whose_announcements_were_all_refused_still_converges() {
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        let mut blocks = chain(3).await;
        h.report(peer, 0).await;
        for _ in 0..2 {
            // Each poll finds the peer one block higher; no announcement arrives.
            let height = h.node.latest_height().unwrap() + 1;
            assert!(is_height_to(&next_poll(&mut h.commands).await, peer));
            h.answer(peer, SyncResponse::Height(height));
            assert!(is_blocks_to(&next_command(&mut h.commands).await, peer));
            h.answer(peer, SyncResponse::Blocks(vec![blocks.remove(0)]));
            h.applied(height).await;
        }
        assert!(is_height_to(&next_poll(&mut h.commands).await, peer));
        h.answer(peer, SyncResponse::Height(3));
        assert!(is_blocks_to(&next_command(&mut h.commands).await, peer));
        h.answer(peer, SyncResponse::Blocks(blocks));
        h.applied(3).await;
        h.task.abort();
    }

    /// A pushed block overtakes the answer: no fault of the peer.
    #[tokio::test(start_paused = true)]
    async fn a_batch_overlapping_a_pushed_block_is_no_failure() {
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        let blocks = chain(1).await;
        h.report(peer, 2).await;
        assert!(is_blocks_to(&next_command(&mut h.commands).await, peer));

        h.blocks
            .try_send(InboundBlock::without_permit(peer, blocks[0].1.clone()))
            .unwrap();
        h.applied(1).await;
        h.answer(peer, SyncResponse::Blocks(blocks));
        let start = tokio::time::Instant::now();
        assert!(is_blocks_to(&next_command(&mut h.commands).await, peer));
        assert_eq!(start.elapsed(), std::time::Duration::ZERO, "no backoff");
        h.task.abort();
    }

    /// Old blocks in answer to a request for new ones are not an overlap.
    #[tokio::test(start_paused = true)]
    async fn old_blocks_in_place_of_those_asked_back_the_peer_off() {
        let mut h = harness();
        let peer = libp2p::PeerId::random();
        let blocks = chain(1).await;
        h.report(peer, 0).await;
        h.blocks
            .try_send(InboundBlock::without_permit(peer, blocks[0].1.clone()))
            .unwrap();
        h.applied(1).await;
        h.answer(peer, SyncResponse::Height(9));
        assert!(is_blocks_to(&next_command(&mut h.commands).await, peer));

        h.answer(peer, SyncResponse::Blocks(blocks));
        assert_silent(&mut h.commands, std::time::Duration::from_millis(900)).await;
        assert!(is_blocks_to(&next_command(&mut h.commands).await, peer));
        h.task.abort();
    }

    /// An authority outside --dev, waiting, with a genesis.
    fn waiting_authority() -> NodeBackend<InMemoryStorage> {
        let mut node = NodeBackend::new(InMemoryStorage::new(), true);
        node.set_producer_key(&mbongo_core::genesis::dev_authority_seed());
        node.set_producer_gate(backend::producer_gate::ProducerGate::waiting(None));
        node.ensure_genesis(&mbongo_core::Genesis::dev()).unwrap();
        node
    }

    async fn wait_for_refusal(node: &NodeBackend<InMemoryStorage>, wanted: &str) {
        for _ in 0..500 {
            if node.production_refusal().is_some_and(|r| r.contains(wanted)) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!(
            "never refused with {wanted:?}: {:?}",
            node.production_refusal()
        );
    }

    #[tokio::test]
    async fn the_orchestrator_starts_the_catch_up_on_the_first_height_answer() {
        let node = waiting_authority();
        assert!(node.production_refusal().unwrap().contains("no peer has answered"));
        let (_block_tx, block_rx) = tokio::sync::mpsc::channel(1);
        let (event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel();
        let (cmd_tx, _cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(run_sync_orchestrator(
            node.clone(),
            block_rx,
            event_rx,
            cmd_tx,
        ));
        let peer_id = libp2p::PeerId::random();
        event_tx.send(SyncEvent::PeerConnected { peer_id }).unwrap();
        event_tx
            .send(SyncEvent::ResponseReceived {
                peer_id,
                response: SyncResponse::Height(0),
            })
            .unwrap();
        wait_for_refusal(&node, "waiting to catch up").await;
        task.abort();
    }

    #[tokio::test]
    async fn the_orchestrator_stops_an_authority_on_a_pushed_signed_block_above_its_tip() {
        // A peer holding the authority key, two blocks ahead.
        let mut ahead = NodeBackend::new(InMemoryStorage::new(), true);
        ahead.set_producer_key(&mbongo_core::genesis::dev_authority_seed());
        ahead.ensure_genesis(&mbongo_core::Genesis::dev()).unwrap();
        ahead.produce_block().await.unwrap();
        ahead.produce_block().await.unwrap();
        let block = mbongo_storage::Storage::get_block_by_height(&*ahead.storage, 2)
            .unwrap()
            .unwrap();

        let node = waiting_authority();
        let (block_tx, block_rx) = tokio::sync::mpsc::channel(1);
        let (_event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel();
        let (cmd_tx, _cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(run_sync_orchestrator(
            node.clone(),
            block_rx,
            event_rx,
            cmd_tx,
        ));
        block_tx
            .try_send(InboundBlock::without_permit(
                libp2p::PeerId::random(),
                block,
            ))
            .unwrap();
        wait_for_refusal(&node, "height 2").await;
        assert_eq!(node.latest_height().unwrap(), 0);
        task.abort();
    }

    /// A block with a parent this node does not have: refused by `apply_block`.
    fn sample_block(height: u64) -> mbongo_core::Block {
        mbongo_core::Block {
            header: mbongo_core::BlockHeader {
                parent_hash: mbongo_core::Hash([9u8; 32]),
                state_root: mbongo_core::Hash::zero(),
                transactions_root: mbongo_core::Hash::zero(),
                timestamp: 1,
                height,
                producer: mbongo_core::Address::zero(),
            },
            body: mbongo_core::BlockBody {
                transactions: Vec::new(),
            },
            producer_signature: [0u8; 64],
        }
    }
}
