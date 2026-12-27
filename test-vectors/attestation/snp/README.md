# SEV-SNP attestation fixtures

Real, hardware-generated AMD SEV-SNP evidence captured on AMD EPYC (Milan)
hardware by third parties and published under Apache-2.0. They contain no
secrets: an attestation report is a signed public statement, and a VCEK
certificate is public key material issued by the AMD Key Distribution
Service. They are used by the `hardware_attestation` test group to prove
that the `amd-sev-snp-verifier` adapter parses real reports, verifies the
real VCEK → ASK → ARK chain against the pinned AMD root, rejects tampering,
and — importantly — **refuses these very reports as unbound**: their
`REPORT_DATA` was chosen by the capturing party, never by a Mbongo
challenge, so no fixture here can satisfy a K challenge binding. Only a
live SEV-SNP guest answering a fresh challenge can (see
`docs/architecture/compute-hardware-attestation-adapter.md` §16).

| File | Bytes | SHA-256 | Provenance |
|---|---|---|---|
| `milan-go-sev-guest/attestation-report.bin` | 1184 | `377e6241d3b373ab1df80c0f96978594e7e21f4797dd6ea95e2957e1c1e26060` | `google/go-sev-guest` `verify/testdata/attestation.bin`, commit `609f29a2` (2022-09-23), Apache-2.0 |
| `milan-go-sev-guest/vcek.der` | 1360 | `0d057f9b6e29a69eda9c0154b259567d291c1c08d73a11e9d31ace07c435b6d8` | `google/go-sev-guest` `verify/testdata/vcek.testcer`, same commit — the VCEK of the chip that signed the report above |
| `milan-virtee-sev/attestation-report.bin` | 1184 | `120d77b213c8868dd42f160ccb0114f05336ec715f6d51070f534b33c7e03f3b` | `sev` crate 8.0.0 (as pinned in `Cargo.lock`), `tests/certs_data/report_milan.hex` (SHA-256 `3d956e9104969a038031a6b63dd6c4b60000619d37702065994f7da76f88ae7d`) decoded from hexadecimal, Apache-2.0 — signed by the VCEK below |
| `vcek-milan-other-chip-virtee.der` | 1360 | `3bbfb6ee259f75a95d13168cfdf2e034181bb93c7c016825731cbe8ea16c95e1` | `virtee/sev` `tests/certs_data/vcek_milan.der`, Apache-2.0 — a VCEK of a **different** Milan chip; chains to the same AMD root but does not sign the `go-sev-guest` report; it signs the `virtee/sev` one |

AMD's certificate revocation lists, fetched on 2026-12-24 from
`https://kdsintf.amd.com/vcek/v1/{product}/crl` (AMD 57230 §4.3). They are
public and signed by AMD; the tests verify each one against the pinned ARK. All
three are current from 2026-11-24 to 2027-01-09, and the tests use a fixed clock
inside those dates, so they do not age.

| File | Bytes | SHA-256 | List number | Revoked |
|---|---|---|---|---|
| `crl-milan.der` | 866 | `ed25d4bf564f383b5d26475f59bf4f111d419b3f03cf19c16598146426ba6584` | 14 | none |
| `crl-genoa.der` | 890 | `a7177c27d88c5288dbfe5a81951e4a3b6210fa8b8c4d1ea1cf49c11884623022` | 13 | serial `020001`, 2022-10-31 |
| `crl-turin.der` | 866 | `736c359524bab68e257380ff2174f1aa7792aadb561b5959eafbcce9d86356d5` | 10 | none |

Facts about the `go-sev-guest` report, as parsed by the official `sev` crate (8.0.0): version 2,
VMPL 0, guest policy `0xb0000` (**debug allowed**, migration not allowed,
SMT allowed), current and reported TCB bootloader 2 / TEE 0 / SNP 5 /
microcode 68, `REPORT_DATA` = `0102030405` followed by zeros, measurement
`b07af962…872b01`. Because debug is allowed, a production `SnpPolicy`
rejects this report with `DebugEnabled`; the tests that need it to pass a
stage use a policy that explicitly allows debug and say so.

Each VCEK certifies the TCB and the chip id of the report it signs (AMD
57230 §3.1): bootloader 2 / TEE 0 / SNP 5 / microcode 68 for the
`go-sev-guest` pair, 3 / 0 / 8 / 115 for the `virtee/sev` pair. The adapter
requires that match. Its refusal tests re-sign edited copies under a key made
for the test run; no such key or certificate is stored here.

Certificate validity: the VCEK has a fixed X.509 validity window. The
fixture tests disable wall-clock certificate validity enforcement
(`enforce_certificate_validity = false`) because the suite runs on a manual
clock; a production policy enables it, and a test asserts that enabling it
with a clock outside the window is refused (`ExpiredCollateral`).

The AMD ARK and ASK roots are not stored here: they are the ones pinned in
the `sev` crate (`sev::certs::snp::builtin::milan`), and the K trust policy
references them by the BLAKE3 digest of their PEM.

Nothing in this directory is a protocol vector. The protocol vectors are
`compute-task/`, `receipt/`, `rpc/` and `transaction/`.
