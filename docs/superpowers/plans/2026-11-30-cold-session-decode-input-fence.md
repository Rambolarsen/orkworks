---
type: Implementation Plan
title: Prepare cold session record decoding outside the input fence
description: Proposes reusing decoded history records only after an authoritative fenced read confirms the exact bytes.
tags: [orkworks, terminal, sessions, performance, concurrency]
status: draft
workflow_status: proposed
---

# Prepare cold session record decoding outside the input fence

Tracks [#1222](https://github.com/Rambolarsen/orkworks/issues/1222). Reduce the
time terminal input can wait behind the first large session refresh. Keep
the existing listing, freshness, and runtime ownership behavior. The proposal
requires owner approval before runtime implementation because it changes
where metadata work runs under [ADR 0102](../../adr/0102-terminal-projection-input-fence.md).

## Evidence and choice

On `c85e5433`, the first full and status-only snapshots of 800 synthetic
ended sessions spent 41.4 and 58.8 ms on filesystem operations, 33.0 and
34.0 ms on JSON decode, and 3.9 and 6.9 ms building the rows. Later passes
used the existing cache for 526–648 rows. The largest timing opportunity
for this first change is decoding cold records. The issue retains all
six passes and the limits of the benchmark.
[Timing evidence](https://github.com/Rambolarsen/orkworks/issues/1222)

Use request-local preparation for decoding and pure normalization. Keep the
current fenced read as the only source of current record bytes. Compare
those bytes exactly before reusing a prepared value. This adds a possible
second file read on cold refreshes, so verify both total refresh time and
input-lock hold time. Stamp-only reuse could avoid that read, but would
extend the existing cache's freshness assumptions to first observation.
Keep any change to that rule out of this proposal.

## Work and publication boundaries

- [ ] In `SessionProjection::prepare_projection`, capture the weak workspace
  lease, metadata root, and weak identity of the current store's
  `session_reader()`. Use the directory state to select only a cold
  remembered-session listing. Release the capacity analysis lane before
  preparation. Use one shared try-only preparation slot. When the slot is
  busy, a refresh takes the existing path immediately, including after
  switching workspaces. Hold no workspace, session, directory-state,
  capacity, or projection guard across preparation I/O or decode.
- [ ] Prepare valid single-leaf session JSON entries on leased Unix stores.
  Use a read-only directory handle validated against the workspace lease,
  then open the fixed `sessions` child and each leaf relative to its
  directory handle. Reuse the existing descriptor-relative no-follow
  patterns in `metadata/replay_cleanup.rs` and
  `read_strict_pinned_metadata_bytes`. Verify each opened record is regular
  before reading. Upgrade the lease to validate the opened metadata root,
  then release the strong reference before scanning records through the
  anchored directory. Use the existing fenced read when preparation
  cannot establish safe eligibility. Windows and unleased stores use
  the existing path, pending their own qualification.
- [ ] Bound one preparation to 800 directory entries examined, 64 KiB per
  accepted record, and 8 MiB total bytes read, including reads that subsequently
  fail decode or exceed the per-record limit. Enforce the tighter remaining
  bound while reading, including any overflow-detection byte. Skip young
  records using the existing two-second cache eligibility rule. Store exact
  bytes and the owned decoded value only for successful preparations.
  Oversize, missing, misnamed, changed, unreadable, or malformed candidates
  have no prepared result. Keep preparation local to this refresh.
- [ ] Keep workspace revalidation, directory discovery and completeness,
  existing stat-cache admission, and live-row reads under their current
  owners. Apply a prepared historical record only for a currently listed
  ID in the still-owned workspace, after an actual authoritative read
  yields byte-for-byte equality. Run identity validation and legacy
  timestamp hydration with the authoritative read. A missing candidate
  or byte mismatch takes the existing decoder once on current bytes.
  Directory and read errors keep their existing results. A prepared
  entry supplies neither a deletion nor an authoritative row on its own.
- [ ] Keep the revisioned decoder shared by metadata readers. Split only
  pure JSON decode and normalization from identity validation and
  filesystem-dependent provenance hydration. Discard preparation unless
  the current workspace and metadata root still match and its reader is
  the same Arc. A same-path reopen can reuse the workspace lease and
  replace the reader. On reader mismatch, use the existing fenced path.
  Preserve the existing final projection checks and the input ownership
  in [ADR 0075](../../adr/0075-responsive-pty-input-delivery.md) and
  [ADR 0041](../../adr/0041-session-runtime-generation-ownership.md).

## Verification and recovery

- [ ] Pause preparation while exercising the real terminal input owner.
  Require dispatch, PTY acknowledgement, and bookkeeping to complete
  before releasing the paused reader. Use a bounded barrier and release
  it on failure. Keep the existing capacity, document, and recency cases.
- [ ] Between preparation and fenced read, replace an aged record with
  other bytes of the same length and timestamp, admit a same-ID live
  runtime, delete a record, and replace the workspace at the same path.
  Verify current values and existing unavailable behavior. Test the
  same-path reopen with a shared lease and a replaced reader. While old
  preparation is paused, require a refresh in the new workspace to
  complete through the fallback and verify that the old preparation holds
  no strong lease. Test a disappearing established directory, fresh
  malformed data, special files, missing leases, and every preparation
  limit. Failed preparation must preserve the existing result or error.
- [ ] Verify legacy hydration uses the authoritative timestamp and that
  a warm refresh with existing valid cache entries performs no prep
  scan. Count prepared decode hits and fallback decodes separately.
  Compare paired full and status-only 800-row samples for lock hold,
  observer wait, total refresh time, extra reads, and peak candidate
  bytes. Keep wall-time comparisons out of deterministic CI assertions.
  Review the measured lock savings, total cold refresh time, and memory
  before production integration. An overall regression needs an owner
  decision on the tradeoff.
- [ ] Run the focused projection and input suites and full repository
  verification before landing any runtime diff. Rollback removes
  preparation and restores the previous decoder call. Session files and
  cache format require no conversion or repair. Live typing verification
  remains owner-controlled.

## Plan review

| Dimension | Rating | Evidence |
| --- | --- | --- |
| Dependencies | 3 | Projection analysis, pinned file access, and revisioned record decoding. |
| Blast radius | 3 | Shared full and status-only cold refresh paths. |
| State changes | 1 | Bounded per-request preparation and no durable changes. |
| Reversibility | 1 | Previous read and decode path remains available. |
| Uncertainty | 4 | Added reads and buffering may outweigh lock savings. Same-path replacement and fallback need the barrier tests. |

**Disposition — ready for owner review.** Fresh enumeration and byte
comparison preserve the existing publication authority. Approve the
leased Unix scope and preparation limits before the implementation or
proof changes the runtime.
