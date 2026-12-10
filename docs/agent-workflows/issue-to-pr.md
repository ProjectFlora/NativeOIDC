# Issue Workflow (Issue → Pull Request → Ready to Merge)

This is the entry point for handling development work based on a GitHub Issue. It defines the execution modes, the phases, and how scheduled runs choose their work. Read [common-rules.md](common-rules.md) before any phase.

## Execution modes

- **Manual mode**: I specify the issue or PR number. Ask questions in this session and wait for my answer.
- **Scheduled mode**: Started by an Orca automation. Pick the target yourself; post questions as Issue comments and end the run.

If the request does not explicitly say "scheduled mode", treat it as manual mode.

If the request names no issue or PR number, do not ask for one: choose the target yourself, following "Choosing a target" below. In manual mode, still ask questions and report in this session.

## Phases

The work is split into three phases, so that each can run in its own session, with its own model.

| Phase | Steps | File | Output for the next phase |
|---|---|---|---|
| `plan` | 1–2: understand the issue, decide the approach | [phase-plan.md](phase-plan.md) | A plan comment on the issue |
| `implement` | 3–5: implement, self-review, open the PR | [phase-implement.md](phase-implement.md) | A PR labeled `agent-pr` |
| `pr` | 6–7: handle CI and reviews, final report | [phase-pr.md](phase-pr.md) | A final report |

Read only the files for the phases you run, plus [common-rules.md](common-rules.md).

### Which phases to run

The request names the phases with `Phases: {list}`. Without it, run all phases (`Phases: all`).

- Manual mode examples:
  - `Follow docs/agent-workflows/issue-to-pr.md for Issue #{number}.` → all phases, in order
  - `Phases: plan. Follow docs/agent-workflows/issue-to-pr.md for Issue #{number}.`
  - `Phases: implement. Follow docs/agent-workflows/issue-to-pr.md for Issue #{number}.`
  - `Phases: pr. Follow docs/agent-workflows/issue-to-pr.md for PR #{number}.`
- Scheduled mode examples (one automation per line, each may use a different model):
  - `Scheduled mode. Follow docs/agent-workflows/issue-to-pr.md.` → all phases
  - `Scheduled mode. Phases: plan. Follow docs/agent-workflows/issue-to-pr.md.`
  - `Scheduled mode. Phases: implement. Follow docs/agent-workflows/issue-to-pr.md.`
  - `Scheduled mode. Phases: pr. Follow docs/agent-workflows/issue-to-pr.md.`

### Target order (scheduled mode)

An automation can set the order in which "Choosing a target" checks its lines, with `Order: {list}` in its prompt:

- `Scheduled mode. Order: priority, ready, pr, implement, plan. Follow docs/agent-workflows/issue-to-pr.md.`

| Token | Meaning |
|---|---|
| `pr` | Lines 0 and 1 of "Choosing a target" (reported PRs that regressed, PRs in progress) |
| `stalled` | Line 2 (stalled work) |
| `implement` | Line 3 (`agent-implement`) |
| `ready` | Line 4 (`agent-ready`, end-to-end) |
| `plan` | Line 5 (`agent-plan`) |
| `priority` | Not a line. As the first token, it makes the issue's Priority the first sort key across all lines (see below) |

- Without `Order:`, the order is `pr, stalled, implement, ready, plan`, the line order below
- Line tokens left out of the list follow the listed ones, in that default order
- `Phases:` still applies: lines for phases this run does not handle are skipped, whatever the order says
- State the order you used in the first message of the run (manual mode) or in the claim comment (scheduled mode)

**Priority** is the `Priority` issue field (a GitHub issue field on the issue itself, not a GitHub Projects field; see "How to retrieve results" in [common-rules.md](common-rules.md)), ranked `Urgent` > `High` > `Medium` > `Low` > not set. A PR takes the Priority of its linked issue.

- Within any line, pick the candidate with the highest Priority, and among equal Priorities the oldest. Where a line below says "the oldest", read it this way
- With `priority` as the first token of `Order:`, collect the candidates of every line this run handles, then pick the one with the highest Priority. Among equal Priorities, the line order given by the rest of the list decides, then the oldest
- If the Priority field cannot be retrieved (see "Verification Rules" in [common-rules.md](common-rules.md)), treat every candidate as "not set", so that the line order alone decides, and say so where you state the order

### Priority and Effort filters (scheduled mode)

An automation can limit itself to some values of the issue's `Priority` and `Effort` issue fields (on the issue itself, not in GitHub Projects), so that automations with different models share the work:

| Filter | Values (`none` = field not set) | Applies to |
|---|---|---|
| `Priorities: {list}` | `Urgent`, `High`, `Medium`, `Low`, `none` | Every line of "Choosing a target" |
| `Efforts: {list}` | `Very High`, `High`, `Medium`, `Low`, `Very Low`, `none` | Every line, unless `Implement efforts:` replaces it |
| `Implement efforts: {list}` | Same as `Efforts:` | Replaces `Efforts:` on the implement-only lines: stalled work resumed in the implement phase, and the implement phase (`agent-implement`). Without it, those lines use `Efforts:` |

End-to-end issues (`agent-ready`) are planned and implemented in one run, so their line uses `Efforts:`, not `Implement efforts:`.

Example: Claude takes Urgent and High work and every issue with Very High effort; a larger model takes the rest, except the implementation of Low and Very Low effort, which goes to a lighter model:

| Automation | Example prompt |
|---|---|
| Claude, Urgent and High | `Scheduled mode. Priorities: Urgent, High. Order: priority, ready, pr, implement, plan. Follow docs/agent-workflows/issue-to-pr.md.` |
| Claude, Very High effort | `Scheduled mode. Priorities: Medium, Low, none. Efforts: Very High. Follow docs/agent-workflows/issue-to-pr.md.` |
| Larger model, everything else | `Scheduled mode. Priorities: Medium, Low, none. Efforts: High, Medium, Low, Very Low, none. Implement efforts: High, Medium, none. Follow docs/agent-workflows/issue-to-pr.md.` |
| Lighter model, small implementations | `Scheduled mode. Phases: implement. Priorities: Medium, Low, none. Efforts: Low, Very Low. Follow docs/agent-workflows/issue-to-pr.md.` |

- A candidate must match every filter that applies to its line; candidates outside any of them are skipped. A PR uses its linked issue's values
- Together, the automations must cover every combination of Priority and Effort, `none` included, on every line. A combination no automation covers is never picked up. In particular, an automation limited to `Phases: implement` cannot take end-to-end issues, so another automation must cover them with the same values
- If a field that a filter uses cannot be retrieved, do not guess: handle nothing in this run, and say so in the run's output. Work must not go to the wrong automation
- The filters are checked when choosing a target. A run that already holds a claim finishes its phase even if a value changes; the next phase goes to the automation that matches the new values
- I may set or change Effort at any time, for example when creating the issue or when approving the plan; the plan's "Effort estimate" (see [phase-plan.md](phase-plan.md)) can help when it is not set yet. Agents do not change the field

### Precheck (scheduled mode)

Set the automation's precheck to `scripts/agent-precheck.sh` with the same phases and filters as its prompt. It skips the run when there is clearly no matching work, among the issues whose Priority and Effort pass the filters: no issue to start, no agent PR in the PR phase (its linked issue labeled `agent-in-progress`, or `agent-ready` for a legacy pause; see "Pauses posted before the phase split"), no other agent PR with failing checks, conflicts, or new activity, no reported PR that regressed, and no stalled issue.

The precheck errs toward starting the run: a run that finds nothing to do is acceptable, but a run must never be skipped while work is waiting. It checks only what is cheap to read, and leaves the full rules (handled feedback IDs, the final-report criteria) to the run. A PR in the PR phase therefore starts the run, even while it waits for CI or a review, unless another run holds an active claim on its issue (see "Claiming an issue", item 8); a claim that cannot be read never skips the run.

| Prompt | Precheck option |
|---|---|
| `Phases: plan, pr` | `--phases plan,pr` (omit for all phases) |
| `Priorities: Medium, Low, none` | `--priorities "Medium,Low,none"` |
| `Efforts: High, Medium, Low, Very Low, none` | `--efforts "High,Medium,Low,Very Low,none"` |
| `Implement efforts: High, Medium, none` | `--implement-efforts "High,Medium,none"` |

The precheck applies the filters the way "Priority and Effort filters" describes (a PR uses its linked issue's values; stalled work passes if either Effort filter matches). An option left out accepts every value, so a precheck that is broader than its prompt only starts runs that end without work, while a narrower one would leave work waiting. If the issue fields cannot be read, the precheck lets the run start, so that the run can report the problem.

### Flows

Each issue follows one of two flows. In scheduled mode, its label decides which.

- **End-to-end flow** (`agent-ready`): plan and implement in one run, without waiting for my approval of the plan. The plan comment is still posted as a record
- **Split flow** (`agent-plan`): post the plan and stop. I approve it before implementation starts

In manual mode, the flow follows the phases I request: all phases is end-to-end, and a single phase is one step of a split flow.

---

## Scheduled Mode Rules

### Labels

| Label | Set by | Meaning |
|---|---|---|
| `agent-ready` | Me | End-to-end flow: start or resume the work |
| `agent-plan` | Me | Split flow: start or resume the plan phase |
| `agent-plan-review` | Agent | Split flow: the plan is posted and waits for my approval |
| `agent-implement` | Me | Split flow: the plan is approved; start or resume the implement phase |
| `agent-in-progress` | Agent | The agent is working on it, or its PR is in the PR phase |
| `agent-needs-input` | Agent | Waiting for my answer or decision |
| `agent-done` | Agent | Ready to merge (waiting for my merge) |
| `agent-pr` | Agent | PR created by the agent (applied to PRs) |

### Transitions

| When | Who | Issue label change |
|---|---|---|
| Starting or resuming work | Agent | `agent-ready`, `agent-plan`, or `agent-implement` → `agent-in-progress` |
| Plan posted (split flow) | Agent | `agent-in-progress` → `agent-plan-review` |
| Approving the plan | Me | `agent-plan-review` → `agent-implement` |
| Asking for a revised plan | Me | Comment on the issue, then `agent-plan-review` → `agent-plan` |
| PR opened | Agent | Stays `agent-in-progress` (the PR phase takes over) |
| Pausing for input | Agent | `agent-in-progress` → `agent-needs-input` |
| After answering | Me | `agent-needs-input` → the `resume-label` in the pause comment |
| Final report | Agent | `agent-in-progress` → `agent-done` |
| A reported PR no longer meets the final-report criteria | Agent | `agent-done` → `agent-in-progress` (see "Rechecking reported PRs") |
| Asking for more work after the report | Me | Comment on the PR or the issue, then `agent-done` → `agent-in-progress` (the PR phase picks it up) |

### Choosing a target (handle only one per run)
Check the following lines in the target order (see "Target order" above; by default, the order of the numbers), skipping lines for phases this run does not handle, and handle the first match.

0. **Reported PR that regressed** (needs `pr`): see "Rechecking reported PRs" below
1. **PR phase** (needs `pr`): an open PR labeled `agent-pr` whose linked issue is labeled `agent-in-progress`, and that meets any of the following
   - The issue's last agent-marker comment (ignoring claim lifecycle comments; see [common-rules.md](common-rules.md)) is a `needs-input` marker with `phase=pr` for this PR. Decide from the label changes after that pause comment in the issue's timeline order, not from comments or timestamps (see "Pause or resume" under "Claiming an issue", item 7):
     - `agent-needs-input` was added after the pause comment: the pause completed, and the issue is `agent-in-progress` again because I resumed it. Resume, with or without a comment from me (a label change alone means "continue as is")
     - `agent-needs-input` was never added after the pause comment: the pause was interrupted before its label write. Finish it instead and do not resume, even if I commented in the meantime (the comment is read when I resume). This case takes precedence over every other condition of this line: none of them may resume an interrupted pause
   - The issue or the PR has a comment from me posted after your last agent-marker post on either of them, ignoring claim lifecycle comments (for example, more work requested after the final report)
   - Has unhandled feedback (including new replies on threads you already replied to)
   - Has failing CI
   - Has conflicts with the base branch
   - Meets the final-report criteria (step 7)
   → Follow [phase-pr.md](phase-pr.md) from step 6 (or go to step 7 if only the last condition applies)
2. **Stalled work** (needs `plan` or `implement`, as below): the oldest open issue labeled `agent-in-progress` that has no open PR, and whose claim has expired or whose handoff is unfinished (both defined below)
   - Expired: the latest claim (see "Claiming an issue": the newest claim that won) is marked `claim-won`, not released, and has an `until` in the past, and the latest agent activity (agent-marker comment or commit on its issue branch `issue-{number}-*`) is either before that `until` or more than 2 hours old. Activity just after the deadline only delays recovery by up to 2 hours; it never blocks it
   - An issue with no claim comment (started before claims existed), or with no claim that won (all withdrawn or unmarked), is stalled when its last agent activity is more than 2 hours old
   - **Unfinished handoff**: a run posted its handoff but its label write never happened. The issue's timeline, not the claims, decides whether the label was written: read every page, as in "Pause or resume" under item 7 of "Claiming an issue", and look only at the label entries after the handoff in timeline order. If the order cannot be established, change nothing and report it. A handoff is **settled** when a `labeled` entry for any `agent-` label other than `agent-in-progress` follows it: either its own label (the handoff finished) or a later one (I moved the issue on, for example by approving or resuming it, so the handoff is superseded). Check these first, before any phase recovery below, and if one applies, finish the handoff and end without resuming any phase:
     - The latest `needs-input` pause comment from an agent is not settled (no `agent-needs-input` entry, nor any other such label, after it): change the label to `agent-needs-input`
     - The latest plan comment has `flow=split` and is not settled (a split plan is always followed by `agent-plan-review`, and an approval adds `agent-implement`): change the label to `agent-plan-review`
     - A claim released with a `next-label` other than `agent-in-progress` (a release written before its label, under the earlier order of item 6) is not settled after its claim comment: change the label to that `next-label`
     - Because a label write leaves an entry after the handoff, a handoff that was already finished is never finished again, even after I resume the issue. Because my own label changes settle it too, a handoff I have already moved past is never replayed over my decision. No claim, pause, or release posted later can hide a pending one, and the finisher does not need to find or edit the claim of the run that posted it
   - **Finishing a handoff** (any case above): claim the issue as usual. After revalidating, mark the claim `claim-won` as the first write, apply the label-write guard (item 4) right before the label write, change the label, and only then release the claim with `next-label` set to the label now set. Like item 7 of "Claiming an issue", the finisher keeps its claim active through the label write, so no other run can finish the same handoff meanwhile. It edits no other claim
     - A finisher that stops before its label write leaves an active `claim-won` claim. Other runs lose to it until it expires; then the handoff still has no label entry after it, so the next run finishes it. A finisher that stops after the label write leaves the label already right; its claim simply expires
     - The finisher's claim takes `phase` and `flow` from what it finishes, not from another claim (a released claim keeps neither): for a pause, `phase` from the pause marker and `flow` from its `resume-label` (`agent-ready`: end-to-end; `agent-plan` or `agent-implement`: split; `agent-in-progress`: the `flow` of the latest plan comment, or split if none records one); for a split plan or `next-label=agent-plan-review`, `phase=plan` and `flow=split`, since only a split-flow plan is handed over for review. Because the unfinished-handoff checks come before the table below, an expired finisher's `phase=plan` claim is never read as a plan that still needs writing
   - Decide what to resume from the expired claim's `phase` and `flow` (see "Reading plan comments" in [common-rules.md](common-rules.md) for which plan counts):
     | Expired claim | Plan posted after that claim? | Resume |
     |---|---|---|
     | `phase=plan`, `flow=split` | Yes | The plan was not handed over. Change the label to `agent-plan-review` and end; no approval exists yet |
     | `phase=plan`, `flow=split` | No | Plan phase again (needs `plan`) |
     | `phase=plan`, `flow=end-to-end` | Yes | Implement phase (needs `implement`) |
     | `phase=plan`, `flow=end-to-end` | No | Plan phase again (needs `plan`), then implement |
     | `phase=implement` (either flow) | — | Implement phase (needs `implement`), continuing on the existing issue branch. The implement claim itself shows that the plan was approved (split) or did not need approval (end-to-end) |
     | No claim (started before claims existed), or no claim that won (all withdrawn or unmarked) | — | If the issue has a plan, its approval is unknown: change the label to `agent-plan-review` and end. Otherwise, plan phase as the split flow (needs `plan`) |
   - Before resuming, claim the issue (see "Claiming an issue" below) with the same `flow`, and say in the claim comment that the earlier run stalled and you are resuming it
3. **Implement phase** (needs `implement`): the oldest open issue labeled `agent-implement`
   → Follow [phase-implement.md](phase-implement.md)
4. **End-to-end issue** (needs `plan` and `implement`): the oldest open issue labeled `agent-ready`
   - If it has no agent-marker comment: follow [phase-plan.md](phase-plan.md), then [phase-implement.md](phase-implement.md)
   - If its last agent-marker comment (ignoring claim lifecycle comments) is a `needs-input` marker: resume from its `phase` and `step`, continuing its `pr` if one is recorded
   - Otherwise, if it has a linked open `agent-pr`: change the label to `agent-in-progress` and end the run, so that the PR phase picks it up
   - Otherwise: resume from the plan phase, reusing the latest plan comment unless my later comments ask for changes
5. **Plan phase** (needs `plan`): the oldest open issue labeled `agent-plan`
   → Follow [phase-plan.md](phase-plan.md)

If nothing matches, end without doing anything.

### Rechecking reported PRs
A final report can stop being true before I merge: a review arrives late, CI starts failing after `main` moves, or a conflict appears. A run with `pr` checks open PRs labeled `agent-pr` whose linked issue is labeled `agent-done`, by Priority and then oldest first (see "Target order").

- Retrieve the PR state according to "Verification Rules" in [common-rules.md](common-rules.md), and compare it with the final-report criteria (step 7 in [phase-pr.md](phase-pr.md))
- The PR has **regressed** if any of the following is true:
  - A check on the current head failed
  - There is unhandled feedback, or an unresolved Orca Bot thread
  - It conflicts with the base branch
  - The head SHA differs from the `head` of the latest final report (see "Markers you write" in [common-rules.md](common-rules.md)), or no final-report comment can be found (the PR changed after the report)
- Checks still pending are not a regression. Leave the PR for a later run
- If the PR regressed:
  1. Post a PR comment (with an agent marker) listing what no longer holds, with the retrieved evidence
  2. Change the issue label from `agent-done` to `agent-in-progress`
  3. Continue with [phase-pr.md](phase-pr.md) from step 6 in the same run, and post a new final report when the criteria hold again
- If a result cannot be retrieved, change no label. Post a PR comment saying what could not be confirmed, unless you already posted the same note for the same head SHA
- If nothing regressed, change nothing and continue with line 1 of "Choosing a target"

When resuming any issue, read the comments posted after your last agent-marker comment, ignoring claim lifecycle comments (see [common-rules.md](common-rules.md)). Only comments identified as "Me" (see "Post Markers" in [common-rules.md](common-rules.md)) count as my answers or instructions. If there is none, treat the label change itself as "continue as is".

Whenever you start working on a chosen issue, claim it first (see "Claiming an issue" below), and change its label to `agent-in-progress` only after your claim wins and is marked `claim-won`. A run that stops between the two leaves the issue on its previous label with an active claim, which a later run handles normally once the claim expires. Because the new claim is marked won before the label changes, it is always the latest claim once the label is `agent-in-progress`, so a claim released by an earlier phase is never mistaken for an unfinished handoff.

### Claiming an issue
A claim keeps two runs from working on the same issue, and tells later runs whether the worker is still active. Plan, implement, and PR work in scheduled mode always runs under a claim, posted on the issue (for PR work, the issue the PR closes).

**The latest claim** is the claim comment with the newest creation time among those that won: marked `claim-won` or `claim-released` (see "Post Markers" in [common-rules.md](common-rules.md)). A claim still marked plain `claim` never acted on the issue: either it lost and its run stopped before withdrawing, or it won and its run stopped before its first write. Such unmarked claims, and withdrawn claims, are ignored by every rule that looks at the latest claim (stalled work, unfinished handoffs, and the flow to keep), so a run that stops before acting can never hide the claim, pause, or release of a run that did act. Unmarked claims still take part in the election in item 2 until they expire, because a run that just posted its claim cannot be told apart from one that stopped; a stopped one only delays other runs, by at most 2 hours.

1. Post an issue comment starting with the claim marker (see "Post Markers" in [common-rules.md](common-rules.md)), with `until` set to 2 hours from now and the issue's `flow`
2. Read the issue comments again. Among the **active** claims (marked `claim` or `claim-won`, so not withdrawn or released, and `until` not yet past), the one with the smallest comment ID wins
3. If yours did not win, edit it to start with `<!-- agent-workflow:claim-withdrawn -->`, do no work on this issue, and continue with the next line of "Choosing a target"
   - If yours won, **revalidate before your first write**, then **record the win** as that first write: edit your claim's first line from `<!-- agent-workflow:claim …` to `<!-- agent-workflow:claim-won …`, keeping every field, before any label change, comment, commit, or other edit. This includes a run that only finishes a handoff (see "Finishing a handoff" under "Stalled work"). A claim that withdraws (below) is never marked won. Everything you decided before the claim may be stale: another run may have finished the work, or I may have changed the label or answered in between. Read the issue's labels and comments, the PR state, and (for a PR pause) every page of the timeline again, and decide the target line and the action again from that fresh state. Only then mark the win and write anything else
     - Leave your own claim out of every claim-based condition while revalidating (stalled work, unfinished handoffs, and active claims of other runs). Judge those by the claims and agent activity that existed before your claim, as when you selected the target; your claim only establishes that you own the issue now. Labels, comments, the PR state, and the timeline are read fresh
     - Count the claims for the cross-run part of the "Repetition Limit" in [common-rules.md](common-rules.md) here, with your own claim left out. Only count now; do not write anything yet
   - If the issue no longer qualifies for the line you chose, or the action is now different (for example, a pause you saw as interrupted was completed by another run and then resumed by me), do not apply the old decision: **withdraw** your claim (edit it to start with `<!-- agent-workflow:claim-withdrawn -->`), change nothing else, and continue with the next line of "Choosing a target". Withdraw rather than release: a claim that did no work must not hide the earlier claims that a later run needs (for example, an expired claim that marks stalled work)
   - **Repetition limit**: only after the checks above, apply the count. All of these must hold: your claim won and is not withdrawn, its `until` is still in the future (check step 4 now), and the freshly decided action is to start or resume phase work. Finishing an interrupted pause or handoff, and withdrawing, follow their own procedures instead. If all hold and the limit is reached, change the label to `agent-in-progress` as usual for the line, then pause under your claim instead of starting the phase work
4. If you find that your own claim's `until` has already passed, do not renew it: an expired claim belongs to scheduled recovery. Stop writing to the issue and its branch, leave the expired claim as it is, and end the run. A later run resumes from what was pushed. (If you must keep working in the same run, post a fresh claim with a new `run` id and compete under step 2 like any other run; never revive the expired one)
   - **Label-write guard**: a handoff label write (items 6 and 7, and "Finishing a handoff" under "Stalled work") is made only while at least 30 minutes remain before your claim's `until`, and only while I have not moved the issue on. Right before the write, read the claim, the issue's current labels, and every page of the timeline after the handoff (your own handoff comment, or the one you are finishing):
     - **Final report**: the report is a PR comment, so it has no place on the issue's timeline. For the `agent-done` write, read the timeline after your own claim comment on the issue instead (its `commented` entry, found by its comment ID). The claim comment precedes the report, and you revalidated the issue after it (item 3), so a label entry after it is one that was made during your run. Your own label write before the report, `agent-done` → `agent-in-progress` when a reported PR regressed, adds only `agent-in-progress`, which the checks below ignore. If your claim comment is not in the timeline, the order cannot be established, as below
     - If less than 30 minutes remain, do not write the label and do not renew the claim at that point: stop as above, and leave the handoff to recovery ("Unfinished handoff" under "Stalled work"). To keep the guard from stopping a normal handoff, renew `until` under item 5 before posting the handoff (the PR, the plan, the pause, or the final report)
     - If the issue is no longer labeled `agent-in-progress`, or the handoff is now settled (a `labeled` entry for an `agent-` label other than `agent-in-progress` follows it in timeline order; see "Unfinished handoff"), I changed the label after your revalidation, for example by approving a plan. Do not write the label: release your claim with `next-label` set to the `agent-` label now on the issue, and end. My label entry follows your claim comment, so this release is settled and is never finished later. If the timeline cannot be read completely, do not write the label either: leave the claim as it is and report it, as for any order that cannot be established
     - The re-read does not close every window: I can still change the label in the seconds between this read and the write, and GitHub has no conditional label write. Then the handoff label replaces my change, the issue stops on it, and I set my label again. Nothing is done twice
   - The margin does not cover every delay after the check. Another run can win only after the claim expires, so a stale write lands after another run's handoff only if at least 30 minutes pass between the check and the moment GitHub applies the write. That time can be spent either before the request is sent (the run is suspended or stalls between its check and dispatching the request) or after it (the request is still in flight). Either way the request itself may then succeed in milliseconds, so a request timeout alone does not close the case. That case is the **residual race**: GitHub has no conditional label write, so a lease cannot exclude it completely. If it happens, the issue ends up on the handoff label again after I resumed it (for example, `agent-needs-input` again), which stops the work rather than duplicating it; I resume it again. This residual race is **accepted**: I chose to accept it rather than add a mechanism that prevents the stale write ("decision: 1" in [#232](https://github.com/ProjectFlora/NativeOIDC/issues/232#issuecomment-7573906118), answering [the options](https://github.com/ProjectFlora/NativeOIDC/issues/232#issuecomment-7572794140)). It needs a stall of 30 minutes or more inside the few seconds between the check and the write, and its only effect is a stop I can see and undo
5. While you work, keep the claim alive: edit your claim comment (keeping `claim-won`) to move `until` to 2 hours from now after each pushed plan step (in the PR phase: after each push and after each batch of review replies), and before any action you expect to take more than 30 minutes. If one action may take longer than 2 hours, set `until` far enough to cover it
6. When your phase ends, hand the claim over in one of two ways:
   - **Release** it when the run ends the phase and stops working on the issue (PR opened, split-flow plan posted, or paused). Like item 7, keep the claim active through the label write, so that no other run can finish your handoff while you may still write the label yourself. Do the writes in this order:
     1. Post what the next step needs: the PR, the plan comment, or the pause comment
     2. Apply the label-write guard (item 4), then change the label (`agent-in-progress` stays when a PR was opened; otherwise `agent-plan-review` or `agent-needs-input`)
     3. Edit the claim to start with `<!-- agent-workflow:claim-released next-label={the label now set} -->`
     - A run that stops after step 1 leaves its `claim-won` claim active until it expires; then the handoff has no label entry after it, and a later run finishes it ("Unfinished handoff" under "Stalled work"). A run that stops after step 2 leaves the label already right; its claim simply expires, and the issue is either no longer `agent-in-progress` or has an open PR, so it is not stalled work
   - **Transfer** it when the same run continues into the next phase (end-to-end: plan, then implement): edit the same claim comment to the new `phase` and move `until` to 2 hours from now, keeping `claim-won`. Do not post a second claim
7. **PR phase**: a PR-phase run (lines 0 and 1 of "Choosing a target") claims the issue with `phase=pr` before any write to the PR or the issue, including the recheck of a reported PR, where it claims before changing the label from `agent-done`. Each PR-phase run handles what is available now and then stops, so it gives up its claim at the end of every run. Unlike item 6, it keeps the claim through the label write, so that no other run can act on the old label:
   1. Post what the run leaves: the final report, the pause comment, or nothing when more work comes later
   2. Change the label: `agent-done` (final report), `agent-needs-input` (paused), or leave `agent-in-progress`. Apply the label-write guard (item 4) right before a label change
   3. Edit the claim to start with `<!-- agent-workflow:claim-released next-label={the label now set} -->`. If the run only found CI or a review still pending and made no other write (no push, reply, comment, report, or label change), add `outcome=waited`: `<!-- agent-workflow:claim-released next-label=agent-in-progress outcome=waited -->`. Waiting runs do not count toward the "Repetition Limit" in [common-rules.md](common-rules.md)

   Recovery when the run stops between these writes (other runs skip the issue until the claim expires):
   - After step 1 of a pause, before step 2: the issue is still `agent-in-progress`, its last agent-marker comment (ignoring claim lifecycle comments) is the `phase=pr` pause, and no `agent-needs-input` label entry follows that comment in the issue's timeline order. Line 1 of "Choosing a target" treats this as an interrupted pause, never as a resume, even if I commented after the pause: claim the issue, set `agent-needs-input`, release the claim, and end

   **Pause or resume**: only the issue's label history tells an interrupted pause from a resume, because both leave the issue `agent-in-progress` after a `phase=pr` pause comment. Read the issue's **timeline**, every page, which lists comments and label changes in the order they happened (see "Issue timeline" in "How to retrieve results" in [common-rules.md](common-rules.md)):
   - Find the pause comment in the timeline by its comment ID (the `commented` entry with that `id`)
   - Look only at the label entries that come **after it in timeline order**. Do not compare `created_at`: it has one-second precision, and the pause comment and its label write often share the same second
   - If the timeline cannot be read completely, or the pause comment is not in it, the order cannot be established: do not resume and do not change the label. Report the ambiguity in the run's output and leave the issue as it is

   | Label entries after the pause comment, in timeline order | Meaning | Action |
   |---|---|---|
   | None for `agent-needs-input` | Interrupted before the label write | Finish the pause: set `agent-needs-input`, release, end |
   | `agent-needs-input` added, then removed (now `agent-in-progress`) | I resumed it, with or without a comment | Resume from step 6, reading my comments after the pause |
   | `agent-needs-input` added and still present | Waiting for me | Not a target |

   Examples: a pause comment and its `agent-needs-input` label in the same second, with the label on a later timeline page, then a label-only resume → resume; a pause comment with no `agent-needs-input` entry after it on any page → interrupted, finish the pause; run B sees an interrupted pause and stops before claiming, run A claims, finishes the pause, and releases, I resume with the label, then B wins its claim → B revalidates (item 3), finds `agent-needs-input` added and removed after the pause, so its action changed: B withdraws its claim without writing, and a later run resumes; nobody pauses the issue again. An implement claim expires with no PR, and run C selects the issue as stalled work, posts a fresh claim, and wins → C revalidates leaving its own claim out, still sees the expired implement claim as the latest one before it, and resumes implementing on the issue branch
   - After step 1 of a final report, before step 2: the issue is still `agent-in-progress`, and a later run finds the final-report criteria met and reports again; nothing is lost
   - After step 2, before step 3: the label is already right; the claim simply expires
8. Lines 0 and 1 of "Choosing a target" skip a PR whose issue has an active claim (not withdrawn, not released, and `until` not yet past) from another run. It is picked up again once that claim is released or expires

**Sequences to check** when changing these rules. In each, run A holds the issue with a won claim, and run B posts a later claim while A holds it, so B loses:
- **Withdrawn loser**: B withdraws. A pauses (pause comment, label, release). B's claim is ignored, A's release is the latest claim, and nothing resumes until I do
- **Interrupted loser**: B stops before withdrawing, so its claim stays plain `claim`. A pauses, then stops before its label write, so its claim stays `claim-won`. B's claim never won, so it is never the latest claim; and the pause has no `agent-needs-input` label entry after it in the timeline. Once A's claim and B's are no longer active, a later run finishes the pause instead of resuming any phase. The finisher takes `phase` and `flow` from the pause marker, not from A's or B's claim, and edits neither. While B's claim is active, it only makes later claimants lose
- **Interrupted winner**: a run wins, then stops before marking `claim-won`. It wrote nothing, its claim is ignored like a loser's, and the issue keeps its previous label for a later run
- **Interrupted finisher (pause)**: run C, finishing A's unfinished pause, marks its claim `claim-won`, then stops before the label write. Other runs lose to C's active claim. Once it expires, the pause still has no `agent-needs-input` label entry after it, so the next run finishes the pause again
- **Late finisher**: C stalls before its label write and its claim expires. D finishes the pause (label, release), and I resume the issue. C comes back and applies the label-write guard before the label write (item 4), finds less than 30 minutes left (or `until` passed), and stops, so the issue is not paused again. Any run that selects the issue later sees the `agent-needs-input` entry after the pause and does not finish it again
- **Stall after the guard**: C passes the guard with at least 30 minutes left and stalls before its label write lands, either before it sends the request or while the request is in flight. D can claim only after C's claim expires, so C's write is either applied before D acts (D then sees the label entry after the pause and does not finish it again) or is applied at least 30 minutes after C's check. Only the latter can put the issue back on `agent-needs-input` after D finished the pause and I resumed it: the accepted residual race of item 4
- **Interrupted finisher (plan review)**: a split-flow run posts its plan and stops before the label write. C marks its own claim `claim-won` with `phase=plan` and `flow=split`, and stops before the label write too. Once C's claim expires, the plan still has no `agent-plan-review` entry after it; the unfinished-handoff checks come before the expired-claim table, so the next run sets `agent-plan-review` instead of planning again
- **Superseded release**: an older run released with `next-label=agent-plan-review` (written before its label, under the earlier order) and stopped before the label write. I approve the plan anyway by setting `agent-implement`. An implement run claims, marks `claim-won`, sets `agent-in-progress`, and expires without a PR. My `agent-implement` entry follows the old release's claim comment, so that release is settled; the unfinished-handoff checks do not send the issue back for review, and the expired implement claim resumes implementation. The same holds for a pause or a split plan that I resumed or approved without its handoff label ever being written
- **Approval during finishing**: C revalidates an unfinished split-plan handoff, marks its claim `claim-won`, and is about to set `agent-plan-review`. Before its write, I approve the plan by setting `agent-implement`. C's label-write guard (item 4) re-reads the labels and the timeline, finds the issue no longer `agent-in-progress` and the plan settled by my `agent-implement` entry, so C does not write the label and releases with `next-label=agent-implement`. The implement phase picks the issue up. Only an approval in the seconds between C's re-read and its write can still be replaced, as item 4 notes
- **Change during a final report**: a PR-phase run E claims the issue, posts its final report on the PR, and is about to set `agent-done`. Before its write, I pause the issue by setting `agent-needs-input`. The report is not on the issue's timeline, so E's label-write guard (item 4) reads the timeline after E's claim comment, finds the issue no longer `agent-in-progress` and a `labeled` entry for `agent-needs-input` after the claim, so E does not write the label and releases with `next-label=agent-needs-input`. If nothing changed, E finds no such entry and sets `agent-done` as usual

### Pauses posted before the phase split
Older `needs-input` markers have only `step` and `pr`, without `phase` or `resume-label`. Those issues were all in the end-to-end flow, and I resume them with `agent-ready`. When a target's last agent-marker comment (ignoring claim lifecycle comments) is such a marker:

- Take the phase from the marker: `pr` recorded or `step` 6–7 → `pr`; `step` 3–5 → `implement`; `step` 1–2 → `plan`
- If the phase is `pr`: the PR phase handles it. A run with `pr` also treats an issue labeled `agent-ready` with such a marker as a "PR phase" target (line 1 above), and changes the label to `agent-in-progress` first
- Otherwise: handle it as an "End-to-end issue" (line 4 above), resuming from that phase and `step`
  - Older steps did not require a plan comment. If the phase is `implement` and the issue has no plan comment, first run [phase-plan.md](phase-plan.md) to record one, then continue with [phase-implement.md](phase-implement.md) in the same run. The plan must reflect work already pushed to the issue branch, if any, and say which steps are done
- New pauses always use the current marker format

### Ending each phase in scheduled mode

| Phase | Flow | End of run |
|---|---|---|
| `plan` | Split | Plan posted; label `agent-plan-review` |
| `plan` | End-to-end | Continue to `implement` in the same run |
| `implement` | Both | PR opened (label stays `agent-in-progress`) or paused; never end otherwise (see "How the phase ends" in [phase-implement.md](phase-implement.md)) |
| `pr` | Both | Handle what is available now and end the run; on the final report, label `agent-done` |

### Pausing for input
Use this both when you need a question or decision answered and when you stop early (for example, 3 failed fixes, a review that never arrives, or a plan that cannot be followed).

- Post an issue comment starting with the `needs-input` marker (see "Post Markers" in [common-rules.md](common-rules.md))
  - For a question: include the options with pros, cons, and a recommendation
  - For an early stop: describe the situation and what you need from me
  - End the comment with the line: ``To resume: reply here, then change the label to `{resume-label}`.``
- Choose `resume-label` by the phase that should pick the work up again and the flow of the issue:

| Phase to resume | End-to-end flow | Split flow |
|---|---|---|
| `plan` | `agent-ready` | `agent-plan` |
| `implement` | `agent-ready` | `agent-implement` |
| `pr` | `agent-in-progress` | `agent-in-progress` |

- The flow is given by the label this run took the issue from: `agent-ready` is end-to-end; `agent-plan` and `agent-implement` are split
  - A run that took the issue from `agent-in-progress` ("Stalled work") uses the `flow` of the latest claim (see "Claiming an issue") or the latest plan comment. If neither records a flow, use split, so that a plan approval is never skipped

- Change the label from `agent-in-progress` to `agent-needs-input` and end the run

---

If anything is unclear, stop and ask.
