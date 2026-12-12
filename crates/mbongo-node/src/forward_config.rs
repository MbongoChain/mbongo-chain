//! The two files of authenticated forwarding between hosts (S3,
//! `docs/architecture/S3_AUTHENTICATED_FORWARDING_PROPOSAL.md` §5), and the TLS
//! configuration each one gives.
//!
//! - `mbongo-forward-listener-v1`, on the producer (`--forward-listener`);
//! - `mbongo-producer-endpoint-v1`, on a follower (`--producer-endpoint`).
//!
//! Certificates are verified by `rustls`, as its defaults do, and no option
//! relaxes it. TLS 1.3 only, with early data and session resumption off: a
//! resumed session would not verify the certificate again.
//!
//! The keys belong to the connection and to nothing else. One that is also the
//! network's authority or this node's P2P identity is refused.

use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use reqwest::Url;
use rustls::client::danger::ServerCertVerifier;
use rustls::client::{Resumption, WebPkiServerVerifier};
use rustls::crypto::{ring, CryptoProvider};
use rustls::pki_types::pem::{self, PemObject};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::{NoServerSessionStorage, WebPkiClientVerifier};
use rustls::{CertificateError, ClientConfig, RootCertStore, ServerConfig};
use serde::Deserialize;

use crate::producer_key::check_private;

/// The producer's file.
pub const LISTENER_SCHEMA: &str = "mbongo-forward-listener-v1";
/// The follower's file.
pub const ENDPOINT_SCHEMA: &str = "mbongo-producer-endpoint-v1";
/// A certificate that ends within this time is reported at start.
const EXPIRY_NOTICE: Duration = Duration::from_secs(30 * 24 * 3600);
/// Longest follower name, in characters.
const MAX_NAME: usize = 64;

/// The SHA-256 of a certificate, as it is on the wire (DER).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    /// The fingerprint of `certificate`.
    pub fn of(certificate: &CertificateDer<'_>) -> Self {
        // The SHA-256 that rustls already uses, so this needs no other crate.
        let suite = ring::cipher_suite::TLS13_AES_128_GCM_SHA256.tls13().expect("a TLS 1.3 suite");
        let digest = suite.common.hash_provider.hash(certificate.as_ref());
        Self(digest.as_ref().try_into().expect("SHA-256 gives 32 bytes"))
    }

    fn parse(text: &str) -> Option<Self> {
        let mut bytes = [0u8; 32];
        hex::decode_to_slice(text, &mut bytes).ok()?;
        Some(Self(bytes))
    }
}

impl std::fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

/// One node the producer takes transactions from.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FollowerEntry {
    name: String,
    certificate_sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListenerFile {
    schema: String,
    listen: SocketAddr,
    certificate: PathBuf,
    key: PathBuf,
    client_anchors: PathBuf,
    followers: Vec<FollowerEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EndpointFile {
    schema: String,
    url: String,
    trust_anchors: PathBuf,
    certificate: PathBuf,
    key: PathBuf,
}

/// The nodes a producer accepts, by certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Followers(Vec<(Fingerprint, String)>);

impl Followers {
    /// The list as the listener file holds it now.
    ///
    /// # Errors
    ///
    /// If the file is not a valid listener file. The caller then accepts no one.
    pub fn read(path: &Path) -> Result<Self, String> {
        Self::check(&read_listener_file(path)?.followers).map_err(|e| shown(path, &e))
    }

    fn check(entries: &[FollowerEntry]) -> Result<Self, String> {
        let mut list: Vec<(Fingerprint, String)> = Vec::with_capacity(entries.len());
        for entry in entries {
            let name = &entry.name;
            // It is written to the log: no spaces, quotes or control characters.
            let plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
            if name.is_empty() || name.len() > MAX_NAME || !name.chars().all(plain) {
                return Err(format!(
                    "a follower name is 1 to {MAX_NAME} letters, digits, '-', '_' or '.'"
                ));
            }
            let print = Fingerprint::parse(&entry.certificate_sha256).ok_or_else(|| {
                format!("follower {name}: certificate_sha256 is not 64 hex characters")
            })?;
            if list.iter().any(|(p, n)| *p == print || n == name) {
                return Err(format!("follower {name}: listed twice"));
            }
            list.push((print, name.clone()));
        }
        if list.is_empty() {
            return Err("followers is empty: no node could forward".to_string());
        }
        Ok(Self(list))
    }

    /// The name of the node whose certificate this is, if it is accepted.
    pub fn name_of(&self, certificate: Fingerprint) -> Option<&str> {
        self.0.iter().find(|(p, _)| *p == certificate).map(|(_, n)| n.as_str())
    }
}

/// What the producer's forward listener needs.
pub struct ListenerConfig {
    /// The file, whose `followers` are read again for each connection.
    pub path: PathBuf,
    /// The address to listen on.
    pub listen: SocketAddr,
    /// TLS 1.3, with a verified certificate from the client.
    pub tls: Arc<ServerConfig>,
    /// The check of a client's certificate that `tls` makes, kept to make it
    /// again at each request.
    pub verifier: Arc<dyn rustls::server::danger::ClientCertVerifier>,
    /// The fingerprint of this listener's own certificate.
    pub fingerprint: Fingerprint,
    /// How many nodes the list accepts at start.
    pub followers: usize,
    /// What the operator should know, and that stops nothing.
    pub notice: Option<String>,
}

impl ListenerConfig {
    /// Reads and checks the producer's file. `chain_keys` are the public keys
    /// that its certificate must not use.
    ///
    /// # Errors
    ///
    /// A description that names files, and never shows what a key file holds.
    pub fn load(path: &Path, chain_keys: &[[u8; 32]]) -> Result<Self, String> {
        let file = read_listener_file(path)?;
        Self::from_file(path, &file, chain_keys).map_err(|e| shown(path, &e))
    }

    fn from_file(
        path: &Path,
        file: &ListenerFile,
        chain_keys: &[[u8; 32]],
    ) -> Result<Self, String> {
        let followers = Followers::check(&file.followers)?.0.len();
        let provider = Arc::new(ring::default_provider());
        let own = Identity::load(path, &file.certificate, &file.key, chain_keys)?;
        let notice = own.check_validity(UnixTime::now(), Role::Server, &provider)?;
        let anchors = Arc::new(read_anchors(path, &file.client_anchors)?);
        let verifier = WebPkiClientVerifier::builder_with_provider(anchors, Arc::clone(&provider))
            .build()
            .map_err(|e| format!("client_anchors: {e}"))?;
        let fingerprint = own.fingerprint();
        let mut tls = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| e.to_string())?
            .with_client_cert_verifier(Arc::clone(&verifier))
            .with_single_cert(own.chain, own.key)
            .map_err(|e| format!("certificate and key: {e}"))?;
        tls.max_early_data_size = 0;
        tls.send_tls13_tickets = 0;
        tls.session_storage = Arc::new(NoServerSessionStorage {});
        Ok(Self {
            path: path.to_path_buf(),
            listen: file.listen,
            tls: Arc::new(tls),
            verifier,
            fingerprint,
            followers,
            notice,
        })
    }
}

/// Where a follower's producer is, and how the two recognise each other.
pub struct ProducerEndpoint {
    /// `https://<host>[:port]/rpc`.
    pub url: Url,
    /// TLS 1.3, with this node's certificate, and no anchors but the file's.
    pub tls: ClientConfig,
    /// The fingerprint of this node's certificate: what the producer lists.
    pub fingerprint: Fingerprint,
    /// What the operator should know, and that stops nothing.
    pub notice: Option<String>,
}

impl ProducerEndpoint {
    /// Reads and checks a follower's file. `chain_keys` are the public keys
    /// that its certificate must not use.
    ///
    /// # Errors
    ///
    /// A description that names files, and never shows what a key file holds.
    pub fn load(path: &Path, chain_keys: &[[u8; 32]]) -> Result<Self, String> {
        let file: EndpointFile = read_json(path)?;
        Self::from_file(path, &file, chain_keys).map_err(|e| shown(path, &e))
    }

    fn from_file(
        path: &Path,
        file: &EndpointFile,
        chain_keys: &[[u8; 32]],
    ) -> Result<Self, String> {
        if file.schema != ENDPOINT_SCHEMA {
            return Err(format!("schema must be {ENDPOINT_SCHEMA}"));
        }
        let url = producer_url(&file.url)?;
        let provider = Arc::new(ring::default_provider());
        let own = Identity::load(path, &file.certificate, &file.key, chain_keys)?;
        let notice = own.check_validity(UnixTime::now(), Role::Client, &provider)?;
        let anchors = read_anchors(path, &file.trust_anchors)?;
        let fingerprint = own.fingerprint();
        let mut tls = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| e.to_string())?
            .with_root_certificates(anchors)
            .with_client_auth_cert(own.chain, own.key)
            .map_err(|e| format!("certificate and key: {e}"))?;
        tls.enable_early_data = false;
        tls.resumption = Resumption::disabled();
        Ok(Self {
            url,
            tls,
            fingerprint,
            notice,
        })
    }
}

/// `https://<host>[:port]`, as `https://<host>[:port]/rpc`.
fn producer_url(text: &str) -> Result<Url, String> {
    // The text itself is never shown: a URL can carry credentials.
    let refuse = || "url must be https://<host>[:port] and nothing else".to_string();
    let mut url = Url::parse(text).map_err(|_| refuse())?;
    let bare = url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    if url.scheme() != "https" || url.host_str().is_none() || !bare {
        return Err(refuse());
    }
    url.set_path("/rpc");
    Ok(url)
}

fn shown(path: &Path, why: &str) -> String {
    format!("{}: {why}", path.display())
}

/// Why a PEM file was refused. Never the library's own words: for a file that
/// has lost its line breaks they hold the file, which can be a private key.
fn pem_error(error: &pem::Error) -> String {
    match error {
        pem::Error::Io(e) => e.to_string(),
        pem::Error::NoItemsFound => "it holds nothing of the expected kind".to_string(),
        _ => "not a valid PEM file".to_string(),
    }
}

/// The most a configuration file may hold. The listener's list is read again
/// while the node runs, so its size bounds that work.
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| shown(path, &e.to_string()))?;
    let mut bytes = Vec::new();
    file.take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| shown(path, &e.to_string()))?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(shown(
            path,
            &format!("larger than {MAX_CONFIG_BYTES} bytes"),
        ));
    }
    serde_json::from_slice(&bytes).map_err(|e| shown(path, &e.to_string()))
}

fn read_listener_file(path: &Path) -> Result<ListenerFile, String> {
    let file: ListenerFile = read_json(path)?;
    if file.schema != LISTENER_SCHEMA {
        return Err(shown(path, &format!("schema must be {LISTENER_SCHEMA}")));
    }
    Ok(file)
}

/// The file `name`, which has to sit beside `config` or below it.
fn beside(config: &Path, name: &Path) -> Result<PathBuf, String> {
    let below = name.components().all(|c| matches!(c, Component::Normal(_)));
    if !below || name.as_os_str().is_empty() {
        return Err("the files it names must sit beside it".to_string());
    }
    Ok(config.parent().unwrap_or(Path::new(".")).join(name))
}

fn read_certificates(
    config: &Path,
    name: &Path,
) -> Result<(PathBuf, Vec<CertificateDer<'static>>), String> {
    let path = beside(config, name)?;
    let certificates = CertificateDer::pem_file_iter(&path)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|e| shown(&path, &pem_error(&e)))?;
    if certificates.is_empty() {
        return Err(shown(&path, "no certificate"));
    }
    Ok((path, certificates))
}

fn read_anchors(config: &Path, name: &Path) -> Result<RootCertStore, String> {
    let (path, certificates) = read_certificates(config, name)?;
    let mut roots = RootCertStore::empty();
    for certificate in certificates {
        roots.add(certificate).map_err(|e| shown(&path, &e.to_string()))?;
    }
    Ok(roots)
}

#[derive(Clone, Copy)]
enum Role {
    Server,
    Client,
}

/// This node's certificate and its key.
struct Identity {
    path: PathBuf,
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
}

impl Identity {
    fn load(
        config: &Path,
        certificate: &Path,
        key: &Path,
        chain_keys: &[[u8; 32]],
    ) -> Result<Self, String> {
        let (path, chain) = read_certificates(config, certificate)?;
        // The certificate holds the public key, which rustls matches with the
        // private key later.
        let uses = |key: &[u8; 32]| chain[0].as_ref().windows(32).any(|part| part == key);
        if chain_keys.iter().any(uses) {
            return Err(shown(
                &path,
                "its key is the network's authority or this node's P2P identity: make a key \
                 for this connection only",
            ));
        }
        let key_path = beside(config, key)?;
        check_private(&key_path, "forwarding key file")?;
        let key = PrivateKeyDer::from_pem_file(&key_path)
            .map_err(|e| shown(&key_path, &pem_error(&e)))?;
        Ok(Self { path, chain, key })
    }

    fn fingerprint(&self) -> Fingerprint {
        Fingerprint::of(&self.chain[0])
    }

    /// Refuses a certificate that the other side could not accept now, and
    /// gives a notice if that is so soon.
    fn check_validity(
        &self,
        now: UnixTime,
        role: Role,
        provider: &Arc<CryptoProvider>,
    ) -> Result<Option<String>, String> {
        self.verify_at(now, role, provider).map_err(|e| shown(&self.path, &e))?;
        let soon = Duration::from_secs(now.as_secs()).saturating_add(EXPIRY_NOTICE);
        let later = self.verify_at(UnixTime::since_unix_epoch(soon), role, provider);
        Ok(later.err().map(|e| {
            shown(
                &self.path,
                &format!("it will not be valid in 30 days, replace it now ({e})"),
            )
        }))
    }

    /// Dates, use and form at `time`. Who issued it is the other side's
    /// question: this node may not hold the authority.
    fn verify_at(
        &self,
        time: UnixTime,
        role: Role,
        provider: &Arc<CryptoProvider>,
    ) -> Result<(), String> {
        let (leaf, rest) = (&self.chain[0], &self.chain[1..]);
        let mut roots = RootCertStore::empty();
        roots.add(leaf.clone()).map_err(|e| e.to_string())?;
        let roots = Arc::new(roots);
        let provider = Arc::clone(provider);
        let result = match role {
            Role::Server => {
                let any = ServerName::try_from("localhost").map_err(|e| e.to_string())?;
                WebPkiServerVerifier::builder_with_provider(roots, provider)
                    .build()
                    .map_err(|e| e.to_string())?
                    .verify_server_cert(leaf, rest, &any, &[], time)
                    .map(|_| ())
            }
            Role::Client => WebPkiClientVerifier::builder_with_provider(roots, provider)
                .build()
                .map_err(|e| e.to_string())?
                .verify_client_cert(leaf, rest, time)
                .map(|_| ()),
        };
        // rustls checks the dates and the use before the issuer and the name,
        // so these answers mean that both were right.
        match result {
            Ok(())
            | Err(rustls::Error::InvalidCertificate(
                CertificateError::UnknownIssuer
                | CertificateError::BadSignature
                | CertificateError::NotValidForName
                | CertificateError::NotValidForNameContext { .. },
            )) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(test)]
#[path = "forward_config_tests.rs"]
mod tests;
