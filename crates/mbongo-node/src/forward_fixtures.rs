//! The files of `tests/forward-tls`, laid out as an operator would have them.
//! Test only, and so are the keys: they are public.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde_json::{json, Value};

use crate::forward_config::Fingerprint;

const SOURCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/forward-tls");

/// A directory of its own, holding every certificate and key.
pub struct Files(PathBuf);

impl Files {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("mbongo-forward-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let files = Self(dir);
        let mut copied = 0;
        for entry in std::fs::read_dir(SOURCE).unwrap() {
            let from = entry.unwrap().path();
            let kind = from.extension().and_then(|e| e.to_str());
            if matches!(kind, Some("pem" | "key")) {
                let name = from.file_name().unwrap().to_str().unwrap();
                files.write(name, &std::fs::read_to_string(&from).unwrap());
                copied += 1;
            }
        }
        assert_eq!(copied, 26, "14 certificate files and 12 keys");
        files
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Writes a file that only its owner can read.
    pub fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::write(&path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        path
    }

    pub fn certificate(&self, name: &str) -> CertificateDer<'static> {
        CertificateDer::from_pem_file(self.path(&format!("{name}.pem"))).unwrap()
    }

    pub fn key(&self, name: &str) -> PrivateKeyDer<'static> {
        PrivateKeyDer::from_pem_file(self.path(&format!("{name}.key"))).unwrap()
    }

    /// A listener file that accepts `followers`, by the names of their files.
    pub fn listener(&self, followers: &[&str]) -> Value {
        let entry = |name: &&str| {
            let print = Fingerprint::of(&self.certificate(name)).to_string();
            json!({ "name": name, "certificate_sha256": print })
        };
        json!({
            "schema": "mbongo-forward-listener-v1",
            "listen": "127.0.0.1:0",
            "certificate": "producer.pem",
            "key": "producer.key",
            "client_anchors": "followers.pem",
            "followers": followers.iter().map(entry).collect::<Vec<_>>(),
        })
    }

    /// The endpoint file of `follower`, for a producer on `port`.
    pub fn endpoint(&self, follower: &str, port: u16) -> Value {
        json!({
            "schema": "mbongo-producer-endpoint-v1",
            "url": format!("https://localhost:{port}"),
            "trust_anchors": "producer.pem",
            "certificate": format!("{follower}.pem"),
            "key": format!("{follower}.key"),
        })
    }

    /// `text` shows nothing that a key file holds.
    pub fn assert_no_secret(&self, text: &str) {
        let mut lines = 0;
        for entry in std::fs::read_dir(&self.0).unwrap() {
            let path: PathBuf = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "key") {
                for line in key_lines(&path) {
                    assert!(!text.contains(&line), "a key is shown: {text}");
                    lines += 1;
                }
            }
        }
        assert!(lines >= 12, "only {lines} key lines to look for");
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn key_lines(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap();
    text.lines().filter(|l| !l.starts_with("-----")).map(str::to_string).collect()
}
