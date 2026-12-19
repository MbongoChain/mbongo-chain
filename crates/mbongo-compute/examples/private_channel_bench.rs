//! What the private channel costs, end to end: a signed identity fetched through
//! a relay, a `CONNECT`, a new TLS connection and one request, as a consumer
//! makes them. Uses only the public API that both the classical channel (#356)
//! and the hybrid one have, so the same file measures both.
//!
//! ```text
//! cargo run --release -p mbongo-compute --example private_channel_bench -- <operations> <concurrency>
//! ```
//!
//! Prints one JSON line: time per operation (median and 95th percentile, one
//! at a time), bytes each way as the relay sees them, and the time and errors
//! with `concurrency` operations at once. CPU time and peak memory are
//! measured from outside, by the caller (`/usr/bin/time -v`).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::routing::get;
use axum::{Json, Router};
use mbongo_compute::clock::{Clock, SystemClock};
use mbongo_compute::data_plane::LocalKey;
use mbongo_compute::private_transport::{server_name, Gateway, PrivateChannel, Role, CHANNEL};
use mbongo_core::ChainId;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const NETWORK: ChainId = ChainId([7; 32]);
const ANSWER: usize = 4096; // about an answer of a few hundred tokens, with its evidence

/// A gateway as small as it can be: the identity, then bytes. It counts them.
async fn relay(
    identity: SocketAddr,
    private: SocketAddr,
    up: Arc<AtomicU64>,
    down: Arc<AtomicU64>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut c, _)) = listener.accept().await {
            let (up, down) = (Arc::clone(&up), Arc::clone(&down));
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut one = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if c.read(&mut one).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(one[0]);
                }
                up.fetch_add(head.len() as u64, Ordering::Relaxed);
                let text = String::from_utf8_lossy(&head);
                let to = if text.starts_with("GET") {
                    identity
                } else {
                    private
                };
                let mut s = TcpStream::connect(to).await.unwrap();
                let _ = (c.set_nodelay(true), s.set_nodelay(true));
                if text.starts_with("GET") {
                    let path = text
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .rsplit('/')
                        .next()
                        .unwrap_or("")
                        .to_owned();
                    let _ = path;
                    s.write_all(b"GET /v1/encryption-identity HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").await.unwrap();
                } else {
                    let ok = b"HTTP/1.1 200 OK\r\n\r\n";
                    down.fetch_add(ok.len() as u64, Ordering::Relaxed);
                    c.write_all(ok).await.unwrap();
                }
                let ((mut cr, mut cw), (mut sr, mut sw)) = (c.into_split(), s.into_split());
                let a = async {
                    let mut b = vec![0u8; 16384];
                    while let Ok(n @ 1..) = cr.read(&mut b).await {
                        up.fetch_add(n as u64, Ordering::Relaxed);
                        if sw.write_all(&b[..n]).await.is_err() {
                            break;
                        }
                    }
                    let _ = sw.shutdown().await;
                };
                let d = async {
                    let mut b = vec![0u8; 16384];
                    while let Ok(n @ 1..) = sr.read(&mut b).await {
                        down.fetch_add(n as u64, Ordering::Relaxed);
                        if cw.write_all(&b[..n]).await.is_err() {
                            break;
                        }
                    }
                    let _ = cw.shutdown().await;
                };
                tokio::join!(a, d);
            });
        }
    });
    url
}

fn quantile(mut v: Vec<f64>, q: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let i = ((v.len() as f64 - 1.0) * q).round() as usize;
    (v[i] * 1000.0).round() / 1000.0
}

#[tokio::main(flavor = "multi_thread")]
async fn main() {
    let args: Vec<usize> = std::env::args().skip(1).map(|a| a.parse().unwrap()).collect();
    let (operations, concurrency) = (
        args.first().copied().unwrap_or(200),
        args.get(1).copied().unwrap_or(16),
    );
    let key = LocalKey::from_seed(&[3; 32]);
    let private = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let private_at = private.local_addr().unwrap();
    let channel = Arc::new(PrivateChannel::new(key.clone(), Role::Provider, NETWORK).unwrap());
    let body = "x".repeat(ANSWER);
    let router = Router::new().route(
        "/answer",
        get(move || {
            let b = body.clone();
            async move { b }
        }),
    );
    tokio::spawn(Arc::clone(&channel).serve(private, router));
    let plain = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let plain_at = plain.local_addr().unwrap();
    let c = Arc::clone(&channel);
    let public = Router::new().route(
        "/v1/encryption-identity",
        get(move || {
            let c = Arc::clone(&c);
            async move { Json(c.identity(SystemClock.now())) }
        }),
    );
    tokio::spawn(async move { axum::serve(plain, public).await.unwrap() });
    let (up, down) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let url = relay(plain_at, private_at, Arc::clone(&up), Arc::clone(&down)).await;
    let dir = std::env::temp_dir().join(format!("private-bench-{}", std::process::id()));
    std::fs::write(&dir, "key").unwrap();
    let gateway = Arc::new(Gateway::new(&url, &dir).unwrap());
    let _ = server_name;

    let one = |gateway: Arc<Gateway>| async move {
        let way = gateway
            .reach(
                Role::Provider,
                key_address(),
                NETWORK,
                Duration::from_secs(30),
            )
            .await
            .map_err(|e| e.to_string())?;
        let url = format!("{}/answer", way.base);
        let r = way
            .http
            .send(reqwest::Method::GET, &url, &[], Vec::new())
            .await
            .map_err(|e| e.to_string())?;
        let n = r.bytes().await.map_err(|e| e.to_string())?.len();
        if n == ANSWER {
            Ok(())
        } else {
            Err(format!("{n} bytes"))
        }
    };
    fn key_address() -> mbongo_core::Address {
        LocalKey::from_seed(&[3; 32]).address()
    }

    for _ in 0..10 {
        one(Arc::clone(&gateway)).await.unwrap(); // warm up
    }
    up.store(0, Ordering::SeqCst);
    down.store(0, Ordering::SeqCst);
    let mut times = Vec::new();
    for _ in 0..operations {
        let t = Instant::now();
        one(Arc::clone(&gateway)).await.unwrap();
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let (sent, received) = (
        up.load(Ordering::SeqCst) as f64 / operations as f64,
        down.load(Ordering::SeqCst) as f64 / operations as f64,
    );
    let started = Instant::now();
    let tasks: Vec<_> = (0..concurrency).map(|_| tokio::spawn(one(Arc::clone(&gateway)))).collect();
    let mut errors = 0;
    for t in tasks {
        if !matches!(t.await, Ok(Ok(()))) {
            errors += 1;
        }
    }
    let together = started.elapsed().as_secs_f64() * 1000.0;
    std::fs::remove_file(dir).ok();
    println!(
        "{}",
        serde_json::json!({
            "channel": CHANNEL, "operations": operations,
            "ms_median": quantile(times.clone(), 0.5), "ms_p95": quantile(times, 0.95),
            "bytes_to_service": sent.round(), "bytes_from_service": received.round(),
            "concurrent": concurrency, "concurrent_ms": (together * 10.0).round() / 10.0, "concurrent_errors": errors,
        })
    );
}
