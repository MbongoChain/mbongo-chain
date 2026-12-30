//! `mbongo-replay-environment:v1`: the host class of G3 §3, as measured.
//!
//! Two environments are compared for equality, field by field, and never for
//! likeness. The processor's model and the number of threads are left out on
//! purpose: they were measured not to change the answer, while the exact
//! program and its instruction set were. Nothing here names an engine: the
//! fields are the same for all, and `arguments` and `variables` are theirs.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::inference::canonical::{self, Value};
use crate::job::{Determinism, JobSpec};

/// The schema of an environment.
pub const ENVIRONMENT_SCHEMA: &str = "mbongo-replay-environment:v1";
/// The domain of its digest.
pub const DOMAIN_ENVIRONMENT: &[u8] = b"mbongo:replay-environment:v1";
/// The member of a job's `params` that holds it.
pub const PARAM: &str = "environment";
/// An instruction profile that names none: the engine chooses by itself, so
/// the answer depends on the machine.
pub const ENGINE_CHOSEN: &str = "engine-chosen";
/// Largest environment, in canonical bytes.
const MAX_BYTES: usize = 16 * 1024;
/// Most files in an engine's directory.
const MAX_FILES: usize = 4_096;

/// The engine that computes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Engine {
    /// Such as `llama.cpp`.
    pub family: String,
    /// Its release or commit.
    pub revision: String,
    /// [`files_digest`] of everything it can load.
    pub files_sha256: String,
    /// The instruction set it is held to, such as `x86-64-avx2`.
    pub instruction_profile: String,
}

/// The model's weights.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    /// Such as `gguf`.
    pub format: String,
    /// SHA-256 of its file, or [`files_digest`] of its directory.
    pub sha256: String,
}

/// The program that puts a job to the engine, and makes the signed bytes of
/// what it answers. Two of them can ask the same engine for different things.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runner {
    /// Such as `mbongo-runner:v1`.
    pub contract: String,
    /// [`named_files_digest`] of its own files.
    pub files_sha256: String,
}

/// What the runner asks of this engine beside what the job says, by the
/// engine's own names. Empty for an engine that needs nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// Added when the job has an output schema, and only then.
    pub with_schema: BTreeMap<String, String>,
}

/// Where a tokenizer or a chat template comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    /// `model-file` when the weights' own hash covers it, else `files`.
    pub source: String,
    /// Its own hash, required for `files`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// Everything outside the request that can change a byte of the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayEnvironment {
    /// [`ENVIRONMENT_SCHEMA`].
    pub schema: String,
    /// The engine.
    pub engine: Engine,
    /// The weights.
    pub model: Model,
    /// Text to tokens.
    pub tokenizer: Component,
    /// Messages to text.
    pub chat_template: Component,
    /// The engine's arguments, in order. Paths, ports, thread counts and logs
    /// are left out: they change nothing in the answer.
    pub arguments: Vec<String>,
    /// The environment variables that change how it computes.
    pub variables: BTreeMap<String, String>,
    /// The format in which the engine's token probabilities are bound to the
    /// answer, if it gives the same numbers each time. Absent: it does not say
    /// so, and an answer holds none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probabilities: Option<String>,
    /// What puts a job to the engine.
    pub runner: Runner,
    /// What it adds to a request, for this engine.
    pub request: Request,
}

/// Why an environment is not usable.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EnvironmentError {
    /// Not this format.
    #[error("ENVIRONMENT_INVALID: {0}")]
    Invalid(&'static str),
    /// A file could not be read.
    #[error("ENVIRONMENT_UNREADABLE: {0}")]
    Unreadable(String),
    /// What is on the disk is not what the environment says.
    #[error("ENVIRONMENT_DIFFERS: {0}")]
    Differs(&'static str),
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn unreadable(e: &std::io::Error) -> EnvironmentError {
    EnvironmentError::Unreadable(e.kind().to_string())
}

impl ReplayEnvironment {
    /// Parses an environment, as a file or as a member of a job's `params`.
    pub fn parse(text: &str) -> Result<Self, EnvironmentError> {
        let invalid = EnvironmentError::Invalid;
        let env: Self = serde_json::from_str(text).map_err(|_| invalid("not this schema"))?;
        if env.schema != ENVIRONMENT_SCHEMA {
            return Err(invalid("schema"));
        }
        let hashes = [
            &env.engine.files_sha256,
            &env.model.sha256,
            &env.runner.files_sha256,
        ];
        if !hashes.into_iter().all(|h| is_sha256(h)) {
            return Err(invalid("a hash is not 64 hex characters"));
        }
        for part in [&env.tokenizer, &env.chat_template] {
            let known = match part.source.as_str() {
                "model-file" => part.sha256.is_none(),
                "files" => part.sha256.as_deref().is_some_and(is_sha256),
                _ => false,
            };
            if !known {
                return Err(invalid("tokenizer or chat template"));
            }
        }
        if env.canonical().len() > MAX_BYTES {
            return Err(invalid("too large"));
        }
        Ok(env)
    }

    /// Its one byte form.
    pub fn canonical(&self) -> Vec<u8> {
        let text = serde_json::to_string(self).expect("an environment serializes");
        canonical::canonicalize(&text, 1 << 20).expect("an environment holds no other construct")
    }

    /// `BLAKE3(DOMAIN_ENVIRONMENT || canonical)`, in hex: its name.
    pub fn digest(&self) -> String {
        hex::encode(mbongo_core::crypto::blake3_hash_multi(&[
            DOMAIN_ENVIRONMENT,
            &self.canonical(),
        ]))
    }

    /// The fields in which two environments differ. None: their answers can be
    /// compared. Any: they cannot, and a difference accuses nobody.
    pub fn differences(&self, other: &Self) -> Vec<&'static str> {
        let (a, b) = (self, other);
        [
            ("engine.family", a.engine.family == b.engine.family),
            ("engine.revision", a.engine.revision == b.engine.revision),
            (
                "engine.instruction_profile",
                a.engine.instruction_profile == b.engine.instruction_profile,
            ),
            (
                "engine.files_sha256",
                a.engine.files_sha256 == b.engine.files_sha256,
            ),
            ("model", a.model == b.model),
            ("tokenizer", a.tokenizer == b.tokenizer),
            ("chat_template", a.chat_template == b.chat_template),
            ("arguments", a.arguments == b.arguments),
            ("variables", a.variables == b.variables),
            ("probabilities", a.probabilities == b.probabilities),
            ("runner.contract", a.runner.contract == b.runner.contract),
            (
                "runner.files_sha256",
                a.runner.files_sha256 == b.runner.files_sha256,
            ),
            ("request", a.request == b.request),
        ]
        .into_iter()
        .filter_map(|(name, same)| (!same).then_some(name))
        .collect()
    }

    /// Checks the files of an engine and a model against this environment. It
    /// reads every byte.
    pub fn check_files(&self, engine: &Path, model: &Path) -> Result<(), EnvironmentError> {
        if files_digest(engine)? != self.engine.files_sha256 {
            return Err(EnvironmentError::Differs("engine.files_sha256"));
        }
        let measured = if model.is_dir() {
            files_digest(model)?
        } else {
            file_sha256(model)?
        };
        if measured != self.model.sha256 {
            return Err(EnvironmentError::Differs("model"));
        }
        Ok(())
    }

    /// Checks the files of a runner against this environment.
    pub fn check_runner(&self, files: &[PathBuf]) -> Result<(), EnvironmentError> {
        if named_files_digest(files)? == self.runner.files_sha256 {
            Ok(())
        } else {
            Err(EnvironmentError::Differs("runner.files_sha256"))
        }
    }
}

/// Why a job cannot be computed again by anyone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReplayable {
    /// Its determinism class promises no equality.
    Determinism,
    /// It names no environment, or not a valid one.
    Environment,
    /// Its environment lets the engine choose its instructions.
    InstructionProfile,
}

/// The environment a job is bound to.
pub fn of_job(spec: &JobSpec) -> Result<ReplayEnvironment, NotReplayable> {
    if spec.determinism != Determinism::BitExactPinned {
        return Err(NotReplayable::Determinism);
    }
    let Value::Object(params) = &spec.params else {
        return Err(NotReplayable::Environment);
    };
    let env = params.get(PARAM).ok_or(NotReplayable::Environment)?;
    let env = String::from_utf8(canonical::serialize(env))
        .ok()
        .and_then(|text| ReplayEnvironment::parse(&text).ok())
        .ok_or(NotReplayable::Environment)?;
    if env.engine.instruction_profile == ENGINE_CHOSEN {
        return Err(NotReplayable::InstructionProfile);
    }
    Ok(env)
}

/// SHA-256 of a file, in hex.
pub fn file_sha256(path: &Path) -> Result<String, EnvironmentError> {
    let mut file = std::fs::File::open(path).map_err(|e| unreadable(&e))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer).map_err(|e| unreadable(&e))?;
        if n == 0 {
            return Ok(hex::encode(hash.finalize()));
        }
        hash.update(&buffer[..n]);
    }
}

/// SHA-256 over the canonical list of every file of a directory, by name with
/// its own SHA-256. A link counts as what it points to. One file more, less or
/// changed gives another digest: an engine loads what it finds beside it.
pub fn files_digest(dir: &Path) -> Result<String, EnvironmentError> {
    let mut names = BTreeSet::new();
    let mut pending = vec![String::new()];
    while let Some(at) = pending.pop() {
        for entry in std::fs::read_dir(dir.join(&at)).map_err(|e| unreadable(&e))? {
            let name = entry.map_err(|e| unreadable(&e))?.file_name();
            let name = name.to_str().ok_or(EnvironmentError::Invalid("a file name"))?;
            let path = if at.is_empty() {
                name.to_owned()
            } else {
                format!("{at}/{name}")
            };
            if dir.join(&path).metadata().map_err(|e| unreadable(&e))?.is_dir() {
                pending.push(path);
            } else {
                names.insert(path);
            }
            if names.len() + pending.len() > MAX_FILES {
                return Err(EnvironmentError::Invalid("too many files"));
            }
        }
    }
    list_digest(
        names
            .into_iter()
            .map(|name| {
                let path = dir.join(&name);
                (name, path)
            })
            .collect(),
    )
}

/// The same, for files that share their directory with others: those named, and
/// no other. A name counts without its path.
pub fn named_files_digest(files: &[PathBuf]) -> Result<String, EnvironmentError> {
    let mut named = BTreeMap::new();
    for file in files {
        let name = file
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(EnvironmentError::Invalid("a file name"))?;
        if named.insert(name.to_owned(), file.clone()).is_some() {
            return Err(EnvironmentError::Invalid("a file named twice"));
        }
    }
    list_digest(named)
}

fn list_digest(files: BTreeMap<String, PathBuf>) -> Result<String, EnvironmentError> {
    if files.is_empty() {
        return Err(EnvironmentError::Invalid("no file"));
    }
    let list = files
        .into_iter()
        .map(|(name, path)| {
            let sha256 = Value::String(file_sha256(&path)?);
            Ok(Value::Object(BTreeMap::from([
                ("name".to_owned(), Value::String(name)),
                ("sha256".to_owned(), sha256),
            ])))
        })
        .collect::<Result<Vec<_>, EnvironmentError>>()?;
    Ok(hex::encode(Sha256::digest(canonical::serialize(
        &Value::Array(list),
    ))))
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// An environment of the reference engine, with stand-in hashes.
    pub(crate) fn environment() -> ReplayEnvironment {
        let here = || Component {
            source: "model-file".to_owned(),
            sha256: None,
        };
        ReplayEnvironment {
            schema: ENVIRONMENT_SCHEMA.to_owned(),
            engine: Engine {
                family: "llama.cpp".to_owned(),
                revision: "b11669".to_owned(),
                files_sha256: "ab".repeat(32),
                instruction_profile: "x86-64-avx2".to_owned(),
            },
            model: Model {
                format: "gguf".to_owned(),
                sha256: "cd".repeat(32),
            },
            tokenizer: here(),
            chat_template: here(),
            arguments: ["--ctx-size", "8192", "--parallel", "1", "--no-cache-prompt"]
                .map(str::to_owned)
                .to_vec(),
            variables: BTreeMap::new(),
            probabilities: Some(super::super::probabilities::FORMAT.to_owned()),
            runner: Runner {
                contract: "mbongo-runner:v1".to_owned(),
                files_sha256: "ef".repeat(32),
            },
            request: Request {
                with_schema: BTreeMap::from([("reasoning_format".to_owned(), "none".to_owned())]),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::environment;
    use super::*;

    #[test]
    fn every_field_counts_and_is_named_when_it_differs() {
        let base = environment();
        assert!(base.differences(&base.clone()).is_empty());
        let edit = |f: &dyn Fn(&mut ReplayEnvironment)| {
            let mut e = base.clone();
            f(&mut e);
            e
        };
        let changed = [
            ("engine.family", edit(&|e| e.engine.family = "other".into())),
            (
                "engine.revision",
                edit(&|e| e.engine.revision = "b1".into()),
            ),
            (
                "engine.instruction_profile",
                edit(&|e| e.engine.instruction_profile = "x".into()),
            ),
            (
                "engine.files_sha256",
                edit(&|e| e.engine.files_sha256 = "00".repeat(32)),
            ),
            ("model", edit(&|e| e.model.sha256 = "00".repeat(32))),
            ("tokenizer", edit(&|e| e.tokenizer.source = "files".into())),
            (
                "chat_template",
                edit(&|e| e.chat_template.sha256 = Some("00".repeat(32))),
            ),
            ("arguments", edit(&|e| e.arguments.push("--x".into()))),
            (
                "variables",
                edit(&|e| drop(e.variables.insert("A".into(), "1".into()))),
            ),
            ("probabilities", edit(&|e| e.probabilities = None)),
            (
                "runner.contract",
                edit(&|e| e.runner.contract = "mbongo-runner:v2".into()),
            ),
            (
                "runner.files_sha256",
                edit(&|e| e.runner.files_sha256 = "00".repeat(32)),
            ),
            ("request", edit(&|e| e.request.with_schema.clear())),
        ];
        assert_eq!(changed.len(), 13);
        for (name, other) in changed {
            assert_eq!(base.differences(&other), [name]);
            assert_ne!(base.digest(), other.digest(), "{name}");
        }
    }

    #[test]
    fn what_is_not_an_environment_is_refused() {
        let good = String::from_utf8(environment().canonical()).unwrap();
        assert_eq!(ReplayEnvironment::parse(&good).unwrap(), environment());
        let runner = format!(
            r#""runner":{{"contract":"mbongo-runner:v1","files_sha256":"{}"}},"#,
            "ef".repeat(32)
        );
        for (from, to) in [
            // One that names no runner, or no request: nobody can tell whether
            // the engine would be asked for the same thing.
            (&runner as &str, ""),
            (
                r#""request":{"with_schema":{"reasoning_format":"none"}},"#,
                "",
            ),
            (&"ef".repeat(32) as &str, "ef"),
            ("environment:v1", "environment:v2"),
            (&"ab".repeat(32) as &str, "ab"),
            (r#""source":"model-file""#, r#""source":"somewhere""#),
            (r#""source":"model-file""#, r#""source":"files""#),
            (r#""variables":{}"#, r#""variables":{},"more":"1""#),
        ] {
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good);
            assert!(ReplayEnvironment::parse(&bad).is_err(), "{to}");
        }
    }

    #[test]
    fn one_file_more_less_or_changed_is_another_engine() {
        let dir = std::env::temp_dir().join(format!("mbongo-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("engine"), "1").unwrap();
        std::fs::write(dir.join("sub/kernel"), "2").unwrap();
        let before = files_digest(&dir).unwrap();
        // The same list, written by hand: the rule is fixed, not only stable.
        let sha = |t: &str| hex::encode(Sha256::digest(t));
        let list = format!(
            r#"[{{"name":"engine","sha256":"{}"}},{{"name":"sub/kernel","sha256":"{}"}}]"#,
            sha("1"),
            sha("2")
        );
        assert_eq!(before, sha(&list));
        std::fs::write(dir.join("extra"), "").unwrap();
        let more = files_digest(&dir).unwrap();
        std::fs::remove_file(dir.join("extra")).unwrap();
        std::fs::write(dir.join("engine"), "3").unwrap();
        let changed = files_digest(&dir).unwrap();
        assert!(before != more && before != changed && more != changed);
        assert!(files_digest(&dir.join("absent")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_runner_is_its_own_files_and_not_those_beside_it() {
        let dir = std::env::temp_dir().join(format!("mbongo-runner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for (name, text) in [("runner", "1"), ("library", "2"), ("sub/runner", "1")] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let files = |names: &[&str]| names.iter().map(|n| dir.join(n)).collect::<Vec<_>>();
        let mut env = environment();
        env.runner.files_sha256 = named_files_digest(&files(&["runner", "library"])).unwrap();
        // In any order, and whatever else is there.
        std::fs::write(dir.join("other"), "").unwrap();
        assert_eq!(env.check_runner(&files(&["library", "runner"])), Ok(()));
        let differs = Err(EnvironmentError::Differs("runner.files_sha256"));
        assert_eq!(env.check_runner(&files(&["runner"])), differs);
        std::fs::write(dir.join("library"), "3").unwrap();
        assert_eq!(env.check_runner(&files(&["runner", "library"])), differs);
        assert!(env.check_runner(&[]).is_err());
        assert!(env.check_runner(&files(&["absent"])).is_err());
        assert!(env.check_runner(&files(&["runner", "sub/runner"])).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
