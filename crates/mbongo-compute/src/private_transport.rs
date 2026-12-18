//! A consumer talks to a provider or a verifier **through** a gateway that
//! cannot read it: TLS 1.3, from the consumer's own program to the service's
//! own process. The gateway relays bytes (`CONNECT`), and nothing else.
//!
//! ```text
//! consumer ══ TLS 1.3 ══════ gateway (relays) ══════════> provider or verifier
//! ```
//!
//! No cryptography is defined here. TLS is `rustls`, the certificate is
//! `rcgen`'s, and everything inside the tunnel is what already existed: signed
//! requests, replay protection, tasks, receipts and reports.
//!
//! **Who is at the other end** is what TLS alone cannot say, because the
//! gateway carries the certificate. So the service signs its trust anchor with
//! its chain key ([`EncryptionIdentity`]), the one that signs its receipts or
//! its reports. The consumer pins that address, and takes it from nobody else.
//! Another certificate, role, network or signer is refused before anything is
//! sent.
//!
//! The TLS key is made when the service starts and is never written: a
//! recording is of no use to someone who later takes the service's files.
//!
//! **The key exchange is X25519MLKEM768 and nothing else** (RFC 10024): a
//! recording is of no use either to someone who later has a quantum computer,
//! as long as ML-KEM or X25519 holds. Both ends offer only that group, so a
//! peer without it is refused at the handshake, and there is nothing to fall
//! back to. The certificate and the statement are still signed classically.
//!
//! **What stays visible to the gateway:** who asks (its own access key), which
//! service, when, for how long, and how many bytes. **What this does not
//! protect:** the service at the other end reads everything, and so does who
//! controls its computer. `docs/architecture/GATEWAY_CONFIDENTIAL_COMPUTE.md`.

use std::future::Future;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::routing::get;
use axum::{Json, Router};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use mbongo_core::{Address, ChainId};
use rcgen::{BasicConstraints, Certificate, CertificateParams, IsCa, KeyUsagePurpose};
use reqwest::Url;
use rustls::crypto::aws_lc_rs;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::NamedGroup;
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

use crate::clock::{Clock, SystemClock};
use crate::data_plane::LocalKey;
use crate::identity::verify_signature;

/// The statement's schema.
pub const IDENTITY_SCHEMA: &str = "encryption-identity-v1";
/// Domain of the signed bytes.
pub const IDENTITY_DOMAIN: &str = "mbongo-encryption-identity:v1";
/// The only channel there is: TLS 1.3, with the hybrid key exchange of RFC
/// 10024 and no other. Another one gets another name here, and a client that
/// does not know it refuses it: there is no silent downgrade.
pub const CHANNEL: &str = "TLS1.3+X25519MLKEM768";
/// The one key exchange group of the channel.
pub const GROUP: NamedGroup = NamedGroup::X25519MLKEM768;

/// The cryptography of the channel: `aws-lc-rs`, for its ML-KEM, with
/// X25519MLKEM768 as the only key exchange. Nothing else in this program uses
/// it, and nothing installs it as a default.
pub fn hybrid_provider() -> CryptoProvider {
    CryptoProvider {
        kx_groups: vec![aws_lc_rs::kx_group::X25519MLKEM768],
        ..aws_lc_rs::default_provider()
    }
}

/// A client's TLS configuration for a channel whose certificate `anchor`
/// vouches for: TLS 1.3, the hybrid group only, nothing resumed.
pub fn client_tls(anchor: CertificateDer<'static>) -> Result<ClientConfig, PrivateError> {
    let mut roots = RootCertStore::empty();
    roots.add(anchor).map_err(|_| PrivateError::Malformed)?;
    let mut tls = ClientConfig::builder_with_provider(Arc::new(hybrid_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| PrivateError::Channel)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.resumption = rustls::client::Resumption::disabled();
    tls.enable_early_data = false;
    Ok(tls)
}
/// The scheme of the signature. Named, so that another can follow.
pub const SIGNATURE_SCHEME: &str = "ed25519";
/// Where a service says who it is, on its own loopback port. Public.
pub const IDENTITY_PATH: &str = "/v1/encryption-identity";
/// Where a gateway passes that on, followed by a [`server_name`].
pub const GATEWAY_IDENTITY_PATH: &str = "/v1/mbongo/private/";
/// How long a statement holds. It is signed again for each request.
pub const IDENTITY_TTL_SECS: u64 = 600;
/// Clock difference tolerated.
const MAX_CLOCK_SKEW_SECS: u64 = 30;
/// Most connections at once, handshakes included.
const MAX_CONNECTIONS: usize = 32;
/// Longest handshake.
const HANDSHAKE: Duration = Duration::from_secs(10);
/// Longest wait for the next request on an open connection.
const IDLE: Duration = Duration::from_secs(120);
/// Largest statement read from a gateway.
const MAX_IDENTITY_BYTES: usize = 16 * 1024;

/// What the service at the other end does. A provider's identity cannot stand
/// in for a verifier's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Runs jobs, and signs receipts.
    Provider,
    /// Computes answers again, and signs reports.
    Verifier,
}

impl Role {
    fn word(self) -> &'static str {
        match self {
            Self::Provider => "provider",
            Self::Verifier => "verifier",
        }
    }
}

/// The name in the certificate, and in the gateway's `CONNECT`. Made from the
/// pinned address, so nobody chooses it. It resolves nowhere.
pub fn server_name(role: Role, address: Address) -> String {
    let short = &hex::encode(address.0)[..32];
    format!("{short}.{}.mbongo.internal", role.word())
}

/// What a service signs about its channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EncryptionIdentity {
    /// [`IDENTITY_SCHEMA`].
    pub schema: String,
    /// What it does.
    pub role: Role,
    /// Hex address of the key that signs this, and its receipts or reports.
    pub address: String,
    /// Hex chain id: an identity of a test network is of no use on another.
    pub chain_id: String,
    /// [`CHANNEL`].
    pub channel: String,
    /// Hex DER of the one certificate that can vouch for the channel.
    pub trust_anchor: String,
    /// [`SIGNATURE_SCHEME`].
    pub signature_scheme: String,
    /// Start of validity.
    pub issued_at: u64,
    /// End of validity.
    pub expires_at: u64,
}

/// An [`EncryptionIdentity`], as the exact text that was signed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedIdentity {
    /// The text.
    pub identity: String,
    /// Hex signature.
    pub signature: String,
}

/// Why there is no private channel. Nothing was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PrivateError {
    /// Not a gateway on this computer, or not a usable key file.
    #[error("PRIVATE_GATEWAY_INVALID")]
    Gateway,
    /// The gateway does not answer.
    #[error("PRIVATE_GATEWAY_UNREACHABLE")]
    Unreachable,
    /// The gateway refuses this access key, or knows no such service.
    #[error("PRIVATE_GATEWAY_REFUSED")]
    Refused,
    /// Not this format.
    #[error("PRIVATE_IDENTITY_MALFORMED")]
    Malformed,
    /// Not signed by the pinned address: a substituted recipient.
    #[error("PRIVATE_IDENTITY_BAD_SIGNATURE")]
    BadSignature,
    /// Signed by it, for another role, network or channel.
    #[error("PRIVATE_IDENTITY_WRONG_PURPOSE")]
    WrongPurpose,
    /// Too old, not started, or valid for too long.
    #[error("PRIVATE_IDENTITY_EXPIRED")]
    Expired,
    /// TLS could not be set up here.
    #[error("PRIVATE_CHANNEL_FAILED")]
    Channel,
}

fn signed_bytes(text: &str) -> Vec<u8> {
    format!("{IDENTITY_DOMAIN}\n{text}").into_bytes()
}

impl SignedIdentity {
    /// The trust anchor, if `address` signed it for this role and network, and
    /// it holds now.
    pub fn verify(
        &self,
        role: Role,
        address: Address,
        chain_id: ChainId,
        now: u64,
    ) -> Result<CertificateDer<'static>, PrivateError> {
        let signature = hex::decode(&self.signature)
            .ok()
            .and_then(|s| <[u8; 64]>::try_from(s).ok())
            .ok_or(PrivateError::Malformed)?;
        if !verify_signature(&address, &signed_bytes(&self.identity), &signature) {
            return Err(PrivateError::BadSignature);
        }
        let d: EncryptionIdentity =
            serde_json::from_str(&self.identity).map_err(|_| PrivateError::Malformed)?;
        if d.schema != IDENTITY_SCHEMA {
            return Err(PrivateError::Malformed);
        }
        if d.role != role
            || d.address != hex::encode(address.0)
            || d.chain_id != hex::encode(chain_id.0)
            || d.channel != CHANNEL
            || d.signature_scheme != SIGNATURE_SCHEME
        {
            return Err(PrivateError::WrongPurpose);
        }
        let held = d.expires_at.checked_sub(d.issued_at);
        if d.issued_at > now.saturating_add(MAX_CLOCK_SKEW_SECS)
            || now > d.expires_at
            || held.is_none_or(|held| held > IDENTITY_TTL_SECS)
        {
            return Err(PrivateError::Expired);
        }
        let der = hex::decode(&d.trust_anchor).map_err(|_| PrivateError::Malformed)?;
        Ok(CertificateDer::from(der))
    }
}

// ── the service's end ────────────────────────────────────────────────

/// The private channel of one service.
pub struct PrivateChannel {
    /// Connections that completed the hybrid handshake, and those that did
    /// not. Counts only: nothing of what they carried.
    pub hybrid: std::sync::atomic::AtomicU64,
    /// See `hybrid`.
    pub refused: std::sync::atomic::AtomicU64,
    key: LocalKey,
    role: Role,
    chain_id: ChainId,
    anchor: Vec<u8>,
    tls: Arc<ServerConfig>,
}

impl PrivateChannel {
    /// A channel for the service whose chain key is `key`. Its TLS key is new,
    /// and exists in this process only. Where it listens is the operator's
    /// business: a gateway is told that by its own operator, not by this.
    pub fn new(key: LocalKey, role: Role, chain_id: ChainId) -> Result<Self, PrivateError> {
        let failed = |_| PrivateError::Channel;
        let mut authority = CertificateParams::new(Vec::new());
        authority.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        authority.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        let authority = Certificate::from_params(authority).map_err(failed)?;
        let name = server_name(role, key.address());
        let leaf = Certificate::from_params(CertificateParams::new(vec![name])).map_err(failed)?;
        let certificate = leaf.serialize_der_with_signer(&authority).map_err(failed)?;
        let secret =
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf.serialize_private_key_der()));
        let mut tls = ServerConfig::builder_with_provider(Arc::new(hybrid_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|_| PrivateError::Channel)?
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(certificate)], secret)
            .map_err(|_| PrivateError::Channel)?;
        // Every connection is a full handshake: nothing is resumed, and no
        // request can be sent early, where it could be replayed.
        tls.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});
        tls.send_tls13_tickets = 0;
        tls.max_early_data_size = 0;
        Ok(Self {
            hybrid: std::sync::atomic::AtomicU64::new(0),
            refused: std::sync::atomic::AtomicU64::new(0),
            key,
            role,
            chain_id,
            anchor: authority.serialize_der().map_err(failed)?,
            tls: Arc::new(tls),
        })
    }

    /// The statement, from `now` on.
    pub fn identity(&self, now: u64) -> SignedIdentity {
        let identity = serde_json::to_string(&EncryptionIdentity {
            schema: IDENTITY_SCHEMA.to_owned(),
            role: self.role,
            address: hex::encode(self.key.address().0),
            chain_id: hex::encode(self.chain_id.0),
            channel: CHANNEL.to_owned(),
            trust_anchor: hex::encode(&self.anchor),
            signature_scheme: SIGNATURE_SCHEME.to_owned(),
            issued_at: now,
            expires_at: now + IDENTITY_TTL_SECS,
        })
        .unwrap_or_default();
        let signature = hex::encode(self.key.sign(&signed_bytes(&identity)));
        SignedIdentity {
            identity,
            signature,
        }
    }

    /// The route that gives the statement. It belongs on the service's plain
    /// port: it is public, and proves itself.
    pub fn identity_router(self: &Arc<Self>) -> Router {
        let channel = Arc::clone(self);
        let answer = move || async move { Json(channel.identity(SystemClock.now())) };
        Router::new().route(IDENTITY_PATH, get(answer))
    }

    /// Serves `router` inside the channel, until it is dropped.
    pub async fn serve(self: Arc<Self>, listener: TcpListener, router: Router) {
        let acceptor = TlsAcceptor::from(Arc::clone(&self.tls));
        let places = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
        loop {
            let Ok(place) = Arc::clone(&places).acquire_owned().await else {
                return;
            };
            let Ok((stream, _)) = listener.accept().await else {
                // Out of handles, for instance: not a reason to stop.
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            let (acceptor, router, channel) = (acceptor.clone(), router.clone(), Arc::clone(&self));
            tokio::spawn(async move {
                let _place = place;
                let count = |n: &std::sync::atomic::AtomicU64| {
                    n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                };
                // Small writes go at once: a request and its answer are a few
                // records, and waiting to group them costs tens of milliseconds.
                let _ = stream.set_nodelay(true);
                let Ok(Ok(stream)) = tokio::time::timeout(HANDSHAKE, acceptor.accept(stream)).await
                else {
                    count(&channel.refused);
                    return;
                };
                // Only one group was offered, so no other can be here. Checked
                // all the same, before a byte of the request is read.
                let group = stream
                    .get_ref()
                    .1
                    .negotiated_key_exchange_group()
                    .map(rustls::crypto::SupportedKxGroup::name);
                if group != Some(GROUP) {
                    log::error!("private channel: a handshake without the hybrid group: closed");
                    count(&channel.refused);
                    return;
                }
                count(&channel.hybrid);
                // Not logged: an error here is the relay's doing, or the
                // consumer leaving.
                let _ = hyper::server::conn::http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(IDLE)
                    .serve_connection(TokioIo::new(stream), TowerToHyperService::new(router))
                    .await;
            });
        }
    }
}

// ── the consumer's end ───────────────────────────────────────────────

/// A gateway, as a way through and nothing more.
#[derive(Clone)]
pub struct Gateway {
    base: Url,
    /// The access key it gave this consumer. It opens no conversation.
    key: String,
}

impl std::fmt::Debug for Gateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Gateway({}, key redacted)", self.base)
    }
}

/// A verified way to one service: its base URL, and the only HTTP client that
/// may be used for it.
#[derive(Debug, Clone)]
pub struct PrivateEndpoint {
    /// The pinned address.
    pub address: Address,
    /// `https://` and the [`server_name`].
    pub base: String,
    /// Trusts the signed certificate and no other, speaks TLS 1.3 and no less,
    /// follows no redirect, and leaves through the gateway only.
    pub http: reqwest::Client,
}

fn client() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
}

impl Gateway {
    /// The gateway at `url`, with the access key in `key_file`. On this
    /// computer only, or at the end of an SSH tunnel: the access key travels
    /// in clear up to there.
    pub fn new(url: &str, key_file: &Path) -> Result<Self, PrivateError> {
        let base = Url::parse(url).map_err(|_| PrivateError::Gateway)?;
        let host = base.host_str().unwrap_or_default().trim_matches(['[', ']']);
        let loopback = host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
        if base.scheme() != "http" || !loopback || base.path() != "/" {
            return Err(PrivateError::Gateway);
        }
        let key = std::fs::read_to_string(key_file).map_err(|_| PrivateError::Gateway)?;
        let key = key.trim().to_owned();
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(PrivateError::Gateway);
        }
        Ok(Self { base, key })
    }

    async fn ask(&self, name: &str) -> Result<SignedIdentity, PrivateError> {
        let http = client()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| PrivateError::Channel)?;
        let url = self
            .base
            .join(&format!("{GATEWAY_IDENTITY_PATH}{name}"))
            .map_err(|_| PrivateError::Gateway)?;
        let answer = http.get(url).bearer_auth(&self.key).send().await;
        let mut answer = answer.map_err(|_| PrivateError::Unreachable)?;
        if !answer.status().is_success() {
            return Err(PrivateError::Refused);
        }
        // Read in parts, and no further than the limit: a gateway cannot make
        // this program hold more.
        let mut bytes = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(|_| PrivateError::Unreachable)? {
            if bytes.len() + part.len() > MAX_IDENTITY_BYTES {
                return Err(PrivateError::Malformed);
            }
            bytes.extend_from_slice(&part);
        }
        serde_json::from_slice(&bytes).map_err(|_| PrivateError::Malformed)
    }

    /// A private way to the service of `address`. What the gateway says is
    /// believed only as far as that address signed it.
    pub async fn reach(
        &self,
        role: Role,
        address: Address,
        chain_id: ChainId,
        timeout: Duration,
    ) -> Result<PrivateEndpoint, PrivateError> {
        let name = server_name(role, address);
        let signed = self.ask(&name).await?;
        let anchor = signed.verify(role, address, chain_id, SystemClock.now())?;
        let tls = client_tls(anchor)?;
        let authorization = reqwest::header::HeaderValue::from_str(&format!("Bearer {}", self.key))
            .map_err(|_| PrivateError::Gateway)?;
        let way = reqwest::Proxy::https(self.base.clone())
            .map_err(|_| PrivateError::Gateway)?
            .custom_http_auth(authorization);
        let http = client()
            .proxy(way)
            .use_preconfigured_tls(tls)
            .https_only(true)
            .http1_only()
            .timeout(timeout)
            .build()
            .map_err(|_| PrivateError::Channel)?;
        Ok(PrivateEndpoint {
            address,
            base: format!("https://{name}"),
            http,
        })
    }
}

/// Binds the channel's port, beside the service's own. Loopback only, like it.
/// Inside a Tokio runtime.
fn bind(address: std::net::SocketAddr) -> Result<TcpListener, String> {
    if !address.ip().is_loopback() {
        return Err("refusing to bind: the private channel binds loopback only".to_owned());
    }
    // Through `std`: its sockets are never inherited by a runner.
    let listener = std::net::TcpListener::bind(address)
        .map_err(|e| format!("bind {address}: {}", e.kind()))?;
    listener.set_nonblocking(true).map_err(|e| format!("bind: {}", e.kind()))?;
    TcpListener::from_std(listener).map_err(|e| format!("bind: {}", e.kind()))
}

/// Opens the channel if the operator asked for one: its routes for the plain
/// port, and the task that serves it.
pub fn open(
    address: Option<std::net::SocketAddr>,
    key: LocalKey,
    role: Role,
    chain_id: ChainId,
    router: Router,
) -> Result<(Router, impl Future<Output = ()> + Send), String> {
    let channel = match address {
        None => None,
        Some(address) => {
            let listener = bind(address)?;
            let channel = PrivateChannel::new(key, role, chain_id).map_err(|e| e.to_string())?;
            Some((Arc::new(channel), listener))
        }
    };
    let plain = channel.as_ref().map_or_else(Router::new, |(c, _)| c.identity_router());
    let serve = async move {
        match channel {
            Some((channel, listener)) => channel.serve(listener, router).await,
            None => std::future::pending().await,
        }
    };
    Ok((plain, serve))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_000_000;
    const NETWORK: ChainId = ChainId([3; 32]);

    fn key(seed: u8) -> LocalKey {
        LocalKey::from_seed(&[seed; 32])
    }

    fn channel() -> PrivateChannel {
        PrivateChannel::new(key(9), Role::Provider, NETWORK).unwrap()
    }

    fn refused(s: &SignedIdentity, role: Role, seed: u8, chain: ChainId, now: u64) -> PrivateError {
        s.verify(role, key(seed).address(), chain, now).unwrap_err()
    }

    #[test]
    fn an_identity_holds_for_its_signer_role_and_network_and_for_a_while() {
        let s = channel().identity(NOW);
        s.verify(Role::Provider, key(9).address(), NETWORK, NOW).unwrap();
        let other = ChainId([4; 32]);
        assert_eq!(
            refused(&s, Role::Provider, 8, NETWORK, NOW),
            PrivateError::BadSignature
        );
        assert_eq!(
            refused(&s, Role::Verifier, 9, NETWORK, NOW),
            PrivateError::WrongPurpose
        );
        assert_eq!(
            refused(&s, Role::Provider, 9, other, NOW),
            PrivateError::WrongPurpose
        );
        for now in [NOW + IDENTITY_TTL_SECS + 1, NOW - MAX_CLOCK_SKEW_SECS - 1] {
            assert_eq!(
                refused(&s, Role::Provider, 9, NETWORK, now),
                PrivateError::Expired
            );
        }
    }

    #[test]
    fn a_changed_identity_is_refused_whatever_changed() {
        let (mine, other) = (channel(), channel());
        let s = mine.identity(NOW);
        let (a, b) = (hex::encode(&mine.anchor), hex::encode(&other.anchor));
        assert_ne!(a, b, "each start makes another TLS key");
        let mut substituted = s.clone();
        substituted.identity = s.identity.replace(&a, &b);
        assert_ne!(substituted.identity, s.identity);
        assert_eq!(
            refused(&substituted, Role::Provider, 9, NETWORK, NOW),
            PrivateError::BadSignature
        );
        // Rightly signed, and not what this client knows how to use.
        let resigned = |from: &str, to: &str| {
            let identity = s.identity.replace(from, to);
            assert_ne!(identity, s.identity);
            let signature = hex::encode(key(9).sign(&signed_bytes(&identity)));
            let s = SignedIdentity {
                identity,
                signature,
            };
            refused(&s, Role::Provider, 9, NETWORK, NOW)
        };
        assert_eq!(resigned(CHANNEL, "TLS1.2"), PrivateError::WrongPurpose);
        // The classical channel of the first version: an old service, or a
        // gateway that pretends to be one, is refused before any connection.
        assert_eq!(resigned(CHANNEL, "TLS1.3"), PrivateError::WrongPurpose);
        assert_eq!(
            resigned("\"ed25519\"", "\"none\""),
            PrivateError::WrongPurpose
        );
        assert_eq!(
            resigned("identity-v1", "identity-v2"),
            PrivateError::Malformed
        );
        let end = format!("{}", NOW + IDENTITY_TTL_SECS);
        assert_eq!(resigned(&end, "99999999999"), PrivateError::Expired);
        assert_eq!(resigned(&a, "zz"), PrivateError::Malformed);
    }

    #[test]
    fn the_channel_offers_the_hybrid_group_and_nothing_else() {
        let provider = hybrid_provider();
        let groups: Vec<NamedGroup> = provider.kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(groups, [GROUP]);
        let anchor = CertificateDer::from(channel().anchor.clone());
        let tls = client_tls(anchor).unwrap();
        assert!(!tls.enable_early_data);
        assert_eq!(channel().tls.max_early_data_size, 0);
        assert_eq!(channel().tls.send_tls13_tickets, 0);
    }

    #[test]
    fn the_name_comes_from_the_address_and_the_role() {
        let name = server_name(Role::Verifier, Address([0xab; 32]));
        assert_eq!(
            name,
            format!("{}.verifier.mbongo.internal", "ab".repeat(16))
        );
    }

    #[test]
    fn a_gateway_is_on_this_computer() {
        let dir = std::env::temp_dir().join(format!("mbongo-gateway-{}", std::process::id()));
        std::fs::write(&dir, "key\n").unwrap();
        assert!(Gateway::new("http://127.0.0.1:8750", &dir).is_ok());
        for url in [
            "http://localhost:1",
            "http://10.0.0.1:1",
            "https://127.0.0.1:1",
            "x",
        ] {
            assert_eq!(Gateway::new(url, &dir).unwrap_err(), PrivateError::Gateway);
        }
        let shown = format!("{:?}", Gateway::new("http://127.0.0.1:1", &dir).unwrap());
        assert!(!shown.contains("key\""), "{shown}");
        std::fs::remove_file(dir).unwrap();
    }
}
