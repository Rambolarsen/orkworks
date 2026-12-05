---
type: Implementation Plan
title: Defer recovered desktop settings until Peon revocation
description: Preserve settings recovery provenance until the existing sidecar authority owner durably denies Peon grants.
tags: [privacy, desktop, peon, implementation]
status: draft
workflow_status: active
---

# Defer recovered desktop settings until Peon revocation

Owner-approved design, [#2174](https://github.com/Rambolarsen/orkworks/issues/2174),
[claim](https://github.com/Rambolarsen/orkworks/issues/2174#issuecomment-7444040855),
[provider controls](../../../specs/gdpr-provider-controls.md).

- Read primary/backup/default and migration candidates without copying or
  publishing. Only a valid current normalized primary is ordinary restore;
  missing files (including a fresh profile indistinguishable from missing
  settings), invalid/backup/default and provider migration candidates are
  pending recovery. Keep the original file as the durable evidence; no
  additional marker or new storage format. Read-only fallback remains usable.
- One Electron main settings owner makes the pending state sticky in-process
  and blocks normal settings writes, Peon mutation, and reviewed-disclosure
  preparation/approval. Do not block authority inspection or denial/recovery
  actions that the user needs to resolve the pending state.
- In the existing ready-generation/settings queue, inspect the candidate and
  use the fixed private observed-revision Peon-only revoke before publishing
  recovered settings. Recheck the generation and candidate before the atomic
  file replacement. On revoke/stale/persistence failure leave the pending
  source unchanged and retain denial; restart cannot mistake an unpublished
  backup for ordinary primary. A crash after durable deny and before settings
  publication retries denial; after publication it cannot restore the old
  grant. Preserve unrelated authority purposes. No actual consent or model
  request in the recovery operation.
- Provider settings push and Peon applied-selection restoration wait for
  recovery and successful provider settings sync. Normalize/clear an
  established Peon selection under the same revoke-before-write rule. Expose
  transient main-owned recovery and generation-scoped provider-sync pending
  flags in settings and explicit Retry using the existing ready runtime.
  After durable denial and settings publication, a failed provider push
  still blocks Peon mutation/approval and offers retry but does not block
  unrelated desktop writes. Disable the affected native preference controls.
  Do not persist either flag or accept a renderer supplied scope. Other
  stored-authority management stays available.
- No live dispatch activation or new sidecar grant interface. Existing
  external whole-profile rollback and multi-instance release qualification
  limits remain; this qualifies the supported Electron recovery path, not
  live admission.

Checks: fail on the old eager backup copy; synthetic missing/invalid primary,
backup, migration, ordinary primary/no-op, denied/stale/restarted/failed
publish/retry cases; actual settings IPC guards, provider push/restoration and
consent gating; focus + complete repository verifier, exact-current-diff
review and hosted checks.

## Review disposition

Ready for the owner-approved deferred publication slice. Dependencies 3
(existing settings queue and private authority RPC), blast radius 4 (all
desktop settings writes pause during recovery), state change 4 (intentional
Peon grant removal, no unrelated-purpose removal), reversibility 3 (fresh
consent required after a committed revoke), uncertainty 3 (native/current
generation and synthetic restart evidence required). Total 17/25. No new
listener, credential, sidecar schema or persistent receipt; normal primary
restore is unchanged. No live activation based on this slice alone.
