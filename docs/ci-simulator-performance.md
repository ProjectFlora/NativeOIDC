# CI: iOS simulator performance on the Apple runners

The Apple CI lanes (`apple_adapters` in `.github/workflows/ci.yml`) run the
iOS authorization flow on GitHub-hosted arm64 runners (3-core M1, 7 GB),
which are VMs too small for a simulator boot: after `simctl bootstatus -b`
returns, the runtime keeps the host saturated for minutes and every device
command blocks until it settles. #235 (PR #251) made the settle visible
(the sampler in `scripts/check-ios-authorization-flow.sh`) and ruled out
boot overlap; #256 measures the two avenues that remained, on the current
main, with the same 3-runs-per-lane methodology (re-run until every
configuration had at least 3 successful lane measurements):

- **More CPU**: the only larger arm64 macOS runner — the M2 Pro **XLarge**
  (5 cores, 14 GB; `macos-latest-xlarge` / `macos-26-xlarge` /
  `xcode-27-xlarge`). The 12-core **Large** is Intel and cannot run the
  arm64 iOS simulator slice, so it is not a candidate.
- **Less boot work**: a different simulator **device type** — prefer the
  newest iPhone generation within the lane's runtime instead of the oldest
  (`scripts/select_ios_simulator.py`; a booted device still wins first, and
  the runtime selection is unchanged).

Rejected candidates, with reasons: reusing a booted, settled device between
steps of a job (verified: exactly one script boots a simulator per Apple
job, in `ci.yml` and `release.yml`; the release-consumer and SPM-package
checks are compile-only, and release jobs are separate runners, so there is
no second boot to reuse); a lighter runtime (no choice inside a lane: the
26-series image ships only 26.x runtimes, the 27-series only 27.x, and the
18 lane installs a fixed 18.6); any explicit readiness wait (every device
command blocks until the CPU-starved simulator settles, #235).

## Method

Three draft pull requests from the same main commit (`b51b0fc`), sequential
re-run attempts (the `rust-ci-{PR number}` concurrency group serializes
re-runs within a PR; the three PRs ran in parallel across different
groups), measured 2026-12-02 20:35 – 2026-12-03 00:21 UTC:

| Variant | Draft PR | Diff | Run | Attempts |
|---|---|---|---|---|
| Baseline | [#312](https://github.com/ProjectFlora/NativeOIDC/pull/312) | comment-only marker in `scripts/check-ios-authorization-flow.sh` (selects the `test` + `apple` jobs) | [46964974173](https://github.com/ProjectFlora/NativeOIDC/actions/runs/46964974173) | 8 (7 in window) |
| XLarge | [#313](https://github.com/ProjectFlora/NativeOIDC/pull/313) | `.github/workflows/ci.yml`: Apple lanes → XLarge labels (selects every job) | [46964987344](https://github.com/ProjectFlora/NativeOIDC/actions/runs/46964987344) | 4 |
| Device | [#314](https://github.com/ProjectFlora/NativeOIDC/pull/314) | `scripts/select_ios_simulator.py`: newest-generation preference + tests (selects `test` + `apple`) | [46964994568](https://github.com/ProjectFlora/NativeOIDC/actions/runs/46964994568) | 6 (5 in window) |

The metric is the `Package Apple XCFramework and run its macOS and iOS flow
checks` step per lane configuration, self-reported by the packaging script
(`[timing] Total` in the job log).

**Cohort.** Every successful per-lane measurement inside the campaign
window: **16 baseline and 13 device measurements (29 total)**. GitHub's
pool reaper discards queued jobs that wait too long, which cancelled 5
baseline lanes and 2 device lanes inside the window; a cancelled lane
contributes nothing. The runs' final attempts (baseline attempt 8 and
device attempt 6; 08:48–09:11 UTC, after the window closed) are
post-campaign re-runs of the same runs: all their lanes succeeded on
standard machines, but they fall outside the campaign and their six
measurements are excluded. Every median and range below is over the
in-window cohort.

## XLarge: not available to this repository

All four attempts of the XLarge draft failed at **runner allocation**, not
in the tests: of the twelve Apple jobs, **none ever got a runner** — every
job records `runner_id 0` with no steps and no logs (the logs endpoint
returns nothing for them). Observed per attempt: six jobs failed within
3 s–2 m 41 s of starting; six were cancelled while queued, three of them
only after 16–20 minutes (attempts 1–3 each had two failures and one
cancellation; the final attempt had three). Attempts 1–3 ended in failure
and the final attempt was cancelled, so no further runs are spent on the
avenue.

Larger hosted runners require the owning organization to be on the GitHub
**Team** or **Enterprise Cloud** plan with a valid credit card on file and
a spending limit greater than zero. The allocation failure itself does not
name the setting that blocked it, but the plan can be read directly: the
organization is on the **Free** plan (GitHub org API, verified
2026-12-04: `plan.name: "free"`, no billing plan). That requirement is not
met, so no XLarge runner exists for this repository. The XLarge change
(draft #313) is left parked for the owner's cost decision — see the cost
section.

## Results: device type (newest vs oldest iPhone generation)

Step duration per configuration (median, then per-measurement values):

| Configuration | Baseline median (n) | Baseline range | Device median (n) | Device range | Delta |
|---|---|---|---|---|---|
| 26-series / iOS 18 | 6m22s (4) | 2m13s..8m17s | 5m06s (5) | 2m25s..7m04s | −20% |
| 26-series / iOS latest | 8m09s (5) | 6m04s..8m17s | 6m22s (3) | 2m26s..11m05s | −22% |
| 27-series / iOS latest | 8m29s (7) | 5m32s..10m37s | 9m03s (5) | 5m23s..12m15s | +7% |

Per-measurement values, with the run attempt each came from (`a1` = the
run's first attempt; 5-core draws flagged):

- Baseline 26/18: 6m46s (a1), 2m13s (a5, 5-core), 8m17s (a6), 5m58s (a7) — 26/latest: 7m22s (a1), 8m10s (a4), 6m04s (a5), 8m17s (a6), 8m09s (a7) — 27/latest: 5m32s (a1), 8m29s (a2), 9m09s (a3), 9m43s (a4), 5m49s (a5), 7m07s (a6), 10m37s (a7)
- Device 26/18: 5m06s (a1), 6m46s (a2), 2m25s (a3, 5-core), 3m50s (a4), 7m04s (a5) — 26/latest: 11m05s (a3), 2m26s (a4, 5-core), 6m22s (a5) — 27/latest: 9m03s (a1), 11m50s (a2), 8m35s (a3), 5m23s (a4), 12m15s (a5)

**Machine class matters.** The settle sampler reports the host's
`hw.ncpu`/`hw.memsize` with every run: 26 of the 29 in-window measurements
ran on the documented standard 3-core M1 / 7 GB VM, but **3 ran on a
5-core / 14 GB machine** — the XLarge spec, apparently served from the
standard arm64 pool during low-demand windows. All three were under low
load (1-min loadavg 71–127) and all three are the fastest steps of the
campaign:

| Variant | Configuration | Attempt | Step | Host |
|---|---|---|---|---|
| Baseline | 26-series / iOS 18 | 5 | 2m13s | 5-core / 14 GB, load 71 |
| Device | 26-series / iOS 18 | 3 | 2m25s | 5-core / 14 GB, load 75 |
| Device | 26-series / iOS latest | 4 | 2m26s | 5-core / 14 GB, load 127 |

The device variant drew that faster machine twice (the baseline once).
Comparing only the standard 3-core machines (the three 5-core measurements
excluded): the device variant is **shorter on iOS 18** (5m56s vs 6m46s,
−12%, n=4 vs 3; the ranges still overlap) but **not shorter on either
latest-iOS lane** (26/latest 8m44s vs 8m09s, +7%, n=2 vs 5; 27/latest
9m03s vs 8m29s, +7%, n=5 vs 7). The full-cohort 26/latest win (−22%) rests
on one 5-core draw and does not survive that cut, and the 26/18 win
shrinks from −20% to −12%. The favorable medians in the table above are
therefore partly machine-draw luck, not a device-generation effect.

Host context (1-minute loadavg on the standard 3-core VM, settle sampler,
in-window measurements): baseline peak 559 / median 295 (24 samples),
device peak 624 / median 350 (20 samples) — up to 208× the 3 available
cores while the simulator settles, exactly the #235 mechanism. The step
total tracks the load, not the device generation: the same step ran from
2m13s (load 71, 5-core machine) to 12m15s (load 595) in this campaign.

Phase breakdown inside the step (median, all in-window measurements of a
variant; the 3 5-core measurements are in the pool):

| Phase | Baseline (n=16) | Device (n=13) |
|---|---|---|
| `simctl bootstatus` (the settle wait) | 2m33s (0m34s..4m13s) | 1m39s (0m33s..6m00s) |
| `uninstall previous app` | 0m44s (0m02s..2m14s) | 1m18s (0m03s..3m02s) |
| `install app` | 0m16s (0m09s..1m07s) | 0m19s (0m09s..0m58s) |
| `wait for result` | 0m18s (0m07s..2m52s) | 0m14s (0m05s..0m38s) |
| Step total | 7m46s (2m13s..10m37s) | 6m46s (2m25s..12m15s) |

A newer generation settles faster on the pooled median (−35% on
`bootstatus`), but the pool mixes host sizes and the device variant drew
the faster 5-core machine twice, so the pooled medians cannot be
attributed to device generation. On the standard 3-core machines only,
the medians are 2m44s vs 2m26s (−11%, n=15 vs 11) — inside the
run-to-run spread (1m13s..4m13s vs 0m51s..6m00s). The offsetting phases
(the device's `uninstall` median is 1m18s against 0m44s in the pool) plus
the mixed pool load leave the whole step without a consistent direction.

## Decision

The adoption rule (plan AC3 for #256): the device change is adopted only
if it shortens the step in **every** configuration over at least 3 runs
each (both variants have ≥ 3 measurements per configuration here). It
fails on every cut: the 27-series / iOS latest configuration is +7%
(inside a 5m23s..12m15s spread) in every cohort, and on the standard
3-core machines the two latest-iOS lanes are also +7% while only iOS 18
improves (−12%). → **Not adopted.** The pull request that lands carries
this record only. If the settle phase itself becomes a target, the
newest-generation preference (draft #314, closed with this record) is the
starting point: its `bootstatus` median was 2m26s against 2m44s on the
standard machines.

## Runner cost

| Runner | Spec | Rate | Notes |
|---|---|---|---|
| Standard arm64 (`macos-latest`, `macos-26`, `xcode-27`) | M1, 3 cores, 7 GB | free and unlimited on public repos; $0.062/min on private | the current lanes |
| XLarge (`macos-latest-xlarge`, `macos-26-xlarge`, `xcode-27-xlarge`) | M2 Pro, 5 cores, 14 GB | $0.102/min, billed from the first minute on public repositories too | requires the organization to be on GitHub Team or Enterprise Cloud, a credit card on file, and a spending limit > 0; **not available to this repository today** (Free plan, verified above) |
| Large (`macos-latest-large`, `macos-26-large`) | Intel, 12 cores, 30 GB | $0.077/min | Intel cannot run the arm64 iOS simulator slice — not a candidate |

The repository is public, so the standard lanes cost $0.00/min; the
XLarge would cost $0.102/min from the first minute. Billable time is the
whole job — checkout, setup, the iOS 18 runtime install, packaging, and
the post-package checks — not just the packaging step. At the measured
median full-job times on the standard runners (16m34s + 11m13s + 12m36s,
median by lane), the three Apple jobs of a run bill 17 + 12 + 13 = 42
minutes (GitHub Actions bills whole minutes, rounded up per job) ≈
**$4.28 per run** at the same wall-clock time. CI fires once per push, so
a PR with 2–10 runs costs ≈ $8.57–$42.84. XLarge would have to be ≥39% faster
(≤ 61% of the standard time) just to cost no more than a *private*
standard run ($0.062/min) — against $0 here, every minute is net spend.
Adoption is the owner's cost decision; if it is approved, draft #313 is
ready (and `release.yml` is out of scope for it, per the plan).

## Runner allocation

Issue #332. The macOS arm64 runners are shared and sometimes have no
capacity. GitHub then cancels a queued job that no hosted runner picked
up after about 15 minutes. The aggregate checks (`Apple validation`,
`CI result`) fail although nothing was tested.

### Measurements

The last 300 `ci.yml` runs (2026-11-25 to 2026-12-11). The wait runs from
job creation to its first step, and the execution time from its first
step to completion (successful jobs only):

| Lane | Label | Jobs | Wait median / p90 / max | Execution median / max |
|---|---|---|---|---|
| Xcode 26, iOS 18 | `macos-26` | 38 | 0.6 / 9.9 / 18.4 min | 16.7 / 22.1 min |
| Xcode 26, iOS 18 (before #360) | `macos-latest` | 80 | 0.1 / 6.7 / 18.4 min | 16.2 / 24.7 min |
| Xcode 26, iOS latest (dropped in #360) | `macos-latest` | 80 | 0.1 / 5.1 / 29.1 min | 11.4 / 17.8 min |
| Xcode 27, iOS latest | `xcode-27` | 126 | 0.1 / 5.6 / 16.2 min | 13.6 / 22.7 min |

The release workflow's iOS 18.6 gate (`apple_minimum_ios` on `macos-26`,
the last 50 `release.yml` runs, 5 jobs): wait median 5.1 / max 6.7 min,
execution median 14.2 / max 14.8 min. The v0.11.0 candidate
[run 48804023402](https://github.com/ProjectFlora/NativeOIDC/actions/runs/48804023402)
lost its first attempt of that job to an allocation failure and passed
on the second.

In the same 300 CI runs, Apple jobs were cancelled 54 times:

| Class | Count | How to recognize it |
|---|---|---|
| Runner not acquired | 25 (22 on the standard labels; 3 asked for the #256 XLarge labels, which this repository cannot use) | `conclusion` `cancelled`, no `runner_name`, ends about 15 minutes after creation, annotation `The job was not acquired by Runner of type hosted even after multiple attempts` (often with the notice `Due to capacity constraints, jobs targeting macOS arm64 runners may experience longer queue times.`) |
| Superseded before start | 13 | No `runner_name`, ends within seconds, annotation `Canceling since a higher priority waiting request for rust-ci-… exists` (the `concurrency` group of `ci.yml`) |
| Cancelled after start | 16 | Has a `runner_name`: superseded or cancelled by hand while running |

A missing runner alone does not establish an allocation failure: a
superseded job has no runner either. Only the annotation does.
Allocation failures continued on `macos-26` after #360 (pull request
runs [48793239939](https://github.com/ProjectFlora/NativeOIDC/actions/runs/48793239939)
and [48617793664](https://github.com/ProjectFlora/NativeOIDC/actions/runs/48617793664)).

### Automatic retry in CI

`.github/workflows/ci-runner-retry.yml` runs after every completed `CI` or
`CodeQL` run and calls `scripts/ci_runner_retry.py`. It re-runs the run's
failed jobs (**Re-run failed jobs**: the same run and commit, so the
required checks update in place) only when all of these hold:

- the run is a `push` or `pull_request` run, concluded `failure`, and is
  on its first or second attempt. The re-runs' completions arrive as
  attempts 2 and 3, and attempt 3 is left alone, so a run is retried at
  most twice. One retry proved often not enough (Dec 11-24, 2026: of the
  48 `CI` runs that lost a job on attempt 1, the 36 that reached attempt 2
  lost a job again 13 times); the limit of two retries is reviewed at the
  end of February 2027, once GitHub's macOS arm64 capacity is expected to
  have recovered
- it is still the newest run of its workflow for its event, head repository
  and branch. A superseded run is not retried, and neither is a run whose
  newer runs cannot be established (the run list is read page by page
  until the run itself appears, skipping forks with the same branch name)
- at least one job carries the "not acquired" annotation above, and every
  other job passed or was skipped, apart from `CI`'s aggregate checks
  `CI result` and `Apple validation` (the `CodeQL` workflow has no
  aggregate job). A run with any other failure or cancellation is
  left as it is, so real failures stay visible

`CodeQL` is covered because its `Analyze (swift)` job runs on `macos-26`
and suffers the same capacity shortage (27 of its 146 `Analyze (swift)`
jobs of Dec 11-24, 2026 never got a runner). Scheduled `CodeQL` runs
(`schedule` event) are not retried, like every other non-`push` /
non-`pull_request` run.

The jobs are read for the inspected attempt. Right before the re-run
request, the newest run is looked up again and then the run itself is
read again, as the last read before the request: it must still be the
newest run, and still that attempt, completed with `failure`. Otherwise
nothing is re-run, so
a manual re-run started while the run was inspected does not lead to a
further attempt. The re-run endpoint takes only the run ID, so a re-run
started between that last read and the request itself cannot be ruled
out.

The workflow's step summary records the decision and its reason. It runs
from the default branch with `actions: write`, never checks out the
inspected run's code, and passes the run's values only through the
environment. To check a decision without re-running anything:

```sh
python3 scripts/ci_runner_retry.py --repo ProjectFlora/NativeOIDC --run-id <id> --dry-run
```

Release runs are never re-run automatically. Their recovery is manual
(see "Recovering from a failed run" in `docs/releasing.md`).

### Alternatives not taken

- **Another runner label for the iOS 18 lane**: no other standard arm64
  label ships Xcode 26 and installs iOS 18.6 headlessly. `macos-latest`
  had the same allocation failures (table above). The XLarge labels are
  not available on this plan (see above). The Intel Large runner cannot
  run the arm64 simulator slice.
- **Retrying inside `ci.yml`**: a run cannot re-run its own jobs while
  it is still in progress.
- **Letting `CI result` pass on an allocation failure**: a selected
  validation that never ran would look like a pass.
