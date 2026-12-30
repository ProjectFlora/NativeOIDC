# keyring-core state store evaluation

Return to the [documentation index](README.md). Tracking:
[#493](https://github.com/ProjectFlora/NativeOIDC/issues/493), which builds on
the host-supplied store interface from
[#489](https://github.com/ProjectFlora/NativeOIDC/issues/489) and the
crates.io publication question in
[#64](https://github.com/ProjectFlora/NativeOIDC/issues/64).

This document evaluates the [keyring-core](https://crates.io/crates/keyring-core)
ecosystem as the basis for an optional official `AuthenticationStateStore`, so
that hosts do not have to write platform storage code themselves. It records a
working prototype, the test results per platform, and a recommendation. It is
an evaluation record, not a published adapter: nothing here ships in a
NativeOIDC package, and the prototype adds no dependency to any of them.

## Baseline and evidence rules

| Item | Value |
| --- | --- |
| Evaluated source | `main` at the PR branch `feature/issue-493-keyring-core-evaluation` |
| Evaluation date | 2026-12-27, revised 2026-12-28, 2026-12-29, and 2026-12-30 with the verified CI results and the review feedback |
| Host | macOS 27.3.1, arm64, Rust 1.99.1, Xcode 27.3 |
| Prototype | `prototypes/keyring-state-store/` (standalone crate, not a workspace member) |
| Ecosystem versions | keyring-core 1.1.1, apple-native-keyring-store 1.0.3, windows-native-keyring-store 1.1.0, android-native-keyring-store 2.0.0 |

Evidence that counts here:

- tests that exist in the repository, cited by name, with the command that ran
  them;
- the crates' published metadata (version, license, MSRV, download counts) from
  crates.io;
- local commands run for this evaluation, listed above;
- CI results for the Windows runner, cited by run (run 52520189283, head
  `9182db5`, for the results below).

AI-generated text, including this document's drafting, is not evidence of
behavior. A platform whose tests did not run on a real store is marked **not
verified**, per the issue's acceptance criteria.

## Summary

- **The ecosystem is healthy.** keyring-core 1.1.1 was published 2026-12-25 and
  is actively maintained; all four crates are MIT OR Apache-2.0 (compatible with
  this project), declare an MSRV of 1.85–1.88 (below this project's 1.99.1), and
  have substantial download counts. No license or toolchain blocker.
- **macOS is verified.** The prototype passes the full
  `check_state_store_conformance` suite against the real login Keychain,
  including the abandoned-save ordering check.
- **Windows is implemented and verified in CI.** The Credential
  Manager store enforces a 2560-byte per-credential limit, which a realistic
  OIDC state exceeds; the CI measurement records the adapter accepting at
  most 2560 bytes. Two workarounds are implemented (chunking, DPAPI file) and
  verified by `tests/size_limit.rs` on the `windows_core` CI job: the
  conformance suite, the size-limit measurement, and both workaround round
  trips passed on run 52520189283, with all 16 prototype tests passing (see
  [Windows](#windows--verified-in-ci)).
- **iOS and Android are not verified.** No harness exists in this repository's
  CI for a Rust build on an iOS device/simulator or an Android emulator with an
  app context. The stores exist and their configuration is documented below.
- **The core is synchronous.** keyring-core exposes blocking calls; the
  prototype bridges them to the async store contract with a blocking-pool design
  that preserves the required ordering. A production adapter should weigh this.
- **Recommendation: adopt with workarounds**, conditional on the items under
  [Unverified and uncertain](#unverified-and-uncertain). A follow-up issue is
  proposed under [Follow-up](#follow-up).

## The ecosystem

| Crate | Version | Published | MSRV | License | Role |
| --- | --- | --- | --- | --- | --- |
| keyring-core | 1.1.1 | 2026-12-25 | 1.85 | MIT OR Apache-2.0 | The store/credential traits and the mock/sample stores |
| apple-native-keyring-store | 1.0.3 | 2026-11-22 | 1.85 | MIT OR Apache-2.0 | macOS Keychain (`keychain`) and iOS Protected Data (`protected`) |
| windows-native-keyring-store | 1.1.0 | 2026-05-24 | 1.88 | MIT OR Apache-2.0 | Windows Credential Manager |
| android-native-keyring-store | 2.0.0 | 2026-11-30 | 1.88 | MIT OR Apache-2.0 | Keystore-encrypted `SharedPreferences` |

The umbrella `keyring` crate (5.0.0-alpha.2, edition 2024) was **not** used: it
is pre-release and pulls stores this evaluation does not need (Linux keyutils,
Secret Service, file, portal). The prototype depends on `keyring-core` and the
platform store crates directly.

The platform stores share one model: a `CredentialStoreApi` implementation
built with `Store::new_with_configuration`, and `Entry` objects addressed by
`(service, user)`. The prototype maps the host's opaque `key` to the entry's
`user` and uses a fixed `service` name
(`native-oidc-prototype`, `DEFAULT_SERVICE`).

## The prototype

`prototypes/keyring-state-store/` is a standalone crate, not a Cargo workspace
member. The library build, the packaging checks, and every published package are
untouched by it; the acceptance criterion "no dependency in the published
packages" holds by construction. It depends on `native-oidc` by path for the
`AuthenticationStateStore` trait and the conformance check (a deviation from the
plan, which listed it as a dev-dependency: the library implements the trait, so
it must be a regular dependency).

What it provides:

| Item | Role |
| --- | --- |
| `KeyringStateStore` | The platform OS credential store behind `AuthenticationStateStore`, selected at compile time. |
| `map_keyring_error` | keyring-core errors to `StoreError`, never carrying a stored value. |
| `split::SplitStateStore` | Chunking workaround for the per-credential size limit (platform-independent). |
| `windows_dpapi::DpapiFileStore` | DPAPI-protected file store (Windows only), the second workaround to compare. |

### Ordering and the async bridge

keyring-core calls are synchronous. `KeyringStateStore` runs each operation on
`tokio::task::spawn_blocking` while holding one `tokio::sync::Mutex` whose owned
guard (`lock_owned`) moves into the blocking task. This gives the property the
store contract requires and the conformance check exercises: operations take
effect in the order they started, even when the caller abandons a call by
dropping its future. An abandoned save still completes its write before a later
delete can acquire the lock, so the entry does not resurrect. A future dropped
before it acquires the lock never starts its operation, which the contract also
allows.

The guarantee has a commit boundary at submission to the blocking pool. A
future dropped while its write waits for the lock never submits the write. Once
the write is submitted, the task completes regardless: `spawn_blocking` runs it
even when the caller was cancelled before the task started, so neither a queued
nor a running write is stopped by the caller's drop. For `SplitStateStore` the
boundary is the meta write: an abandoned save whose meta write was submitted
commits its generation, and a later load reads it. The contract allows both
cases ("operations take effect in the order they started"). Two tests cover
this over a gated inner store whose operations run through the production
ordering helper, so a regression in the helper fails them:
`an_abandoned_save_commits_when_its_meta_write_started` abandons the caller at
metadata publication, then loads and deletes the committed generation, and
`a_followup_started_during_a_gated_meta_write_is_ordered_behind_it` starts a
delete while the write is still gated and verifies the follow-up takes effect
after it, so the entry does not resurrect.

Each store instance owns its own mutex, so the ordering is per instance: two
instances addressing the same service and key do not share the gate, and
nothing sequences them against each other. A production adapter could shard the
lock per key, and would need cross-instance coordination if it allows several
instances over one entry; the prototype records both as design points, not
defects. The windows-native-keyring-store documentation independently warns that
operating on one entry from different threads does not reliably sequence, which
this design addresses within one instance.

### Error mapping

`StoreError` carries no message by design, so a store cannot pass a value into
an error or a log. `map_keyring_error` maps:

| keyring-core error | StoreError |
| --- | --- |
| `TooLong` | `ValueTooLarge` |
| `NoStorageAccess` | `Unavailable` |
| `NoEntry` | handled at the call site (a missing entry is `None` on load, success on delete) |
| everything else (`BadEncoding`, `BadDataFormat`, `PlatformFailure`, `Invalid`, `Ambiguous`, `NotSupportedByStore`, …) | `Other` |

The variants that carry data (`BadEncoding`, `BadDataFormat`) map to `Other`
without reading the data, so no value can leak through the mapping. The unit
test `keyring_errors_map_without_values` checks this for every variant.

## Results per platform

### macOS — verified

The login Keychain store passes the full conformance suite:

```
the_macos_keychain_store_conforms ... ok
```

run by `cargo test` in `prototypes/keyring-state-store` on the host above
(tests/conformance.rs). `check_state_store_conformance` covers: deleting a
missing entry succeeds, a missing entry loads as no value, a saved value loads
unchanged, saving again replaces the whole value, entries are independent, a
large value (16 KiB) is saved or rejected as too large without changing the
entry, delete removes only the targeted entry, and a delete takes effect after a
save the caller abandoned. The Keychain accepted the 16 KiB value (its limit is
far above the Credential Manager's).

The mock-store tests also run on macOS and pass:
`the_keyring_adapter_over_the_mock_store_conforms`,
`the_split_store_over_the_mock_store_conforms`,
`the_split_store_round_trips_values_above_any_single_chunk`, and
`the_split_store_keeps_the_previous_value_when_a_save_fails`.

Apple configuration the prototype exposes or notes: the macOS Keychain store
uses the login (User) keychain by default and can be configured to the System,
Common, or Dynamic keychain; the iOS Protected Data store (`protected` feature)
supports an `access-group` and `cloud-sync` configuration and a per-entry
`AccessPolicy` (AfterFirstUnlock, WhenUnlocked, WhenPasscodeSetThisDeviceOnly,
RequireUserPresence, and ThisDeviceOnly variants). These map to the issue's
"accessibility settings, access groups, and entitlements" item, but were not
exercised here (iOS is not verified).

### Windows — verified in CI

The Credential Manager store (`windows-native-keyring-store`) is wired into
`KeyringStateStore::new` for `cfg(windows)`. Two tests run on the `windows_core`
CI job (the new step "Test the keyring-core state store prototype (Issue #493)"):

- `the_windows_credential_manager_store_conforms` (tests/conformance.rs): the
  full conformance suite against the real Credential Manager.
- `tests/size_limit.rs`: the size-limit measurement and the workaround
  comparison (below).

**Verified on the `windows_core` job.** Run
[52520189283](https://github.com/ProjectFlora/NativeOIDC/actions/runs/52520189283)
(job
[162870211648](https://github.com/ProjectFlora/NativeOIDC/actions/runs/52520189283/job/162870211648))
on head `9182db5` passed all 16 prototype tests: the 6 library unit tests (the
2 error-mapping tests, the 2 ordering tests — the abandoned save at its commit
boundary and the follow-up ordered behind a gated meta write — and the 2 DPAPI
tests, the failed temp write and the partial-temp cleanup), the 5-test
conformance suite including the Credential Manager conformance, and the 5
size-limit tests (the fixture-shape check, the limit measurement, single-entry
rejection, and both workaround round trips). The prototype code is unchanged
since head `9182db5`; later revisions of this document do not alter it, so this
run remains the exact-head evidence for the implementation above.

The CI step runs the prototype tests with `-- --nocapture`, so the size-limit
test's measurement reaches the log: run 52520189283 records `measured
Credential Manager secret limit: 2560 bytes`. That is the maximum secret the
adapter under test accepts: the store validates against
`CRED_MAX_CREDENTIAL_BLOB_SIZE` (2560 bytes) before writing, so the adapter's
own size check bounds the measurement. The test requires the measured limit to
be bounded and to reject one byte more.

The local environment is macOS, and a Windows cross-check could not type-check the
Windows-only code because the `ring` dependency (transitive from `native-oidc`)
needs MSVC C headers that this host does not provide for the Windows target, so
the Windows CI job remains the verifier of the Windows-only code.

Known Credential Manager limits (from windows-sys 0.61 constants, which the
store enforces before writing):

| Limit | Value | Effect on the state store |
| --- | --- | --- |
| `CRED_MAX_CREDENTIAL_BLOB_SIZE` | 2560 bytes | The secret (the serialized state) must fit in 2560 bytes; a larger save is rejected as `TooLong` → `ValueTooLarge`, leaving the existing entry unchanged. |
| `CRED_MAX_USERNAME_LENGTH` | 513 | The host key (mapped to the username) must fit. |
| `CRED_MAX_GENERIC_TARGET_NAME_LENGTH` | 32767 | The generated target name (prefix + user + delimiter + service + suffix) must fit. |

**Key case aliases on Windows.** The Credential Manager compares target names
case-insensitively ([CREDENTIALW.TargetName](https://learn.microsoft.com/en-us/windows/win32/api/wincred/ns-wincred-credentialw#members)),
and the store builds the target name from the entry's `user` — the host's opaque
`key` (`{delimiter}{user}{delimiter}{service}{delimiter}`). Two keys that differ
only in case, such as `Account` and `account`, therefore address one credential:
saving one replaces the other, and deleting one signs out the other. The
prototype maps the key to `user` without encoding, and the conformance suite
cannot detect this because its keys differ by suffix
(`{prefix}.conformance-1` vs `{prefix}.conformance-2`), not case; the aliasing
itself was not exercised on the real store (see
[Unverified and uncertain](#unverified-and-uncertain)). Before adoption, the
adapter needs a case-preserving key encoding and a two-key independence test:
two keys differing only in case must save, load, and delete independently.

The store's own warning that concurrent operations on one entry are not reliably
sequenced is addressed by the prototype's ordering design.

### iOS — not verified

The Protected Data store (`apple-native-keyring-store`, `protected` feature) is
wired into `KeyringStateStore::new` for `cfg(ios)`. It was not exercised: this
repository's CI has no harness that builds a Rust library for an iOS
device/simulator and runs a conformance test on it. The Apple lanes build and
test the Swift adapters, not a Rust iOS target. Marked not verified.

### Android — not verified

The Keystore-backed `SharedPreferences` store
(`android-native-keyring-store`) is wired into `KeyringStateStore::new` for
`cfg(target_os = "android")`. It was not exercised: the store initializes through
JNI and requires an Android application context (`ndk-context`), and running a
conformance test needs an emulator with an app that hosts the Rust library. The
repository's Android CI runs Kotlin unit and emulator tests, not a Rust target.
The issue's Android items (initialization, behavior after restart, backup and
restore) therefore remain not verified. The store's configuration
(`name`, `filename`, `divider`, `user-auth-required`, `user-auth-timeout`) is
documented by the crate.

## Windows size limit and the two workarounds

The issue asks to test a realistic state with large access, refresh, and ID
tokens against the Credential Manager limit, and to compare splitting the value
with a DPAPI-protected file. The fixture is the shape the library persists: the
serialized JSON of an `AuthenticationState`, as `StoredSession` writes it, with
substantial access, refresh, and ID tokens (the `realistic_state` helper in
tests/size_limit.rs builds one with the library's own serializer, and
`the_realistic_fixture_is_the_persisted_state_shape_above_the_limit` checks the
shape and size over the mock store on every platform). A realistic serialized
OIDC state with three large tokens exceeds the 2560-byte limit
(`a_realistic_state_exceeds_the_limit_as_one_credential` asserts a
single-credential save is rejected as `ValueTooLarge`).

`measure_limit` in tests/size_limit.rs finds the largest accepted secret length
by binary search and prints it, so the CI run records the measured limit rather
than assuming the constant.

### Workaround 1: chunking (`SplitStateStore`)

`SplitStateStore` is platform-independent: it wraps any `AuthenticationStateStore`
and stores one value as numbered chunks plus a small meta entry naming the
current generation. A save writes every chunk of a fresh, unique generation
first and updates the meta entry last, so a failed save leaves the previous
value readable and a load reads exactly one generation. An abandoned save
leaves the previous value readable only up to the commit boundary at submission
of its meta write to the blocking pool: once the meta write is submitted, the
abandoned save can still commit its generation and a later load reads it (see
[Ordering and the async bridge](#ordering-and-the-async-bridge)). The default
chunk size (2048 bytes) is below the Credential Manager limit.

Verified on macOS and in the mock tests:
`the_split_store_over_the_mock_store_conforms` and
`the_split_store_round_trips_values_above_any_single_chunk` pass, and
`the_split_store_keeps_the_previous_value_when_a_save_fails` confirms a failed
save keeps the previous value. The Windows run
(`the_split_store_stores_a_realistic_state_above_the_limit`) stores a realistic
state above the limit across chunks and reads it back unchanged (run 52520189283,
head `9182db5`, with the fixture at the exact persisted `AuthenticationState`
shape).

Costs and limits: one meta read plus one read per chunk on load, several writes
on save; the host key must not contain `#` (the generated-key separator). The
orphan chunks are the real cost. They accumulate from both directions: a failed
or abandoned save can leave the chunks of its unfinished generation behind, and
a successful replacement overwrites the meta entry, orphaning the previous
generation's chunks even though the save succeeded — so ordinary replacement can
leave older token-bearing credentials behind even after a successful sign-out.
No load reads the orphans, and a delete of the same key removes only the
generation the meta entry names. Reclaiming them needs the earlier generations
retained plus a cleanup retry path, which the prototype defers; reclamation with
a retry path is a requirement before adoption (see
[Recommendation](#recommendation) and [Follow-up](#follow-up)). The maintainer
confirmed the deferral for the evaluation prototype on 2026-12-28
([Issue #493 comment](https://github.com/ProjectFlora/NativeOIDC/issues/493#issuecomment-8147982963));
the reclamation requirement is tracked in
[#501](https://github.com/ProjectFlora/NativeOIDC/issues/501). These are
recorded as the workaround's trade-offs.

### Workaround 2: DPAPI-protected file (`DpapiFileStore`)

`DpapiFileStore` (Windows only) encrypts each value with `CryptProtectData`
(per-user scope, `CRYPTPROTECT_UI_FORBIDDEN`) and writes one file per key under
`%LOCALAPPDATA%` (which does not roam). The file carries no Credential Manager
size limit, so a full state fits without splitting. A write replaces the file
atomically (temp file, then rename), so a failed save leaves the previous value
readable, and a temp file left by a failed write or rename is removed.

Protections and their limits: only the same user on the same machine can
unprotect the file; it does not sync or roam; anything running as the same user
can read it, exactly as with Credential Manager. The opaque key is hashed into
the file name with an unkeyed hash, so the file name leaks which keys an app uses
(the content stays protected). The store also assumes a single writer per
directory: the ordering lock is per instance and the temp file path is derived
from the key alone, so two instances over one directory share every temp path —
one save's rename or failure cleanup can consume or remove the other's
in-progress temp file. Writer coordination over the directory and per-write
unique temp paths are requirements before adoption.
`the_dpapi_file_store_stores_a_realistic_state_above_the_limit`
checks the round trip and that the file on disk does not contain the plaintext
(run 52520189283, head `9182db5`).

### Comparison

| | Chunking | DPAPI file |
| --- | --- | --- |
| Size limit | Works around it (chunks ≤ limit) | Not bound by it |
| Backend | The OS credential store | An app-data file, DPAPI-encrypted |
| Syncs across devices | Depends on credential-store and account configuration (Windows roaming unverified) | No |
| Atomicity of a whole value | Generation-tagged; orphans from failed saves and from successful replacements | Atomic file rename |
| Extra reads on load | One per chunk | One file read |
| Key exposure | Key in the credential target name | Key hashed into the file name (unkeyed) |
| Platform | Any (wraps any store) | Windows only |

The CI run records the measured limit (the size-limit test prints it, and the
step runs with `-- --nocapture` so the log carries it: 2560 bytes on run
52520189283) and whether both workarounds round-trip a realistic state; both
did on that run (head `9182db5`), and the recommendation weighs them with that
evidence.

## License, maintenance, MSRV, build time, binary size

- **License.** All four crates are MIT OR Apache-2.0, compatible with this
  project's Apache-2.0. A production adapter would need the usual license review
  (cargo-deny), which the prototype's standalone lockfile does not trigger.
- **Maintenance.** keyring-core 1.1.1 published 2026-12-25; the platform stores
  were published in 2026. Active.
- **MSRV.** The crates declare 1.85–1.88; this project's `rust-version` is
  1.99.1, so no MSRV conflict. The prototype builds at 1.99.1.
- **Build time.** The keyring stack adds 23 crates that are not already in
  `native-oidc`'s dependency tree. A from-scratch release build of the prototype
  tree took 13.63 s on the host above (`cargo clean && cargo build --release`);
  `native-oidc` alone took 10.72 s (`cargo build --release --lib`) on the same
  host, a difference of about 2.9 s for the keyring stack and the prototype
  crate. Both numbers include the full `native-oidc` tree, so this is a coarse
  single-host measurement, not an isolation of the keyring stack alone.
- **Binary size.** The prototype's own release rlib is 295 KiB. The keyring and
  core-foundation rlibs total about 5.3 MiB, but rlib size is dominated by
  metadata and FFI declarations, not linked code: the platform stores are thin
  bindings over system frameworks (Keychain, Credential Manager) that the binary
  already links or that the OS provides. Because the prototype is standalone, the
  binary-size impact on any published package today is **zero**. A production
  adapter's impact would be the linked code of those thin bindings, measured on a
  real target before adoption.

## Packaging evaluation

NativeOIDC is not published to crates.io ([#64](https://github.com/ProjectFlora/NativeOIDC/issues/64)),
so an official adapter could not be a plain `cargo add` dependency for host
applications. Packaging options, given that constraint:

- **Rust hosts:** a git dependency on the adapter crate, or a vendored path,
  until NativeOIDC and the adapter are on crates.io (#64 unblocks this).
- **Swift (iOS/macOS):** the adapter would ship inside the XCFramework or as a
  separate Swift package that bundles a prebuilt Rust static library, like the
  current NativeOIDC Apple package.
- **Kotlin (Android):** the adapter would ship inside the AAR or as a separate
  Maven artifact bundling the Rust `.so`, like the current Android package.
- **.NET (Windows):** the adapter would ship inside the NuGet package or as a
  separate one bundling the DLL, like the current Windows wrapper.

Each option means the adapter is distributed per platform through the existing
channels rather than as a portable crate, and each adds a packaging and release
surface. This is a real cost of an official adapter and is part of the follow-up
proposal below.

## Recommendation

**Adopt with workarounds**, conditional on the items under
[Unverified and uncertain](#unverified-and-uncertain).

Reasons:

- The ecosystem is healthy (active maintenance, compatible license, no MSRV
  conflict), so the approach is not a dead end.
- macOS passes the full conformance suite against the real store, which is the
  strongest single piece of evidence that the trait and the platform stores fit
  together.
- The Windows size limit is real for OIDC states with large tokens, but two
  viable workarounds exist (chunking, DPAPI file), both implemented and tested.
- The async bridge (blocking pool + owned-lock ordering) satisfies the contract,
  though a synchronous core is an integration consideration.

Reasons this is conditional, not a plain adopt:

- iOS and Android are not verified; an official default store must work on the
  platforms NativeOIDC targets.
- Packaging across four platform channels (#64) is non-trivial.
- A production adapter must reclaim the chunking orphans — including the ones a
  successful replacement leaves behind — with a retry path ([#501](https://github.com/ProjectFlora/NativeOIDC/issues/501)),
  preserve the host key's case on Windows (the Credential Manager compares target
  names case-insensitively), decide the per-key lock and cross-instance question,
  and complete a license/dependency review.

If the follow-up verification (below) confirms iOS and Android, "adopt with
workarounds" firms up into an implementation decision; the Windows CI results
already support it. If iOS or Android cannot be made to work acceptably, the
recommendation falls back to "use another approach" (hosts keep supplying their
own stores, which #489 already supports).

## Follow-up

Proposed follow-up issue (for the maintainer to open), titled approximately
"Implement an official keyring-based state store adapter":

- Finish verification on iOS (Protected Data) and Android (Keystore) with real
  device/emulator harnesses, and record the results.
- Reclaim the chunking orphans — failed, abandoned, and left by successful
  replacements — with a retry path (tracked in
  [#501](https://github.com/ProjectFlora/NativeOIDC/issues/501)), and decide
  the per-key locking and cross-instance design for production.
- Preserve the host key's case on Windows: a case-preserving key encoding and a
  two-key independence test are requirements before adoption, because the
  Credential Manager compares target names case-insensitively and the prototype
  maps the key straight to the entry's `user`.
- Decide the Windows large-value strategy (chunking vs DPAPI file) from the CI
  evidence.
- Design the async story (the core is synchronous) for a production adapter.
- Package the adapter for Swift, Kotlin, and .NET given #64, and run the license
  and dependency review.
- Keep the store optional: no dependency in the published packages unless the
  maintainer decides otherwise.

## Unverified and uncertain

- **iOS**: not verified (no Rust iOS harness in CI).
- **Android**: not verified (needs an emulator and an app context).
- **Windows measured limit**: recorded. The `measure_limit` test measured the
  largest accepted secret at 2560 bytes (run 52520189283, head `9182db5`; the
  log line is cited in [Windows](#windows--verified-in-ci)). This equals the
  enforced `CRED_MAX_CREDENTIAL_BLOB_SIZE` — the adapter's own size check
  bounds the measurement — and the test requires the measured limit to be
  bounded and to reject one byte more. The conformance, size-limit, and
  workaround results are verified on the same run.
- **Windows key case-insensitivity**: the target-name aliasing of keys that
  differ only in case is documented from the platform docs (see
  [Windows](#windows--verified-in-ci)) and affects the prototype's direct
  key-to-user mapping, but no test exercised it on the real Credential Manager.
- **Build time and binary size**: coarse single-host measurements; the rlib sizes
  are not linked-binary sizes.
- **Packaging**: an evaluation of options, not an implementation.

## Out of scope

- Publishing an adapter or adding any dependency to `native-oidc`
- iOS device/simulator and Android emulator test harnesses
- Linux (development and CI host only, #252)
- Changes to the store contract or the session logic