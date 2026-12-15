---
type: Implementation Plan
title: Qualify persistent session erasure evidence
description: Proposed isolated tests for custody, crash settlement, migration and record retirement before any production work.
tags: [orkworks, privacy, storage, recovery]
status: draft
workflow_status: proposed
---

# Qualify persistent session erasure evidence

For [#2173](https://github.com/Rambolarsen/orkworks/issues/2173), determine
whether [proposed ADR 0145](../../adr/0145-session-erasure-custody.md) can
keep a forgotten session out of recovery without losing unrelated sessions
or retaining an unbounded history. Only the documents are in scope now.
Use the [retention direction](../../../specs/gdpr-readiness.md) and
[session storage contract](../../../specs/session-storage.md). No new default,
product dependency, release flag, real key, profile or cleanup is authorized.

## Evidence and plan review

The [JSON drill](../../../privacy/erasure-recovery.md) recovered loose data.
The [model](https://github.com/Rambolarsen/orkworks/pull/3505) checks changed
inventory, candidate substitution, ID reuse and interruptions. Its immutable
witness and atomic steps cannot establish filesystem durability, key custody
or lock behavior. The [backup contract](../specs/2026-11-07-session-backup-restore-contract.md)
requires quiescence and a distinct restore fence. Never qualify via a normal
workspace open or infer eligibility from a surviving legacy row.

| Production risk | Rating and evidence |
| --- | --- |
| Dependencies | 5. Independent OS credential owners, maintenance, backup and each payload owner must agree. |
| Blast radius | 5. Missing profile authority can stop every enrolled workspace. |
| State changes | 5. Erasure, key retirement and epoch changes can make older history inaccessible. |
| Reversibility | Unknown. Original preservation cannot establish safe rollback after commitment. |
| Uncertainty | 5. No qualified physical checkpoint update, platform isolation or retention limit. |

Assessment incomplete. **Ready for owner review of the isolated experiment.
Investigate before any runtime decision.** The first experiment can use a
temporary directory and simulated OS owner. Preserve no output beyond
synthetic counts, failure stages and reviewed build metadata.

## Sequence and pass conditions

1. **Disposable persistence test after approval.** Keep a standalone test
   harness outside product imports and packaging. Reuse the Python model as
   the reference for externally visible results. Fix canonical encoding,
   size bounds, duplicate rejection and synthetic keys in test fixtures.
   Model the checkpoint independently from two temporary slots and the
   private job inventory. Exercise two lineages in one profile. Show the
   exact selection survives restart and unrelated backups still work. A
   simulated anchor supplies no evidence of native credential behavior.
2. **Fault matrix.** Stop before and after each slot write, flush, directory
   publication, anchor update, owner effect, acknowledgment and cleanup.
   Restart twice. Inject truncated writes, missing inventory, old valid slots,
   same-sequence forks, changed selection, failed readback, key loss, full
   disk and interrupted rotation. Interleave backup, restore, finalization
   and delayed outputs. Require either the unchanged precommit state, exact
   committed recovery or an explicit hold. A simulated transactional owner
   that commits its effect and receipt together must recover after a crash
   before acknowledgment without repeating the effect. The equivalent
   loose-file case with no durable receipt must hold. Fail on unnecessary
   holds in the proven case, duplicate effects, stale reads, lost controls
   or automatic replacement authority.
3. **Retention and enrollment rehearsal.** Try a fresh namespace, legacy
   files with no trusted history, reused IDs, retired keys and stale copies
   after a generation change. Interrupt each cutover. Keep an old wrapped
   epoch secret and demonstrate that surviving keys cannot recover it.
   Restart just before and after the protected epoch deadline, roll back
   the clock and lock the key store during retirement. Verify no deadline
   extension, admission on uncertainty or loss of live keys. Prove old copies
   cannot re-enter through any supported route. Measure peak space including
   both slots, pending inventory, staging, preservation and replacement
   backup. Establish the safe refusal point and time needed to retire an
   epoch. Submit a bounded schedule and capacity proposal for owner review.
4. **Separate platform decision.** Only after review, test isolated macOS
   and Windows accounts with disposable credentials and packaged identities.
   Require independent evidence of update durability across forced shutdown,
   process exclusion, key access boundaries, reset, reinstall, downgrade,
   account and device transfer, profile restore and backup exclusions. Test
   an old valid authority replaced alongside the workspace. Record which
   actor supplies independent freshness or declare the route unsupported.
   Keep unsupported configurations disabled.
5. **Production decision.** Require an accepted ADR, reviewed physical format
   and threat model, explicit retention and migration approval, privacy
   register and notice updates, operational recovery drill, owner-by-owner
   JSON and SQL evidence and release-specific tests. A passing experiment
   alone cannot enable production use. Preserve [#2173](https://github.com/Rambolarsen/orkworks/issues/2173)
   until the deployed behavior is verified.
