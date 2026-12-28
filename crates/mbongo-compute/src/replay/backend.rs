//! What an inference engine must offer before its answers can be computed
//! again, and which engines that was shown for.
//!
//! The verifier runs any engine through the existing
//! [`RuntimeAdapter`](crate::job::RuntimeAdapter), and names it by a
//! [`ReplayEnvironment`]. This table adds what neither says: the settings
//! without which an engine's answers vary, and whether anyone really ran it.
//! **An engine that is only intended never gives T2**, whatever it returns.

use super::environment::ReplayEnvironment;
use super::probabilities;

/// Whether an engine was really run and compared here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Same bytes on several machines, with the evidence in the repository.
    Demonstrated,
    /// Planned. Its documentation says it can; nothing here has shown it.
    Intended,
}

/// An engine's adapter contract.
#[derive(Debug, Clone, Copy)]
pub struct Backend {
    /// The `engine.family` it answers to.
    pub family: &'static str,
    /// Whether it was shown.
    pub standing: Standing,
    /// Instruction profiles whose answers were compared, or are planned.
    pub instruction_profiles: &'static [&'static str],
    /// Arguments it needs, each with its value, or alone.
    pub arguments: &'static [(&'static str, Option<&'static str>)],
    /// Variables it needs.
    pub variables: &'static [(&'static str, &'static str)],
    /// Sampling settings it has no equivalent for. A job must leave them off.
    pub unsupported_sampling: &'static [&'static str],
    /// Formats of token probabilities that were shown to repeat exactly. An
    /// environment may declare one of these, or none.
    pub probabilities: &'static [&'static str],
}

/// llama.cpp on a processor: the reference.
pub const LLAMA_CPP: Backend = Backend {
    family: "llama.cpp",
    standing: Standing::Demonstrated,
    instruction_profiles: &["x86-64-avx2"],
    arguments: &[
        ("--parallel", Some("1")),
        ("--n-gpu-layers", Some("0")),
        ("--no-cache-prompt", None),
    ],
    variables: &[],
    unsupported_sampling: &[],
    probabilities: &[probabilities::FORMAT],
};

/// `DeepInfer`, read at commit `cdd32f0c` and **never run here**: it needs
/// accelerators we do not have. Its documentation asks for these switches and a
/// fixed `seq_seed`. Its own test compares batched and single runs in one
/// process; it states nothing across machines, accelerators or layouts, so
/// each of those is part of the environment.
pub const DEEPINFER: Backend = Backend {
    family: "deepinfer",
    standing: Standing::Intended,
    instruction_profiles: &["nvidia-sm100", "ascend-950"],
    arguments: &[],
    variables: &[
        ("DEEPINFER_BATCH_INVARIANT", "1"),
        ("DEEPINFER_ENABLE_MTP_VARLEN", "0"),
    ],
    unsupported_sampling: &["min_p_milli"],
    // It returns probabilities. Nobody has shown how they repeat, nor whether
    // equality or closeness is the right comparison for them.
    probabilities: &[],
};

/// Every engine with an adapter contract.
pub const BACKENDS: &[Backend] = &[LLAMA_CPP, DEEPINFER];

/// Why an environment cannot give T2, whoever runs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unsuitable {
    /// No adapter contract for this engine.
    #[error("BACKEND_UNKNOWN")]
    Unknown,
    /// The contract exists, and nobody has shown it holds.
    #[error("BACKEND_NOT_DEMONSTRATED")]
    NotDemonstrated,
    /// Its answers were not compared under this instruction profile.
    #[error("INSTRUCTION_PROFILE_NOT_DEMONSTRATED")]
    InstructionProfile,
    /// A setting without which its answers vary is absent or different.
    #[error("DETERMINISTIC_SETTING_MISSING")]
    Setting,
    /// The environment declares probabilities that nobody showed to repeat.
    #[error("PROBABILITIES_NOT_DEMONSTRATED")]
    Probabilities,
}

impl Backend {
    /// The contract for an engine family.
    pub fn of(family: &str) -> Option<&'static Self> {
        BACKENDS.iter().find(|b| b.family == family)
    }

    /// Whether an environment sets what this engine needs. Says nothing about
    /// [`Standing`].
    pub fn settings_hold(&self, env: &ReplayEnvironment) -> Result<(), Unsuitable> {
        if !self.instruction_profiles.contains(&env.engine.instruction_profile.as_str()) {
            return Err(Unsuitable::InstructionProfile);
        }
        let given = |name: &str, value: Option<&str>| {
            let mut at = env.arguments.iter().enumerate().filter(|(_, a)| *a == name);
            // Twice would leave the engine to decide which one counts.
            let (Some((i, _)), None) = (at.next(), at.next()) else {
                return false;
            };
            value.is_none() || env.arguments.get(i + 1).map(String::as_str) == value
        };
        let arguments = self.arguments.iter().all(|(name, value)| given(name, *value));
        let variables = self
            .variables
            .iter()
            .all(|(k, v)| env.variables.get(*k).map(String::as_str) == Some(v));
        if arguments && variables {
            Ok(())
        } else {
            Err(Unsuitable::Setting)
        }
    }
}

/// Whether answers made in this environment can reach T2.
pub fn suitable(env: &ReplayEnvironment) -> Result<(), Unsuitable> {
    let backend = Backend::of(&env.engine.family).ok_or(Unsuitable::Unknown)?;
    if backend.standing != Standing::Demonstrated {
        return Err(Unsuitable::NotDemonstrated);
    }
    backend.settings_hold(env)?;
    match &env.probabilities {
        Some(format) if !backend.probabilities.contains(&format.as_str()) => {
            Err(Unsuitable::Probabilities)
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::environment::testing::environment;
    use super::super::environment::{Component, Engine, Model, Request};
    use super::*;

    fn reference() -> ReplayEnvironment {
        let mut env = environment();
        env.arguments.extend(["--n-gpu-layers", "0"].map(str::to_owned));
        env
    }

    /// `DeepInfer` as its adapter would describe it. Interface only.
    fn deepinfer() -> ReplayEnvironment {
        let files = || Component {
            source: "files".to_owned(),
            sha256: Some("ef".repeat(32)),
        };
        ReplayEnvironment {
            engine: Engine {
                family: "deepinfer".to_owned(),
                revision: "cdd32f0ce5827ccdb817745d961d27c5353ec61e".to_owned(),
                files_sha256: "12".repeat(32),
                instruction_profile: "nvidia-sm100".to_owned(),
            },
            model: Model {
                format: "safetensors".to_owned(),
                sha256: "34".repeat(32),
            },
            tokenizer: files(),
            chat_template: files(),
            arguments: ["--ep", "8", "--cp", "1"].map(str::to_owned).to_vec(),
            variables: DEEPINFER
                .variables
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            // What llama.cpp is asked, or shown to do, is not asked of it.
            request: Request::default(),
            probabilities: None,
            ..reference()
        }
    }

    #[test]
    fn the_reference_engine_is_suitable_only_with_its_settings() {
        assert_eq!(suitable(&reference()), Ok(()));
        for i in 0..LLAMA_CPP.arguments.len() {
            let (name, _) = LLAMA_CPP.arguments[i];
            let mut env = reference();
            env.arguments.retain(|a| a != name);
            assert_eq!(suitable(&env), Err(Unsuitable::Setting), "without {name}");
        }
        let mut twice = reference();
        twice.arguments.extend(["--parallel", "8"].map(str::to_owned));
        assert_eq!(suitable(&twice), Err(Unsuitable::Setting));
        let mut gpu = reference();
        let at = gpu.arguments.iter().position(|a| a == "--n-gpu-layers").unwrap();
        gpu.arguments[at + 1] = "99".to_owned();
        assert_eq!(suitable(&gpu), Err(Unsuitable::Setting));
        let mut wide = reference();
        wide.engine.instruction_profile = "x86-64-avx512".to_owned();
        assert_eq!(suitable(&wide), Err(Unsuitable::InstructionProfile));
    }

    #[test]
    fn deepinfer_fits_the_same_contract_and_is_not_claimed() {
        let env = deepinfer();
        // The same format holds it, and reads back.
        let text = String::from_utf8(env.canonical()).unwrap();
        assert_eq!(ReplayEnvironment::parse(&text).unwrap(), env);
        // Its settings are checked...
        assert_eq!(DEEPINFER.settings_hold(&env), Ok(()));
        let mut varies = env.clone();
        varies.variables.remove("DEEPINFER_BATCH_INVARIANT");
        assert_eq!(DEEPINFER.settings_hold(&varies), Err(Unsuitable::Setting));
        // ...and it still reaches nothing.
        assert_eq!(suitable(&env), Err(Unsuitable::NotDemonstrated));
        assert!(env.differences(&reference()).contains(&"engine.family"));
    }

    #[test]
    fn probabilities_are_a_capability_that_an_engine_declares() {
        let with = |format: Option<&str>| ReplayEnvironment {
            probabilities: format.map(str::to_owned),
            ..reference()
        };
        // None is another environment, and a usable one.
        assert_eq!(suitable(&with(None)), Ok(()));
        assert_eq!(with(None).differences(&reference()), ["probabilities"]);
        assert_eq!(
            suitable(&with(Some("mbongo-token-probabilities:v2"))),
            Err(Unsuitable::Probabilities)
        );
        // What llama.cpp was shown to do says nothing about another engine.
        assert!(DEEPINFER.probabilities.is_empty());
        assert_eq!(deepinfer().probabilities, None);
    }

    #[test]
    fn an_unknown_engine_is_refused() {
        let mut env = reference();
        env.engine.family = "vllm".to_owned();
        assert_eq!(suitable(&env), Err(Unsuitable::Unknown));
    }
}
