#!/usr/bin/env python3
"""Re-run a CI run once when it failed only because no runner was acquired.

GitHub cancels a job that no hosted runner picks up within about 15
minutes, with the annotation NOT_ACQUIRED below. The aggregate checks then
fail although nothing was tested. This script decides whether a completed
`CI` run failed only that way and, if so, re-runs its failed jobs in the
same run (same commit, same required checks). The rule, the measurements
behind it, and the other cancellation classes are in
docs/ci-simulator-performance.md ("Runner allocation").

  ci_runner_retry.py --repo OWNER/REPO --run-id ID [--dry-run]

It reads the run through `gh api` (GH_TOKEN), writes the decision to
stdout and GITHUB_STEP_SUMMARY, and posts `rerun-failed-jobs` only when
the decision is to retry and --dry-run is not given.
"""

import argparse
import json
import os
import subprocess
import sys
from urllib.parse import quote

NOT_ACQUIRED = "was not acquired by Runner"
# Jobs that only collect other jobs' results: they fail whenever a job they
# need was cancelled, so their failure says nothing on its own.
AGGREGATE_JOBS = frozenset({"CI result", "Apple validation"})
EVENTS = frozenset({"push", "pull_request"})


def not_acquired(job, annotations):
    """True when the job was cancelled before any runner took it, by GitHub's
    runner acquisition timeout (not by concurrency or by hand)."""
    return (
        job.get("conclusion") == "cancelled"
        and not job.get("runner_name")
        and any(NOT_ACQUIRED in message for message in annotations.get(job["id"], ()))
    )


def decide(run, jobs, annotations, newest_run_id):
    """Return (retry, reason) for a completed workflow run.

    run: the workflow run object; jobs: the jobs of its latest attempt;
    annotations: {job id: [annotation messages]} for cancelled jobs without
    a runner; newest_run_id: the newest run of the same workflow for the
    same event, head repository and head branch.
    """
    if run.get("event") not in EVENTS:
        return False, f"event {run.get('event')!r} is not push or pull_request"
    if run.get("conclusion") != "failure":
        return False, f"run concluded {run.get('conclusion')!r}, not 'failure'"
    if run.get("run_attempt") != 1:
        return False, f"attempt {run.get('run_attempt')} is not the first; only one automatic retry per run"
    if newest_run_id != run["id"]:
        return False, f"superseded by run {newest_run_id}"
    stuck = [job for job in jobs if not_acquired(job, annotations)]
    if not stuck:
        return False, "no job was cancelled for lack of a runner"
    stuck_ids = {job["id"] for job in stuck}
    others = [
        job for job in jobs
        if job["id"] not in stuck_ids
        and job.get("conclusion") not in ("success", "skipped")
        and job["name"] not in AGGREGATE_JOBS
    ]
    if others:
        listed = ", ".join(f"{job['name']} ({job.get('conclusion') or job.get('status')})" for job in others)
        return False, f"other jobs did not pass: {listed}"
    listed = ", ".join(job["name"] for job in stuck)
    return True, f"no runner acquired for: {listed}"


def gh_api(path, method="GET"):
    out = subprocess.run(
        ["gh", "api", "--method", method, path],
        check=True, capture_output=True, text=True, encoding="utf-8",
    ).stdout
    return json.loads(out) if out.strip() else None


def newest_run_id(repo, run):
    """The newest run of the same workflow, event, head repository and branch."""
    runs = gh_api(
        f"repos/{repo}/actions/workflows/{run['workflow_id']}/runs"
        f"?event={quote(run['event'], safe='')}&branch={quote(run['head_branch'], safe='')}&per_page=50"
    )["workflow_runs"]
    head_repo = (run.get("head_repository") or {}).get("full_name")
    same = [r for r in runs if (r.get("head_repository") or {}).get("full_name") == head_repo]
    if not same:
        return run["id"]
    return max(same, key=lambda r: r["run_number"])["id"]


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", required=True)
    parser.add_argument("--run-id", required=True, type=int)
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args(argv)

    run = gh_api(f"repos/{args.repo}/actions/runs/{args.run_id}")
    jobs = gh_api(f"repos/{args.repo}/actions/runs/{args.run_id}/jobs?filter=latest&per_page=100")["jobs"]
    annotations = {
        job["id"]: [a.get("message", "") for a in gh_api(f"repos/{args.repo}/check-runs/{job['id']}/annotations")]
        for job in jobs
        if job.get("conclusion") == "cancelled" and not job.get("runner_name")
    }
    retry, reason = decide(run, jobs, annotations, newest_run_id(args.repo, run))

    action = "re-running failed jobs" if retry else "no retry"
    if retry and args.dry_run:
        action = "would re-run failed jobs (dry run)"
    line = f"Run {run['id']} attempt {run.get('run_attempt')} ({run.get('event')}, {run.get('head_sha', '')[:7]}): {action}: {reason}"
    print(line)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as f:
            f.write(f"### Runner acquisition retry\n\n[Run {run['id']}]({run.get('html_url', '')}): {action}: {reason}\n")
    if retry and not args.dry_run:
        gh_api(f"repos/{args.repo}/actions/runs/{run['id']}/rerun-failed-jobs", method="POST")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
