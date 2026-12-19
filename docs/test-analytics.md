# Test analytics

CI test results reach [Codecov Test Analytics](https://docs.codecov.com/docs/test-analytics)
as JUnit XML reports: per-test outcomes, durations, and failure and flakiness
history per branch and pull request. This page records which suites are
uploaded, how the upload is configured, where to inspect the results, and how
the other suites stand as follow-ups. The code-coverage side (LCOV, HTML
report) is a separate integration described in [coverage reports](coverage-report.md).

## What runs and what it produces

| Suite | Job | Report source | Flag |
| --- | --- | --- | --- |
| Android unit tests | `Android package and adapters validation` (`android_adapters` in `ci.yml`) | The JUnit XML of `./native/android/gradlew -p native/android testDebugUnitTest`, written by Gradle to `native/android/build/test-results/testDebugUnitTest/` | `android-unit` |

The upload step in that job:

- reuses the SHA-pinned `codecov/codecov-action@v7.1.1` of the coverage trial (#416),
- uploads exactly the unit-test JUnit XML (`disable_search: true`, an explicit
  file glob), so no other file in the job directory is picked up,
- submits the XML as test results, not coverage (`report_type: test_results`,
  the action's default otherwise),
- passes the repository `CODECOV_TOKEN` secret: the org's Codecov policy
  requires a token for uploads it treats as protected-branch commits (#414),
- never changes the job result (`continue-on-error: true` and
  `fail_ci_if_error: false`), and
- runs even when the tests failed (`if: !cancelled()`), so a failed run still
  reports its results while the Actions job stays failed.

The step runs on every CI trigger of the job (pull requests and pushes to
`main`), so Test Analytics accumulates history on `main`, where the duration
and flakiness signals are most useful.

## Where to inspect results

- **Per run**: the `Upload Android unit-test results to Codecov` step of the
  `android_adapters` job logs the upload result; on a pull request, Codecov
  also posts its own status and comment.
- **History**: the repository's page on codecov.io, Test Analytics tab:
  per-test outcomes, durations, and flaky-test signals per branch, with the
  `android-unit` flag identifying this suite.

## Credentials and fork pull requests

Same-repository pull requests and pushes to `main` have the `CODECOV_TOKEN`
repository secret, so the upload is authorized. A fork pull request has no
secret: the action attempts a tokenless upload, which the org policy may
reject. Either way the upload cannot fail the job (`continue-on-error: true`
and `fail_ci_if_error: false`), and the test result itself is unchanged: a
failing test fails the job exactly as before.

## Other suites

Assessed for follow-up; none is uploaded today.

| Suite | Report format today | What it would take |
| --- | --- | --- |
| Android instrumented tests (`connectedDebugAndroidTest`) | Gradle also writes JUnit XML (under `build/outputs/androidTest-results/`) | A second upload with its own flag: the suite runs twice per job (API 28 and 35 emulator lanes), and the emulator runs are slower and less frequent |
| Rust (`cargo test`) | None: `cargo test` writes no JUnit XML | A converter step (for example `cargo2junit`) parsing the libtest output, a new tool dependency in the `test` job |
| Swift (`swift test` / XCTest) | None natively in this repo's flows | An XCTest-to-JUnit-XML conversion in the Apple jobs, or an Xcode result-bundle parser |
| .NET wrapper tests | None | A TRX-to-JUnit-XML conversion in the Windows jobs |

## Follow-ups

- Record which follow-up suites are worth adding once the Android data is in
  use (#426).
- Native-adapter code coverage is tracked separately in #417.