# Phase: PR (Steps 6–7)

Handle CI results and review feedback on an agent PR until it is ready to merge, then report. Read [common-rules.md](common-rules.md) first.

## Before starting
- Read the PR, its linked issue, and the latest plan on the issue (see "Reading plan comments" in [common-rules.md](common-rules.md)), if there is one
- Retrieve the PR state according to "Verification Rules" in [common-rules.md](common-rules.md)
- When pausing for input in this phase (scheduled mode), use `phase=pr`, the PR number, and `resume-label=agent-in-progress`
- Scheduled mode: claim the issue with `phase=pr` before any write to the PR or the issue, keep the claim alive after each push and each batch of review replies, and hand off when the run ends (see "Claiming an issue" in [issue-to-pr.md](issue-to-pr.md), items 4–6). If another run holds an active claim on the issue, leave the PR alone

## 6. Handle CI and reviews
- Retrieve CI results and feedback according to "Verification Rules" in [common-rules.md](common-rules.md)
- If CI fails: identify the cause and fix it
- For each unhandled comment from me (see "Post Markers" in [common-rules.md](common-rules.md)), regardless of when it was posted:
  - Treat it as an instruction and follow it. If the intent is unclear, ask me (in scheduled mode, follow "Pausing for input" in [issue-to-pr.md](issue-to-pr.md))
  - Reply with what you changed, including the `Handled:` line. Resolve inline threads after replying, following "Before resolving a thread" in "Post Markers" in [common-rules.md](common-rules.md). For a review body or top-level PR comment, post the reply as a PR comment
- For each unhandled comment from Copilot or Orca Bot, regardless of when it was posted:
  - Do not accept it blindly; judge whether it is valid (reviewers are AI and may be wrong or excessive)
  - Valid: fix it and reply with what you changed. Resolve inline threads after replying, following "Before resolving a thread" in "Post Markers" in [common-rules.md](common-rules.md)
  - Not valid: do not change the code; reply with your reasoning. Leave inline threads unresolved (see the table in "Post Markers" in [common-rules.md](common-rules.md))
  - In every reply, include the `Handled:` line. For a review body or top-level PR comment, post the reply as a PR comment
  - Unsure: do not change the code; consult me
  - Copilot and Orca Bot contradict each other: do not change the code; consult me
  - If Orca Bot rejects your reasoning in the same thread twice, stop arguing and consult me
- After pushing fixes or replying, wait for re-review according to "Review Waiting Rules" below
- If fixing the same cause fails 3 times, stop and report the situation
  - Scheduled mode: follow "Pausing for input" in [issue-to-pr.md](issue-to-pr.md)

## 7. Final report (do not merge)
When all of the following are true, report without merging and end the work. Each condition must be confirmed with results you actually retrieved (see "Verification Rules" in [common-rules.md](common-rules.md)). If any condition could not be confirmed, it is not met.
- All CI checks pass on the current PR head
- At least one current-head approval qualifies under "Qualifying approval" below
- Every feedback comment is handled (its ID is listed on a `Handled:` line), including comments in resolved threads
- No unresolved inline threads remain, except Copilot threads whose latest comment is your "not fixed" reasoning
  - An unresolved Orca Bot thread always blocks the final report, even if you replied. Wait for Orca Bot to resolve it or reply
- No conflicts with the base branch (resolve them if there are any)

Report contents:
- Summary of the changes
- PR URL
- Feedback you did not apply, and why
  - List unresolved Copilot threads separately with their links, as "Needs your decision before merging"
- Points you were unsure about, and remaining issues
- Evidence, copied from the actual command output and retrieved right before reporting:
  - PR head SHA and mergeability against the base
  - Every check run name and its conclusion for that SHA
  - The qualifying source (review or top-level PR comment), ID, author login, review state if applicable, and full matching SHA from the source. For Orca Bot include the opening marker and exact verdict. For a comment quote the explicit head association too
  - Number of unresolved threads and of unhandled feedback comments (must be 0, except the listed Copilot threads)

A report without this evidence, or with evidence for an older SHA, is not a valid final report.

Where to report:
- Manual mode: in this session
- Scheduled mode, in this order:
  1. Post the report as a PR comment starting with the final-report marker (see "Markers you write" in [common-rules.md](common-rules.md))
  2. Immediately before marking work done, retrieve the head and all step 7 conditions again. If the head changed, the cited approval no longer qualifies, or any condition fails, post an agent-marker correction, keep `agent-in-progress`, and return to step 6. Apply the verification rules if a read fails
  3. Run `scripts/agent-claim.sh handoff {issue} {claim id} --label agent-done --after {claim id}` ("Claiming an issue", item 5, in [issue-to-pr.md](issue-to-pr.md))

  A run interrupted before step 3 leaves the issue in progress. Recheck all conditions before reporting again.

### Qualifying approval

Read all pages of reviews and PR comments directly from GitHub. Match the author by REST `user.login` and the full 40-character SHA against the freshly retrieved PR head. Either of these decisions suffices for the approval condition alone.

- **Orca Bot** — A submitted `COMMENTED` or `APPROVED` review or a top-level PR comment by `saitomarch` starting with `<!-- orca-bot -->` must give its own explicit, unconditional `Review OK` verdict. Accept a standalone `Review OK` below the `🤖 **Orca Bot review**` heading, even when verification notes follow. Ignore quotes, examples, negations, inline replies and references to another review’s verdict. For a review require matching `commit_id`. The body need not repeat that SHA. A PR comment has no review commit metadata, so its body must explicitly identify the full SHA it approves. Timing, a short hash or an incidental SHA mention cannot establish that link.
- **Copilot** — Require a submitted review by `copilot-pull-request-reviewer[bot]` with state `APPROVED` and matching `commit_id`. A comment, quota notice or `COMMENTED` review cannot qualify.

Re-evaluate each reviewer independently after every push and before reporting. Reject deleted, dismissed, edited-away or withdrawn approvals. A later withdrawal or superseding negative decision from the same reviewer for that head (including `CHANGES_REQUESTED`) invalidates its earlier approval until it approves again. If the association, order or continued validity is unclear, do not count it. Handling feedback or resolving threads never supplies approval.

---

## Review Waiting Rules

There are two reviewers, and they arrive at different times.
- **Copilot**: reviews automatically when the PR is created (usually within a few minutes)
- **Orca Bot**: currently reviews each repository once every three hours on a rotating schedule
  - It posts from the same account as the agent and me (`saitomarch`). Identify its posts by the `<!-- orca-bot -->` marker (see "Post Markers" in [common-rules.md](common-rules.md))

How the two reviewers interact:
- Orca Bot may skip a SHA Copilot reviewed, even if Copilot did not approve
- Orca Bot checks new replies on its own unresolved threads on each visit, even when the code has not changed
- Process feedback from both reviewers as it arrives, even while waiting for approval. Only step 7 permits a final report or `agent-done`

### Waiting in manual mode
1. After opening the PR or pushing, check both reviewers for up to 15 minutes. Continue step 6 throughout, check the other step 7 conditions as soon as either approval qualifies, and restart for any new head.
2. If Copilot submits `COMMENTED` (including a quota notice) without approval and no qualifying verdict exists, request a targeted manual Orca Bot review immediately. Give the reviewer the PR URL and full head SHA and ask for an explicit verdict on that commit. A scheduled run may skip it.
3. Otherwise, if approval is still missing, check the actual next scheduled run for this repository after the push or PR creation. For an unresolved Orca Bot thread awaiting a response to your reasoning, use the next visit after your reply. If the schedule is unknown or the visit skips the review, request the targeted manual review instead.
4. Keep processing feedback while waiting. For a scheduled review, allow 30 minutes after the applicable scheduled start. For a targeted review, use its agreed response deadline. If the request cannot be arranged, or approval or a thread response is still missing at that point, report the blocker without a final report or `agent-done`. A request or timeout never counts as approval.

### Re-review (after pushing)
- Copilot: if no re-review of the latest SHA arrives automatically, re-request it
- Orca Bot: use the repository schedule or targeted review above for the new head

### Waiting in scheduled mode
- Do not wait. Handle the CI results and feedback available at that moment. If a Copilot comment may prevent review, flag the need for a targeted manual Orca Bot review of the current head. If approval is missing, leave the issue in progress and hand off under item 5 of "Claiming an issue"
- The next run picks up where you left off (see "Choosing a target" in [issue-to-pr.md](issue-to-pr.md))
