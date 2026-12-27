# AGENTS.md

Instructions for coding agents working in this repository. Keep this file short: it is loaded into every session.

## Project

NativeOIDC is a Rust client library for OAuth 2.0 / OpenID Connect in native apps, with thin platform adapters:

- Shared Rust core (`src/`): all OAuth/OIDC protocol handling lives here
- Swift adapters for iOS/iPadOS and macOS (`Sources/NativeOIDC/`), Kotlin adapter for Android (`native/android/`), both via UniFFI
- Windows C ABI and .NET wrapper (`native/windows/`)

Design rules that are easy to break:

- Keep protocol logic in the Rust core. Adapters only launch the browser and handle the redirect lifecycle
- Authorization always uses the external browser. Never embed the flow in a WebView
- `Sources/NativeOIDC/native_oidc.swift` is generated. Change the Rust side, run `scripts/generate-bindings.sh`, then run `cp target/uniffi/swift/native_oidc.swift Sources/NativeOIDC/native_oidc.swift`. Never edit the generated file by hand
- Host apps own persistence and encryption of the auth state. The core may define the store contract (`src/store/`) and call a store that the host supplies. Do not add persistent storage to the library
- Platform minimums (iOS/iPadOS 18, macOS 15, Android API 28) are decided. Do not change them without an issue

Docs: [docs/README.md](docs/README.md) (index), [ROADMAP.md](ROADMAP.md), [FEATURE_MATRIX.md](FEATURE_MATRIX.md), [CONTRIBUTING.md](CONTRIBUTING.md) (branch and release policy).

## Checks

Run what matches the files you changed. CI runs the full set; [docs/ci-job-selection.md](docs/ci-job-selection.md) explains which jobs run for which paths.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-targets --all-features
cargo doc --locked --no-deps
python3 -m unittest discover -s scripts -p 'test_*.py'   # scripts/ changes
scripts/check-spm-bindings.sh                              # FFI changes
./native/android/gradlew -p native/android testDebugUnitTest   # Android changes
```

If a check cannot run in your environment (no Xcode, no Android SDK, no Windows), say so in your report. Never write that it passed.

## Working on issues

For issue/PR work, follow [docs/agent-workflows/issue-to-pr.md](docs/agent-workflows/issue-to-pr.md), and read [common-rules.md](docs/agent-workflows/common-rules.md) first.

- The maintainer does the final merge. Bring the PR to a mergeable state and report
- Everything posted to GitHub (comments, PRs, commits, branch names) is in English
- Talk to the person running you in their language

## When you get stuck

- In the issue workflow, the "Repetition Limit" in [common-rules.md](docs/agent-workflows/common-rules.md) decides when to stop, when to take a documented default, and when to continue with a different approach. Follow it instead of the threshold below
- Outside the issue workflow: if you repeat the same command, edit, or reasoning without new information (3 times for reasoning, 5 for actions), stop. Do not try a variation of the same thing
- A truncated tool result or file read is not a reason to stop: read it again in smaller chunks first
- If your output was cut off, or the user tells you that you were looping, do not resume the previous line of thought
- When you stop:
  - In a scheduled run of the issue workflow, when its rules say to pause, follow "Pausing for input" in [issue-to-pr.md](docs/agent-workflows/issue-to-pr.md), so that the pause is recorded on GitHub and the issue is not picked up again without a decision. Put the summary below in the pause comment
  - In any other session, output only the summary below and wait for the user's decision. Do not start new work in the same message
- Summary (keep it short):
  1. **Current state**: what you tried, in order, and the result of each
  2. **Problem**: why you cannot proceed, with the evidence (logs, errors) and any hypothesis about the cause
  3. **Options**: possible next steps, with the risk or cost of each, and which one you recommend
