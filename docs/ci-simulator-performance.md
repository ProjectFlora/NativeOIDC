# CI: iOS simulator performance on the Apple runners

The Apple CI lanes (`apple_adapters` in `.github/workflows/ci.yml`) run the
iOS authorization flow on GitHub-hosted arm64 runners (3-core M1, 7 GB),
which are VMs too small for a simulator boot: after `simctl bootstatus -b`
returns, the runtime keeps the host saturated for minutes and every device
command blocks until it settles. #235 (PR #251) made the settle visible
(the sampler in `scripts/check-ios-authorization-flow.sh`) and ruled out
boot overlap; #256 measures the two avenues that remained, on the current
main, with the same 3-runs-per-lane methodology:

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
| Baseline | [#312](https://github.com/ProjectFlora/NativeOIDC/pull/312) | comment-only marker in `scripts/check-ios-authorization-flow.sh` (selects the `test` + `apple` jobs) | [46964974173](https://github.com/ProjectFlora/NativeOIDC/actions/runs/46964974173) | 5 |
| XLarge | [#313](https://github.com/ProjectFlora/NativeOIDC/pull/313) | `.github/workflows/ci.yml`: Apple lanes → XLarge labels (selects every job) | [46964987344](https://github.com/ProjectFlora/NativeOIDC/actions/runs/46964987344) | 2 (cancelled) |
| Device | [#314](https://github.com/ProjectFlora/NativeOIDC/pull/314) | `scripts/select_ios_simulator.py`: newest-generation preference + tests (selects `test` + `apple`) | [46964994568](https://github.com/ProjectFlora/NativeOIDC/actions/runs/46964994568) | 4 |

The metric is the `Package Apple XCFramework and run its macOS and iOS flow
checks` step per lane configuration, median over the successful per-lane
measurements (a run contributes the lanes that succeeded: GitHub discards
queued jobs that wait too long in the pool, which cancelled an individual
lane in a few attempts). The settle sampler's host facts and the step's
`[timing]` phase breakdown are recorded for context.

## XLarge: not available to this repository

Both attempts of the XLarge draft failed at **runner allocation**, not in
the tests: every Apple job finished within seconds with `runner_id 0`, no
steps and no logs (the reaper then cancelled the remainder of the run).
Larger runners require the owning organization to be on the GitHub **Team**
or **Enterprise Cloud** plan with a valid credit card on file and a
spending limit greater than zero; that is not the case for this
repository, so no XLarge runner exists for it. The run was cancelled so no
further runs are spent on the avenue. The XLarge change (draft #313) is
left parked for the owner's cost decision — see the cost section.

## Results: device type (newest vs oldest iPhone generation)

Step duration per configuration (median, then per-measurement values):

| Configuration | Baseline median (n) | Baseline range | Device median (n) | Device range | Delta |
|---|---|---|---|---|---|
| 26-series / iOS 18 | 5m58s (3) | 2m13s..8m17s | 3m50s (3) | 2m25s..7m04s | −36% |
| 26-series / iOS latest | 8m10s (4) | 6m04s..8m17s | 6m22s (3) | 2m26s..11m05s | −22% |
| 27-series / iOS latest | 8m26s (4) | 5m49s..10m38s | 8m35s (3) | 5m23s..12m15s | +2% |

Per-measurement values (in attempt order; each run's lanes are one attempt):

- Baseline 26/18: 2m13s, 8m17s, 5m58s — 26/latest: 8m10s, 6m04s, 8m17s, 8m09s — 27/latest: 9m44s, 5m49s, 7m07s, 10m38s
- Device 26/18: 2m25s, 3m50s, 7m04s — 26/latest: 11m05s, 2m26s, 6m22s — 27/latest: 8m35s, 5m23s, 12m15s

**Machine class matters.** The settle sampler reports the host's
`hw.ncpu`/`hw.memsize` with every run: 17 of the 20 measurements ran on
the documented standard 3-core M1 / 7 GB VM, but **3 ran on a 5-core /
14 GB machine** — the XLarge spec, apparently served from the standard
arm64 pool during low-demand windows. All three were under low load
(1-min loadavg 71–127) and all three are the fastest steps of the whole
campaign:

| Variant | Configuration | Attempt | Step | Host |
|---|---|---|---|---|
| Baseline | 26-series / iOS 18 | 3 | 2m13s | 5-core / 14 GB, load 71 |
| Device | 26-series / iOS 18 | 2 | 2m25s | 5-core / 14 GB, load 75 |
| Device | 26-series / iOS latest | 3 | 2m26s | 5-core / 14 GB, load 127 |

The device variant drew that faster machine twice. Excluding the 3-core
measurements only, the device variant is **not faster in any
configuration**: 26/18 7m08s vs 5m27s (−24%, n=2 each), 26/latest 8m10s
vs 8m44s (+7%, n=4 vs 2), 27/latest 8m26s vs 8m35s (+2%, n=4 vs 3). The
−36%/−22% medians in the table above are the luck of the machine draw, not
a device-generation effect.

Host context (1-minute loadavg on the standard 3-core VM, settle sampler):
baseline peak 530 / median 283 (16 samples), device peak 624 / median 331
(15 samples) — 24–208× the 3 available cores while the simulator
settles, exactly the #235 mechanism. The step total tracks the load, not
the device generation: the same step ran from 2m13s (load 71, 5-core
machine) to 12m15s (load 595) in this campaign.

Phase breakdown inside the step (median, all measurements of a variant):

| Phase | Baseline (n=11) | Device (n=9) |
|---|---|---|
| `simctl bootstatus` (the settle wait) | 2m44s (0m34s..4m13s) | 1m39s (0m33s..6m00s) |
| `uninstall previous app` | 0m44s (0m02s..2m14s) | 1m04s (0m03s..3m02s) |
| `install app` | 0m17s (0m09s..1m07s) | 0m17s (0m09s..0m58s) |
| `wait for result` | 0m14s (0m07s..2m52s) | 0m12s (0m05s..0m38s) |
| Step total | 8m09s (2m13s..10m37s) | 6m22s (2m25s..12m15s) |

A newer generation does settle faster on median (−41% on `bootstatus`),
but the ranges overlap (0m34s..4m13s vs 0m33s..6m00s) and the offsetting
phases plus pool load leave the whole step without a consistent
direction.

## Decision

The adoption rule (plan AC3 for #256): the device change is adopted only
if it shortens the step in **every** configuration over at least 3 runs
each. The 27-series / iOS latest configuration is not shorter (+2%, inside
a 5m49s..12m15s spread), and with the 3-core-only subset no configuration
is shorter → **not adopted**. The pull request that lands carries this
record only. If the settle phase itself becomes a target, the
newest-generation preference (draft #314, closed with this record) is the
starting point: its `bootstatus` median was 1m39s against 2m44s.

## Runner cost

| Runner | Spec | Rate | Notes |
|---|---|---|---|
| Standard arm64 (`macos-latest`, `macos-26`, `xcode-27`) | M1, 3 cores, 7 GB | free and unlimited on public repos; $0.062/min on private | the current lanes |
| XLarge (`macos-latest-xlarge`, `macos-26-xlarge`, `xcode-27-xlarge`) | M2 Pro, 5 cores, 14 GB | $0.102/min, billed from the first minute on public repositories too | requires the organization to be on GitHub Team or Enterprise Cloud, a credit card on file, and a spending limit > 0; **not available to this repository today** |
| Large (`macos-latest-large`, `macos-26-large`) | Intel, 12 cores, 30 GB | $0.077/min | Intel cannot run the arm64 iOS simulator slice — not a candidate |

The repository is public, so the standard lanes cost $0.00/min; the
XLarge would cost $0.102/min from the first minute. At the measured
median step, the three Apple jobs of a run total ≈ 22 min ≈ **$2.30 per
run** at the same time, and the XLarge would have to be ≥39% faster
(≤ 61% of the standard time) just to cost no more than a *private*
standard run — against $0 here, every minute is net spend. Per pull
request (several CI runs) that is roughly $5–20. Adoption is the owner's
cost decision; if it is approved, draft #313 is ready (and `release.yml`
is out of scope for it, per the plan).
