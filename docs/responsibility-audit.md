# Duplication and Script Responsibility Audit

This audit looks for duplicated code that costs maintenance, and checks the
responsibilities of the development, distribution, and verification scripts
([#275](https://github.com/ProjectFlora/NativeOIDC/issues/275)). The goal is
not fewer Python or shell files or fewer lines: each candidate is judged by
the behavior differences it hides, how often it changes, what could go wrong,
and what sharing would add in dependencies and complexity.

- **Baseline:** `main` at `dd66ea3236221948cdf08292d46d78cca13b14e4`
  (2026-12-09). Every `path:line` and change count below refers to that
  commit. A change count is the number of commits that touched the file
- **Not covered:** names of workflows, jobs, steps, and scripts
  ([#253](https://github.com/ProjectFlora/NativeOIDC/issues/253)), and names
  of the implementation and public API
  ([#254](https://github.com/ProjectFlora/NativeOIDC/issues/254)). The
  callback and cancel contracts from
  [#246](https://github.com/ProjectFlora/NativeOIDC/issues/246) and the IPv6
  loopback work in
  [#270](https://github.com/ProjectFlora/NativeOIDC/issues/270) are taken as
  given; no candidate below changes them

## Decisions

| Decision | Meaning |
| --- | --- |
| Split | Worth doing; it has its own issue, reviewable on its own |
| Keep | The duplication or the split of responsibilities is intended, or sharing would cost more than it saves |
| Defer | Worth doing only when a stated condition holds, such as the next logic change to that file |

None of the split issues blocks a release, and finishing this audit does not
mean they are done.

## Classification of the tracked files

Generated code and independent consumers are not counted as duplication:
they are separate on purpose.

| Class | Location | Notes |
| --- | --- | --- |
| Product runtime (Rust core) | `src/` except `src/windows/`, `src/ffi.rs` | Protocol, validation, state, PKCE, transport abstraction |
| FFI surface | `src/ffi.rs`, `uniffi-bindgen.rs` | UniFFI definitions and the binding generator entry point |
| Generated bindings | `Sources/NativeOIDC/native_oidc.swift`; the Kotlin bindings, generated at build time by `scripts/generate-bindings.sh` and not tracked | Not edited by hand |
| OS adapters | `src/windows/` and `native/windows/` (Windows C ABI, header, .NET wrapper); `Sources/NativeOIDC/*Adapter.swift`, `URLSessionNativeHttpTransport.swift` (Apple); `native/android/src/main/` (Android) | Each follows its OS's execution model |
| Build, distribution, CI | `.github/`, `build.rs`, `build_support/`, `Package.swift`, `scripts/` (packaging, release, CI selection, signature and publication checks) | Run by workflows or by maintainers |
| Mock providers | `scripts/ios-mock-oauth-provider.py`, `scripts/real_browser_mock_provider.py`, `SwiftTests/NativeOIDCTests/MacOSMockOAuthProvider.swift`, `native/consumer-smoke/windows/mock-provider/`, `samples/android/.../MockOidcProvider.kt` | Stand in for an authorization server |
| Consumer fixtures | `native/consumer-smoke/`, `native/apple/*Smoke.swift`, `native/apple/MacOSRealBrowserCheck.swift`, `samples/` | Build against the published packages, the way an application would |
| Tests | `tests/`, `SwiftTests/`, `native/android/src/test/`, `native/android/src/androidTest/`, `scripts/test_*.py`, unit tests inside `src/` | |

## Candidate 1: mock OAuth providers

### Sources

| Provider | Callback | Lifecycle and result | Used by | Tests | Changes |
| --- | --- | --- | --- | --- | --- |
| `scripts/ios-mock-oauth-provider.py` (144 lines) | Custom scheme `nativeoidc-smoke://oauth/callback` (`:33-43`) | Writes its port to `--port-file`, then `serve_forever()` (`:130-140`); stopped by `kill` from `scripts/check-ios-authorization-flow.sh:33-35`. No result record | `check-ios-authorization-flow.sh:210`; the iOS sample's mock mode (`samples/ios/README.md:125`) | `scripts/test_ios_mock_oauth_provider.py` | 2 |
| `scripts/real_browser_mock_provider.py` (261 lines) | Loopback `http://127.0.0.1:<port>/oauth/callback` (`is_loopback_callback`, `:96`) | Prints its base URL, keeps a JSON result in `--result-file`, exits when the token request is answered or after `--timeout`, with exit status 0 only on success | `check-macos-real-browser.sh:61`, `check-windows-real-browser.ps1:93`; the macOS and Windows samples' mock mode (`samples/macos/README.md:109`, `samples/windows/README.md:137`) | `scripts/test_real_browser_mock_provider.py` (277 lines) | 2 |
| `scripts/mock_oauth_provider_common.py` | Shared request validation | Imported by both providers | Both providers | `scripts/test_ios_mock_oauth_provider.py` | — |
| `SwiftTests/NativeOIDCTests/MacOSMockOAuthProvider.swift` (311 lines) | Loopback | In process, inside XCTest, on Network.framework | `MacOSAuthorizationAdapterTests.swift` | Is test code | 1 |
| `native/consumer-smoke/windows/mock-provider/Program.cs` (392 lines) | None: serves refresh (`/token`) and revocation (`/revoke`) only | Exits when both requests arrived or on timeout | `scripts/check-windows-release-consumer.ps1:90-96` | Is test code | — |
| `samples/android/.../MockOidcProvider.kt` (298 lines) | App Link or custom scheme | In the sample app | The Android sample | — | — |

### Duplication and differences

The two Python providers previously shared, nearly line for line: the `GET /authorize`
parameter checks (`client_id`, `response_type`, `scope`,
`code_challenge_method=S256`, `state`, `code_challenge`), the 302 redirect
to the callback with `code` and `state`, the `POST /token` body reading
(16 KiB limit, ASCII, `parse_qs(strict_parsing=True)`), the PKCE S256
computation, `single()`, and `respond()`. Compare
`ios-mock-oauth-provider.py:21-128` with `real_browser_mock_provider.py:118-234`.

They differed where the duplicated part runs:

| Behavior | iOS provider | Real-browser provider |
| --- | --- | --- |
| Second authorization request | Replaces the stored one | Rejected (`duplicate authorization request`) |
| Second token request | Served again | Rejected after the first success |
| Empty `code_verifier` | Compared as `None` with the stored challenge (fails) | Rejected explicitly |
| `Cache-Control: no-store` on the token response | Missing | Sent |
| `refresh_token` in the token response | Sent | Not sent |
| Errors | Logged to stdout only | Recorded in the result file |

Some of these were intentional: the iOS sample runs this provider for several
sign-ins in a row, so the iOS provider must keep accepting new authorization
requests. Others were drift: the missing `Cache-Control` and the lack of any
test. A fix to the shared checks today must be made twice, and nothing
catches a mistake in the iOS copy.

### Options

| Option | Effect | Cost |
| --- | --- | --- |
| Share the request validation in a module next to the scripts (`scripts/mock_oauth_provider_common.py`), keep each provider's callback check, lifecycle, and result recording | One copy of the protocol checks, tested once; the iOS provider gains tests | A sibling import: both scripts must keep working when run directly as `python3 scripts/<name>.py`, which puts `scripts/` first on `sys.path`, on macOS, Windows, and Linux |
| Merge both into one program with modes | One file | Mixes two callback models and two lifecycles that the samples document separately; a larger CLI |
| Keep | No work | The drift above continues |

The Swift, C#, and Kotlin providers are kept: they run in their own runtimes
(XCTest, a .NET consumer fixture, an Android app), serve different endpoints,
and sharing with Python would add a Python dependency to those builds.

**Independence:** the providers emulate the authorization server; none
shares code with the SDK under test, so sharing between the two Python
providers does not let an SDK mistake pass. The shared module must still be
tested on its own, since both checks would rely on it.

**Impact:** no API, ABI, stored JSON, or release ZIP change. The samples'
README commands and each provider's CLI and output must stay the same.

**Decision: Split** —
[#363](https://github.com/ProjectFlora/NativeOIDC/issues/363).

## Candidate 2: JSON and state logic inside shell scripts

| Script | Embedded Python | Purpose | Tests | Changes | Decision |
| --- | --- | --- | --- | --- | --- |
| `scripts/check-gpg-keyserver.sh` (193 lines) | None; the 470-line parser moved to `scripts/openpgp_key.py` and is called from the script (`:94`, `:118`) | OpenPGP packet parsing: fingerprints (RFC 9580) and self-signature checks | `scripts/test_check_gpg_keyserver.py` (583 lines) drives the shell script end to end; `scripts/test_openpgp_key.py` (141 lines) drives the parser directly | 6 | Split |
| `scripts/check-android-maven-publication-status.sh` (464 lines) | Seven `python3 -c` or `python3 -` snippets (`:175`, `:198`, `:255`, `:272`, `:287`, `:308`, `:349`) | Reading GitHub API JSON: tag, workflow run, job states | `scripts/test_check_android_maven_publication_status.py` (553 lines) | 7 | Defer |
| `scripts/check-android-maven-bundle.sh` | Two (`:88`, `:169`) | Gradle module metadata | — | 1 | Keep |
| `scripts/check-spm-manifest.sh` | One (`:67`) | Package manifest check | — | 9 | Keep |
| `scripts/install-ios-simulator-runtime.sh` | One (`:24`) | `simctl` JSON | — | 1 | Keep |
| `scripts/check-ios-authorization-flow.sh` | One (`:183`) | Simulator state | — | 19 | Keep |

**`check-gpg-keyserver.sh`:** the OpenPGP parser is the largest Python
program in the repository that is not a file of its own. Because it only
exists while the script runs, no linter or editor sees it, and its tests can
only reach it through keyserver round trips in the shell script. Moving it to
`scripts/openpgp_key.py` and calling that file from the script keeps the
shell responsible for what it does well (fetching from keyservers, retries,
temporary files, cleanup, reporting) and lets the parser be tested directly.
The script is run from a checkout (`release.yml:145`), so a sibling file is
always present. **Split** —
[#364](https://github.com/ProjectFlora/NativeOIDC/issues/364).

**`check-android-maven-publication-status.sh`:** each snippet is short, and
the existing test covers the script's decisions. Moving the JSON handling
into a module is worth it only together with a change to that logic; doing it
alone would rewrite a tested script without changing what it decides.
**Defer** until the next change to how the script reads the GitHub API.

**The rest:** one or two short snippets each, next to the command whose
output they read. Moving them out would add files without removing any
logic. **Keep**.

Shell keeps the starting of external commands, environment setup, and
cleanup in every case above.

**Impact:** CI and release tooling only. `scripts/select_ci_jobs.py` maps
scripts to CI jobs, so a new file must be added to its mapping.

## Candidate 3: Windows (Rust) and macOS (Swift) loopback listeners

### Sources

- Windows: `src/windows/loopback.rs` (487 lines, tokio; limits at `:12-14`:
  16 KiB read threshold, 32 connections, 5-second header timeout), driven by
  `src/windows/ops.rs`. 4 changes
- macOS: `LoopbackHTTPListener` in
  `Sources/NativeOIDC/MacOSAuthorizationAdapter.swift:163` (a Swift actor on
  `NWListener`). 4 changes
- Shared specification: [loopback-callback.md](loopback-callback.md), 12
  changes. It already lists where the two disagree (D1–D12) and where tests
  were missing

### Options

| Option | Effect | Cost |
| --- | --- | --- |
| Shared implementation: run the Rust listener on macOS through UniFFI | One listener | Replaces the Swift actor's cancellation and readiness with a Rust task bridged through FFI, which is the contract [#246](https://github.com/ProjectFlora/NativeOIDC/issues/246) documented; adds a Rust networking path to the Apple build |
| Shared test specification: one list of request cases from the specification, run against both listeners | Catches drift without sharing code | Each OS needs its own test harness; the case list must be kept in the specification |
| Keep | No work | D1 and D2 stay open; the coverage gaps stay open |

The shared implementation is rejected: the cost is in the contract, not in
the code. Two listeners that are checked against one specification is the
model `loopback-callback.md` already uses.

Two parts are worth doing now:

- **Tests from the specification.** The specification says the Swift tests
  do not cover redirect template validation or the 16 KiB read threshold,
  and neither OS has a test for the threshold. Adding them changes no
  behavior. **Split** —
  [#365](https://github.com/ProjectFlora/NativeOIDC/issues/365).
  **Done:** both OSes now test the template cases and the read threshold
  from the specification, asserting each OS's side of D11 and D12, and
  [loopback-callback.md](loopback-callback.md) maps each case to its test.
- **D1 and D2 on macOS.** The macOS listener has no header timeout and no
  connection limit, so a local process can hold any number of connections
  open for the whole operation. Windows bounds both. The callback still
  arrives (`MacOSAuthorizationAdapterTests.swift:29`), so this is a resource
  bound, not a broken flow. **Split** —
  [#366](https://github.com/ProjectFlora/NativeOIDC/issues/366).
  **Done:** the macOS listener now closes a connection without complete
  headers after 5 seconds and handles at most 32 connections at a time,
  with further connections waiting, as on Windows;
  [loopback-callback.md](loopback-callback.md) states both as shared
  behavior and no longer lists D1 and D2.

**Keep** D3–D8 and D10 as documented. D9, D11, and D12 change which redirect
URIs are accepted and need a compatibility decision first; IPv6 stays with
[#270](https://github.com/ProjectFlora/NativeOIDC/issues/270).

**Independence:** shared test cases are taken from the specification, not
from either implementation, so a mistake in one listener is not copied into
the other's tests.

**Impact:** no API, ABI, or stored JSON change. [#366](https://github.com/ProjectFlora/NativeOIDC/issues/366) changes how the macOS
listener treats stalled or excess connections, which a normal browser
callback never hits.

## Candidate 4: build, distribution, and consumer verification

### Release asset checksums

Downloading a release asset and checking it against the release's
`SHA256SUMS` is written five times:

| Location | Matching the `SHA256SUMS` line | Line count check | Check |
| --- | --- | --- | --- |
| `scripts/download-release-aar.sh:24-33` (used by `release.yml:522`, `:592`) | `awk '$2 == file'`: exact file name | Exactly one | `sha256sum --check --strict` |
| `release-consumer.yml:30-41` (Apple) | `grep -F "  <name>"`: substring | None | `shasum -a 256 -c -` |
| `release-consumer.yml:325-336` (Android) | Substring | None | `shasum -a 256 -c -` |
| `release-consumer.yml:458-470` (Docs) | Substring | None | `shasum -a 256 -c -` |
| `release-consumer.yml:401-418` (Windows, PowerShell) | Regex anchored at the end of the line | None | `Get-FileHash`, compared as text |

The substring match also selects any asset whose name starts with the
expected name (for example `<name>.sig`), and `shasum -c` then checks that
file as well, which fails when it was not downloaded. No such asset exists
today, and no lines at all already fail (`shasum` exits 1 on empty input),
so this is a latent false failure, not a missed check. But the rule differs
per job, and `release-consumer.yml` changed 32 times.

| Option | Effect | Cost |
| --- | --- | --- |
| Generalize `download-release-aar.sh` into a script for any asset, used by the bash jobs; give the Windows step the same exactly-once rule | One rule for which line is checked | One more script reference per job; `select_ci_jobs.py` mapping |
| Keep | No work | Five rules for one check |

**Historical checkout constraint:** The Docs consumer job checks out the
selected release tag, detaches at the commit the release was built from, and
then downloads and verifies the archive. If #367 replaces that inline step with
a call to a new script in the working tree, any applicable release built before
that script was added will fail before its checksum is checked. #367 must keep
the shared checksum helper available from the workflow revision (for example via
a separate checkout) while running the documentation checker against the release
build commit, and must include a dispatch against a release that predates the
helper in its verification steps.

**Independence:** `SHA256SUMS` is written by `release.yml:476-481` with
`shasum`. The checker shared among consumer jobs is not shared with the
generator, so a generator mistake is still caught.

**Decision: Split** —
[#367](https://github.com/ProjectFlora/NativeOIDC/issues/367).
**Done:** `scripts/download-release-asset.sh` replaces
`download-release-aar.sh` and checks any asset against exactly one
`SHA256SUMS` line whose file name equals the asset name. `release.yml` and
the Apple, Android, and Docs consumer jobs call it; the Docs job runs it from
a sparse checkout of the workflow revision. The Windows job, which checks
out the release tag, applies the same rule in PowerShell.

### Per-platform consumer checks

`check-apple-release-consumer.sh`, `check-android-release-consumer.sh`,
`verify-android-maven-consumer.sh` (with `check-android-maven-consumer.sh`),
and `check-windows-release-consumer.ps1` each build a different package with
a different toolchain against the published artifacts. Their preparation
steps (making a work directory, downloading) are a few lines each and are
tied to each toolchain. They are independent checks by design. **Keep**.

## Summary

| # | Candidate | Decision | Issue |
| --- | --- | --- | --- |
| 1 | Python mock providers' request validation | Split | [#363](https://github.com/ProjectFlora/NativeOIDC/issues/363) |
| 1 | Swift, C#, and Kotlin mock providers | Keep | — |
| 2 | OpenPGP parser in `check-gpg-keyserver.sh` | Split | [#364](https://github.com/ProjectFlora/NativeOIDC/issues/364) |
| 2 | JSON snippets in `check-android-maven-publication-status.sh` | Defer: next change to its GitHub API handling | — |
| 2 | Other short inline snippets | Keep | — |
| 3 | Shared loopback implementation | Keep (rejected) | — |
| 3 | Loopback tests from the specification | Split | [#365](https://github.com/ProjectFlora/NativeOIDC/issues/365) |
| 3 | macOS header timeout and connection limit (D1, D2) | Split | [#366](https://github.com/ProjectFlora/NativeOIDC/issues/366) |
| 3 | D3–D12 | Keep; D9, D11, D12 wait for a compatibility decision; IPv6 in #270 | — |
| 4 | Release asset checksum checks | Split | [#367](https://github.com/ProjectFlora/NativeOIDC/issues/367) |
| 4 | Per-platform consumer checks | Keep | — |
