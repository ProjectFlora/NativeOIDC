# Contributing

This document is the repository's branch-management policy: how work
branches are named, started, kept, and removed, and where the release and
CI rules live. It applies to every contribution, human or agent.

## Branches and pull requests

The repository follows GitHub Flow:

- Start ordinary work from the latest upstream `main`.
- Do the work on a short-lived branch.
- Open a pull request back to `main`. The PR carries the maintainer review
  and the required CI checks; the maintainer merges. Required CI selects
  only the jobs a change can affect (see
  [CI job selection](docs/ci-job-selection.md)).
- Delete the branch once its PR merges (see "Branch lifetime" below).

Do not push directly to `main` and do not branch from a release tag or
another in-flight branch unless the work genuinely belongs there; `main`
is the only base for ordinary work.

## Branch naming

Branch names are English and kebab-case, and they say what the branch is
for:

| Work | Name | Example |
| --- | --- | --- |
| Tracked work (an issue drives it) | `issue-{number}-{short-description}` | `issue-403-windows-validation-order` |
| Release preparation | `release/vX.Y.Z` | `release/v1.0.1` |

- The `issue-` form is the standard for tracked work. The agent issue
  workflow creates and matches these branches (`docs/agent-workflows/`,
  e.g. the naming rule in `phase-implement.md` and the `issue-{number}-*`
  branch matching for stalled-work recovery), and every branch created by
  an agent run follows it.
- `release/vX.Y.Z` is a short-lived exception for a release preparation PR
  (version, changelog, and docs updates); see the
  [release procedure](docs/releasing.md). It is deleted after the PR
  merges, like any other branch.
- A future `maint/X.Y` form for maintenance branches is described in
  [maintenance branches](docs/releasing.md#maintenance-branches).
- A possible future switch of ordinary branches to a `feature/` prefix is
  tracked in #411 and is not the current convention; until that issue
  decides otherwise, the names above are the standard.

## Branches and worktrees

The branch is the shared unit of work; a worktree is only a local checkout
convenience that lets several branches be worked on at once (agent runs
work in worktrees for this reason). Rules:

- Create the branch when the work starts, from the latest `main`, and push
  it as soon as it carries a commit: pushed commits are the record a later
  run or another contributor resumes from.
- Reuse the branch while its work is open. A resumed agent run continues
  on its existing `issue-{number}-*` branch instead of starting a new one.
- One branch per concern: do not stack unrelated changes on a branch that
  already has an open PR.

## Branch lifetime

Delete a branch when its PR merges, and also when its PR closes without
merging or its work is abandoned. GitHub offers to delete the head branch
after a merge; do it. A merged branch left behind is stale within days:
`main` moves, and the branch becomes a wrong base for the next attempt.
Never keep a merged branch "just in case" — the commits live on in `main`.

## Where the rules live

- [Release procedure](docs/releasing.md): the release sequence, candidate
  validation, publication, verification, recovery from a failed run, and
  maintenance branches.
- [CI job selection](docs/ci-job-selection.md): which CI jobs run for which
  changes.
- [Agent workflows](docs/agent-workflows/issue-to-pr.md): how agent runs
  take an issue from plan to PR, including the claim, pause, and handoff
  rules; `AGENTS.md` points agents here.

When a rule changes, change it in the document that owns it and update any
cross-reference, so there is never two answers to the same question.