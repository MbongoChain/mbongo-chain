//! AMD SEV-SNP attestation adapter (`snp-adapter-v1`, the first backend of
//! `hardware-attestation-v1`).
//!
//! The first **hardware-backed** [`AttestationVerifier`]: real evidence is
//! the fixed 1,184-byte SEV-SNP attestation report a guest obtains from its
//! platform security processor through `/dev/sev-guest`, signed by the
//! chip's Versioned Chip Endorsement Key (VCEK), which chains through the
//! AMD SEV Signing Key (ASK) to the AMD Root Key (ARK). Parsing, chain and
//! signature verification are done by the official VirTEE/AMD `sev` crate
//! with pure-Rust cryptography; the ARK and ASK are the ones pinned in that
//! crate, referenced from the K [`TrustPolicy`] by the BLAKE3 digest of
//! their PEM, so a deployment still decides which roots it trusts and can
//! revoke one.
//!
//! What the adapter adds on top of the crate, and what makes parsing
//! different from attestation:
//!
//! - **binding**: `REPORT_DATA` must equal
//!   `SHA-512(domain || challenge_id || nonce || session_id || executor ||
//!   task_id || purpose || environment_public_key)` for the K challenge the
//!   evidence answers — the guest chose that value before the platform
//!   signed it, so the challenge, the session, the executor, the task, the
//!   purpose and the environment key are all covered by the signature;
//! - **certified identity**: the TCB and the chip id AMD certified in the
//!   VCEK must be the ones the report states. The crate checks signatures
//!   only, so without this the TCB minimum and the chip denylist would read
//!   values nothing ties to the key that signed them;
//! - **platform policy**: guest policy bits (debug, migration), SMT state,
//!   VMPL, report version, per-component TCB minimums, guest SVN, a
//!   chip-id denylist, the K measurement allowlist over the BLAKE3 digest of
//!   the 48-byte launch measurement, a bounded validity window and, when
//!   the clock is wall time, the VCEK's X.509 validity;
//! - **certificate revocation**: AMD's revocation list for the product,
//!   supplied by the deployment, must be signed by the pinned ARK, be
//!   current, and not name the ARK or the ASK;
//! - **normalization** into the K [`VerifiedAttestation`] with the
//!   `HARDWARE_ATTESTED` label, so J and the release authority never see a
//!   vendor structure.
//!
//! **No test root exists in this adapter.** The only roots it knows are the
//! AMD ARKs; the reference test root of [`super::reference`] is not a
//! format it understands. `production_grade()` is `true` only under a
//! strict [`SnpPolicy`].
//!
//! What this adapter does **not** decide: whether the evidence satisfies
//! the workload's policy (J), whether a release happens (the K release
//! authority), or whether the output is correct (nothing does, #52).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use parity_scale_codec::{Decode, Encode};
use rsa::signature::Verifier as _;
use sev::certs::snp::{builtin, ca, Certificate, Chain, Verifiable};
use sev::firmware::guest::AttestationReport;
use sev::firmware::host::TcbVersion;
use sev::parser::ByteParser;
use sha2::{Digest, Sha512};
use x509_cert::crl::CertificateList;
use x509_cert::der::asn1::{ObjectIdentifier, OctetStringRef};
use x509_cert::der::referenced::OwnedToRef as _;
use x509_cert::der::{Decode as _, Encode as _};

use super::{
    AttestationChallenge, AttestationVerifier, EvidenceEnvelope, SecurityLabel, TrustAnchor,
    TrustPolicy, VerifiedAttestation, VerifyError,
};

/// The hardware attestation contract version (non-consensus).
pub const HARDWARE_ATTESTATION_VERSION: &str = "hardware-attestation-v1";
/// This adapter's version (non-consensus).
pub const SNP_ADAPTER_VERSION: &str = "snp-adapter-v1";
/// The evidence format this adapter understands.
pub const SNP_FORMAT: &str = "amd-sev-snp-report:v1";
/// This adapter's verifier kind.
pub const SNP_VERIFIER_KIND: &str = "amd-sev-snp-verifier";
/// Abstract environment type reported for an SNP guest.
pub const SNP_ENVIRONMENT_TYPE: &str = "amd-sev-snp-guest";
/// The size of an SEV-SNP attestation report.
pub const SNP_REPORT_LEN: usize = 1184;
/// Domain separator for `REPORT_DATA`.
const DOMAIN_REPORT_DATA: &[u8] = b"mbongo:snp-report-data:v1";

/// The VCEK extensions the adapter reads: AMD publication 57230 rev. 1.05,
/// §3.1, tables 10 (family 19h) and 11 (family 1Ah).
mod oid {
    use super::ObjectIdentifier;

    pub const STRUCT_VERSION: ObjectIdentifier =
        ObjectIdentifier::new_unwrap("1.3.6.1.4.1.3704.1.1");
    /// Parent of every `TCB_VERSION` component.
    pub const TCB: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.4.1.3704.1.3");
    pub const BL_SPL: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.4.1.3704.1.3.1");
    pub const TEE_SPL: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.4.1.3704.1.3.2");
    pub const SNP_SPL: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.4.1.3704.1.3.3");
    pub const UCODE_SPL: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.4.1.3704.1.3.8");
    pub const FMC_SPL: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.4.1.3704.1.3.9");
    pub const HW_ID: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.4.1.3704.1.4");
    /// RSASSA-PSS, the algorithm AMD signs its certificates and lists with.
    pub const RSASSA_PSS: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.10");
}

/// AMD product line whose root the adapter pins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Encode, Decode)]
pub enum SnpProduct {
    /// EPYC 7003 (Zen 3).
    Milan,
    /// EPYC 9004 (Zen 4).
    Genoa,
    /// EPYC 9005 (Zen 5).
    Turin,
}

impl SnpProduct {
    fn ark_pem(self) -> &'static [u8] {
        match self {
            Self::Milan => builtin::milan::ARK,
            Self::Genoa => builtin::genoa::ARK,
            Self::Turin => builtin::turin::ARK,
        }
    }

    fn ask_pem(self) -> &'static [u8] {
        match self {
            Self::Milan => builtin::milan::ASK,
            Self::Genoa => builtin::genoa::ASK,
            Self::Turin => builtin::turin::ASK,
        }
    }

    /// The K trust-anchor id for this product's ARK.
    pub fn anchor_id(self) -> &'static str {
        match self {
            Self::Milan => "amd-ark-milan",
            Self::Genoa => "amd-ark-genoa",
            Self::Turin => "amd-ark-turin",
        }
    }

    /// BLAKE3 of the pinned ARK PEM: the value a deployment's K
    /// [`TrustAnchor::public_key`] must carry for this product.
    pub fn ark_digest(self) -> [u8; 32] {
        *blake3::hash(self.ark_pem()).as_bytes()
    }

    /// The K trust anchor for this product.
    pub fn trust_anchor(self) -> TrustAnchor {
        TrustAnchor {
            anchor_id: self.anchor_id().to_owned(),
            public_key: self.ark_digest(),
            revoked: false,
        }
    }

    /// The `structVersion` of this product's VCEKs (57230 §3.1).
    fn vcek_struct_version(self) -> u8 {
        match self {
            Self::Milan | Self::Genoa => 0,
            Self::Turin => 1,
        }
    }

    /// The length of this product's `hwID` (57230 §3.1, note 4).
    fn hw_id_len(self) -> usize {
        match self {
            Self::Milan | Self::Genoa => 64,
            Self::Turin => 8,
        }
    }

    fn ca_chain(self) -> Result<ca::Chain, VerifyError> {
        let ark = Certificate::from_pem(self.ark_pem()).map_err(|_| VerifyError::UntrustedRoot)?;
        let ask = Certificate::from_pem(self.ask_pem()).map_err(|_| VerifyError::UntrustedRoot)?;
        Ok(ca::Chain { ark, ask })
    }
}

/// The payload of an [`EvidenceEnvelope`] in the [`SNP_FORMAT`] format.
/// The environment public key travels beside the report because
/// `REPORT_DATA` carries its hash, not the key.
#[derive(Clone, PartialEq, Eq, Encode, Decode)]
pub struct SnpEvidence {
    /// Product line (selects the pinned root).
    pub product: SnpProduct,
    /// The raw attestation report, exactly [`SNP_REPORT_LEN`] bytes.
    pub report: Vec<u8>,
    /// The chip's VCEK certificate, DER.
    pub vcek_der: Vec<u8>,
    /// The X25519 public key the guest generated inside itself and bound
    /// into `REPORT_DATA`.
    pub environment_key: [u8; 32],
}

impl SnpEvidence {
    /// Serialises as an envelope payload.
    pub fn to_payload(&self) -> Vec<u8> {
        self.encode()
    }

    /// Parses an envelope payload.
    pub fn from_payload(payload: &[u8]) -> Result<Self, VerifyError> {
        Self::decode(&mut &payload[..]).map_err(|_| VerifyError::Malformed)
    }
}

impl fmt::Debug for SnpEvidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "SnpEvidence({:?}, report {} bytes ref {}, vcek {} bytes, environment key {})",
            self.product,
            self.report.len(),
            hex::encode(&blake3::hash(&self.report).as_bytes()[..8]),
            self.vcek_der.len(),
            hex::encode(&self.environment_key[..8])
        )
    }
}

/// Per-component TCB minimum. Compared component-wise; a report passes only
/// if every component of both its reported and current TCB is at least
/// the minimum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TcbMinimum {
    /// Bootloader SVN.
    pub bootloader: u8,
    /// TEE SVN.
    pub tee: u8,
    /// SNP firmware SVN.
    pub snp: u8,
    /// Microcode SVN.
    pub microcode: u8,
}

/// Deployment platform policy for SNP guests. Non-consensus. This is the
/// vendor-specific half of the trust policy; the vendor-neutral half
/// (anchors, measurement allowlist, windows) stays in the K [`TrustPolicy`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // deployment flags, each independently meaningful
pub struct SnpPolicy {
    /// Product line.
    pub product: SnpProduct,
    /// Minimum TCB, component-wise.
    pub min_tcb: TcbMinimum,
    /// Minimum guest SVN.
    pub min_guest_svn: u32,
    /// Accept a guest whose policy permits debugging. Never in production.
    pub allow_debug: bool,
    /// Accept a guest whose policy permits migration by a migration agent.
    pub allow_migration: bool,
    /// Accept a platform with SMT enabled (a side-channel consideration).
    pub allow_smt: bool,
    /// Highest VMPL accepted (0 = only the most privileged level).
    pub max_vmpl: u32,
    /// Lowest report version accepted.
    pub min_report_version: u32,
    /// Chip ids the deployment refuses (a per-chip revocation list).
    pub revoked_chips: BTreeSet<[u8; 64]>,
    /// Enforce the VCEK's X.509 validity against `now` as Unix seconds.
    /// True in production; false only where the clock is not wall time.
    pub enforce_certificate_validity: bool,
    /// AMD's certificate revocation list for the product, DER, as published
    /// at `https://kdsintf.amd.com/vcek/v1/{product}/crl`. The deployment
    /// supplies and refreshes it; evidence never carries it, so a guest
    /// cannot choose an older one. Checked whenever present.
    pub revocation_list: Option<Vec<u8>>,
    /// Refuse all evidence while no revocation list is supplied. True in
    /// production.
    pub require_revocation_list: bool,
    /// Longest window an envelope may claim for a report.
    pub max_report_validity_secs: u64,
}

impl SnpPolicy {
    /// A strict production policy: no debug, no migration, no SMT, VMPL 0,
    /// report version 2 or later, certificate validity enforced, a
    /// ten-minute window. It refuses everything until the deployment sets
    /// [`SnpPolicy::revocation_list`].
    pub fn production(product: SnpProduct, min_tcb: TcbMinimum, min_guest_svn: u32) -> Self {
        Self {
            product,
            min_tcb,
            min_guest_svn,
            allow_debug: false,
            allow_migration: false,
            allow_smt: false,
            max_vmpl: 0,
            min_report_version: 2,
            revoked_chips: BTreeSet::new(),
            enforce_certificate_validity: true,
            revocation_list: None,
            require_revocation_list: true,
            max_report_validity_secs: 600,
        }
    }

    /// Whether this policy is strict enough for the verifier to report
    /// production grade: debug and migration refused, VMPL 0 only,
    /// certificate validity enforced, and a revocation list required.
    pub fn is_strict(&self) -> bool {
        !self.allow_debug
            && !self.allow_migration
            && self.max_vmpl == 0
            && self.enforce_certificate_validity
            && self.require_revocation_list
    }
}

/// The `REPORT_DATA` a guest must place in its report to answer
/// `challenge` while offering `environment_key`:
/// `SHA-512(domain || challenge_id || nonce || session_id || executor ||
/// task_id || purpose || environment_key)`. SHA-512 fills the 64-byte field
/// exactly; no truncation.
pub fn report_data_binding(
    challenge: &AttestationChallenge,
    environment_key: &[u8; 32],
) -> [u8; 64] {
    let mut h = Sha512::new();
    h.update(DOMAIN_REPORT_DATA);
    h.update(challenge.challenge_id.0);
    h.update(challenge.nonce);
    h.update(challenge.session_id.0);
    h.update(challenge.executor.0);
    h.update(challenge.task_id);
    h.update([challenge.purpose.tag()]);
    h.update(environment_key);
    let out = h.finalize();
    let mut rd = [0u8; 64];
    rd.copy_from_slice(&out);
    rd
}

/// Parses a raw report. Length must be exact.
pub fn parse_report(bytes: &[u8]) -> Result<AttestationReport, VerifyError> {
    if bytes.len() != SNP_REPORT_LEN {
        return Err(VerifyError::Malformed);
    }
    AttestationReport::from_bytes(bytes).map_err(|_| VerifyError::Malformed)
}

/// Packs a TCB into the AMD `TCB_VERSION` u64 layout (bootloader byte 0,
/// TEE byte 1, SNP byte 6, microcode byte 7) for K's coarse
/// `security_version`. The component-wise check is the authoritative one.
fn packed_tcb(t: TcbVersion) -> u64 {
    u64::from(t.bootloader)
        | (u64::from(t.tee) << 8)
        | (u64::from(t.snp) << 48)
        | (u64::from(t.microcode) << 56)
}

fn tcb_at_least(t: TcbVersion, min: TcbMinimum) -> bool {
    t.bootloader >= min.bootloader
        && t.tee >= min.tee
        && t.snp >= min.snp
        && t.microcode >= min.microcode
}

/// What AMD certified about a VCEK: the TCB the key was derived for and the
/// chip it belongs to. Meaningful only once the certificate's chain has been
/// verified; reading it checks no signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcekIdentity {
    /// The certified TCB. `fmc` is present for Turin only.
    pub tcb: TcbVersion,
    /// The certified hardware id: 64 bytes, or 8 for Turin.
    pub hw_id: Vec<u8>,
}

impl VcekIdentity {
    /// Reads the identity from the certificate's AMD extensions. Every
    /// deviation from the published format is [`VerifyError::Malformed`]: a
    /// missing or repeated extension, a value of another type or range, a
    /// structure version that is not the product's, or a non-zero component
    /// this adapter does not compare (57230 §3.1, note 3: always zero).
    pub fn from_certificate(vcek: &Certificate, product: SnpProduct) -> Result<Self, VerifyError> {
        let x509: x509_cert::Certificate = vcek.clone().into();
        let mut extensions = BTreeMap::new();
        for ext in x509.tbs_certificate.extensions.iter().flatten() {
            if extensions.insert(ext.extn_id, ext.extn_value.as_bytes()).is_some() {
                return Err(VerifyError::Malformed);
            }
        }
        let raw = |id: ObjectIdentifier| extensions.get(&id).copied().ok_or(VerifyError::Malformed);
        let integer =
            |id: ObjectIdentifier| u8::from_der(raw(id)?).map_err(|_| VerifyError::Malformed);

        if integer(oid::STRUCT_VERSION)? != product.vcek_struct_version() {
            return Err(VerifyError::Malformed);
        }
        let fmc = match product {
            SnpProduct::Milan | SnpProduct::Genoa => None,
            SnpProduct::Turin => Some(integer(oid::FMC_SPL)?),
        };
        let compared = [oid::BL_SPL, oid::TEE_SPL, oid::SNP_SPL, oid::UCODE_SPL];
        for id in extensions.keys().filter(|id| id.parent() == Some(oid::TCB)) {
            let read = compared.contains(id) || (*id == oid::FMC_SPL && fmc.is_some());
            if !read && integer(*id)? != 0 {
                return Err(VerifyError::Malformed);
            }
        }
        // The specification types hwID as an OCTET STRING; the certificates
        // AMD issues carry the bare bytes. The length tells the two apart.
        let value = raw(oid::HW_ID)?;
        let hw_id = if value.len() == product.hw_id_len() {
            value
        } else {
            OctetStringRef::from_der(value).map_err(|_| VerifyError::Malformed)?.as_bytes()
        };
        if hw_id.len() != product.hw_id_len() {
            return Err(VerifyError::Malformed);
        }
        Ok(Self {
            tcb: TcbVersion {
                fmc,
                bootloader: integer(oid::BL_SPL)?,
                tee: integer(oid::TEE_SPL)?,
                snp: integer(oid::SNP_SPL)?,
                microcode: integer(oid::UCODE_SPL)?,
            },
            hw_id: hw_id.to_vec(),
        })
    }

    /// Whether `chip_id`, the report's 64-byte field, names the certified
    /// chip. A shorter `hwID` fills the start of the field and the rest must
    /// be zero. A masked (all-zero) `chip_id` never matches a real chip.
    pub fn is_chip(&self, chip_id: &[u8; 64]) -> bool {
        chip_id
            .split_at_checked(self.hw_id.len())
            .is_some_and(|(id, rest)| id == self.hw_id && rest.iter().all(|b| *b == 0))
    }
}

/// Checks the CA certificates against `list`, AMD's certificate revocation
/// list in DER (57230 §4.3, RFC 5280 §5), at `now` in Unix seconds.
///
/// The ARK signs the list, so the list speaks for the certificates the ARK
/// issued: the ASK and the ARK itself. **It says nothing about a VCEK**: the
/// ASK issues those, and all of them carry serial number zero (57230,
/// table 9), so no list could name one. A compromised chip or TCB is refused
/// by [`SnpPolicy::revoked_chips`] and [`SnpPolicy::min_tcb`].
///
/// The list must be a complete version 2 list issued and signed by `ark`,
/// with an end date; otherwise it is [`VerifyError::RevocationListInvalid`].
/// So is a list or an entry with a critical extension: the adapter processes
/// none, and those are what mark a partial, delta or indirect list. Outside
/// its dates it is [`VerifyError::ExpiredCollateral`].
pub fn check_revocation_list(
    list: &[u8],
    ark: &Certificate,
    ask: &Certificate,
    now: u64,
) -> Result<(), VerifyError> {
    const INVALID: VerifyError = VerifyError::RevocationListInvalid;
    let ark: x509_cert::Certificate = ark.clone().into();
    let ask: x509_cert::Certificate = ask.clone().into();
    let list = CertificateList::from_der(list).map_err(|_| INVALID)?;
    let tbs = &list.tbs_cert_list;

    if tbs.signature != list.signature_algorithm || tbs.signature.oid != oid::RSASSA_PSS {
        return Err(INVALID);
    }
    let key = ark.tbs_certificate.subject_public_key_info.owned_to_ref();
    let key = rsa::RsaPublicKey::try_from(key).map_err(|_| VerifyError::UntrustedRoot)?;
    let signature =
        rsa::pss::Signature::try_from(list.signature.raw_bytes()).map_err(|_| INVALID)?;
    // Over the encoding of what was parsed, so nothing unread is trusted.
    let signed = tbs.to_der().map_err(|_| INVALID)?;
    rsa::pss::VerifyingKey::<sha2::Sha384>::new(key)
        .verify(&signed, &signature)
        .map_err(|_| INVALID)?;

    if tbs.version != x509_cert::Version::V2 || tbs.issuer != ark.tbs_certificate.subject {
        return Err(INVALID);
    }
    let entries = tbs.revoked_certificates.as_deref().unwrap_or_default();
    let mut extensions = tbs
        .crl_extensions
        .iter()
        .chain(entries.iter().filter_map(|e| e.crl_entry_extensions.as_ref()))
        .flatten();
    if extensions.any(|e| e.critical) {
        return Err(INVALID);
    }
    let next_update = tbs.next_update.ok_or(INVALID)?;
    if now < tbs.this_update.to_unix_duration().as_secs()
        || now > next_update.to_unix_duration().as_secs()
    {
        return Err(VerifyError::ExpiredCollateral);
    }
    let revoked = |cert: &x509_cert::Certificate| {
        entries.iter().any(|e| e.serial_number == cert.tbs_certificate.serial_number)
    };
    if revoked(&ask) || revoked(&ark) {
        return Err(VerifyError::CertificateRevoked);
    }
    Ok(())
}

/// Stage 1: chain and signature. Resolves the product's pinned root, checks
/// that the K trust policy names that root by its digest and has not revoked
/// it, verifies VCEK → ASK → ARK, then the report's signature by the VCEK.
/// Returns the parsed report and the VCEK. Establishes genuineness only;
/// nothing here is a binding or a policy check.
pub fn verify_chain_and_signature(
    evidence: &SnpEvidence,
    trust: &TrustPolicy,
) -> Result<(AttestationReport, Certificate), VerifyError> {
    let anchor = trust.live_anchor(evidence.product.anchor_id())?;
    if anchor.public_key != evidence.product.ark_digest() {
        return Err(VerifyError::UntrustedRoot);
    }
    let report = parse_report(&evidence.report)?;
    let vcek = Certificate::from_der(&evidence.vcek_der).map_err(|_| VerifyError::Malformed)?;
    let chain = Chain {
        ca: evidence.product.ca_chain()?,
        vek: vcek,
    };
    (&chain).verify().map_err(|_| VerifyError::UntrustedRoot)?;
    (&chain, &report).verify().map_err(|_| VerifyError::BadSignature)?;
    Ok((report, chain.vek))
}

/// Stage 2: binding, platform policy and normalization over an
/// already-genuine report. Pure; takes `now` explicitly.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn check_platform_policy(
    report: &AttestationReport,
    vcek: &Certificate,
    evidence: &SnpEvidence,
    envelope: &EvidenceEnvelope,
    challenge: &AttestationChallenge,
    policy: &SnpPolicy,
    trust: &TrustPolicy,
    now: u64,
) -> Result<VerifiedAttestation, VerifyError> {
    check_platform_policy_lax(
        report,
        vcek,
        evidence,
        envelope,
        challenge,
        policy,
        trust,
        now,
        SnpLaxity::STRICT,
    )
}

/// How lax a stage-2 check is. Only [`SnpLaxity::STRICT`] is used by the
/// adapter; the other forms exist for the negative-control verifiers in the
/// test group. Never a production option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one independent switch per control
pub struct SnpLaxity {
    /// Skip the `REPORT_DATA` binding check.
    pub skip_binding: bool,
    /// Skip the measurement allowlist.
    pub skip_measurement: bool,
    /// Skip the comparison of the VCEK's TCB with the reported TCB.
    pub skip_certified_tcb: bool,
    /// Skip the comparison of the VCEK's hardware id with the chip id.
    pub skip_certified_chip: bool,
}

impl SnpLaxity {
    /// The strict check.
    pub const STRICT: Self = Self {
        skip_binding: false,
        skip_measurement: false,
        skip_certified_tcb: false,
        skip_certified_chip: false,
    };
}

/// Stage 2 with laxity. See [`check_platform_policy`].
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn check_platform_policy_lax(
    report: &AttestationReport,
    vcek: &Certificate,
    evidence: &SnpEvidence,
    envelope: &EvidenceEnvelope,
    challenge: &AttestationChallenge,
    policy: &SnpPolicy,
    trust: &TrustPolicy,
    now: u64,
    laxity: SnpLaxity,
) -> Result<VerifiedAttestation, VerifyError> {
    if evidence.product != policy.product {
        return Err(VerifyError::UntrustedRoot);
    }
    // Certified identity, before anything reads the report's TCB or chip id:
    // AMD derives a VCEK per chip and per reported TCB, so a key extracted
    // at an old TCB signs under a certificate that says so.
    let certified = VcekIdentity::from_certificate(vcek, evidence.product)?;
    if !laxity.skip_certified_tcb && certified.tcb != report.reported_tcb {
        return Err(VerifyError::CertificateTcbMismatch);
    }
    if !laxity.skip_certified_chip && !certified.is_chip(&report.chip_id) {
        return Err(VerifyError::CertificateChipMismatch);
    }
    if report.version < policy.min_report_version {
        return Err(VerifyError::PlatformStateUnacceptable);
    }
    // Binding: the guest chose REPORT_DATA before the platform signed it.
    if !laxity.skip_binding
        && report.report_data != report_data_binding(challenge, &evidence.environment_key)
    {
        return Err(VerifyError::ChallengeMismatch);
    }
    if policy.revoked_chips.contains(&report.chip_id) {
        return Err(VerifyError::RevokedPlatform);
    }
    if report.vmpl > policy.max_vmpl {
        return Err(VerifyError::PlatformStateUnacceptable);
    }
    if report.policy.debug_allowed() && !policy.allow_debug {
        return Err(VerifyError::DebugEnabled);
    }
    if report.policy.migrate_ma_allowed() && !policy.allow_migration {
        return Err(VerifyError::PlatformStateUnacceptable);
    }
    if report.plat_info.smt_enabled() && !policy.allow_smt {
        return Err(VerifyError::PlatformStateUnacceptable);
    }
    if !tcb_at_least(report.reported_tcb, policy.min_tcb)
        || !tcb_at_least(report.current_tcb, policy.min_tcb)
    {
        return Err(VerifyError::SecurityVersionTooLow);
    }
    if report.guest_svn < policy.min_guest_svn {
        return Err(VerifyError::SecurityVersionTooLow);
    }
    let measurement = *blake3::hash(&report.measurement).as_bytes();
    if !laxity.skip_measurement {
        if trust.measurement.revoked.contains(&measurement) {
            return Err(VerifyError::MeasurementRevoked);
        }
        if !trust.measurement.allowed.contains(&measurement) {
            return Err(VerifyError::MeasurementNotAllowed);
        }
    }
    // Window: the report carries no time; the envelope's claim is bounded
    // by policy, and the K challenge is the real freshness (§16 of the
    // architecture).
    if now < envelope.issued_at {
        return Err(VerifyError::EvidenceNotYetValid);
    }
    let expires_at = envelope
        .expires_at
        .min(envelope.issued_at.saturating_add(policy.max_report_validity_secs));
    if now > expires_at {
        return Err(VerifyError::EvidenceExpired);
    }
    if policy.enforce_certificate_validity {
        let x509: x509_cert::Certificate = vcek.clone().into();
        let nb = x509.tbs_certificate.validity.not_before.to_unix_duration().as_secs();
        let na = x509.tbs_certificate.validity.not_after.to_unix_duration().as_secs();
        if now < nb || now > na {
            return Err(VerifyError::ExpiredCollateral);
        }
    }
    match &policy.revocation_list {
        Some(list) => {
            let ca = evidence.product.ca_chain()?;
            check_revocation_list(list, &ca.ark, &ca.ask, now)?;
        }
        None if policy.require_revocation_list => {
            return Err(VerifyError::RevocationListMissing);
        }
        None => {}
    }
    Ok(VerifiedAttestation {
        verifier: SNP_VERIFIER_KIND.to_owned(),
        format: SNP_FORMAT.to_owned(),
        security_label: SecurityLabel::HardwareAttested,
        trust_anchor: evidence.product.anchor_id().to_owned(),
        session_id: challenge.session_id,
        executor: challenge.executor,
        task_id: challenge.task_id,
        challenge_id: challenge.challenge_id,
        purpose: challenge.purpose,
        issued_at: envelope.issued_at,
        expires_at,
        environment_type: SNP_ENVIRONMENT_TYPE.to_owned(),
        measurement,
        security_version: packed_tcb(report.reported_tcb),
        debug_disabled: !report.policy.debug_allowed(),
        environment_key: evidence.environment_key,
        evidence_reference: envelope.reference(),
    })
}

/// The SEV-SNP verifier.
pub struct SnpVerifier {
    policy: SnpPolicy,
}

impl fmt::Debug for SnpVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "SnpVerifier({:?}, strict {}, min_tcb {:?})",
            self.policy.product,
            self.policy.is_strict(),
            self.policy.min_tcb
        )
    }
}

impl SnpVerifier {
    /// A verifier under `policy`.
    pub fn new(policy: SnpPolicy) -> Self {
        Self { policy }
    }

    /// The policy.
    pub fn policy(&self) -> &SnpPolicy {
        &self.policy
    }

    fn verify_with(
        &self,
        envelope: &EvidenceEnvelope,
        challenge: &AttestationChallenge,
        trust: &TrustPolicy,
        now: u64,
        skip_signature: bool,
        laxity: SnpLaxity,
    ) -> Result<VerifiedAttestation, VerifyError> {
        if envelope.format != SNP_FORMAT {
            return Err(VerifyError::UnknownFormat);
        }
        let evidence = SnpEvidence::from_payload(&envelope.payload)?;
        let (report, vcek) = if skip_signature {
            // Negative control only: parse without any chain or signature
            // check.
            let anchor = trust.live_anchor(evidence.product.anchor_id())?;
            if anchor.public_key != evidence.product.ark_digest() {
                return Err(VerifyError::UntrustedRoot);
            }
            (
                parse_report(&evidence.report)?,
                Certificate::from_der(&evidence.vcek_der).map_err(|_| VerifyError::Malformed)?,
            )
        } else {
            verify_chain_and_signature(&evidence, trust)?
        };
        check_platform_policy_lax(
            &report,
            &vcek,
            &evidence,
            envelope,
            challenge,
            &self.policy,
            trust,
            now,
            laxity,
        )
    }
}

impl AttestationVerifier for SnpVerifier {
    fn kind(&self) -> &str {
        SNP_VERIFIER_KIND
    }

    fn formats(&self) -> Vec<String> {
        vec![SNP_FORMAT.to_owned()]
    }

    fn security_label(&self) -> SecurityLabel {
        SecurityLabel::HardwareAttested
    }

    fn production_grade(&self) -> bool {
        self.policy.is_strict()
    }

    fn verify(
        &self,
        envelope: &EvidenceEnvelope,
        challenge: &AttestationChallenge,
        trust: &TrustPolicy,
        now: u64,
    ) -> Result<VerifiedAttestation, VerifyError> {
        self.verify_with(envelope, challenge, trust, now, false, SnpLaxity::STRICT)
    }
}

/// Deliberately unsafe SNP verifiers, so the hardware test group can prove
/// it catches them. Never registered anywhere but a test.
pub mod negative {
    use super::{
        AttestationChallenge, AttestationVerifier, EvidenceEnvelope, SecurityLabel, SnpLaxity,
        SnpPolicy, SnpVerifier, TrustPolicy, VerifiedAttestation, VerifyError, SNP_FORMAT,
        SNP_VERIFIER_KIND,
    };

    /// Skips chain and signature verification.
    #[derive(Debug)]
    pub struct SignatureBlindSnpVerifier(pub SnpVerifier);
    /// Skips the `REPORT_DATA` binding check.
    #[derive(Debug)]
    pub struct BindingBlindSnpVerifier(pub SnpVerifier);
    /// Skips the measurement allowlist.
    #[derive(Debug)]
    pub struct MeasurementBlindSnpVerifier(pub SnpVerifier);

    macro_rules! blind {
        ($t:ident, $skip_sig:expr, $lax:expr) => {
            impl $t {
                /// Under `policy`.
                pub fn new(policy: SnpPolicy) -> Self {
                    Self(SnpVerifier::new(policy))
                }
            }
            impl AttestationVerifier for $t {
                fn kind(&self) -> &str {
                    SNP_VERIFIER_KIND
                }
                fn formats(&self) -> Vec<String> {
                    vec![SNP_FORMAT.to_owned()]
                }
                fn security_label(&self) -> SecurityLabel {
                    SecurityLabel::HardwareAttested
                }
                fn production_grade(&self) -> bool {
                    false
                }
                fn verify(
                    &self,
                    envelope: &EvidenceEnvelope,
                    challenge: &AttestationChallenge,
                    trust: &TrustPolicy,
                    now: u64,
                ) -> Result<VerifiedAttestation, VerifyError> {
                    self.0.verify_with(envelope, challenge, trust, now, $skip_sig, $lax)
                }
            }
        };
    }

    blind!(SignatureBlindSnpVerifier, true, SnpLaxity::STRICT);
    blind!(
        BindingBlindSnpVerifier,
        false,
        SnpLaxity {
            skip_binding: true,
            ..SnpLaxity::STRICT
        }
    );
    blind!(
        MeasurementBlindSnpVerifier,
        false,
        SnpLaxity {
            skip_measurement: true,
            ..SnpLaxity::STRICT
        }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn products_have_distinct_pinned_roots() {
        assert_ne!(
            SnpProduct::Milan.ark_digest(),
            SnpProduct::Genoa.ark_digest()
        );
        assert_ne!(
            SnpProduct::Genoa.ark_digest(),
            SnpProduct::Turin.ark_digest()
        );
        for p in [SnpProduct::Milan, SnpProduct::Genoa, SnpProduct::Turin] {
            let chain = p.ca_chain().expect("pinned roots parse");
            assert!(
                (&chain.ark, &chain.ask).verify().is_ok(),
                "{p:?} ARK signs ASK"
            );
        }
    }

    #[test]
    fn strictness_defines_production_grade() {
        let strict = SnpPolicy::production(SnpProduct::Milan, TcbMinimum::default(), 0);
        assert!(SnpVerifier::new(strict.clone()).production_grade());
        let mut lax = strict.clone();
        lax.allow_debug = true;
        assert!(!SnpVerifier::new(lax).production_grade());
        let mut no_list = strict;
        no_list.require_revocation_list = false;
        assert!(!SnpVerifier::new(no_list).production_grade());
    }
}
