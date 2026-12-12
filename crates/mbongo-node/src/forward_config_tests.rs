//! The two files: what is accepted, and that everything else stops the node
//! with a message that shows no secret (T14, T13).

use serde_json::{json, Value};

use super::*;
use crate::forward_fixtures::Files;

/// `file` with each of `changes` made. `null` removes a field.
fn with(mut file: Value, changes: &Value) -> String {
    for (key, value) in changes.as_object().unwrap() {
        if value.is_null() {
            file.as_object_mut().unwrap().remove(key).expect("a field to remove");
        } else {
            file[key] = value.clone();
        }
    }
    file.to_string()
}

#[test]
fn a_fingerprint_is_the_sha256_of_the_certificate() {
    let known = CertificateDer::from(b"abc".to_vec());
    assert_eq!(
        Fingerprint::of(&known).to_string(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn a_listener_file_gives_tls_without_early_data_or_resumption() {
    let files = Files::new();
    let both = files.listener(&["follower-a", "follower-b"]);
    let path = files.write("listener.json", &both.to_string());
    let config = ListenerConfig::load(&path, &[]).unwrap();
    assert_eq!(config.followers, 2);
    assert_eq!(config.notice, None);
    assert_eq!(config.tls.max_early_data_size, 0);
    assert_eq!(config.tls.send_tls13_tickets, 0);
    assert!(!config.tls.session_storage.can_cache());
    let list = Followers::read(&path).unwrap();
    let of = |name: &str| Fingerprint::of(&files.certificate(name));
    assert_eq!(list.name_of(of("follower-b")), Some("follower-b"));
    assert_eq!(list.name_of(of("stranger")), None);
}

#[test]
fn an_endpoint_file_gives_the_rpc_path_and_no_early_data() {
    let files = Files::new();
    let path = files.write(
        "endpoint.json",
        &files.endpoint("follower-a", 9955).to_string(),
    );
    let endpoint = ProducerEndpoint::load(&path, &[]).unwrap();
    assert_eq!(endpoint.url.as_str(), "https://localhost:9955/rpc");
    assert!(!endpoint.tls.enable_early_data);
    assert_eq!(endpoint.notice, None);
    let print = Fingerprint::of(&files.certificate("follower-a"));
    assert_eq!(endpoint.fingerprint, print);
}

#[test]
fn a_wrong_listener_file_is_refused() {
    let files = Files::new();
    files.write("empty.pem", "");
    let good = files.listener(&["follower-a"]);
    let print = good["followers"][0]["certificate_sha256"].clone();
    let one = |name: &str, print: &Value| json!({"name": name, "certificate_sha256": print});
    let cases = [
        (json!({"schema": "mbongo-forward-listener-v2"}), "schema"),
        (json!({"verify": false}), "unknown field `verify`"),
        (json!({"client_anchors": null}), "missing field"),
        (json!({"listen": "producer:9955"}), "socket address"),
        (json!({"key": "nothing.key"}), "nothing.key"),
        (json!({"key": "../producer.key"}), "beside"),
        (json!({"certificate": "/etc/producer.pem"}), "beside"),
        (json!({"certificate": ""}), "beside"),
        (json!({"key": "impostor.key"}), "certificate and key"),
        (json!({"key": "producer.pem"}), "producer.pem"),
        (json!({"certificate": "producer-expired.pem"}), "expired"),
        // A client certificate, and an authority, cannot serve.
        (json!({"certificate": "follower-a.pem"}), "follower-a.pem"),
        (json!({"certificate": "authority.pem"}), "authority.pem"),
        (json!({"client_anchors": "empty.pem"}), "no certificate"),
        (json!({"followers": []}), "followers is empty"),
        (json!({"followers": [one("a", &json!("00"))]}), "64 hex"),
        (json!({"followers": [one("a b", &print)]}), "follower name"),
        (json!({"followers": [one("", &print)]}), "follower name"),
        (
            json!({"followers": [one("a", &print), one("b", &print)]}),
            "listed twice",
        ),
        (
            json!({"followers": [one("a", &print), one("a", &json!("0".repeat(64)))]}),
            "listed twice",
        ),
    ];
    assert_eq!(cases.len(), 20, "cases stated before they run");
    for (changes, why) in cases {
        let path = files.write("listener.json", &with(good.clone(), &changes));
        let Err(err) = ListenerConfig::load(&path, &[]) else {
            panic!("accepted: {changes}");
        };
        assert!(err.contains(why), "{changes}: {err}");
        assert!(err.contains("listener.json"), "{err}");
        files.assert_no_secret(&err);
    }
    // A key that has lost its line breaks, whole and cut short. The library's
    // error would hold the whole file, as decimal bytes.
    let one_line = std::fs::read_to_string(files.path("producer.key"))
        .unwrap()
        .replace(['\r', '\n'], "");
    let cut = one_line.trim_end_matches('-').to_string();
    for text in [one_line, cut] {
        files.write("broken.pem", &text);
        for field in ["key", "certificate", "client_anchors"] {
            let changes = json!({ field: "broken.pem" });
            let path = files.write("listener.json", &with(good.clone(), &changes));
            let Err(err) = ListenerConfig::load(&path, &[]) else {
                panic!("accepted: {changes}");
            };
            assert!(err.ends_with("not a valid PEM file"), "{changes}: {err}");
        }
    }
    // The file it was made from is accepted, so each change is the reason.
    let path = files.write("listener.json", &good.to_string());
    assert!(ListenerConfig::load(&path, &[]).is_ok());
}

#[test]
fn a_wrong_endpoint_file_is_refused() {
    let files = Files::new();
    let good = files.endpoint("follower-a", 9955);
    let cases = [
        (json!({"schema": "mbongo-forward-listener-v1"}), "schema"),
        (json!({"insecure": true}), "unknown field `insecure`"),
        (json!({"trust_anchors": null}), "missing field"),
        (json!({"url": "http://localhost:9955"}), "url must be https"),
        (
            json!({"url": "https://localhost:9955/rpc"}),
            "url must be https",
        ),
        (
            json!({"url": "https://localhost:9955/?x"}),
            "url must be https",
        ),
        (
            json!({"url": "https://user:hidden@localhost"}),
            "url must be https",
        ),
        (json!({"url": "localhost:9955"}), "url must be https"),
        (json!({"trust_anchors": "follower-a.key"}), "follower-a.key"),
        (
            json!({"certificate": "follower-b.pem"}),
            "certificate and key",
        ),
        (json!({"certificate": "follower-expired.pem"}), "expired"),
        (
            json!({"certificate": "follower-early.pem"}),
            "not valid yet",
        ),
        (
            json!({"certificate": "follower-wrong-use.pem"}),
            "follower-wrong-use.pem",
        ),
        (json!({"key": "../follower-a.key"}), "beside"),
    ];
    assert_eq!(cases.len(), 14, "cases stated before they run");
    for (changes, why) in cases {
        let path = files.write("endpoint.json", &with(good.clone(), &changes));
        let Err(err) = ProducerEndpoint::load(&path, &[]) else {
            panic!("accepted: {changes}");
        };
        assert!(err.contains(why), "{changes}: {err}");
        assert!(!err.contains("hidden"), "{err}");
        files.assert_no_secret(&err);
    }
    let path = files.write("endpoint.json", &good.to_string());
    assert!(ProducerEndpoint::load(&path, &[]).is_ok());
}

/// The key of the connection cannot be the authority's, nor the P2P identity.
#[test]
fn a_chain_key_is_refused_as_a_connection_key() {
    let files = Files::new();
    // An Ed25519 PKCS#8 key ends with its 32-byte seed.
    let der = files.key("follower-b").secret_der().to_vec();
    let seed: [u8; 32] = der[der.len() - 32..].try_into().unwrap();
    let public = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key().to_bytes();
    let path = files.write(
        "endpoint.json",
        &files.endpoint("follower-b", 9955).to_string(),
    );
    assert!(ProducerEndpoint::load(&path, &[[7; 32]]).is_ok());
    let Err(err) = ProducerEndpoint::load(&path, &[[7; 32], public]) else {
        panic!("accepted");
    };
    assert!(err.contains("make a key for this connection only"), "{err}");

    let mut own = files.listener(&["follower-a"]);
    own["certificate"] = json!("follower-b.pem");
    own["key"] = json!("follower-b.key");
    let path = files.write("listener.json", &own.to_string());
    let Err(err) = ListenerConfig::load(&path, &[public]) else {
        panic!("accepted");
    };
    assert!(err.contains("make a key for this connection only"), "{err}");
}

/// The certificate ends on 2125-12-31. The operator hears of it 30 days before.
#[test]
fn a_certificate_about_to_expire_gives_a_notice() {
    let files = Files::new();
    let config = files.path("endpoint.json");
    let own = Identity::load(
        &config,
        Path::new("follower-a.pem"),
        Path::new("follower-a.key"),
        &[],
    )
    .unwrap();
    let provider = Arc::new(ring::default_provider());
    let at = |seconds| {
        let now = UnixTime::since_unix_epoch(Duration::from_secs(seconds));
        own.check_validity(now, Role::Client, &provider)
    };
    let end: u64 = 4_922_899_199; // 2125-12-31T23:59:59Z
    let day = 24 * 3600;
    assert_eq!(at(end - 31 * day), Ok(None));
    let notice = at(end - 29 * day).unwrap().unwrap();
    assert!(notice.contains("30 days"), "{notice}");
    assert!(at(end + 1).unwrap_err().contains("expired"));
}

#[cfg(unix)]
#[test]
fn a_key_that_others_can_read_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let files = Files::new();
    let path = files.write(
        "endpoint.json",
        &files.endpoint("follower-a", 9955).to_string(),
    );
    let key = files.path("follower-a.key");
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o640)).unwrap();
    let Err(err) = ProducerEndpoint::load(&path, &[]) else {
        panic!("accepted");
    };
    assert!(err.contains("expected mode 600"), "{err}");
}

/// The list is read again while the node runs: its size bounds that work. A
/// file past 1 MiB is refused unread, and the listener then accepts no one.
#[test]
fn a_list_past_one_mebibyte_is_refused() {
    let files = Files::new();
    let mut file = files.listener(&["follower-a"]);
    let path = files.write("listener.json", &file.to_string());
    assert!(Followers::read(&path).is_ok());
    file["padding"] = Value::String("x".repeat(1024 * 1024));
    let path = files.write("listener.json", &file.to_string());
    let err = Followers::read(&path).unwrap_err();
    assert!(err.contains("larger than 1048576 bytes"), "{err}");
}
