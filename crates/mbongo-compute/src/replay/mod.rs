//! Technical level T2: a job's output computed again by someone else (G3).
//!
//! Design: `docs/architecture/INDEPENDENT_VERIFICATION.md`, under
//! `docs/architecture/G3_REEXECUTION_PREREQUISITES.md`. Non-consensus: the
//! chain sees nothing of it, and no task, receipt or job format changes.
//!
//! | Part | What it does |
//! |---|---|
//! | [`environment`] | Names everything outside the request that can change a byte of the answer |
//! | [`backend`] | What an inference engine must offer, and which ones were really run |
//! | [`probabilities`] | How probable the model found its own words: part of the answer, if the engine declares it |
//! | [`assess`] | Checks the evidence, runs the job again, compares bytes |
//! | [`report`] | The verdict, signed, and bound to the task and the receipt |
//! | [`service`] | The verifier on loopback, and its client |
//!
//! **What T2 means.** The output is the one this job gives under the stated
//! environment. It does **not** say who computed it first, on what hardware,
//! or whether the answer is true. A provider that obtained the same bytes in
//! another way gets the same verdict, by design ([`report::Semantics`]).

pub mod assess;
pub mod backend;
pub mod environment;
pub mod probabilities;
pub mod report;
pub mod service;
