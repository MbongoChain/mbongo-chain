//! Who may use this provider, and how much of it.
//!
//! The operator lists accounts. Every other account is refused, however valid
//! its signature: an empty list accepts nobody. The check sits where a request
//! is authenticated, so no signed route can be reached around it, and it is
//! made again before a task runs.
//!
//! A file is read again for each decision, so removing an account takes effect
//! at once. A file that cannot be read or does not parse refuses everyone.

use std::path::PathBuf;

use mbongo_core::Address;
use serde::{Deserialize, Serialize};

use crate::job::JobSpec;

/// Largest consumers file read.
const MAX_FILE_BYTES: u64 = 256 * 1024;

fn default_open_tasks() -> usize {
    2
}

/// An accepted account, and its limits. A limit that is absent is the
/// provider's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Consumer {
    /// The operator's name for it.
    pub name: String,
    /// Its account, 32 bytes of hex.
    pub account: String,
    /// Tasks it may have waiting or running at once.
    #[serde(default = "default_open_tasks")]
    pub max_open_tasks: usize,
    /// Longest job, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_wall_ms: Option<u64>,
    /// Most memory a job may ask for, in MiB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_memory_mib: Option<u64>,
    /// Largest input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_bytes: Option<u64>,
    /// Largest output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_bytes: Option<u64>,
}

impl Consumer {
    /// An account with the default limits.
    pub fn new(name: &str, account: Address) -> Self {
        Self {
            name: name.to_owned(),
            account: hex::encode(account.0),
            max_open_tasks: default_open_tasks(),
            max_wall_ms: None,
            max_memory_mib: None,
            max_input_bytes: None,
            max_output_bytes: None,
        }
    }

    fn address(&self) -> Option<Address> {
        let digits = self.account.strip_prefix("0x").unwrap_or(&self.account);
        Some(Address(hex::decode(digits).ok()?.try_into().ok()?))
    }

    /// Whether a job stays within this account's limits.
    pub fn admits(&self, spec: &JobSpec) -> bool {
        let within = |limit: Option<u64>, value: u64| limit.is_none_or(|limit| value <= limit);
        within(self.max_wall_ms, spec.max_wall_ms)
            && within(self.max_memory_mib, spec.max_memory_mib)
            && within(self.max_input_bytes, spec.input.max_bytes)
            && within(self.max_output_bytes, spec.output.max_bytes)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConsumersFile {
    consumers: Vec<Consumer>,
}

/// The list cannot be read, so nobody is accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("consumers: {0}")]
pub struct ConsumersUnavailable(String);

/// The accounts a provider accepts.
#[derive(Debug, Clone)]
pub enum Consumers {
    /// These. The default is nobody.
    Listed(Vec<Consumer>),
    /// Those of a file, read each time.
    File(PathBuf),
}

impl Default for Consumers {
    fn default() -> Self {
        Self::Listed(Vec::new())
    }
}

impl Consumers {
    /// These accounts, with the default limits.
    pub fn accounts(accounts: &[Address]) -> Self {
        Self::Listed(accounts.iter().map(|a| Consumer::new("listed", *a)).collect())
    }

    /// Every accepted account.
    pub fn all(&self) -> Result<Vec<(Address, Consumer)>, ConsumersUnavailable> {
        let unavailable = |what: String| ConsumersUnavailable(what);
        let list = match self {
            Self::Listed(list) => list.clone(),
            Self::File(path) => {
                let io = |e: std::io::Error| unavailable(e.kind().to_string());
                if std::fs::metadata(path).map_err(io)?.len() > MAX_FILE_BYTES {
                    return Err(unavailable("the file is too large".to_owned()));
                }
                let bytes = std::fs::read(path).map_err(io)?;
                serde_json::from_slice::<ConsumersFile>(&bytes)
                    .map_err(|e| unavailable(e.to_string()))?
                    .consumers
            }
        };
        let mut accepted: Vec<(Address, Consumer)> = Vec::with_capacity(list.len());
        for consumer in list {
            let address = consumer
                .address()
                .ok_or_else(|| unavailable(format!("{}: not an account", consumer.name)))?;
            // Two entries for one account would leave its limits undecided.
            if accepted.iter().any(|(known, _)| *known == address) {
                return Err(unavailable(format!("{}: listed twice", consumer.name)));
            }
            accepted.push((address, consumer));
        }
        Ok(accepted)
    }

    /// This account's entry, or `None`: it is not accepted.
    pub fn find(&self, account: &Address) -> Result<Option<Consumer>, ConsumersUnavailable> {
        Ok(self.all()?.into_iter().find(|(a, _)| a == account).map(|(_, c)| c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, text: &str) -> Consumers {
        let path =
            std::env::temp_dir().join(format!("mbongo-consumers-{}-{name}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        Consumers::File(path)
    }

    #[test]
    fn nobody_is_accepted_unless_listed() {
        assert_eq!(Consumers::default().find(&Address([1; 32])), Ok(None));
        let one = Consumers::accounts(&[Address([1; 32])]);
        assert!(one.find(&Address([1; 32])).unwrap().is_some());
        assert!(one.find(&Address([2; 32])).unwrap().is_none());
    }

    #[test]
    fn a_change_to_the_file_takes_effect_at_once() {
        let account = "07".repeat(32);
        let listed = format!(r#"{{"consumers":[{{"name":"a","account":"0x{account}"}}]}}"#);
        let consumers = file("change", &listed);
        assert_eq!(
            consumers.find(&Address([7; 32])).unwrap(),
            Some(Consumer {
                account: format!("0x{account}"),
                ..Consumer::new("a", Address([7; 32]))
            })
        );
        file("change", r#"{"consumers":[]}"#);
        assert_eq!(consumers.find(&Address([7; 32])), Ok(None));
    }

    #[test]
    fn a_list_that_cannot_be_trusted_accepts_nobody() {
        let one = format!(r#"{{"name":"a","account":"{}"}}"#, "07".repeat(32));
        for (name, text) in [
            ("broken", "{".to_owned()),
            ("other-field", r#"{"consumers":[],"open":true}"#.to_owned()),
            (
                "short",
                r#"{"consumers":[{"name":"a","account":"07"}]}"#.to_owned(),
            ),
            ("twice", format!(r#"{{"consumers":[{one},{one}]}}"#)),
            (
                "typo",
                format!(
                    r#"{{"consumers":[{}]}}"#,
                    one.replace('}', r#","max_wall":5}"#)
                ),
            ),
        ] {
            assert!(file(name, &text).find(&Address([7; 32])).is_err(), "{name}");
        }
        let missing = Consumers::File(PathBuf::from("no-such-file"));
        assert!(missing.find(&Address([7; 32])).is_err());
    }
}
