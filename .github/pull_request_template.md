## Summary

<!-- What changed and why, in a few bullets. Link the issue this closes, e.g. "Fixes #82". -->

-

## Privacy impact

<!-- Replace this comment with a standalone declaration. See privacy/README.md.
Use "Privacy: unchanged - reason" or "Privacy: changed [activity-id, other-id] - before and after".
For removal of an unregistered flow alone, use
"Privacy: removed-unregistered - reason | Evidence: path/to/changed/test-or-report".
For registered changes update the register and link tests, notice impact and review decision.
When unchanged and the source or dependency check flags a match or cannot compare, add
"Privacy assessment: <full PR head SHA> - <why the flagged changes leave processing unchanged>".
For vendor register edits, priority changes (including group changes or deadline extensions)
or an unavailable base comparison, also add after review
"Privacy decision: approved <full PR head SHA> | Evidence: <non-sensitive record ID>".
Maintainers may self-review. Recheck after each push. Keep real data and private assessments out of the PR. -->

## Test plan

<!-- For each changed surface (e.g. desktop, Rust, or docs), name the smallest
     relevant check you ran and its result; note broader checks separately.
     If you could not run a relevant check, say why.

     If verification failed or was interrupted, add a short note from existing
     logs. Name the original test or step and the scope of the run. Summarize
     what you diagnosed (or say the cause is unknown) and any corrective action.
     State what you reran and the final result, or why you did not retry.
     If only a narrower check passed, keep the broader failure visible. -->

- [ ]
- [ ]

## Code review

<!-- AGENTS.md requires a completed code review before merge for any PR
     touching apps/desktop/ or crates/orkworksd/. The gate is the review, not a
     specific command: use the harness's native command if it works (e.g.
     /code-review low), else the requesting-code-review skill, or a user-started
     review-only session. Always state an explicit effort: low is the default and
     expected (diff-scoped, no repo-wide exploration). Record the method, reviewed
     code head SHA, effort, and findings disposition here or link the review
     artifact. Only if no route can complete the review, record why it is pending
     and the owner's decision to wait, authorize a bounded retry, or use a
     permitted path. A later code
     change requires a fresh review; docs-only commits do not invalidate it
     when the code diff is unchanged. Escalate to medium effort or higher only for
     bigger/riskier changes such as architecture/runtime, concurrency/lifecycle,
     protocol/schema/migration, security-sensitive work, or unusually large
     diffs — prefer splitting the PR over escalating the review. Summarize the
     findings and how each was addressed (fixed, or noted as intentional) — or
     state why this PR is exempt (e.g. docs-only). Automated bot reviews alone
     do not satisfy this gate. -->

- Method:
- Reviewed code head SHA:
- Effort:
- Findings & disposition:

## Review comments

<!-- Record how review comments were handled so reviewers and future
     readers can follow the outcome: fixed, or intentionally left with a
     one-line reason. -->

- Fixed:
- Left (why):
