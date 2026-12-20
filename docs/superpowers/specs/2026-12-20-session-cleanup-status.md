---
type: Design Proposal
title: Report incomplete session cleanup across restarts
description: Proposed status ownership and recovery evidence for Desktop Delete, direct Forget and automatic archive expiry.
tags: [orkworks, privacy, storage, recovery]
status: draft
workflow_status: proposed
---

# Report incomplete session cleanup across restarts

For [#2173](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7873677662)
and [readiness §3](../../../specs/gdpr-readiness.md#3-limit-retention-and-verify-removal).
A session can disappear from the list while organization or recommendation
cleanup still needs attention. The list cannot serve as a queue for that work.
The proposal below requires independent review and approval before storage,
protocol, cleanup or startup changes. Preserve the current timers and user
preferences.

## Immediate feedback

Keep the existing HTTP status codes. After the shared cleanup routine reports
a failure, use its record-removal evidence for both Desktop Delete and direct
Forget. Only positive evidence permits saying the session record was removed.
Otherwise say that cleanup could not be confirmed. An empty error or a lost
Delete response is also inconclusive. Avoid automatic retries, paths, raw
errors and advice to repeat a destructive operation. Preserve actionable
preflight refusals. A missing row after refresh proves nothing about remaining
copies. A response alone cannot provide restart recovery or notify the user
about background expiry.

## Evidence available from private SQLite storage

The internal `SessionStore::cleanup_status` read checks the workspace and
opening epoch in the same snapshot as the first deletion job. A matching
tombstone establishes pending work even when ordinary reads hide the session
and all progress bits are set. A failed read, changed opening or invalid first
job makes the status unavailable. The check reads no session document and
cannot advance cleanup.

An empty queue means only that no job was recorded in this snapshot. The
journal can disappear with the database or roll back with a restore. This
check cannot detect that rollback, establish historical completion or cover
the default JSON backend. It has no startup, API or Desktop caller. The
independent evidence and activation requirements below still apply.

## Proposed durable status

Project the existing [proposed maintenance record](../../adr/0145-session-erasure-custody.md)
into a restricted status view. Do not introduce another database or infer
success from a workspace flag that a restore can replace. No independent
authority has qualified yet.

| Proven state | What the affected user sees | Permitted next action |
| --- | --- | --- |
| Refused before any effect | Specific refusal where known | Resolve the cause and make a new decision |
| Intent committed, effects outstanding | Cleanup pending | Inspect current status |
| Session record removed, remaining work unverified | Session record removed, cleanup incomplete | Review outstanding owners |
| Missing, conflicting or rolled-back evidence | Cleanup status unavailable | Keep affected data isolated and request reconciliation |
| Every owner verified and completion durably recorded | Local cleanup verified | Dismiss the completed notice |

The sidecar owns the status. Desktop shows a persistent workspace warning
outside the session list, including when the list is empty. Show a profile
warning when the affected scope cannot be established. Make the same status
available on restricted startup if ordinary open fails. Refresh on reconnect,
workspace change and operation updates. Invalidate stale responses before
display. Acknowledging a warning never clears the underlying work. Do not
expose paths, session content, owner tokens, native identifiers or raw errors.
The public status needs only a bounded state, trigger and safe next action.
Authorize every lookup against the current account and workspace. Retain
operation evidence under the approved custody limits, with no separate
notification history. Keep exports, native histories and external backups
outside any local success claim.

## Ordering and retry

1. Serialize work under the [restore admission plan](../plans/2026-12-19-default-restore-admission.md).
   Check authorization, generation and protection before committing. Reserve
   space through acknowledgment and recovery. Persist the exact operation,
   trigger and owner inventory before any destructive effect. If status
   cannot be durably recorded, stop before starting. Expiry must respect a
   changed timer or favorite and skip targets with unresolved work.
2. Include the Desktop Delete path in `session_actions.rs`. It may perform
   managed worktree cleanup before the shared evidence removal. Track that
   effect separately with its original authorization and identity. Refusal
   or preservation of a dirty tree never authorizes removal on retry.
   Never replay a Git removal from a missing session row.
3. Bind every intent and receipt to the operation, exact generation, owner,
   step and before/after commitments. Preserve the decision after metadata
   disappears. A changed protection or an ambiguous result stops further
   effects. A repeated request can inspect the existing job only after
   authorization. An ID alone cannot select an earlier job or a replacement
   generation.
4. Narrow the retry rule in proposed ADR 0145 before implementation. Old
   bytes may have returned after an effect. Retry only with independent
   proof of non-execution and renewed checks. With an exact transactional
   receipt and matching postimage, acknowledge without repeating. Otherwise
   hold. This includes a loose file that disappeared without a receipt.
   An interrupted write of the status itself must also hold on uncertainty.
5. Verify all owners and derived references in isolation before recording
   completion. Reconcile on startup before ordinary reads, cleanup, GC or
   evaluation. Keep a restricted status path available without loading
   session content. Do not reconstruct permission from a legacy backup,
   a vanished row or a successful orphan scrub.

## Verification and decision

- Reproduce failures before and after each owner effect for all three
  triggers. Interrupt before response delivery, after metadata removal,
  during recommendation cleanup and during acknowledgment. Restart twice.
  Check visible status with an empty session list and a locked authority.
- Restore the pre-effect bytes after deletion. Count owner calls and require
  zero repeated effects. With a matching receipt, require one effect total.
  Test concurrent desktop and expiry requests, reused IDs, two accounts,
  worktree preservation, workspace switches and delayed callbacks.
- Before rollout require reviewed ADR, owner-specific settlement proofs,
  migration and downgrade behavior, privacy register and notice review,
  and packaged fresh-install and upgrade evidence on both supported OSes.
  Existing profiles cannot derive historical proof from surviving files.
  Old binaries must not bypass unresolved work. If rollback cannot preserve
  those safeguards, keep activation disabled.
