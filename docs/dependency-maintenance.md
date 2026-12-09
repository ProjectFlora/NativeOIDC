# Dependency Maintenance

This page records how NativeOIDC decides on UniFFI upgrades and on its JWT
library, and how the dependency graph is audited for security advisories
([Issue #66](https://github.com/ProjectFlora/NativeOIDC/issues/66)).

## UniFFI version

**Decision (2026-12-09): UniFFI is pinned to 0.33.0**
([Issue #133](https://github.com/ProjectFlora/NativeOIDC/issues/133)).
Re-evaluate when UniFFI publishes a release newer than 0.33.0.

### Findings for 0.33.0

0.33.0 (2026-11-25) was evaluated with the re-evaluation steps below.

- **Swift 6 `Sendable`.** The release contains
  [mozilla/uniffi-rs#2943](https://github.com/mozilla/uniffi-rs/pull/2943):
  the async foreign-trait helpers `uniffiTraitInterfaceCallAsync` and
  `uniffiTraitInterfaceCallAsyncWithError`, and the `NativeHttpTransport`
  call site that uses them, take `@Sendable` closures. The bindings that
  0.32.2 generated failed a full Swift 6 language-mode build with
  `SendingClosureRisksDataRace`; the 0.33.0 bindings build in the Swift 6
  language mode for macOS and the iOS simulator, so the Swift 5
  language-mode pin was removed from `Package.swift`
  ([Swift language mode](distribution-channels.md#swift-language-mode)).
- **Macro scaffolding is a feature.** 0.33.0 generates the scaffolding in
  the UniFFI macros only with the new `macro-scaffolding` feature, which is
  a default feature. This crate disables the default features, so
  `Cargo.toml` enables `macro-scaffolding` explicitly. Without it the
  library exports no UniFFI API and the generated Swift and Kotlin contain
  no functions or types.
- **Generated Swift API.** Apart from `@Sendable`, the regenerated
  `Sources/NativeOIDC/native_oidc.swift` differs from the 0.32.2 output in
  the contract version (30 to 33), the API checksums, `@Sendable` on the
  public `FfiConverterType*_lower` functions, and an unused converter for
  `&mut [u8]` arguments. The module and file names stay `native_oidc`: the
  new default module name is the library name, which is `native_oidc` for
  this crate. No public type or protocol changes its `Sendable`
  conformance; `NativeHttpTransport` and the generated classes and records
  were already `Sendable`.
- **Other breaking changes.** The Kotlin `disable_java_cleaner` option is
  renamed to `java_8_compatible` (not used here; the Android minSdk is 28),
  and the deprecated library-mode API of `uniffi-bindgen` as a crate is
  removed (not used here: the `uniffi-bindgen` binary calls
  `uniffi::uniffi_bindgen_main`).
- **Dependencies.** The new crates in `Cargo.lock` (`uniffi_parse_rs` and
  its dependencies) come in only through `uniffi_bindgen`, behind the
  `uniffi-cli` feature, so they are not linked into the release libraries
  and the license and advisory checks are unchanged.

### Earlier decision (2026-11-21)

The first evaluation kept UniFFI at 0.32.2, then the latest release,
because the Swift 6 fix was merged into the upstream `main` branch but not
released. It rejected two other ways to make the bindings Swift 6 clean
before a release:

| Option | Compatibility | Maintenance cost | Risk |
| --- | --- | --- | --- |
| Pin to a git revision of upstream `main` | Brings the unreleased breaking changes | A non-crates.io source for the build, the license inventory, and `cargo deny` | Unreleased code in shipped bindings |
| Patch the generated Swift after generation | No change for consumers | A patch step to maintain on every regeneration | Conflicts with the policy of not hand-editing generated files ([ROADMAP.md](../ROADMAP.md)) |

### Re-evaluation

When UniFFI publishes a release newer than 0.33.0, evaluate it as follows.
If every step passes, upgrade in a pull request that updates the pin
(`Cargo.toml`, `Cargo.lock`), regenerates the checked-in bindings, and
updates the version references in [README.md](../README.md),
[ROADMAP.md](../ROADMAP.md), and [FEATURE_MATRIX.md](../FEATURE_MATRIX.md).

1. Read the release notes for breaking changes, in particular to the Swift
   and Kotlin generators, async calls, module naming, and the Cargo
   features (this crate disables the default features).
2. Regenerate the bindings and review the diff of the checked-in Swift API
   and the generated Kotlin, including the module and file names.
3. Run CI, including the MSRV job and the Apple and Android package and adapter
   validations, and the dependency license and audit checks.
4. Build the regenerated Swift API in the Swift 6 language mode on macOS.
   A full build is needed: `swiftc -typecheck` does not run the check that
   reports `SendingClosureRisksDataRace`. The Apple CI job does this
   through `scripts/check-spm-package.sh`, because the package targets are
   not pinned to a language mode.

## JWT library

**Decision (2026-11-22): use `jsonwebtoken` 12 with the `rust_crypto`
backend**
([Issue #197](https://github.com/ProjectFlora/NativeOIDC/issues/197)).

`jsonwebtoken` 9.3.1 was affected by
[GHSA-h395-gr6q-cpjc](https://github.com/advisories/GHSA-h395-gr6q-cpjc)
(CVE-2026-25537, fixed in 10.3.0): an `exp` or `nbf` claim with the wrong
JSON type was treated as absent. NativeOIDC was not exploitable, because
[src/id_token.rs](../src/id_token.rs) deserializes the time claims into typed
fields and checks them itself, but the shipped graph should not contain a
known affected version.

From 10.0 the crate requires a crypto backend. The options were:

| Option | Benefit | Cost |
|---|---|---|
| **`rust_crypto` (chosen)** | Pure Rust, so no new C code is built for the release targets; with 12.0.0 it uses `rsa` 0.10, which fixes RUSTSEC-2023-0071, so no advisory is ignored | Adds RustCrypto crates (`rsa`, `p256`, `p384`, `ed25519-dalek`, `hmac`, `sha2` 0.11, and their dependencies) to the shipped graph, all under licenses `deny.toml` already allows |
| `aws_lc_rs` | One C library, maintained by AWS, for every algorithm | Builds C and assembly for every release target (iOS, Android, macOS, Windows) and changes the license inventory |
| A custom `CryptoProvider` on `ring` | `ring` is already shipped through `rustls` | NativeOIDC maintains its own RS256/ES256 glue, and `CryptoProvider::install_default` is process-wide, so it can conflict with a host that installs its own |

The `rust_crypto` provider is selected from the crate feature, so
NativeOIDC never calls `CryptoProvider::install_default`. Only `RS256` and
`ES256` signatures are verified, always with public keys from the JWKS. The
RustCrypto verifier accepts RSA moduli from 1024 bits, while `ring` required
2048, so [src/id_token.rs](../src/id_token.rs) rejects RSA keys shorter than
2048 bits (RFC 7518 section 3.3) before verifying.

## Security advisory audit

The [Dependency audit](../.github/workflows/dependency-audit.yml) workflow
runs `cargo deny check advisories` against the
[RustSec advisory database](https://rustsec.org/). It runs every Monday, on
manual dispatch, and on pull requests and pushes to `main` that change
`Cargo.toml`, `Cargo.lock`, `deny.toml`, or the workflow. It is not part of
the CI workflow, because a new advisory would otherwise fail every unrelated pull
request.

The check covers the same graph as the license check (`[graph]` in
[deny.toml](../deny.toml)): the dependencies linked into the release
libraries for the release targets. It excludes the dev-dependencies and the
`uniffi-cli` feature, which only builds the binding generator. A
vulnerability, unmaintained, or unsound advisory against any crate in that
graph, direct or transitive, fails the check; a yanked crate is a warning.

When the scheduled run fails, update the affected dependency in a pull
request. If the advisory does not affect the release libraries, add it to
`ignore` in `deny.toml` with a comment that says why and when to revisit it.

Limits:

- Only advisories in the RustSec database are checked. An advisory published
  only as a GitHub Security Advisory is not reported. For example,
  GHSA-h395-gr6q-cpjc (see [JWT library](#jwt-library)) was found only by
  checking `Cargo.lock` against [OSV](https://osv.dev/) by hand.
- The Android build tools (Gradle and its plugins) and the Swift and .NET
  tooling are not audited.
