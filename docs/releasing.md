# Releasing

This is the maintainer procedure for publishing a version of NativeOIDC.
Every release is produced by the [Release workflow](../.github/workflows/release.yml),
which is dispatched manually. Do not push version tags by hand: the workflow
creates the tag itself (see [Why CI creates the tag](#why-ci-creates-the-tag)).

## Overview

| Step | Where | Result |
| --- | --- | --- |
| 1. Prepare | Pull request to `main` | Version, changelog, and docs updated |
| 2. Candidate run | Release workflow, `publish: false` | All packages built and consumer-validated; nothing published |
| 3. Publish run | Release workflow from `main`, `publish: true` | Release commit, `vX.Y.Z` tag, GitHub Release with assets and `SHA256SUMS`, the Android library on Maven Central, and the .NET wrapper on NuGet (see [Publishing to NuGet](#publishing-to-nuget)) |
| 4. Verify | Published release consumer validation workflow; real system-browser verification on a Mac and a Windows machine; sample app update | Published assets and the Swift package resolve and build; the published documentation set matches its commit; the real-browser result is recorded; a pull request updates the sample apps |

Every release run — a candidate or a publish — starts with a key server
check: it derives the fingerprint of every primary key in the
`GPG_PRIVATE_KEY` secret and requires each to resolve at `keys.openpgp.org`,
retrying briefly to absorb key-server propagation lag. Maven Central's sync
validation fetches the signing key's public key from the key server, so a
key that is not there yet fails the run before any package is built rather
than after a full build ([Repository settings](#repository-settings)). The
check is fail-safe: it also fails when the secret holds only public key
material (nothing to sign with) or a key it cannot fingerprint (an
unsupported version, or a truncated or malformed packet), so those break the
run early instead of at the Maven signing step.

### Verification levels

Three different verifications apply to release work; keep them apart:

| Level | What runs | When |
| --- | --- | --- |
| Routine CI | The jobs a change can affect ([ci-job-selection.md](ci-job-selection.md)) | Every pull request and every merge to `main` |
| Candidate validation | The Release workflow with `publish: false` (step 2) | Before publication, and for any change to the release pipeline |
| Formal publication | The Release workflow with `publish: true` (step 3), dispatched explicitly by a maintainer | Once per release |

A merged pull request that passed routine CI is not a candidate
validation, and a successful candidate run is not a publication: only the
step 3 dispatch publishes, and it rebuilds and revalidates everything from
the commit it dispatches from.

## 1. Prepare the release

In a pull request to `main`:

- Set `version` in `Cargo.toml` to the release version and update
  `Cargo.lock` (`cargo update -p native-oidc`). Set the same version in the
  `native-oidc` entry of `prototypes/keyring-state-store/Cargo.lock`, which
  CI also builds with `--locked`. The workflow rejects any version that does
  not match the crate version.
- Move the `CHANGELOG.md` `[Unreleased]` entries under the new version.
- Update README's download section, the SPM installation version (the
  `from:` version and Xcode dependency rule), the Maven Central
  dependency version, and any version-specific notes.
- If dependencies changed, check that `THIRD_PARTY_LICENSES.txt` still
  reads correctly (CI uploads it as the `third-party-licenses` artifact;
  see [License notices](#license-notices)).
- Recheck Windows client support as required by the
  [support matrix](support-matrix.md). For 1.0.0, complete the
  [final verification record](support-matrix.md#final-100-verification).

Do not edit the `NativeOIDCBinary` URL or checksum in `Package.swift`; the
release workflow writes them into the release commit at the version tag.
`main`'s copy is not updated by a release (see
[Why CI creates the tag](#why-ci-creates-the-tag)).

To keep `main` closer to released versions, maintainers may optionally update
the binary target in a release preparation PR to point at the previous
published release. This is not required: the workflow will rewrite it at the
tag anyway, and `scripts/check-spm-manifest.sh` allows the manifest to lag
the Cargo version (see [Why CI creates the tag](#why-ci-creates-the-tag)).

Merge the pull request once CI passes.

## 2. Run a release candidate

A candidate run builds and validates every package without publishing
anything. It can be dispatched from any branch, which is how release
pipeline changes get checked before they merge — but only from `main` or
a fully trusted branch: the key server check holds the signing key
(`GPG_PRIVATE_KEY`) in its environment and runs the dispatched branch's
copy of the check script, so a branch that is not trusted with the private
signing key must not be dispatched. (Publish runs are already restricted
to `main` by the version check, so this concerns candidates only.)

The first job is the key server check (the signing key's public part must
resolve at `keys.openpgp.org`). If the key is not published, the run fails
there and the build jobs are skipped, so a missing key costs one job, not a
full build.

```sh
gh workflow run release.yml --ref main -f version=X.Y.Z -f publish=false
```

`gh workflow run` returns the created run's URL when it is available; keep
it, because it binds everything below to this dispatch. If no URL is
printed, find the run under **Actions > Release** (or with
`gh run list --workflow release.yml --limit 5 --json databaseId,status,headSha,createdAt`)
and identify it by the dispatch actor and time window, then verify its
inputs (`version`, `publish: false`) and its source commit. Stop and
investigate if the evidence does not single out one run: two dispatches of
the same inputs on the same commit are indistinguishable by inputs alone,
and watching the wrong one records a run that passed while the intended
candidate is queued or failed. Then watch the identified run:

```sh
gh run watch {run-id}
```

Or, in GitHub: **Actions > Release > Run workflow**, choose the branch, enter
the version, and leave **publish** unchecked, then open the run it starts.

Confirm that every job succeeds, including **Prepare and validate release
Package.swift** (`spm_manifest`). That job's log shows the rewritten
`Package.swift` diff: the URL must be
`https://github.com/ProjectFlora/NativeOIDC/releases/download/vX.Y.Z/NativeOIDC-Apple-X.Y.Z.zip`.
The **Validate release version** step summary names the release the
generated notes will start from and links the comparison; it must be the
previous release (see [Release notes range](#release-notes-range)).

The Apple jobs build and validate with the Xcode the `setup-xcode`
composite action selects (a stable Xcode 27.x on the `xcode-27` image; App
Store Connect requires Xcode 26 or later), the same version in `release.yml`
and `release-consumer.yml`. In the **Build Apple release package and run its
tests** job, the **Record toolchain versions** step summary records the
Rust and Xcode versions, and the `scripts/package-apple-xcframework.sh`
step summary records the iOS simulator runtime the iOS flow ran on (the
newest iOS 27.x on the image).

The iOS 18 deployment minimum is validated by **Validate Apple release
package on the iOS 18 minimum** (`apple_minimum_ios`), because the
`xcode-27` image cannot install an iOS 18 runtime headlessly. It runs on
`macos-26` with Xcode 26.6, installs the iOS 18.6 runtime, and runs the
iOS authorization flow and the Apple consumer check against the archive
the Apple build job uploaded, so the candidate is also checked with an
Xcode 26 consumer toolchain. Its step summary records the Xcode and the
iOS runtime. `publish` needs this job, so a candidate whose minimum was not
validated cannot be published.

The native ARM64 package (Issue #434) is validated by the Windows ARM64
jobs on `windows-11-arm` runners. **Build Windows ARM64 release package and
run its tests** records the host OS/image, the toolchain versions, and the
MSVC ARM64 toolset check in its **Add the ARM64 target and record host and
toolchain** step summary, and the packaged DLL's PE machine (0xAA64) with
the DLL's and the ZIP's SHA-256 in its **Verify the packaged DLL is ARM64
and record its hashes** step. **Validate Windows ARM64 release consumers**
builds and runs the C++ and .NET consumers natively against the package and
records every built consumer executable's PE machine (all must be 0xAA64).
Together these step summaries are the release record's copy of the trial
lane's evidence ([docs/windows-arm64-trial.md](windows-arm64-trial.md)).
The x64 package keeps its own jobs and asset name unchanged.

The NuGet package (Issue #469) is validated by **Build the NuGet package and
validate its x64 consumer** (`nuget_package`): it builds `NativeOIDC.X.Y.Z.nupkg`
from the run's two Windows ZIP assets with `scripts/package-nuget.ps1`, which
checks both DLLs' PE machines and version resources against the release
version, requires the ZIPs to carry the same notice and wrapper-source bytes,
verifies the packed entries and bytes and the nuspec identity, and runs the
x64 consumer against the package. **Validate the NuGet package ARM64
consumer** (`nuget_arm64_consumer`) runs the same consumer natively on
`windows-11-arm` against the `win-arm64` native asset. A candidate run is
the package's validation gate before publication (see
[Publishing to NuGet](#publishing-to-nuget)).

To change the release Xcode, update the runner label and the action's
`version` input together, after checking the
[runner-images README](https://github.com/actions/runner-images/tree/main/images/macos)
for the image's installed Xcode versions and simulator runtimes.
[docs/ci-toolchains.md](ci-toolchains.md) records where the pin lives
and how to bump it.

In the **Build and validate the release documentation set** job, the
**Build and validate the documentation set** step summary gives the
documentation set's file count, the SHA-256 of the archive (the set is
assembled twice and both assemblies must be identical), and which language
guides still being written are present; an absent guide names its tracking
issue. Download the `release-docs` artifact, open
`NativeOIDC-Docs-X.Y.Z/README.md`, and check that it names the version and
the dispatched commit, and that a few of its guide links open.

When a change touches the Maven Central publication, add
`-f dry_run_maven=true` to the candidate run. The `dry_run_maven` job runs the
`publish_maven` steps against the real Maven Central and Central Portal, but
read-only. It adopts the AAR of the GitHub Release `vX.Y.Z` if one exists,
and otherwise the candidate AAR from the `android` job. It classifies the
version (`decide --read-only`, see [the Maven Central state](#the-maven-central-state)),
checks that the Portal accepts the token with a status query for a
deployment ID that does not exist, and builds and checks the signed bundle.
It never uploads, publishes, drops, or writes the deployment record. Its
step summary lists the decision, its evidence, and the bundle's files. Like
the key server check, it holds the signing key and the Portal token, so
dispatch it only from `main` or a fully trusted branch.

Record the candidate: note the dispatched source commit SHA and the run URL
in the release tracking issue, so the publication can be traced back to the
commit the candidate validated. Record it only after verifying, on the run
itself, that its inputs and source SHA match the dispatch and that its
conclusion is successful — another run can share the source SHA, and
recording it would satisfy the step 3 check even when the intended candidate
failed.

If `main` advances after a successful candidate run, dispatch a new candidate
at the new head before publishing. The workflow does not publish an artifact
validated at a different commit — the publish run rebuilds and revalidates
everything from the commit it dispatches from — so the new head must pass its
own candidate run first (see step 3).

## 3. Publish

Before dispatching, confirm the signing key's public part is resolvable at
the key server. The run re-checks this with a short retry, but a freshly
published key can take minutes to hours to propagate through the pool:

```sh
curl -s -o /dev/null -w '%{http_code}\n' \
    "https://keys.openpgp.org/vks/v1/by-fingerprint/<fingerprint>"
```

The fingerprint is the one `gpg --list-keys --fingerprint` shows for the
key in the `GPG_PRIVATE_KEY` secret. Expect `200`.

If `main` has advanced since the last successful candidate run, run a new
candidate at the new head first (see step 2): this run validates the commit
it dispatches from, not a previously candidate-validated commit.

Comparing `main` against the recorded candidate SHA has a race: if another
pull request merges between the comparison and the dispatch, the run picks
up the newer commit, which has no successful candidate run. Hold merges to
`main` while making the comparison, and keep them held until GitHub accepts
the dispatch. Compare against the live ref of the repository that receives
the dispatch, not the locally cached remote-tracking ref (`git rev-parse
origin/main` can be stale):

```sh
git ls-remote --exit-code origin refs/heads/main
```

Stop if the lookup fails. Dispatch only when this SHA equals the candidate's
recorded source commit. If it differs, `main` moved: run a new candidate at
the new head before dispatching.

Dispatch from `main` with **publish** checked:

```sh
gh workflow run release.yml --ref main -f version=X.Y.Z -f publish=true
```

The run rebuilds and revalidates everything; the archive it publishes, and
the checksum written into `Package.swift`, come from this run, not from the
candidate run in step 2, and its bytes may differ from the candidate's.
Then the `publish` job:

1. Commits the validated `Package.swift` as `release: vX.Y.Z` on top of the
   dispatched `main` commit (it fails if anything else changed).
2. Creates the annotated `vX.Y.Z` tag on that commit and pushes **only the
   tag**. `main` is not updated.
3. Creates the GitHub Release with the Apple, Android, and the two Windows
   packages (x64 and ARM64, Issue #434) and the documentation set
   (`NativeOIDC-Docs-X.Y.Z.zip`) as assets, plus
   `SHA256SUMS`, and release notes generated from the previous
   release (see [Release notes range](#release-notes-range)).

After the GitHub Release is created, the `publish_maven` job publishes
`net.project-flora.nativeoidc:native-oidc-android:X.Y.Z` to Maven Central:

1. It checks out the `vX.Y.Z` tag, downloads `native-oidc-android-X.Y.Z.aar`
   and `SHA256SUMS` from the GitHub Release, and checks the AAR against its
   `SHA256SUMS` line (`scripts/download-release-asset.sh`). This SHA-256 is the
   expected value for every later check.
2. It classifies the version (`scripts/android_maven_central_release.py decide`,
   see [the Maven Central state](#the-maven-central-state)). A version that
   is already complete on Maven Central with the same AAR passes here.
3. Otherwise it builds the signed Central bundle with
   `scripts/check-android-maven-bundle.sh`. Gradle adopts the Release
   AAR instead of building one (`-PadoptedAar`, with the AAR build excluded),
   so the job runs no Rust NDK build. The POM, the module metadata, and the
   sources and javadoc jars are generated from the tag. The check requires
   the AAR, and its entry in the module metadata, to have the expected
   SHA-256, and requires every file's signature and its `.md5`/`.sha1`
   checksums. Each signature must additionally verify with the signing
   key and carry no armor `Version:` header and no unreplaced `@`
   placeholder. The build drops the `Version:` header right after
   signing: it is the armor version string of the bcpg jar in the Gradle
   distribution, which still carries Bouncy Castle's unreplaced
   release-name token (`Version: BCPG v@RELEASE_NAME@` in v0.7.0,
   Issue #169). Armor headers are comments outside the signed data, so
   dropping one leaves the signature valid.
4. It uploads the bundle to the Central Portal (`android_maven_central_release.py upload`,
   `publishingType=AUTOMATIC`), records the deployment, and waits until the
   Portal reports it `PUBLISHED` (30 × 60 s). Publishing can still fail
   after validation, so `PUBLISHING` is not success. A `FAILED` deployment
   fails the job and is recorded. A timeout fails the job with "re-run
   later", and the re-run resumes from the recorded deployment. The job
   does not wait for the Central sync; the consumer validation in step 4
   does.

So Maven Central and the GitHub Release ship the same AAR bytes. The
candidate run's `android` job runs the same publication check on an
unsigned publication that builds its own AAR; pull request CI runs the
same check signed, with a generated throwaway key and a Central Portal
bundle, so the signature checks run on every pull request that touches
Android.

In parallel with it, the `publish_nuget` job publishes the .NET wrapper
to nuget.org (see [Publishing to NuGet](#publishing-to-nuget)): it pushes
this run's `release-nuget` artifact — the package the candidate validation
above built from the same ZIP bytes — through nuget.org Trusted Publishing,
in the `nuget` environment whose required reviewer is the explicit
maintainer gate. Both publication jobs need only `validate_version` and
`publish`, so neither is a prerequisite for the other: a pending or failed
Maven publication does not hold the NuGet publication back, and a partial
release is diagnosed per job, not per order.

### The Maven Central state

`publish_maven` records each upload in the GitHub Release: an
`upload-started` attempt is written before the bundle is posted, and the
deployment ID once the Portal returns it. If the record cannot be written,
nothing is uploaded. Local failures, such as a missing Portal secret, happen
before the marker is written. An upload POST that never connected (name
resolution failed, or the connection was refused) marks its attempt
`failed`, so a re-run can upload. Any other failure keeps the marker,
because the bundle may have arrived. The record is append-only. Each write adds a new asset
`maven-central-deployment-<n>.json` holding the full record, and the
highest `<n>` whose asset is complete (state `uploaded`) is the current one.
An incomplete `starter` asset, which a failed upload can leave, is a write
that did not happen. It is skipped, but its number is never reused. No asset
is ever replaced: `gh release upload --clobber` deletes the old asset before
uploading, so an interrupted replacement could lose the `upload-started`
marker and let a re-run upload twice. The Gradle plugin's
own upload (`publishAndReleaseToMavenCentral`) is not used, because it does
not report the deployment ID. Only documented
[Publisher API](https://central.sonatype.org/publish/publish-portal-api/)
endpoints are called: upload and status. Nothing publishes or drops a
deployment; `AUTOMATIC` deployments publish themselves after validation.

`decide` reads Maven Central (the same ten files as the consumer
availability gate), the record, and the Portal status of the latest recorded
deployment:

| Maven Central | Latest record attempt | Portal status | Outcome |
| --- | --- | --- | --- |
| All ten answer 200 | Any | Not queried | The AAR on Central must have the expected SHA-256: `verified`, or a failure on a mismatch |
| All ten answer 404 | None | Not queried | `upload` |
| Some answer 200, the rest 404 | None or `failed` | Not queried | Fail closed: a publication exists (still syncing, or published before deployment records existed); re-run later |
| Any file answers something other than 200 or 404 (no answer, 5xx, 403, 410) | None or `failed` | Not queried | Fail closed: the absence of the version is not established; re-run later |
| Incomplete | `upload-started`, no ID | Not queried | Fail closed (see [Upload started but not recorded](#upload-started-but-not-recorded)) |
| Incomplete | Deployment ID | `PENDING`, `VALIDATING`, `VALIDATED`, `PUBLISHING` | Wait (30 × 60 s), then continue with the state reached; fail with "re-run later" if still in flight. `VALIDATED` that persists fails closed: it waits for a manual publish, which this pipeline never requests |
| Incomplete | Deployment ID | `PUBLISHED` | Wait for the ten files (30 × 60 s), then check the AAR: `verified`; fail with "re-run later" if the sync has not completed |
| Incomplete | Deployment ID | `FAILED` | Show the Portal's `errors`, mark the attempt `failed`, and `upload` if all ten files answer 404 (otherwise fail closed as above). The deployment is not dropped, because Sonatype asks to keep failed deployments for support requests |
| All ten answer 404 | `failed` | Not queried | `upload`, unless three deployments have failed: then fail closed, since the failure is not transient. Only failed attempts with a deployment ID count; an upload the Portal refused (for example a 401 for a revoked token) or that never connected created no deployment and does not count |
| Any | Deployment ID | Unknown ID, 4xx, or no answer after retries | Fail closed |

An upload needs affirmative evidence of absence: every one of the ten files
must answer 404. `upload` runs `decide` again and uploads only on `upload`. A run therefore
never uploads a version that is on Maven Central or has a deployment in
flight or published.

Publishing is refused unless the run is dispatched from `main`, the commit is
on `main`, and the `vX.Y.Z` tag does not already exist.

## Publishing to NuGet

The `publish_nuget` job publishes `NativeOIDC` to nuget.org after the GitHub
Release exists, the way `publish_maven` publishes the Android library to Maven
Central. The package is this run's own `release-nuget` artifact: the
`nuget_package` job built it from the run's two Windows ZIP assets with
`scripts/package-nuget.ps1`, so the nupkg carries the release's own DLL bytes
and notices, validated on both architectures (`nuget_package` with the x64
consumer, `nuget_arm64_consumer` natively on ARM64) before the tag exists. The
nupkg is not a GitHub Release asset; the publish job consumes the run artifact,
so recovering a failed publication depends on whether that artifact still
exists (see below).

The job pushes through nuget.org Trusted Publishing, the setup SlimBridge
established (ProjectFlora/SlimBridge#218): it exchanges its GitHub OIDC token
(`id-token: write`) for a one-hour API key with the SHA-pinned `NuGet/login`
action, and no long-lived NuGet key is stored anywhere. NuGet versions are
immutable and a duplicate push is refused, so the push uses
`--skip-duplicate`: **Re-run failed jobs** after a partial failure resumes by
skipping the version that already landed, and no Maven-style deployment record
is needed. The `nuget` environment's required reviewer is the explicit
maintainer step: the job waits for an approval before it can obtain a key.

### Recovering a failed publication

When `publish_nuget` fails after the GitHub Release exists, the recovery
depends on the run's `release-nuget` artifact:

- **While the artifact exists**: fix the cause, then **Re-run failed jobs**.
  The re-run reuses the run's jobs: it downloads the same artifact and does
  not rebuild the package (`nuget_package` already succeeded, so it does not
  re-run), waits for the `nuget` environment's reviewer again, and
  `--skip-duplicate` skips a version that already landed. The general re-run
  window in [Recovering from a failed run](#recovering-from-a-failed-run)
  applies here as well.
- **After the artifact expired**: **Re-run failed jobs** fails at the artifact
  download — the re-run does not rebuild the package, because `nuget_package`
  already succeeded and does not re-run — and a fresh publish dispatch of the
  same version stops at the existing-tag guard in `validate_version`, which
  refuses a publish whose `vX.Y.Z` tag already exists. The tag and the Release
  stay, so the version cannot be published again: fix forward with a
  new patch release, the way [Recovering from a failed
  run](#recovering-from-a-failed-run) does for a version whose tag exists.

A version skipped this way simply has no package on nuget.org, and that is the
record of the skip: the feed's version list shows the gap, the skipped
version's GitHub Release and ZIP assets are unaffected, and the README's
statement that the channel starts at the first release published through it
stays true. The `release-consumer.yml` NuGet jobs do fail for the skipped tag,
because its tag carries a `release.yml` with `publish_nuget`, so those jobs
expect the package and do not skip the release; if the published consumer
checks are ever run for that version, the NuGet failure is expected. Note the
skipped version in the fix-forward release's commit or release notes, so the
generated notes carry the explanation forward.

Rebuilding the same version from the Release's Windows ZIPs and pushing it by
hand is not the documented path: it needs a nuget.org API key outside Trusted
Publishing, and the rebuilt package would skip both the CI consumer validation
and the `nuget` environment's gate.

### One-time setup (lead-time item)

Before the first publication, the maintainer completes — as the Maven
namespace registration was for #81:

1. nuget.org: a Trusted Publishing policy owned by the ProjectFlora account,
   scoped to the `NativeOIDC` package ID, for repository
   `ProjectFlora/NativeOIDC`, workflow `release.yml`, environment `nuget`.
2. GitHub: the `nuget` environment on this repository, with a required
   reviewer. The first run that references the environment creates it without
   protection, so add the reviewer before the first publish dispatch; until
   then the job would run without the gate.
3. GitHub: the `NUGET_USER` secret — the nuget.org profile name the policy
   belongs to, which `NuGet/login` needs as its `user` input. If the same
   nuget.org account publishes SlimBridge's packages, the organization-level
   `NUGET_USER` from that setup already exists.

Versions released before the first publication are not backfilled: NuGet
versions are immutable, and the channel starts at the first release published
through `publish_nuget`. The `release-consumer.yml` NuGet jobs skip such
releases, decided from the release tag's own `release.yml`: a tag whose
workflow carries `publish_nuget` must have the package on nuget.org and fails
without it, as the `windows_arm64` job fails without the ARM64 asset.

## 4. Verify the published release

Tags pushed by the workflow's `GITHUB_TOKEN` do not trigger other workflows,
so run the published consumer checks manually:

```sh
gh workflow run release-consumer.yml --ref main -f version=X.Y.Z
```

This downloads each published asset, verifies it against `SHA256SUMS`, and
runs the Apple, Android, Windows, and Windows ARM64 consumers against the
downloaded archives. The Windows ARM64 job decides applicability from the
tag's own release workflow: versions whose release predates the native
ARM64 package (Issue #434) skip the job, as the `docs` job skips releases
without the documentation set, while a version built by a workflow that
carries the `windows_arm64` job fails when the published asset is missing.
Its `android_maven` job additionally consumes the Android library
from Maven Central the way a foreign Gradle consumer would: a
publication-status check fails fast when the version was never published to
Central (releases before `publish_maven` was added in #132, for example
v0.5.0, or a release whose `publish_maven` job failed or was cancelled --
the tag is pushed before that job runs, so the check reads the release
run's job results, and checks Maven Central itself before rejecting a
failed publication: a visible or still-syncing artifact is let through,
and an incomplete or in-progress outcome falls back to the retry loop),
then a retry loop absorbs the Central sync -- a direct HTTP check
on the full publication (the AAR, the POM, the module metadata, the
sources and javadoc jars, and their signatures), a strict
`checkDebugAarMetadata` resolution of the POM, AAR and transitive
dependencies, and the full consumer smoke on an emulator (Issue #137).

Its `spm` job resolves the `vX.Y.Z` tag through Swift Package Manager by URL, which also verifies the
manifest's checksum against the published archive.

Its `docs` job downloads `NativeOIDC-Docs-X.Y.Z.zip`, verifies it against
`SHA256SUMS`, and checks it with `scripts/check-release-docs.py` against the
tag's first parent, the commit the release was built from (the release
commit changes only `Package.swift`): the version and full commit SHA on
the entry page, the required files, every relative link, the file list,
and that every repository file in the set is byte-identical to that
commit. A successful candidate run does not show that the published set is
correct; this job does.

Its `nuget` and `nuget_arm64` jobs consume the .NET wrapper from nuget.org
the way a foreign consumer would (see
[Publishing to NuGet](#publishing-to-nuget)): they skip releases whose tag's
`release.yml` predates the `publish_nuget` job, and otherwise restore
`NativeOIDC` at the version from nuget.org — a restore failure fails the job —
then build and run the consumer natively on their architecture against the
package's RID asset.

Record the run URL, with the result of every job including `docs`, in the
release tracking issue.

CI does not open a real system browser on macOS or Windows. Run the
[real system-browser verification](real-browser-verification.md) on a Mac
and a Windows machine at the `vX.Y.Z` tag (on Windows, with the published
`native-oidc-windows-X.Y.Z.zip`), and record the result in the release
tracking issue in the format that document gives.

### Update the sample apps

The [sample apps](README.md#sample-apps) use a published release, and no CI
job builds them, so they do not follow a new release on their own. The Swift
samples pin a minor line (`upToNextMinor`), so they pick up a patch release
but not a new minor release. After a minor release is published, and after a
patch release that the samples should require, open a pull request that
updates every sample to `X.Y.Z`:

| Sample | Pinned version |
| --- | --- |
| `samples/ios` | `minimumVersion` in `NativeOidcSample.xcodeproj/project.pbxproj` |
| `samples/macos` | `.upToNextMinor(from:)` in `Package.swift` |
| `samples/android` | The default `nativeOidcVersion` in `app/build.gradle.kts` |
| `samples/windows` | The default package directory in `cpp/CMakeLists.txt` and `dotnet/NativeOidcSample.csproj` |

In the same pull request:

- Update the versions, asset names, and download links in each sample's
  README.
- Adapt the sample sources to the public API changes in the release (for
  example, the renames in the [naming audit](naming-audit.md)). The comments
  that mention the old pinned line mark the places to change.
- Run each sample's flow against the local mock provider, as its README
  describes, and update its "Verified environment" section with the version
  and the environment used. Record what you could not run, instead of
  leaving the old record.

## Maintenance branches

The release workflow publishes only from `main`: a publish run is refused
unless it is dispatched from `main` and the dispatched commit is on `main`
(see [The Maven Central state](#the-maven-central-state)). A maintenance
branch therefore changes what this document can promise, and it is worth one
only when an older series has real fix demand — users still on it, fixes
that must ship without waiting for the next release cut from `main` — not
in anticipation.

When a maintenance branch such as `maint/1.0` is justified:

- Start it from the highest release tag of that series (for `maint/1.0`,
  the latest `v1.0.x` tag), so the branch carries exactly the released
  state.
- Land each fix on `main` first when it applies there, then cherry-pick it
  to the maintenance branch, so the two never diverge silently. Each pick
  goes through a pull request with the routine CI like any other change.
- Delete the maintenance branch when the series is no longer supported.

Publication from a maintenance branch is not supported today and needs its
own design and validation before use: the release commit, the tag, the
release-notes range, and the Maven publication are all built around a
dispatch from `main` (see [Why CI creates the tag](#why-ci-creates-the-tag)
and [Release notes range](#release-notes-range)). Until such a path exists
and is validated, fixes for an older line ride the next release cut from
`main`.

## License notices

Every release package ships `LICENSE`, `THIRD_PARTY_LICENSES.txt` and
`RUST_STANDARD_LIBRARY_COPYRIGHT.html` (see the README's
[Third-party licenses](../README.md#third-party-licenses) section for the
locations). The notices are generated, never edited by hand:

- `scripts/generate-third-party-licenses.sh` runs cargo-about with
  `about.toml` (which crates and targets: the crates linked into the
  release libraries for every release target, without dev and build
  dependencies) and `about.hbs` (the text, including the Rust standard
  library and UniFFI-generated bindings sections). It runs offline and
  requires the pinned cargo-about version.
- The Rust standard library is not in `Cargo.lock`, so the script takes its
  notices from the active Rust toolchain: it appends the toolchain version
  and the license files of compiler-builtins and libm (the parts not under
  `MIT OR Apache-2.0`, with copyright notices of their own) from the
  rust-src component, which it installs, and copies the toolchain's
  `share/doc/rust/COPYRIGHT-library.html` as
  `RUST_STANDARD_LIBRARY_COPYRIGHT.html`. The output therefore depends on
  `Cargo.lock` and the toolchain, and each package generates it with the
  toolchain that builds it. The release workflow pins every package job to
  the same Rust version (the `setup-rust-toolchain` action's `toolchain`
  input, spelled out in the package jobs of `release.yml`), so all
  packages ship the same notices; change them together, as documented in
  [docs/ci-toolchains.md](ci-toolchains.md).
- The Apple packaging script, the Android release build
  (`generateLicenseNotices`) and `scripts/package-windows.ps1` (after the
  workflow step that runs the script) put the files into the packages.
  The consumer checks and `scripts/check-android-maven-bundle.sh`
  fail when a package lacks them; the Android consumer check also requires
  them in the consumer app's APK.
- `cargo deny check licenses` (`deny.toml`) runs in CI and in the release
  workflow's version validation. It allows MPL-2.0 only for the UniFFI
  crates and CDLA-Permissive-2.0 only for `webpki-roots`.

Maintenance:

- **A dependency under a new license**: check that the license is
  compatible with Apache-2.0 and what it requires of binary distribution,
  then add it to `deny.toml` (as a per-crate exception when it should stay
  limited to that crate) and to `accepted` in `about.toml`.
- **A `ring` update**: `about.toml` pins the checksums of ring's license
  files, so generation fails until they are reviewed and the checksums
  updated.
- **A Rust toolchain update**: check that the toolchain still has the two
  license files the script appends, and whether another part of the
  standard library gained a license other than `MIT OR Apache-2.0` (its
  `library/` sources in rust-src).
- **A cargo-about or cargo-deny update**: change the version in
  `scripts/generate-third-party-licenses.sh` (cargo-about) and in the
  `setup-cargo-tools` action's version map (which installs the tools the
  `ci.yml` and `release.yml` checks use) together.

`release-consumer.yml` runs the same consumer checks, so it requires the
notices too and can validate only v0.7.1 and later. v0.1.0 through v0.7.0
shipped without them; their notices were generated afterwards from each
tag's `Cargo.lock` and the Rust version of each release run, and attached
to the GitHub Releases as `THIRD_PARTY_LICENSES-<version>.txt` and
`RUST_STANDARD_LIBRARY_COPYRIGHT-<version>.html`, leaving `SHA256SUMS`
unchanged
([#161](https://github.com/ProjectFlora/NativeOIDC/issues/161)).

Its Windows jobs (x64 and ARM64) check out the release tag instead of the
dispatched ref, so the Windows consumer script and fixtures match the
package under test. The ARM64 job validates the published
`native-oidc-windows-arm64-X.Y.Z.zip` asset with `scripts/check-windows-release-consumer.ps1 -Architecture arm64`
on a `windows-11-arm` runner, and skips releases that predate the asset. The success-path fixtures added for
[#165](https://github.com/ProjectFlora/NativeOIDC/issues/165) need a
loopback HTTP revocation endpoint, which releases before that change
reject.

## Why CI creates the tag

Swift Package Manager reads `Package.swift` at the version tag, and that
manifest must contain the SHA-256 checksum of the published XCFramework
archive. The checksum is a build output: it is only known after the
archive is actually built, so a tag pushed before the build can never
contain it. The workflow therefore builds and validates the archive first
and then tags a release commit that carries it:

```text
main ── A ── B            (B: dispatched commit)
               \
                R          release: vX.Y.Z  (Package.swift only)  ← tag vX.Y.Z
```

The release commit is reachable only from its tag; the workflow never
rewrites `main`'s `Package.swift`. `main` therefore keeps the binary target
last committed to it by hand, and it falls further behind the Cargo version
with every release unless someone updates it.
`scripts/check-spm-manifest.sh` accepts any such lag and rejects only a
manifest that leads the Cargo version. Releases up to 0.6.0 were published
while the repository was named `ProjectFlora/AppAuth-Rust`; the check also
accepts their original asset URLs, which GitHub redirects after the rename
([#146](https://github.com/ProjectFlora/NativeOIDC/issues/146)), so
renaming the repository does not invalidate the binary target on `main`.
SPM consumers resolve released
versions by tag and are unaffected; depending on the `main` branch through
SPM is not supported.

### Updating main's Package.swift

To keep `main` closer to released versions, maintainers may optionally update
the binary target in a release preparation PR to point at the previous
published release (e.g., for preparing v0.8.0, use v0.7.0's URL and checksum).

- Update both `url` and `checksum` together; do not edit them manually after
  that.
- Merge the PR once CI passes (`scripts/check-spm-manifest.sh` will succeed if
  the manifest does not lead the Cargo version).

Once main catches up to a prior release (e.g., v0.7.x), legacy URL acceptances
in `scripts/check-spm-manifest.sh` will no longer be needed but are retained
for safety until then.

### Release notes range

Because each release commit is reachable only from its tag, earlier release
tags are not in the new tag's history. Left to choose the starting tag
itself, GitHub picks the last tag in that history, which is `v0.4.0`, the
last release tagged on `main`, so every release would list everything
since `v0.4.0`. The workflow therefore passes the starting tag explicitly
(`--notes-start-tag`): the highest published, non-draft,
non-prerelease GitHub Release whose `vX.Y.Z` tag sorts below the new
version by SemVer. A patch for an older line (for example `v0.6.1` after
`v0.7.0`) therefore starts at `v0.6.0`, and a tag left without a GitHub
Release by a failed run is skipped. If no earlier release is found, the
run fails rather than generating notes from the wrong range. GitHub
compares the two tags through their merge base, so the notes list the pull
requests merged to `main` between the two dispatched commits.
Releases v0.6.0 and v0.7.0 were published with notes starting at `v0.4.0`
and were corrected afterwards
([#151](https://github.com/ProjectFlora/NativeOIDC/issues/151)).

### What the packaging self-test checks

This section is the reference description of the determinism self-test in
`scripts/package-apple-xcframework.sh`; other documents link here rather
than restating it.

The release run builds the Rust libraries and stages the package once.
The script then repeats two steps and requires identical bytes:

- `xcodebuild -create-xcframework` runs a second time, and both
  canonicalized `Info.plist` files must match
  (`scripts/normalize_xcframework_plist.py`).
- `ditto` zips the same staged tree a second time, and both archives must
  have the same SHA-256 after `scripts/normalize_zip.py`.

Staging (`cp`, `lipo`, `xattr -cr`, `touch -t`) runs once, and both
comparisons run in the same job, on the same machine, with the same
toolchain. Only the zip comparison runs under `TZ=UTC`; the plist
comparison runs earlier, in the runner's local timezone. The self-test
therefore shows only that the plist and zip steps repeat byte-identically
within one run. It does not show that a rebuild, a repeated staging pass,
or a run on another machine would produce the same archive. The manifest
checksum does not rely on that: it is computed from the one archive that
is published.

Each self-test output is removed as soon as its comparison succeeds, and
an EXIT trap removes whatever exists when the script exits any other way,
so a run never leaves its self-test outputs behind. The guard checks the
whole output directory rather than just the staged package, and the
directory remains after any run — successful, failed, or interrupted —
so re-running requires removing it in full
(`rm -rf target/apple/release-package`). The removal also deletes archives
of previous runs, so move any archive you keep somewhere else first.

### Packaging phases and timings

`scripts/package-apple-xcframework.sh` runs five phases in order: build
(UniFFI bindings and the four Rust slices), stage, XCFramework (with the
plist check above), verify (the macOS static-link smoke test in
`scripts/check-apple-static-link-smoke.sh` and the iOS authorization flow in
`scripts/check-ios-authorization-flow.sh`), and archive (with the zip check
above). It writes an **Apple packaging phases** table to the step summary,
with each phase's result and duration and the iOS flow's own rows (app
build, simulator selection, `simctl boot`, `simctl bootstatus`, uninstall,
mock provider, install, launch, result). A failed run still writes the table, and
the phase that stopped it is marked `failed`.

The iOS flow boots its simulator after the build, not during it. Booting it
in the background while the Rust slices build was measured in Issue #178:
the wait for the boot disappeared, but the simulator's boot and settling
competed with cargo for the hosted runner's CPU. The overlapped builds
slowed down by more than the boot time saved, so the whole step was slower
in both CI lanes.

Each verification script also runs on its own against an existing staging.

## Recovering from a failed run

- **Key server check failed** (no package was built): the job fails when a
  signing key's public part is not resolvable at `keys.openpgp.org` (the log
  names the fingerprint and the lookup URL; upload the ASCII-armored public
  key at <https://keys.openpgp.org/upload>, wait for the pool to propagate,
  confirm the `200` with the curl check in step 3, and dispatch the run
  again), or when the secret cannot be used for signing as-is — it holds
  only public key material, or a key the check cannot fingerprint
  (unsupported version, truncated or malformed packet); the log names the
  reason. In the latter cases, fix the repository secret
  (`gpg --armor --export-secret-keys <fpr>`) and dispatch the run again.
- **A job never got a runner**: a job is `cancelled` about 15 minutes
  after it was queued, with no runner, and its annotations say
  `The job was not acquired by Runner of type hosted even after multiple attempts`.
  This is GitHub's macOS arm64 capacity, not a failure of the release; it
  usually hits `apple_minimum_ios` on `macos-26` (see "Runner allocation"
  in [ci-simulator-performance.md](ci-simulator-performance.md)). Use
  **Re-run failed jobs** on the same run. It validates the same dispatched
  commit and the archive the run already built, and `publish` still runs
  only after the iOS 18.6 job passes. Do not dispatch a new run for it: a
  new candidate builds a new archive, and a new publish dispatch can
  cancel a pending one (see the `concurrency` note in `release.yml`).
  Release runs are never re-run automatically. A job cancelled without
  that annotation (by hand, or superseded) is not this case.

A publish run moves through these states. Find the state from the failed
job and the evidence it names, then follow its procedure. **Re-run failed
jobs** reuses the run's built artifacts and job outputs. GitHub allows it
for 30 days after the run; after that, a version whose tag exists cannot be
published again, so fix forward with a new patch version.

| State | How to recognize it | Resume |
| --- | --- | --- |
| Before the tag | A job before **Create release commit and tag** failed | Nothing was published. Fix the cause and dispatch the workflow again |
| Tag pushed, no GitHub Release | **Generate checksums and publish assets** failed; `vX.Y.Z` exists, the Release does not | SPM cannot resolve the tag, because its binary asset does not exist. Delete the tag (`git push origin :refs/tags/vX.Y.Z`), then **Re-run failed jobs**, so the same built artifacts are reused |
| GitHub Release created, no upload started | `publish_maven` failed before **Upload to Maven Central**, or `upload` failed before writing the record; the Release has no `maven-central-deployment-<n>.json` | Fix the cause (credentials, signing key), then **Re-run failed jobs**. The job adopts the Release AAR again; no rebuild |
| Upload started but not recorded | `decide` fails with "deployment ID was never recorded" | See [below](#upload-started-but-not-recorded) |
| Deployment validating or publishing | `decide` or `upload` fails with "still … after the wait" | **Re-run failed jobs** later. The job resumes from the recorded deployment and uploads nothing |
| Deployment failed | `upload` fails with "the Portal reported FAILED" and the Portal's `errors` (validation or publishing failed) | Fix the cause if it is outside the bundle (for example, the key not on the key server), then **Re-run failed jobs**: the job uploads a new deployment. A problem in the bundle itself needs a code change, so fix forward with a new patch version. After three failed deployments the job refuses to upload; refused uploads (such as a 401 from a revoked token) do not count |
| Published, sync propagating | `decide` fails with "Maven Central still lacks files" | Nothing to fix. **Re-run failed jobs** later, or dispatch `release-consumer.yml` once the files are visible |
| Fully published | `decide` reports `verified` | Done. A version on Maven Central cannot be replaced or deleted. If the AAR on Central differs from the Release asset, the job fails and the version must be fixed forward |

- **Release published with a problem**: do not move or recreate the tag or replace its assets. Consumers may already have resolved it, and SPM caches the checksum. Fix forward with a new patch version.

### Upload started but not recorded

The record says an upload began, but the run stopped before the deployment
ID was written: the bundle may or may not have reached the Portal. The job
fails closed instead of uploading a second deployment. To resume:

1. Look in the failed run's **Upload to Maven Central** log for
   `Uploaded the bundle as Central Portal deployment <id>`, or at
   <https://central.sonatype.com/publishing/deployments> for a deployment
   named `net.project-flora.nativeoidc-native-oidc-android-X.Y.Z`.
2. List the record snapshots with their states:
   `gh release view vX.Y.Z --json assets --jq '.assets[] | select(.name | startswith("maven-central-deployment-")) | "\(.name) \(.state)"'`.
   The current snapshot is the highest-numbered one in the `uploaded` state.
   An asset in the `starter` state is a failed write (GitHub can leave one
   after a 502 during an upload): skip it, and do not delete it.
3. Download the current snapshot
   (`gh release download vX.Y.Z --pattern maven-central-deployment-<n>.json`)
   and edit its last attempt:
   - If a deployment exists, set `"state": "uploaded"` and
     `"deploymentId": "<id>"`.
   - If none exists, set `"state": "failed"`.
4. Save it under a number above every listed asset, `starter` ones included
   (`maven-central-deployment-<m>.json`). Upload it as a new asset
   (`gh release upload vX.Y.Z maven-central-deployment-<m>.json`) without
   `--clobber`; never replace or delete a snapshot. Then **Re-run failed jobs**.

- **Consumer validation (`release-consumer.yml`) failed**: the `android_maven`
  job logs four distinct causes. The publication-status check failing means
  the version never reached Maven Central: a release predating #132 or a
  mistyped version has no Maven publication at all, so dispatch a published
  version; a release whose `publish_maven` job failed or was cancelled
  fails the check only when the artifact is also absent from Maven Central
  (the job can fail after the Central Portal deployment was released):
  resume the release run as the state table above says (remove the tag
  first if the tag-pushing job also did not complete); if the deployment
  was published, re-dispatch once the sync completes. The
  availability gate
  404ing means the Central sync is still propagating: re-dispatch once the
  portal deployment is released. A strict-resolution or emulator-smoke
  failure is a real consumer problem in the published artifact; a version
  already on Central cannot be replaced, so fix forward with a new patch
  version.

- **Publish run cancelled (same-version dispatch)**: if you accidentally dispatched another release candidate while a publish was queued, the pending publish may be cancelled without notice. Check the Actions tab for a cancelled run; if so, dispatch the publish again.

## Repository settings

- The repository was renamed from `ProjectFlora/AppAuth-Rust` to
  `ProjectFlora/NativeOIDC` for v0.7.0
  ([#146](https://github.com/ProjectFlora/NativeOIDC/issues/146)). GitHub
  redirects the former URL for git, the web, and release asset downloads,
  and Swift packages pinned to v0.1.0 through v0.6.0 resolve through that
  redirect. **Never create a new repository named `ProjectFlora/AppAuth-Rust`**:
  doing so ends the redirect and breaks those consumers.

- `release-consumer.yml` expects the release asset names and Maven
  coordinates of v0.7.0 and later, and the license notices of v0.7.1 and
  later (see [License notices](#license-notices)). Releases up to v0.6.0
  used the former names, and v0.7.0 lacks the notices, so none of them can
  be revalidated with the current workflow. Releases up to v0.8.0 published
  the Rust API reference alone as `NativeOIDC-API-Docs-<version>.zip`
  instead of the documentation set; the `docs` job reports them as not
  applicable, and their assets are not rewritten.

- The `publish` job needs `contents: write`. If tag rulesets protect `v*`,
  allow `github-actions[bot]` (the GitHub Actions app) to create those tags.

- Branch protection on `main` is unaffected: the workflow pushes only tags.

- The `publish_maven` job needs `contents: write` to read the Release assets
  and add the deployment record snapshots `maven-central-deployment-<n>.json`. If GitHub
  immutable releases are enabled, a published Release no longer accepts new
  assets: the record write fails, so the job stops before uploading, and
  the record would have to move elsewhere before the next release.

- The `publish_maven` job, and `dry_run_maven` on a candidate run, read
  these repository secrets:
  - `MAVEN_USER` and `MAVEN_PASSWORD`: a Central Portal user token with
    publishing rights to the verified `net.project-flora` namespace.
  - `GPG_PRIVATE_KEY`: the ASCII-armored private signing key. Its public key
    must be published to `keys.openpgp.org`, where Maven Central's sync
    validation fetches it (its absence rejected v0.6.0's upload,
    [#131](https://github.com/ProjectFlora/NativeOIDC/issues/131)). The
    `keyserver` job in the Release workflow enforces this on every run,
    candidate and publish: it derives the fingerprint of every primary key
    in the secret and requires each to resolve at
    `https://keys.openpgp.org/vks/v1/by-fingerprint/<fingerprint>`,
    retrying three times with 30-second pauses. The key server does not
    resolve subkey fingerprints on that endpoint, so only the primary keys
    are checked; a lookup by primary fingerprint returns the whole key
    block, subkeys included.
  - `GPG_PASSPHRASE`: the passphrase of that key.

- The `publish_nuget` job runs in the `nuget` environment — its required
  reviewer is the explicit maintainer gate for the NuGet publication — and
  reads the `NUGET_USER` secret; both are set up with the nuget.org Trusted
  Publishing policy under
  [Publishing to NuGet](#publishing-to-nuget). The job needs `id-token: write`
  for the OIDC exchange and no repository write: it pushes the run's package
  artifact and records nothing.

- `keys.openpgp.org`'s live lookup endpoints are the `vks/v1/...` ones; the
  older `vkb/v1/...` endpoints answer `404` even for published keys, so do
  not use them to check a key. Upload a public key at
  <https://keys.openpgp.org/upload>.
