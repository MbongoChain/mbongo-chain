//! Mbongo Compute Hardware Attestation: the named test group for
//! `hardware-attestation-v1` / `snp-adapter-v1`.
//!
//! Four layers, kept apart on purpose:
//!
//! 1. **Captured real evidence** (`test-vectors/attestation/snp/`): a real
//!    AMD EPYC Milan report and its VCEK, published by Google under
//!    Apache-2.0. These prove parsing, the real VCEK → ASK → ARK chain
//!    against the pinned AMD root, signature tamper rejection, real platform
//!    policy rejection (the report allows debug), and — decisively — that
//!    real evidence whose `REPORT_DATA` was not chosen for a Mbongo
//!    challenge is **refused as unbound**. Parsing is not attestation.
//! 2. **Stage-2 unit tests** on an *unsigned* copy of the same report whose
//!    `REPORT_DATA` is set to a Mbongo binding: binding, platform policy and
//!    normalization logic, in isolation from the chain. These are mocks by
//!    construction and prove nothing about hardware.
//! 3. **Re-signed pairs** under a throwaway test root, for the comparison of
//!    the VCEK's certified TCB and chip id with the report, and revocation
//!    lists signed under it: everything but the field under test is valid.
//!    They prove the check, not hardware. AMD's own lists are captured too.
//! 4. **Live tests** (`#[ignore]`): run only on a SEV-SNP guest through
//!    `snp_live_test`; reported as ignored, never as passed, elsewhere.
//!
//! Negative-control verifiers (signature-, binding- and measurement-blind)
//! must accept what the strict adapter rejects, or the group is vacuous.

use std::collections::{BTreeMap, BTreeSet};

use mbongo_compute::confidential::reference::{
    ReferenceAttestationRoot, ReferenceAttestationVerifier, REFERENCE_FORMAT,
};
use mbongo_compute::confidential::snp::negative::{
    BindingBlindSnpVerifier, MeasurementBlindSnpVerifier, SignatureBlindSnpVerifier,
};
use mbongo_compute::confidential::snp::{
    check_platform_policy, check_platform_policy_lax, check_revocation_list, parse_report,
    report_data_binding, verify_chain_and_signature, SnpEvidence, SnpLaxity, SnpPolicy, SnpProduct,
    SnpVerifier, TcbMinimum, VcekIdentity, HARDWARE_ATTESTATION_VERSION, SNP_ADAPTER_VERSION,
    SNP_ENVIRONMENT_TYPE, SNP_FORMAT, SNP_REPORT_LEN, SNP_VERIFIER_KIND,
};
use mbongo_compute::confidential::{
    seal_input, to_policy_evidence, unwrap_key, wrap_key, AttestationChallenge,
    AttestationVerifier, ChallengeId, ContentKey, EnvironmentKey, EvidenceEnvelope,
    MeasurementPolicy, Purpose, ReleaseId, SecurityLabel, TrustPolicy, VerifyError, WrapBinding,
};
use mbongo_compute::identity::SessionId;
use mbongo_compute::policy::{
    self, compose, dimension, templates, Advertisement, Claim, DerivedFacts, EvidenceLevel, Scope,
    SessionFacts, Source, TaskFacts, Value,
};
use mbongo_core::Address;
use p384::ecdsa::signature::Signer as _;
use rsa::pkcs8::EncodePublicKey as _;
use rsa::signature::{RandomizedSigner as _, SignatureEncoding as _};
use sev::certs::snp::Verifiable as _;
use x509_cert::crl::{CertificateList, RevokedCert};
use x509_cert::der::asn1::{BitString, ObjectIdentifier, OctetString};
use x509_cert::der::{Decode as _, Encode as _};
use x509_cert::ext::Extension;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::SubjectPublicKeyInfoOwned;

const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../test-vectors/attestation/snp"
);
const NOW: u64 = 1_000;
/// Byte offset of `REPORT_DATA` in an SEV-SNP report (ABI §7.3, table 23).
const REPORT_DATA_OFFSET: usize = 0x50;
/// Byte offset of `MEASUREMENT`.
const MEASUREMENT_OFFSET: usize = 0x90;
/// Byte offset of `SIGNATURE`.
const SIGNATURE_OFFSET: usize = 0x2A0;

fn read(name: &str) -> Vec<u8> {
    std::fs::read(format!("{FIXTURES}/{name}")).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn real_report() -> Vec<u8> {
    let r = read("milan-go-sev-guest/attestation-report.bin");
    assert_eq!(r.len(), SNP_REPORT_LEN);
    r
}

fn real_vcek() -> Vec<u8> {
    read("milan-go-sev-guest/vcek.der")
}

fn other_chip_vcek() -> Vec<u8> {
    read("vcek-milan-other-chip-virtee.der")
}

fn env_key() -> EnvironmentKey {
    EnvironmentKey::from_bytes([0x5Eu8; 32])
}

fn challenge(session: u8, executor: u8, task: u8) -> AttestationChallenge {
    AttestationChallenge {
        challenge_id: ChallengeId([0xC1u8; 32]),
        nonce: [0x4Eu8; 32],
        session_id: SessionId([session; 32]),
        executor: Address([executor; 32]),
        task_id: [task; 32],
        purpose: Purpose::ConfidentialInputRelease,
        issued_at: NOW - 10,
        expires_at: NOW + 50,
    }
}

fn evidence(report: Vec<u8>, vcek: Vec<u8>) -> SnpEvidence {
    SnpEvidence {
        product: SnpProduct::Milan,
        report,
        vcek_der: vcek,
        environment_key: env_key().public(),
    }
}

fn envelope(ev: &SnpEvidence, c: &AttestationChallenge) -> EvidenceEnvelope {
    EvidenceEnvelope {
        format: SNP_FORMAT.into(),
        verifier_kind: SNP_VERIFIER_KIND.into(),
        challenge_id: c.challenge_id,
        session_id: c.session_id,
        executor: c.executor,
        issued_at: NOW - 5,
        expires_at: NOW + 60,
        payload: ev.to_payload(),
    }
}

/// The real report's measurement digest, as K sees it.
fn real_measurement_digest() -> [u8; 32] {
    let r = parse_report(&real_report()).unwrap();
    *blake3::hash(&r.measurement).as_bytes()
}

fn trust(allow_measurement: bool) -> TrustPolicy {
    let mut anchors = BTreeMap::new();
    anchors.insert(
        SnpProduct::Milan.anchor_id().to_owned(),
        SnpProduct::Milan.trust_anchor(),
    );
    let allowed: BTreeSet<[u8; 32]> = if allow_measurement {
        [real_measurement_digest()].into_iter().collect()
    } else {
        BTreeSet::new()
    };
    TrustPolicy {
        accepted_formats: [SNP_FORMAT.to_owned()].into_iter().collect(),
        anchors,
        measurement: MeasurementPolicy {
            allowed,
            revoked: BTreeSet::new(),
            min_security_version: 0,
            allow_debug: true,
        },
        max_evidence_age_secs: 300,
        challenge_ttl_secs: 60,
        release_ttl_secs: 60,
    }
}

/// A policy that the captured report can pass stage 2 under: debug and SMT
/// allowed (the fixture has both), certificate validity not enforced and no
/// revocation list required (the clock is not wall time). Explicitly **not** production grade.
fn lenient() -> SnpPolicy {
    let mut p = SnpPolicy::production(SnpProduct::Milan, TcbMinimum::default(), 0);
    p.allow_debug = true;
    p.allow_smt = true;
    p.enforce_certificate_validity = false;
    p.require_revocation_list = false;
    p
}

/// The real report with `REPORT_DATA` replaced by a Mbongo binding. Its
/// signature is then invalid: a stage-2 mock, never a stage-1 fixture.
fn bound_copy(c: &AttestationChallenge, key: &[u8; 32]) -> Vec<u8> {
    let mut r = real_report();
    r[REPORT_DATA_OFFSET..REPORT_DATA_OFFSET + 64].copy_from_slice(&report_data_binding(c, key));
    r
}

fn stage2(
    report: &[u8],
    ev: &SnpEvidence,
    c: &AttestationChallenge,
    policy: &SnpPolicy,
    t: &TrustPolicy,
    now: u64,
) -> Result<mbongo_compute::confidential::VerifiedAttestation, VerifyError> {
    let parsed = parse_report(report).unwrap();
    let vcek = sev::certs::snp::Certificate::from_der(&ev.vcek_der).unwrap();
    check_platform_policy(&parsed, &vcek, ev, &envelope(ev, c), c, policy, t, now)
}

// ── layer 1: captured real evidence ───────────────────────────────────────

#[test]
fn hw01_real_milan_report_parses_and_chains_to_the_pinned_amd_root() {
    let ev = evidence(real_report(), real_vcek());
    let (report, _vcek) =
        verify_chain_and_signature(&ev, &trust(true)).expect("real chain and signature");
    assert_eq!(report.version, 2);
    assert_eq!(report.vmpl, 0);
    assert!(
        report.policy.debug_allowed(),
        "the captured guest allowed debug"
    );
    assert!(!report.policy.migrate_ma_allowed());
    assert_eq!(
        (
            report.reported_tcb.bootloader,
            report.reported_tcb.tee,
            report.reported_tcb.snp,
            report.reported_tcb.microcode
        ),
        (2, 0, 5, 68)
    );
    assert_eq!(
        &report.report_data[..5],
        &[1, 2, 3, 4, 5],
        "REPORT_DATA chosen by the capturing party"
    );
    assert_eq!(HARDWARE_ATTESTATION_VERSION, "hardware-attestation-v1");
    assert_eq!(SNP_ADAPTER_VERSION, "snp-adapter-v1");
}

#[test]
fn hw02_real_report_is_refused_as_unbound_to_any_mbongo_challenge() {
    // Genuine, chained, signed — and useless to Mbongo: its REPORT_DATA does
    // not answer this challenge. Parsing is not attestation.
    let c = challenge(1, 0xA1, 7);
    let ev = evidence(real_report(), real_vcek());
    let v = SnpVerifier::new(lenient());
    let r = v.verify(&envelope(&ev, &c), &c, &trust(true), NOW);
    assert_eq!(r, Err(VerifyError::ChallengeMismatch));
}

#[test]
fn hw08_tampered_signature_and_signed_fields_are_rejected() {
    let t = trust(true);
    for (name, offset) in [
        ("signature", SIGNATURE_OFFSET),
        ("report_data", REPORT_DATA_OFFSET),
        ("measurement", MEASUREMENT_OFFSET),
        ("policy", 0x08),
        ("reported_tcb", 0x180),
    ] {
        let mut r = real_report();
        r[offset] ^= 0x01;
        let ev = evidence(r, real_vcek());
        assert_eq!(
            verify_chain_and_signature(&ev, &t).err(),
            Some(VerifyError::BadSignature),
            "{name}"
        );
    }
    let mut short = real_report();
    short.pop();
    assert_eq!(
        verify_chain_and_signature(&evidence(short, real_vcek()), &t).err(),
        Some(VerifyError::Malformed)
    );
}

#[test]
fn hw09_untrusted_root_and_unknown_format_are_rejected() {
    let ev = evidence(real_report(), real_vcek());
    // No anchor at all.
    let mut none = trust(true);
    none.anchors.clear();
    assert_eq!(
        verify_chain_and_signature(&ev, &none).err(),
        Some(VerifyError::UntrustedRoot)
    );
    // An anchor entry under the Milan id whose digest is another root.
    let mut wrong = trust(true);
    wrong.anchors.get_mut("amd-ark-milan").unwrap().public_key = SnpProduct::Genoa.ark_digest();
    assert_eq!(
        verify_chain_and_signature(&ev, &wrong).err(),
        Some(VerifyError::UntrustedRoot)
    );
    // Evidence labelled Genoa: the chain to the Genoa root fails.
    let mut genoa = trust(true);
    genoa.anchors.insert(
        SnpProduct::Genoa.anchor_id().into(),
        SnpProduct::Genoa.trust_anchor(),
    );
    let mut mislabelled = ev.clone();
    mislabelled.product = SnpProduct::Genoa;
    assert_eq!(
        verify_chain_and_signature(&mislabelled, &genoa).err(),
        Some(VerifyError::UntrustedRoot)
    );
    // The reference format is not an SNP format.
    let c = challenge(1, 0xA1, 7);
    let mut env = envelope(&ev, &c);
    env.format = REFERENCE_FORMAT.into();
    assert_eq!(
        SnpVerifier::new(lenient()).verify(&env, &c, &trust(true), NOW),
        Err(VerifyError::UnknownFormat)
    );
    // Garbage payload.
    let mut garbage = envelope(&ev, &c);
    garbage.payload = b"not an snp payload".to_vec();
    assert_eq!(
        SnpVerifier::new(lenient()).verify(&garbage, &c, &trust(true), NOW),
        Err(VerifyError::Malformed)
    );
}

#[test]
fn hw10_revoked_root_other_chip_and_revoked_chip_are_rejected() {
    let ev = evidence(real_report(), real_vcek());
    let mut revoked = trust(true);
    revoked.anchors.get_mut("amd-ark-milan").unwrap().revoked = true;
    assert_eq!(
        verify_chain_and_signature(&ev, &revoked).err(),
        Some(VerifyError::RevokedRoot)
    );
    // Another Milan chip's VCEK chains to the same root but did not sign this report.
    let other = evidence(real_report(), other_chip_vcek());
    assert_eq!(
        verify_chain_and_signature(&other, &trust(true)).err(),
        Some(VerifyError::BadSignature)
    );
    // Chip denylist (stage 2).
    let c = challenge(1, 0xA1, 7);
    let bound = bound_copy(&c, &env_key().public());
    let mut p = lenient();
    p.revoked_chips.insert(parse_report(&bound).unwrap().chip_id);
    assert_eq!(
        stage2(&bound, &ev, &c, &p, &trust(true), NOW).err(),
        Some(VerifyError::RevokedPlatform)
    );
}

#[test]
fn hw13_real_report_with_debug_allowed_fails_a_production_policy() {
    let c = challenge(1, 0xA1, 7);
    let ev = evidence(real_report(), real_vcek());
    let bound = bound_copy(&c, &env_key().public());
    let production = SnpPolicy::production(SnpProduct::Milan, TcbMinimum::default(), 0);
    assert!(SnpVerifier::new(production.clone()).production_grade());
    assert_eq!(
        stage2(&bound, &ev, &c, &production, &trust(true), NOW).err(),
        Some(VerifyError::DebugEnabled)
    );
    // Debug allowed but SMT refused: the platform has SMT enabled.
    let mut no_smt = lenient();
    no_smt.allow_smt = false;
    assert_eq!(
        stage2(&bound, &ev, &c, &no_smt, &trust(true), NOW).err(),
        Some(VerifyError::PlatformStateUnacceptable)
    );
    // VMPL policy.
    let mut vmpl = lenient();
    vmpl.max_vmpl = 0;
    assert!(
        stage2(&bound, &ev, &c, &vmpl, &trust(true), NOW).is_ok(),
        "the report is VMPL 0"
    );
    // Report version policy.
    let mut version = lenient();
    version.min_report_version = 3;
    assert_eq!(
        stage2(&bound, &ev, &c, &version, &trust(true), NOW).err(),
        Some(VerifyError::PlatformStateUnacceptable)
    );
}

#[test]
fn hw11_measurement_allowlist_is_enforced() {
    let c = challenge(1, 0xA1, 7);
    let ev = evidence(real_report(), real_vcek());
    let bound = bound_copy(&c, &env_key().public());
    assert_eq!(
        stage2(&bound, &ev, &c, &lenient(), &trust(false), NOW).err(),
        Some(VerifyError::MeasurementNotAllowed)
    );
    let mut revoked = trust(true);
    revoked.measurement.revoked.insert(real_measurement_digest());
    assert_eq!(
        stage2(&bound, &ev, &c, &lenient(), &revoked, NOW).err(),
        Some(VerifyError::MeasurementRevoked)
    );
    assert!(stage2(&bound, &ev, &c, &lenient(), &trust(true), NOW).is_ok());
}

#[test]
fn hw12_tcb_and_guest_svn_minimums_are_enforced_component_wise() {
    let c = challenge(1, 0xA1, 7);
    let ev = evidence(real_report(), real_vcek());
    let bound = bound_copy(&c, &env_key().public());
    for (name, min) in [
        (
            "bootloader",
            TcbMinimum {
                bootloader: 3,
                ..TcbMinimum::default()
            },
        ),
        (
            "tee",
            TcbMinimum {
                tee: 1,
                ..TcbMinimum::default()
            },
        ),
        (
            "snp",
            TcbMinimum {
                snp: 6,
                ..TcbMinimum::default()
            },
        ),
        (
            "microcode",
            TcbMinimum {
                microcode: 69,
                ..TcbMinimum::default()
            },
        ),
    ] {
        let mut p = lenient();
        p.min_tcb = min;
        assert_eq!(
            stage2(&bound, &ev, &c, &p, &trust(true), NOW).err(),
            Some(VerifyError::SecurityVersionTooLow),
            "{name}"
        );
    }
    let mut exact = lenient();
    exact.min_tcb = TcbMinimum {
        bootloader: 2,
        tee: 0,
        snp: 5,
        microcode: 68,
    };
    assert!(
        stage2(&bound, &ev, &c, &exact, &trust(true), NOW).is_ok(),
        "equal to the report's TCB passes"
    );
    let mut svn = lenient();
    svn.min_guest_svn = 1;
    assert_eq!(
        stage2(&bound, &ev, &c, &svn, &trust(true), NOW).err(),
        Some(VerifyError::SecurityVersionTooLow)
    );
}

#[test]
fn hw14_stale_windows_and_expired_collateral_are_rejected() {
    let c = challenge(1, 0xA1, 7);
    let ev = evidence(real_report(), real_vcek());
    let bound = bound_copy(&c, &env_key().public());
    let parsed = parse_report(&bound).unwrap();
    let vcek = sev::certs::snp::Certificate::from_der(&ev.vcek_der).unwrap();
    let mut expired = envelope(&ev, &c);
    expired.expires_at = NOW - 1;
    assert_eq!(
        check_platform_policy(
            &parsed,
            &vcek,
            &ev,
            &expired,
            &c,
            &lenient(),
            &trust(true),
            NOW
        )
        .err(),
        Some(VerifyError::EvidenceExpired)
    );
    let mut future = envelope(&ev, &c);
    future.issued_at = NOW + 1;
    assert_eq!(
        check_platform_policy(
            &parsed,
            &vcek,
            &ev,
            &future,
            &c,
            &lenient(),
            &trust(true),
            NOW
        )
        .err(),
        Some(VerifyError::EvidenceNotYetValid)
    );
    // The policy caps a generous envelope window.
    let mut capped = lenient();
    capped.max_report_validity_secs = 1;
    let mut generous = envelope(&ev, &c);
    generous.issued_at = NOW - 10;
    generous.expires_at = NOW + 1_000;
    assert_eq!(
        check_platform_policy(
            &parsed,
            &vcek,
            &ev,
            &generous,
            &c,
            &capped,
            &trust(true),
            NOW
        )
        .err(),
        Some(VerifyError::EvidenceExpired)
    );
    // Certificate validity, enforced against a clock outside the VCEK window.
    let mut strict_time = lenient();
    strict_time.enforce_certificate_validity = true;
    assert_eq!(
        stage2(&bound, &ev, &c, &strict_time, &trust(true), NOW).err(),
        Some(VerifyError::ExpiredCollateral)
    );
    // And inside it.
    let x: x509_cert::Certificate = vcek.clone().into();
    let inside = x.tbs_certificate.validity.not_before.to_unix_duration().as_secs() + 1;
    let mut env_inside = envelope(&ev, &c);
    env_inside.issued_at = inside - 5;
    env_inside.expires_at = inside + 60;
    assert!(check_platform_policy(
        &parsed,
        &vcek,
        &ev,
        &env_inside,
        &c,
        &strict_time,
        &trust(true),
        inside
    )
    .is_ok());
}

// ── layer 2: binding and normalization on an unsigned bound copy ─────────

#[test]
fn hw03_binding_derivation_covers_every_field_and_fills_report_data() {
    let base = challenge(1, 0xA1, 7);
    let key = env_key().public();
    let rd = report_data_binding(&base, &key);
    assert_eq!(rd.len(), 64);
    let variants: Vec<(&str, AttestationChallenge, [u8; 32])> = vec![
        (
            "challenge_id",
            AttestationChallenge {
                challenge_id: ChallengeId([0xC2; 32]),
                ..base.clone()
            },
            key,
        ),
        (
            "nonce",
            AttestationChallenge {
                nonce: [0x4F; 32],
                ..base.clone()
            },
            key,
        ),
        ("session", challenge(2, 0xA1, 7), key),
        ("executor", challenge(1, 0xB2, 7), key),
        ("task", challenge(1, 0xA1, 8), key),
        (
            "purpose",
            AttestationChallenge {
                purpose: Purpose::ResultRelease,
                ..base.clone()
            },
            key,
        ),
        ("environment_key", base.clone(), [0x99; 32]),
    ];
    for (name, c, k) in variants {
        assert_ne!(
            report_data_binding(&c, &k),
            rd,
            "{name} must change REPORT_DATA"
        );
    }
}

#[test]
fn hw04_to_hw07_bindings_are_enforced_by_stage_two() {
    let c = challenge(1, 0xA1, 7);
    let key = env_key().public();
    let ev = evidence(real_report(), real_vcek());
    let bound = bound_copy(&c, &key);
    let ok =
        stage2(&bound, &ev, &c, &lenient(), &trust(true), NOW).expect("bound copy passes stage 2");
    assert_eq!(
        (ok.session_id, ok.executor, ok.task_id, ok.challenge_id),
        (c.session_id, c.executor, c.task_id, c.challenge_id)
    );
    // Same report presented for another session, executor or task: refused.
    for (name, other) in [
        ("session", challenge(2, 0xA1, 7)),
        ("executor", challenge(1, 0xB2, 7)),
        ("task", challenge(1, 0xA1, 8)),
    ] {
        assert_eq!(
            stage2(&bound, &ev, &other, &lenient(), &trust(true), NOW).err(),
            Some(VerifyError::ChallengeMismatch),
            "{name}"
        );
    }
    // Environment key substitution after quoting: the host swaps the key
    // beside the report; REPORT_DATA still hashes the original.
    let mut swapped = ev.clone();
    swapped.environment_key = EnvironmentKey::from_bytes([0x77; 32]).public();
    assert_eq!(
        stage2(&bound, &swapped, &c, &lenient(), &trust(true), NOW).err(),
        Some(VerifyError::ChallengeMismatch)
    );
    // A fresh challenge with a new nonce: the old bound report is stale.
    let fresh = AttestationChallenge {
        nonce: [0x4F; 32],
        challenge_id: ChallengeId([0xC3; 32]),
        ..c.clone()
    };
    assert_eq!(
        stage2(&bound, &ev, &fresh, &lenient(), &trust(true), NOW).err(),
        Some(VerifyError::ChallengeMismatch)
    );
}

#[test]
fn hw16_normalization_carries_provenance_and_no_vendor_structure() {
    let c = challenge(1, 0xA1, 7);
    let ev = evidence(real_report(), real_vcek());
    let bound = bound_copy(&c, &env_key().public());
    let v = stage2(&bound, &ev, &c, &lenient(), &trust(true), NOW).unwrap();
    assert_eq!(v.security_label, SecurityLabel::HardwareAttested);
    assert_eq!(v.verifier, SNP_VERIFIER_KIND);
    assert_eq!(v.format, SNP_FORMAT);
    assert_eq!(v.trust_anchor, "amd-ark-milan");
    assert_eq!(v.environment_type, SNP_ENVIRONMENT_TYPE);
    assert_eq!(v.measurement, real_measurement_digest());
    assert_eq!(v.security_version, 2 | (5u64 << 48) | (68u64 << 56));
    assert!(
        !v.debug_disabled,
        "the fixture allows debug, faithfully reported"
    );
    assert_eq!(v.environment_key, env_key().public());
    assert_eq!(v.purpose, Purpose::ConfidentialInputRelease);
    let rendered = format!("{v:?}");
    assert!(
        !rendered.contains("AttestationReport"),
        "no vendor structure leaks through"
    );
}

#[test]
fn hw17_normalized_evidence_satisfies_j_confidential_and_nothing_weaker_does() {
    let c = challenge(1, 0xA1, 7);
    let ev = evidence(real_report(), real_vcek());
    let bound = bound_copy(&c, &env_key().public());
    let v = stage2(&bound, &ev, &c, &lenient(), &trust(true), NOW).unwrap();
    let evidence_record = to_policy_evidence(&v);
    assert_eq!(evidence_record.level, EvidenceLevel::Attested);
    let mut claims = BTreeMap::new();
    claims.insert(
        dimension::CONTRACT_VERSION.to_owned(),
        Claim::plain(Value::Token("provider-policy-v1".into()), Scope::Session),
    );
    claims.insert(
        dimension::REPRESENTATION_TAGS.to_owned(),
        Claim::plain(
            Value::Set(["r".to_owned()].into_iter().collect()),
            Scope::Session,
        ),
    );
    claims.insert(
        dimension::PROFILE_TAGS.to_owned(),
        Claim::plain(
            Value::Set(["p".to_owned()].into_iter().collect()),
            Scope::Session,
        ),
    );
    claims.insert(
        dimension::CONFIDENTIAL_EXECUTION.to_owned(),
        Claim {
            value: Value::Bool(true),
            scope: Scope::Session,
            evidence: Some(evidence_record),
        },
    );
    let facts = SessionFacts {
        session_id: c.session_id,
        proved_executor: c.executor,
        worker_class: None,
        claims,
    };
    let task = TaskFacts {
        executor: c.executor,
        profile_tag: "p".into(),
        representation_tag: "r".into(),
    };
    let ad = Advertisement {
        provider_id: "P".into(),
        executors: vec![c.executor],
        issued_at: 0,
        expires_at: u64::MAX,
        revoked: false,
        claims: BTreeMap::new(),
        worker_classes: BTreeMap::new(),
    };
    let policy = compose(&[templates::confidential(Source::DataOwner)]).unwrap();
    let dec = policy::eligible(
        &policy::Input {
            task: &task,
            session: &facts,
            advertisement: &ad,
            derived: &DerivedFacts::default(),
            now: NOW,
        },
        &policy,
    );
    assert!(dec.eligible, "{dec:?}");
    assert_eq!(dec.lowest_evidence, EvidenceLevel::Attested);
    // The same claim without the record: ATTESTATION_REQUIRED.
    let mut bare = facts.clone();
    bare.claims.insert(
        dimension::CONFIDENTIAL_EXECUTION.to_owned(),
        Claim::plain(Value::Bool(true), Scope::Session),
    );
    let dec = policy::eligible(
        &policy::Input {
            task: &task,
            session: &bare,
            advertisement: &ad,
            derived: &DerivedFacts::default(),
            now: NOW,
        },
        &policy,
    );
    assert!(!dec.eligible);
}

#[test]
fn hw20_hw21_content_key_wraps_only_to_the_attested_environment_key() {
    let c = challenge(1, 0xA1, 7);
    let ev = evidence(real_report(), real_vcek());
    let bound = bound_copy(&c, &env_key().public());
    let v = stage2(&bound, &ev, &c, &lenient(), &trust(true), NOW).unwrap();
    let key = ContentKey::from_bytes([0x10; 32]);
    let binding = WrapBinding {
        release_id: ReleaseId([1; 32]),
        task_id: c.task_id,
        executor: c.executor,
        session_id: c.session_id,
    };
    let wrapped = wrap_key(
        &key,
        v.environment_key,
        &EnvironmentKey::from_bytes([0x70; 32]),
        [0x80; 24],
        &binding,
    )
    .unwrap();
    assert!(
        unwrap_key(&wrapped, &env_key(), &binding).unwrap().equals(&key),
        "the attested environment unwraps"
    );
    assert!(
        unwrap_key(&wrapped, &EnvironmentKey::from_bytes([0x71; 32]), &binding).is_err(),
        "a host-held key cannot"
    );
    let sealed = seal_input(&key, [0x40; 24], &c.task_id, &[0x30; 32], b"secret input");
    let opened = mbongo_compute::confidential::open_input(
        &unwrap_key(&wrapped, &env_key(), &binding).unwrap(),
        &c.task_id,
        &[0x30; 32],
        &sealed,
    )
    .unwrap();
    assert_eq!(opened.as_bytes(), b"secret input");
}

#[test]
fn hw24_hw25_evidence_renderings_carry_references_not_reports() {
    let c = challenge(1, 0xA1, 7);
    let ev = evidence(real_report(), real_vcek());
    let shown = format!(
        "{ev:?} {:?} {:?}",
        envelope(&ev, &c),
        SnpVerifier::new(lenient())
    );
    assert!(
        !shown.contains(&hex::encode(&real_report()[..32])),
        "no report bytes"
    );
    assert!(
        !shown.contains(&hex::encode(&real_vcek()[..32])),
        "no certificate bytes"
    );
    assert!(
        shown.contains("ref "),
        "a hash reference is what logs carry"
    );
}

#[test]
fn hw27_hw28_reference_root_is_never_accepted_and_production_grade_is_strictness() {
    let root = ReferenceAttestationRoot::from_seed(&[0xA7; 32], "test-root");
    let mut t = trust(true);
    t.anchors.insert("test-root".into(), root.anchor());
    t.accepted_formats.insert(REFERENCE_FORMAT.into());
    let c = challenge(1, 0xA1, 7);
    let mut env = envelope(&evidence(real_report(), real_vcek()), &c);
    env.format = REFERENCE_FORMAT.into();
    assert_eq!(
        SnpVerifier::new(lenient()).verify(&env, &c, &t, NOW),
        Err(VerifyError::UnknownFormat)
    );
    assert!(!SnpVerifier::new(lenient()).production_grade());
    assert!(SnpVerifier::new(SnpPolicy::production(
        SnpProduct::Milan,
        TcbMinimum::default(),
        0
    ))
    .production_grade());
    assert!(!ReferenceAttestationVerifier.production_grade());
}

#[test]
fn hw23_reference_verifier_and_confidential_auth_v1_are_unchanged() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let report = rt.block_on(mbongo_compute::confidential::suite::run_all(|| {
        Box::new(ReferenceAttestationVerifier)
    }));
    assert!(report.passed(), "{}", report.render());
    assert_eq!(report.cases.len(), 30);
}

// ── the VCEK's certified identity against the report ─────────────────────
//
// Two genuine Milan pairs, and pairs signed under a throwaway test root. The
// genuine ones cannot show a refusal in isolation: any edit to a report
// breaks AMD's signature first. The test root re-signs the edited evidence,
// so its chain, its signature and its binding are all valid and only the
// comparison under test can refuse. The root exists in this file alone; the
// adapter refuses it.

/// Byte offset of `CURRENT_TCB`.
const CURRENT_TCB_OFFSET: usize = 0x38;
/// Byte offset of `REPORTED_TCB`.
const REPORTED_TCB_OFFSET: usize = 0x180;
/// Byte offset of `CHIP_ID`.
const CHIP_ID_OFFSET: usize = 0x1A0;

const OID_STRUCT_VERSION: &str = "1.3.6.1.4.1.3704.1.1";
const OID_BL_SPL: &str = "1.3.6.1.4.1.3704.1.3.1";
const OID_TEE_SPL: &str = "1.3.6.1.4.1.3704.1.3.2";
const OID_SNP_SPL: &str = "1.3.6.1.4.1.3704.1.3.3";
const OID_SPL_4: &str = "1.3.6.1.4.1.3704.1.3.4";
const OID_UCODE_SPL: &str = "1.3.6.1.4.1.3704.1.3.8";
const OID_FMC_SPL: &str = "1.3.6.1.4.1.3704.1.3.9";
const OID_HW_ID: &str = "1.3.6.1.4.1.3704.1.4";

/// The report of the `virtee/sev` pair; its VCEK is [`other_chip_vcek`].
fn virtee_report() -> Vec<u8> {
    let r = read("milan-virtee-sev/attestation-report.bin");
    assert_eq!(r.len(), SNP_REPORT_LEN);
    r
}

/// Keys and CA certificates that exist for one test process. The RSA key is
/// small because it protects nothing and is generated in a debug build; it
/// serves as both ARK and ASK.
struct TestRoot {
    ca: sev::certs::snp::ca::Chain,
    ca_key: rsa::pss::SigningKey<sha2::Sha384>,
    vcek_key: p384::ecdsa::SigningKey,
}

fn sign_certificate(
    mut cert: x509_cert::Certificate,
    key: &rsa::pss::SigningKey<sha2::Sha384>,
) -> x509_cert::Certificate {
    let tbs = cert.tbs_certificate.to_der().unwrap();
    let signature = key.sign_with_rng(&mut rsa::rand_core::OsRng, &tbs);
    cert.signature = BitString::from_bytes(&signature.to_vec()).unwrap();
    cert
}

fn test_root() -> &'static TestRoot {
    static ROOT: std::sync::OnceLock<TestRoot> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let private = rsa::RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 1024).unwrap();
        let spki = private.to_public_key().to_public_key_der().unwrap();
        let ca_key = rsa::pss::SigningKey::<sha2::Sha384>::new(private);
        // The real CA certificates with the test key in place of AMD's.
        let ca_certificate = |pem: &[u8]| -> sev::certs::snp::Certificate {
            let mut cert: x509_cert::Certificate =
                sev::certs::snp::Certificate::from_pem(pem).unwrap().into();
            cert.tbs_certificate.subject_public_key_info =
                SubjectPublicKeyInfoOwned::from_der(spki.as_bytes()).unwrap();
            sign_certificate(cert, &ca_key).into()
        };
        TestRoot {
            ca: sev::certs::snp::ca::Chain {
                ark: ca_certificate(sev::certs::snp::builtin::milan::ARK),
                ask: ca_certificate(sev::certs::snp::builtin::milan::ASK),
            },
            ca_key,
            vcek_key: p384::ecdsa::SigningKey::from_slice(&[0x07; 48]).unwrap(),
        }
    })
}

/// Edits the real VCEK, puts the test key in it and signs it under the test
/// root.
fn test_vcek(edit: impl FnOnce(&mut x509_cert::Certificate)) -> Vec<u8> {
    let root = test_root();
    let mut cert = x509_cert::Certificate::from_der(&real_vcek()).unwrap();
    edit(&mut cert);
    let point = root.vcek_key.verifying_key().to_encoded_point(false);
    cert.tbs_certificate.subject_public_key_info.subject_public_key =
        BitString::from_bytes(point.as_bytes()).unwrap();
    sign_certificate(cert, &root.ca_key).to_der().unwrap()
}

/// Binds the real report to `c`, edits it and signs it with the test key.
fn test_report(c: &AttestationChallenge, edit: impl FnOnce(&mut [u8])) -> Vec<u8> {
    let mut report = bound_copy(c, &env_key().public());
    edit(&mut report);
    let signature: p384::ecdsa::Signature = test_root().vcek_key.sign(&report[..SIGNATURE_OFFSET]);
    let mut rs = signature.to_bytes();
    let (r, s) = rs.split_at_mut(48);
    // The ABI stores each half little-endian in a zero-padded 72-byte field.
    for (half, offset) in [(r, SIGNATURE_OFFSET), (s, SIGNATURE_OFFSET + 72)] {
        half.reverse();
        report[offset..offset + 48].copy_from_slice(half);
        report[offset + 48..offset + 72].fill(0);
    }
    report
}

/// Index of the one extension with this OID.
fn extension_index(cert: &x509_cert::Certificate, oid: &str) -> usize {
    let oid = ObjectIdentifier::new_unwrap(oid);
    let extensions = cert.tbs_certificate.extensions.as_ref().unwrap();
    let found: Vec<usize> =
        (0..extensions.len()).filter(|i| extensions[*i].extn_id == oid).collect();
    assert_eq!(found.len(), 1, "exactly one {oid}");
    found[0]
}

fn set_extension(cert: &mut x509_cert::Certificate, oid: &str, value: &[u8]) {
    let i = extension_index(cert, oid);
    cert.tbs_certificate.extensions.as_mut().unwrap()[i].extn_value =
        OctetString::new(value).unwrap();
}

fn set_integer(cert: &mut x509_cert::Certificate, oid: &str, value: u8) {
    set_extension(cert, oid, &value.to_der().unwrap());
}

/// Both stages under the test root: the crate's own chain and signature
/// check, then the adapter's production stage 2 with `laxity`. The first two
/// must pass, so an error can only come from stage 2.
fn verify_under_test_root(
    ev: &SnpEvidence,
    c: &AttestationChallenge,
    policy: &SnpPolicy,
    laxity: SnpLaxity,
) -> Result<mbongo_compute::confidential::VerifiedAttestation, VerifyError> {
    let report = parse_report(&ev.report).unwrap();
    let chain = sev::certs::snp::Chain {
        ca: test_root().ca.clone(),
        vek: sev::certs::snp::Certificate::from_der(&ev.vcek_der).unwrap(),
    };
    (&chain).verify().expect("the test chain is valid");
    (&chain, &report).verify().expect("the test VCEK signed this report");
    check_platform_policy_lax(
        &report,
        &chain.vek,
        ev,
        &envelope(ev, c),
        c,
        policy,
        &trust(true),
        NOW,
        laxity,
    )
}

const TCB_BLIND: SnpLaxity = SnpLaxity {
    skip_certified_tcb: true,
    ..SnpLaxity::STRICT
};
const CHIP_BLIND: SnpLaxity = SnpLaxity {
    skip_certified_chip: true,
    ..SnpLaxity::STRICT
};

/// Acceptance case 1: the reference pairs are accepted.
#[test]
fn hw45_hw46_reference_pairs_are_accepted() {
    let c = challenge(1, 0xA1, 7);
    for (name, report, vcek, tcb) in [
        ("go-sev-guest", real_report(), real_vcek(), (2, 0, 5, 68)),
        (
            "virtee/sev",
            virtee_report(),
            other_chip_vcek(),
            (3, 0, 8, 115),
        ),
    ] {
        let ev = evidence(report, vcek);
        let mut t = trust(false);
        let parsed = parse_report(&ev.report).unwrap();
        t.measurement.allowed.insert(*blake3::hash(&parsed.measurement).as_bytes());
        // Untouched AMD bytes against the pinned AMD root.
        let (report, vcek) = verify_chain_and_signature(&ev, &t).expect(name);
        let certified = VcekIdentity::from_certificate(&vcek, SnpProduct::Milan).expect(name);
        assert_eq!(
            (
                certified.tcb.bootloader,
                certified.tcb.tee,
                certified.tcb.snp,
                certified.tcb.microcode
            ),
            tcb,
            "{name}"
        );
        assert_eq!(certified.tcb, report.reported_tcb, "{name}");
        assert_eq!(certified.hw_id, report.chip_id, "{name}");
        // The whole adapter: a captured report answers no Mbongo challenge,
        // so the binding is the one check left out, and the only one that
        // refuses when it is put back.
        let env = envelope(&ev, &c);
        BindingBlindSnpVerifier::new(lenient()).verify(&env, &c, &t, NOW).expect(name);
        assert_eq!(
            SnpVerifier::new(lenient()).verify(&env, &c, &t, NOW),
            Err(VerifyError::ChallengeMismatch),
            "{name}"
        );
    }
    // The same pair, bound and re-signed under the test root: nothing is left
    // out. This is the baseline the refusals below depart from by one field.
    let ev = evidence(test_report(&c, |_| {}), test_vcek(|_| {}));
    verify_under_test_root(&ev, &c, &lenient(), SnpLaxity::STRICT).expect("baseline");
}

/// Acceptance case 2: a TCB mismatch is refused, for that reason.
#[test]
fn hw45_tcb_mismatch_is_refused_as_a_tcb_mismatch() {
    let c = challenge(1, 0xA1, 7);
    // Each component alone, on the certificate side.
    for (name, oid, value) in [
        ("bootloader", OID_BL_SPL, 1),
        ("tee", OID_TEE_SPL, 1),
        ("snp", OID_SNP_SPL, 4),
        ("microcode", OID_UCODE_SPL, 67),
        ("microcode above 127", OID_UCODE_SPL, 200),
    ] {
        let ev = evidence(
            test_report(&c, |_| {}),
            test_vcek(|cert| set_integer(cert, oid, value)),
        );
        assert_eq!(
            verify_under_test_root(&ev, &c, &lenient(), SnpLaxity::STRICT),
            Err(VerifyError::CertificateTcbMismatch),
            "{name}"
        );
        assert!(
            verify_under_test_root(&ev, &c, &lenient(), TCB_BLIND).is_ok(),
            "{name}: the TCB comparison is the only check that refuses"
        );
    }
    // What the check is for: a key certified at microcode 68 signs a report
    // claiming 115, under a policy that requires 115. Without the comparison
    // the minimum is satisfied by a claim.
    let forged = evidence(
        test_report(&c, |r| {
            r[REPORTED_TCB_OFFSET + 7] = 115;
            r[CURRENT_TCB_OFFSET + 7] = 115;
        }),
        test_vcek(|_| {}),
    );
    let mut patched = lenient();
    patched.min_tcb.microcode = 115;
    assert_eq!(
        verify_under_test_root(&forged, &c, &patched, SnpLaxity::STRICT),
        Err(VerifyError::CertificateTcbMismatch)
    );
    assert!(verify_under_test_root(&forged, &c, &patched, TCB_BLIND).is_ok());
}

/// Acceptance case 3: a chip id mismatch is refused, for that reason.
#[test]
fn hw46_chip_id_mismatch_is_refused_as_a_chip_mismatch() {
    let c = challenge(1, 0xA1, 7);
    let real_chip = parse_report(&real_report()).unwrap().chip_id;
    let mut last_bit = real_chip;
    last_bit[63] ^= 1;
    let other_chip = parse_report(&virtee_report()).unwrap().chip_id;
    for (name, chip) in [("one bit", last_bit), ("another chip", other_chip)] {
        let ev = evidence(
            test_report(&c, |_| {}),
            test_vcek(|cert| set_extension(cert, OID_HW_ID, &chip)),
        );
        assert_eq!(
            verify_under_test_root(&ev, &c, &lenient(), SnpLaxity::STRICT),
            Err(VerifyError::CertificateChipMismatch),
            "{name}"
        );
        assert!(
            verify_under_test_root(&ev, &c, &lenient(), CHIP_BLIND).is_ok(),
            "{name}: the chip comparison is the only check that refuses"
        );
    }
    // What the check is for: a revoked chip's key signs a report that names
    // another chip. Without the comparison the denylist reads a claim.
    let forged = evidence(
        test_report(&c, |r| {
            r[CHIP_ID_OFFSET..CHIP_ID_OFFSET + 64].copy_from_slice(&other_chip);
        }),
        test_vcek(|_| {}),
    );
    let mut denylist = lenient();
    denylist.revoked_chips.insert(real_chip);
    assert_eq!(
        verify_under_test_root(&forged, &c, &denylist, SnpLaxity::STRICT),
        Err(VerifyError::CertificateChipMismatch)
    );
    assert!(verify_under_test_root(&forged, &c, &denylist, CHIP_BLIND).is_ok());
}

#[test]
fn hw45_hw46_the_test_root_is_refused_by_the_adapter() {
    let c = challenge(1, 0xA1, 7);
    let ev = evidence(test_report(&c, |_| {}), test_vcek(|_| {}));
    assert_eq!(
        SnpVerifier::new(lenient()).verify(&envelope(&ev, &c), &c, &trust(true), NOW),
        Err(VerifyError::UntrustedRoot)
    );
}

#[test]
fn hw45_hw46_a_vcek_without_a_readable_identity_is_malformed() {
    type Edit = fn(&mut x509_cert::Certificate);
    fn remove(cert: &mut x509_cert::Certificate, oid: &str) {
        let i = extension_index(cert, oid);
        cert.tbs_certificate.extensions.as_mut().unwrap().remove(i);
    }
    fn repeat(cert: &mut x509_cert::Certificate, oid: &str) {
        let i = extension_index(cert, oid);
        let extensions = cert.tbs_certificate.extensions.as_mut().unwrap();
        let copy = extensions[i].clone();
        extensions.push(copy);
    }
    let c = challenge(1, 0xA1, 7);
    let cases: [(&str, Edit); 12] = [
        ("no extensions", |x| x.tbs_certificate.extensions = None),
        ("no structVersion", |x| remove(x, OID_STRUCT_VERSION)),
        ("no component", |x| remove(x, OID_UCODE_SPL)),
        ("no hwID", |x| remove(x, OID_HW_ID)),
        ("repeated component", |x| repeat(x, OID_UCODE_SPL)),
        ("repeated hwID", |x| repeat(x, OID_HW_ID)),
        ("Turin structVersion", |x| {
            set_integer(x, OID_STRUCT_VERSION, 1);
        }),
        ("component not an INTEGER", |x| {
            set_extension(x, OID_UCODE_SPL, &[0x04, 0x01, 68]);
        }),
        ("component above 255", |x| {
            set_extension(x, OID_UCODE_SPL, &[0x02, 0x02, 0x01, 0x44]);
        }),
        ("trailing byte after a component", |x| {
            set_extension(x, OID_UCODE_SPL, &[0x02, 0x01, 68, 0]);
        }),
        ("placeholder not zero", |x| set_integer(x, OID_SPL_4, 1)),
        ("hwID of 63 bytes", |x| {
            set_extension(x, OID_HW_ID, &[0x3A; 63]);
        }),
    ];
    for (name, edit) in cases {
        let ev = evidence(test_report(&c, |_| {}), test_vcek(edit));
        // Refused even when neither comparison is made.
        for laxity in [
            SnpLaxity::STRICT,
            SnpLaxity {
                skip_certified_tcb: true,
                ..CHIP_BLIND
            },
        ] {
            assert_eq!(
                verify_under_test_root(&ev, &c, &lenient(), laxity),
                Err(VerifyError::Malformed),
                "{name}"
            );
        }
    }
}

/// The formats the Milan pairs do not exercise. Built from the published
/// tables, not from captured evidence.
#[test]
fn hw45_hw46_wrapped_hw_id_and_turin_layout_are_read() {
    let parse = |der: Vec<u8>, product| {
        let cert = sev::certs::snp::Certificate::from_der(&der).unwrap();
        VcekIdentity::from_certificate(&cert, product)
    };
    let plain = parse(real_vcek(), SnpProduct::Milan).unwrap();
    let wrapped = test_vcek(|cert| {
        let der = OctetString::new(plain.hw_id.clone()).unwrap().to_der().unwrap();
        set_extension(cert, OID_HW_ID, &der);
    });
    assert_eq!(parse(wrapped, SnpProduct::Milan), Ok(plain));

    let turin = test_vcek(|cert| {
        set_integer(cert, OID_STRUCT_VERSION, 1);
        set_integer(cert, OID_BL_SPL, 2);
        set_extension(cert, OID_HW_ID, &[1, 2, 3, 4, 5, 6, 7, 8]);
        // Table 11 has no spl_4 and adds fmcSPL.
        let i = extension_index(cert, OID_SPL_4);
        cert.tbs_certificate.extensions.as_mut().unwrap()[i].extn_id =
            ObjectIdentifier::new_unwrap(OID_FMC_SPL);
        set_integer(cert, OID_FMC_SPL, 9);
    });
    assert_eq!(
        parse(turin.clone(), SnpProduct::Milan),
        Err(VerifyError::Malformed)
    );
    let identity = parse(turin, SnpProduct::Turin).unwrap();
    assert_eq!(identity.tcb.fmc, Some(9));
    assert_eq!(identity.tcb.bootloader, 2);
    let mut chip = [0u8; 64];
    chip[..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    assert!(identity.is_chip(&chip));
    chip[63] = 1;
    assert!(
        !identity.is_chip(&chip),
        "the rest of the field must be zero"
    );
    assert!(!identity.is_chip(&[0; 64]), "a masked chip id is no chip");
}

// ── negative controls ─────────────────────────────────────────────────────

// ── AMD's certificate revocation lists ────────────────────────────────────
//
// The three lists AMD published, checked against its pinned CA certificates,
// and lists signed under the test root. Every refusal below differs from an
// accepted list by the one property under test.

/// 2026-12-24T00:00:00Z: inside the dates of the three captured lists.
const LIST_NOW: u64 = 1_798_070_400;
/// The serial number AMD's Genoa list revokes.
const REVOKED_GENOA_SERIAL: [u8; 3] = [0x02, 0x00, 0x01];

fn amd_list(product: SnpProduct) -> Vec<u8> {
    read(match product {
        SnpProduct::Milan => "crl-milan.der",
        SnpProduct::Genoa => "crl-genoa.der",
        SnpProduct::Turin => "crl-turin.der",
    })
}

/// AMD's pinned ARK and ASK for a product.
fn amd_ca(product: SnpProduct) -> sev::certs::snp::ca::Chain {
    use sev::certs::snp::builtin::{genoa, milan, turin};
    let (ark, ask) = match product {
        SnpProduct::Milan => (milan::ARK, milan::ASK),
        SnpProduct::Genoa => (genoa::ARK, genoa::ASK),
        SnpProduct::Turin => (turin::ARK, turin::ASK),
    };
    sev::certs::snp::ca::Chain {
        ark: sev::certs::snp::Certificate::from_pem(ark).unwrap(),
        ask: sev::certs::snp::Certificate::from_pem(ask).unwrap(),
    }
}

fn check(list: &[u8], ca: &sev::certs::snp::ca::Chain, now: u64) -> Result<(), VerifyError> {
    check_revocation_list(list, &ca.ark, &ca.ask, now)
}

fn serial_of(cert: &sev::certs::snp::Certificate) -> SerialNumber {
    x509_cert::Certificate::from(cert.clone()).tbs_certificate.serial_number
}

fn entry(serial_number: SerialNumber) -> RevokedCert {
    RevokedCert {
        serial_number,
        revocation_date: CertificateList::from_der(&amd_list(SnpProduct::Milan))
            .unwrap()
            .tbs_cert_list
            .this_update,
        crl_entry_extensions: None,
    }
}

fn critical_extension() -> Extension {
    Extension {
        // issuingDistributionPoint: what makes a list partial or indirect.
        extn_id: ObjectIdentifier::new_unwrap("2.5.29.28"),
        critical: true,
        extn_value: OctetString::new([0x30, 0x00]).unwrap(),
    }
}

/// Edits AMD's Milan list, then signs it under the test root, whose ARK
/// carries the same name.
fn test_list(edit: impl FnOnce(&mut CertificateList)) -> Vec<u8> {
    let mut list = CertificateList::from_der(&amd_list(SnpProduct::Milan)).unwrap();
    edit(&mut list);
    let tbs = list.tbs_cert_list.to_der().unwrap();
    let signature = test_root().ca_key.sign_with_rng(&mut rsa::rand_core::OsRng, &tbs);
    list.signature = BitString::from_bytes(&signature.to_vec()).unwrap();
    list.to_der().unwrap()
}

/// Acceptance: AMD's own lists are authentic and clear the pinned CA.
#[test]
fn hw47_amd_lists_are_authentic_and_clear_the_pinned_ca() {
    let products = [
        (SnpProduct::Milan, vec![]),
        (SnpProduct::Genoa, vec![REVOKED_GENOA_SERIAL]),
        (SnpProduct::Turin, vec![]),
    ];
    for (product, revoked) in products {
        let list = amd_list(product);
        let serials: Vec<Vec<u8>> = CertificateList::from_der(&list)
            .unwrap()
            .tbs_cert_list
            .revoked_certificates
            .unwrap_or_default()
            .iter()
            .map(|e| e.serial_number.as_bytes().to_vec())
            .collect();
        assert_eq!(serials, revoked, "{product:?}: what AMD revoked");
        assert_eq!(
            check(&list, &amd_ca(product), LIST_NOW),
            Ok(()),
            "{product:?}"
        );
    }
    // Why a list cannot name a VCEK: they all carry serial number zero.
    for vcek in [real_vcek(), other_chip_vcek()] {
        let vcek = sev::certs::snp::Certificate::from_der(&vcek).unwrap();
        assert_eq!(serial_of(&vcek).as_bytes(), [0]);
    }
}

/// Refusal: a revoked CA certificate, on AMD's own list and under the test
/// root.
#[test]
fn hw47_a_revoked_ca_certificate_is_refused_as_revoked() {
    // AMD's genuine Genoa list, against an ASK carrying the serial it names.
    // The list check reads the serial alone; the chain check is stage 1.
    let mut ca = amd_ca(SnpProduct::Genoa);
    let list = amd_list(SnpProduct::Genoa);
    assert_eq!(check(&list, &ca, LIST_NOW), Ok(()), "the pinned ASK");
    let mut old: x509_cert::Certificate = ca.ask.clone().into();
    old.tbs_certificate.serial_number = SerialNumber::new(&REVOKED_GENOA_SERIAL).unwrap();
    ca.ask = old.into();
    assert_eq!(
        check(&list, &ca, LIST_NOW),
        Err(VerifyError::CertificateRevoked)
    );

    let ca = &test_root().ca;
    let other = || entry(SerialNumber::new(&[0x7F]).unwrap());
    let naming = |entries: Vec<RevokedCert>| {
        test_list(|l| l.tbs_cert_list.revoked_certificates = Some(entries))
    };
    assert_eq!(
        check(&naming(vec![other(), other()]), ca, LIST_NOW),
        Ok(()),
        "another certificate"
    );
    for (name, cert) in [("ASK", &ca.ask), ("ARK", &ca.ark)] {
        assert_eq!(
            check(&naming(vec![other(), entry(serial_of(cert))]), ca, LIST_NOW),
            Err(VerifyError::CertificateRevoked),
            "{name}"
        );
    }
}

/// The adapter's own stage 2 at wall-clock time, with certificate validity
/// enforced as in production.
fn stage2_with_list(
    list: Option<Vec<u8>>,
    required: bool,
    now: u64,
) -> Result<mbongo_compute::confidential::VerifiedAttestation, VerifyError> {
    let c = challenge(1, 0xA1, 7);
    let ev = evidence(bound_copy(&c, &env_key().public()), real_vcek());
    let mut env = envelope(&ev, &c);
    env.issued_at = now - 5;
    env.expires_at = now + 60;
    let mut policy = lenient();
    policy.enforce_certificate_validity = true;
    policy.revocation_list = list;
    policy.require_revocation_list = required;
    let report = parse_report(&ev.report).unwrap();
    let vcek = sev::certs::snp::Certificate::from_der(&ev.vcek_der).unwrap();
    check_platform_policy(&report, &vcek, &ev, &env, &c, &policy, &trust(true), now)
}

/// The adapter applies the check with AMD's pinned CA and fails closed.
#[test]
fn hw48_the_adapter_fails_closed_without_a_usable_list() {
    let milan = || Some(amd_list(SnpProduct::Milan));
    assert!(stage2_with_list(milan(), true, LIST_NOW).is_ok());

    let missing = Err(VerifyError::RevocationListMissing);
    assert_eq!(stage2_with_list(None, true, LIST_NOW), missing);
    assert!(stage2_with_list(None, false, LIST_NOW).is_ok());

    // A supplied list is checked even where none is required.
    for required in [true, false] {
        for (name, list) in [
            ("not a list", b"not a list".to_vec()),
            ("another product's list", amd_list(SnpProduct::Genoa)),
            ("a list signed by the test root", test_list(|_| {})),
        ] {
            assert_eq!(
                stage2_with_list(Some(list), required, LIST_NOW),
                Err(VerifyError::RevocationListInvalid),
                "{name}, required {required}"
            );
        }
        // The list's own dates: 60 days later the VCEK is still valid.
        assert_eq!(
            stage2_with_list(milan(), required, LIST_NOW + 60 * 86_400),
            Err(VerifyError::ExpiredCollateral)
        );
    }
    assert!(
        stage2_with_list(None, false, LIST_NOW + 60 * 86_400).is_ok(),
        "nothing but the list is out of date there"
    );
    let production = SnpPolicy::production(SnpProduct::Milan, TcbMinimum::default(), 0);
    assert!(production.require_revocation_list && production.revocation_list.is_none());
}

/// Each unusable list differs from the accepted one by a single edit made
/// before signing, or by damage after it.
#[test]
fn hw48_a_list_that_is_not_complete_current_and_signed_is_refused() {
    type Edit = fn(&mut CertificateList);
    let ca = &test_root().ca;
    let good = test_list(|_| {});
    assert_eq!(check(&good, ca, LIST_NOW), Ok(()), "control");
    // Non-critical extensions are accepted: AMD's lists carry two.
    let mut noted = critical_extension();
    noted.critical = false;
    let noted = test_list(|l| l.tbs_cert_list.crl_extensions.as_mut().unwrap().push(noted));
    assert_eq!(
        check(&noted, ca, LIST_NOW),
        Ok(()),
        "non-critical extension"
    );

    let edits: [(&str, Edit); 7] = [
        ("version 1", |l| {
            l.tbs_cert_list.version = x509_cert::Version::V1
        }),
        ("another issuer", |l| {
            l.tbs_cert_list.issuer =
                x509_cert::Certificate::from(test_root().ca.ask.clone()).tbs_certificate.subject;
        }),
        ("no end date", |l| l.tbs_cert_list.next_update = None),
        ("critical list extension", |l| {
            l.tbs_cert_list.crl_extensions.as_mut().unwrap().push(critical_extension());
        }),
        ("critical entry extension", |l| {
            let mut e = entry(SerialNumber::new(&[0x7F]).unwrap());
            e.crl_entry_extensions = Some(vec![critical_extension()]);
            l.tbs_cert_list.revoked_certificates = Some(vec![e]);
        }),
        ("another algorithm", |l| {
            let oid = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.12");
            l.tbs_cert_list.signature.oid = oid;
            l.signature_algorithm.oid = oid;
        }),
        ("two algorithms", |l| {
            l.signature_algorithm.parameters = None
        }),
    ];
    for (name, edit) in edits {
        assert_eq!(
            check(&test_list(edit), ca, LIST_NOW),
            Err(VerifyError::RevocationListInvalid),
            "{name}"
        );
    }

    // Damage after signing: the ASK's entry removed from a list naming it.
    let named = test_list(|l| {
        l.tbs_cert_list.revoked_certificates = Some(vec![entry(serial_of(&ca.ask))]);
    });
    assert_eq!(
        check(&named, ca, LIST_NOW),
        Err(VerifyError::CertificateRevoked)
    );
    let mut stripped = CertificateList::from_der(&named).unwrap();
    stripped.tbs_cert_list.revoked_certificates = None;
    let mut trailing = good.clone();
    trailing.push(0);
    for (name, list) in [
        ("entry removed", stripped.to_der().unwrap()),
        ("trailing byte", trailing),
        ("truncated", good[..good.len() - 1].to_vec()),
        ("empty", Vec::new()),
    ] {
        assert_eq!(
            check(&list, ca, LIST_NOW),
            Err(VerifyError::RevocationListInvalid),
            "{name}"
        );
    }

    // The dates, to the second.
    let dates = CertificateList::from_der(&good).unwrap().tbs_cert_list;
    let from = dates.this_update.to_unix_duration().as_secs();
    let to = dates.next_update.unwrap().to_unix_duration().as_secs();
    assert_eq!(check(&good, ca, from), Ok(()));
    assert_eq!(check(&good, ca, to), Ok(()));
    assert_eq!(
        check(&good, ca, from - 1),
        Err(VerifyError::ExpiredCollateral)
    );
    assert_eq!(
        check(&good, ca, to + 1),
        Err(VerifyError::ExpiredCollateral)
    );
}

#[test]
fn negative_controls_are_caught() {
    let c = challenge(1, 0xA1, 7);
    let t = trust(true);
    // A forged report (unsigned bound copy) under a trusted anchor id.
    let forged = evidence(bound_copy(&c, &env_key().public()), real_vcek());
    let env = envelope(&forged, &c);
    assert_eq!(
        SnpVerifier::new(lenient()).verify(&env, &c, &t, NOW),
        Err(VerifyError::BadSignature),
        "strict rejects"
    );
    assert!(
        SignatureBlindSnpVerifier::new(lenient()).verify(&env, &c, &t, NOW).is_ok(),
        "signature-blind accepts — caught"
    );
    // The real, unbound report.
    let real = evidence(real_report(), real_vcek());
    let env = envelope(&real, &c);
    assert_eq!(
        SnpVerifier::new(lenient()).verify(&env, &c, &t, NOW),
        Err(VerifyError::ChallengeMismatch)
    );
    assert!(
        BindingBlindSnpVerifier::new(lenient()).verify(&env, &c, &t, NOW).is_ok(),
        "binding-blind accepts — caught"
    );
    // A bound copy the strict verifier would still reject on signature; use
    // the signature-blind path's output shape through the measurement-blind
    // verifier with an empty allowlist on the real report.
    let empty = trust(false);
    assert_eq!(
        BindingBlindSnpVerifier::new(lenient()).verify(&env, &c, &empty, NOW),
        Err(VerifyError::MeasurementNotAllowed)
    );
    let both = MeasurementBlindSnpVerifier::new(lenient());
    assert_eq!(
        both.verify(&env, &c, &empty, NOW),
        Err(VerifyError::ChallengeMismatch),
        "measurement-blind still binds"
    );
}

// ── layer 4: live hardware (ignored unless run on an SEV-SNP guest) ───────

/// Runs only on a SEV-SNP guest: `cargo test -p mbongo-compute --test
/// hardware_attestation -- --ignored`. Reads the results file written by
/// `snp_live_test` from `MBONGO_SNP_LIVE_RESULT` and asserts every REAL_*
/// line is YES. Elsewhere it is reported as ignored, never as passed.
#[test]
#[ignore = "requires a live AMD SEV-SNP guest; see docs/architecture/compute-hardware-attestation-adapter.md §16"]
fn hw_live_snp_guest_end_to_end() {
    let path = std::env::var("MBONGO_SNP_LIVE_RESULT")
        .expect("MBONGO_SNP_LIVE_RESULT must point at the snp_live_test results file");
    let text = std::fs::read_to_string(&path).expect("results file");
    let required = [
        "REAL_QUOTE_GENERATED=YES",
        "REAL_QUOTE_VERIFIED=YES",
        "REAL_CHALLENGE_BOUND=YES",
        "REAL_SESSION_BOUND=YES",
        "REAL_TASK_BOUND=YES",
        "REAL_EXECUTOR_BOUND=YES",
        "REAL_ENVIRONMENT_KEY_BOUND=YES",
        "REAL_MEASUREMENT_CHECKED=YES",
        "REAL_SECURITY_STATE_CHECKED=YES",
        "REAL_J_POLICY_PASS=YES",
        "REAL_KEY_RELEASE=YES",
        "REAL_PRIVATE_INPUT_DECRYPTED_INSIDE_PROTECTED_ENV=YES",
        "RESULT=PASS_HARDWARE",
    ];
    for line in required {
        assert!(
            text.lines().any(|l| l.trim() == line),
            "missing {line} in {path}"
        );
    }
}
