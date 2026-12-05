---
type: Implementation Plan
title: Revoke Peon authority before changed preferences
description: Preserve unchanged restoration, fence changed applied and saved Peon preferences, and order desktop persistence after durable purpose-wide revocation.
tags: [privacy, peon, providers, implementation]
status: draft
workflow_status: active
---

# Revoke Peon authority before changed preferences

Scope: [#2174](https://github.com/Rambolarsen/orkworks/issues/2174),
[approved provider controls](../../../specs/gdpr-provider-controls.md),
[claim](https://github.com/Rambolarsen/orkworks/issues/2174#issuecomment-7439360941).
The owner authorized the Peon-only preference ordering slice. The read-only
disclosure UI is separately owned. No grant issuance, Taskmaster preference
mutation, or dispatch integration.

- The sidecar has two independent preference owners: saved settings and
  successfully applied Peon selection. Compare normalized selected route and
  selected-provider availability before replacing already established saved
  settings; compare the effective applied selection before replacing it.
  Hold the corresponding short existing mutation owner through revocation,
  using the authority owner innermost. Do not hold it through provider tests
  or await. A failed revoke leaves the previous setting/state unchanged.
- Use the already merged revision-bound purpose-wide removal. Capture the
  observed document and reject a concurrent revision instead of overwriting
  newer authority. Unrelated grants survive; failure retains local denial.
- In Electron main, use the existing ready-generation and settings-write
  owners to compare normalized saved selection and revoke Peon authority
  before persisting a changed preference. The private fixed authority RPC
  accepts a revision-bound Peon-only removal; renderer IPC must not accept
  this internal action. Confirm a committed denial with no Peon records.
  Unchanged preference and initial ordinary sidecar restoration do not
  automatically discard grants. A failed settings write after a successful
  revoke does not reauthorize.
- The startup restoration and settings backup recovery paths have independent
  provenance. This slice is not activation qualification: recovered/ambiguous
  preference invalidation, first-restore provenance, all other preference
  writers and atomic reviewed-disclosure/consent fences must be qualified
  before any grant can authorize live dispatch.

Checks: synthetic store tests with independently read grants, unchanged and
changed preferences, failure and retry; actual sidecar credential/revision
router checks; real desktop save-handler tests and bounded internal transport
tests; full repository verification and current-diff review before PR.

## Review disposition

Ready for this non-activating ordering slice, not for dispatch. Dependencies 3
(existing desktop and sidecar owners); blast radius 3 (shared provider
preferences); state change 4 (intentional durable removal, other purposes
preserved); reversibility 3 (code rollback cannot re-create a revoked grant;
fresh reviewed consent will be required); uncertainty 3 (bounded testing,
first-restore and backup provenance remain unresolved). Total 16/25.
No new listener, credential, workspace contract or storage format. Keep the
existing privacy store as the innermost owner. Verify the failed-change
retry, re-selection without resurrection, and startup/no-op behavior; never
claim this slice establishes the later atomic consent lease.
