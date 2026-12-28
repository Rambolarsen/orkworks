---
type: Architecture Decision
title: Slow terminal projections compute outside the input fence
description: Accepted capacity-analysis separation that preserves input ownership and rejects stale writes.
tags: [orkworks, architecture, terminal, concurrency]
status: stable
---

# Slow terminal projections compute outside the input fence

- Status: accepted
- Deciders: Rambolarsen
- Date: 2026-11-01

## Context

[#1222](https://github.com/Rambolarsen/orkworks/issues/1222) identifies a conflict
between ADR 0075's input fencing and session listing: capacity analysis runs
under the same global mutex required to admit each keystroke. The observed
request took 2.157 seconds, and the user reports burst/freeze typing.

## Decision

Implement the owner-approved [responsive input design](../superpowers/specs/2026-10-31-terminal-input-lag-design.md).
Keep ADR 0075's input preparation/enqueue and bookkeeping fence. Bound pure capacity analysis independently, capture immutable inputs under a
short fence, scan outside it, then validate runtime/control/capability identity
and a capacity control revision before applying results within the existing
projection. Ordinary output can advance counters during analysis: commit only
the scanned prefix and preserve newer counters. Other state changes reject the
session observation and retain its current committed capacity. Workspace changes
produce unavailable, never an authoritative empty list or stale provider writes.
Metadata and organization projection retain their existing fenced ordering. Reuse exact-key pure analysis and fail closed for
oversized/racing password observations before input admission.

This narrows the session projection locking implementation documented in the
architecture reference; it does not supersede ADR 0075, ADR 0041 or ADR 0092.
ADR 0065's observation-window policy remains unchanged. Synchronize
the canonical architecture/runtime instructions with the implementation; the implementation retains their input/lifecycle authority.

## Consequences

Typing no longer waits for capacity computation, including a cold scan of
large retained output. Remaining metadata/Git work inside the fence is unchanged
and must be measured after repair. A stale observation temporarily preserves
current committed capacity; continuous output alone does not starve list updates. Large or racing output may
conservatively suppress input-derived metadata while still delivering terminal
bytes. Capacity-control revision advancement must cover each state-machine mutator
and accepted input, including no-op rechecks and ABA state changes.
No schema migration, terminal restart, automatic retry or attention-authority
expansion is introduced. Rollback is a code revert and owner-controlled restart.

Owner acceptance: 2026-11-01, “go ahead, implement”, followed by “keep going”.

## Amendment 2026-11-10: remaining Git/document inspection

The accepted [branch projection amendment](0102-branch-document-association.md#amendment-2026-11-10-responsive-projection-inspection)
operationalizes the remaining-I/O follow-up from this decision. Session refresh
captures location-only inputs under the existing fence, performs Git and
document validation outside it, and compares fresh context plus current
location/runtime/workspace identity before returning. Prepared branch selections
use nonblocking, generation-checked publication. Capacity computation and commit,
input ownership, metadata/organization ordering and retention remain unchanged.
No new location revision, metadata schema or storage activation is introduced.

## Amendment 2026-11-19: output timestamp persistence

[Terminal output timestamp persistence](../superpowers/plans/2026-11-19-terminal-output-recency-contention.md)
stages and syncs the next record outside the locks that protect terminal input.
Publication verifies the workspace store, runtime generation and record revision
under the existing workspace and session write protections. Directory sync
follows publication outside the workspace lock. The terminal input fence and
delivery ordering in ADR 0075 still apply.

The owner approved this scope on 2026-11-19.

## Amendment 2026-11-30: cold history decoding

The owner approved the measured cold-refresh tradeoff in
[#1222](https://github.com/Rambolarsen/orkworks/issues/1222). The
[cold decoding plan](../superpowers/plans/2026-11-30-cold-session-decode-input-fence.md)
allows bounded preparation of historical records on leased Unix stores.
One nonblocking slot owns preparation. An occupied slot leaves other
refreshes on the existing path. Preparation uses read-only directory
handles and releases its strong lease reference before scanning records.

The fenced listing still determines which records exist and reads the
current bytes. It reuses a prepared decode only after byte-for-byte
comparison and revalidates the exact workspace reader. Identity checking,
legacy timestamp hydration, failures, and the existing stat cache retain
their authority. A new workspace or reader cannot inherit prepared rows.
Established directories, Windows, and unleased stores use the existing
read path. There is no higher authority for preparation and no migration.


## Amendment 2026-12-04: cold organization record decoding

The owner accepted the [bounded organization preparation design and measured
tradeoff](https://github.com/Rambolarsen/orkworks/issues/1222#issuecomment-7417492179)
with “go ahead”. In synthetic populated 800-row comparisons, the initial input
fence held 9–38 ms less; status cold refresh took 17–19 ms longer overall.
These observations are not live typing or release performance qualification.

Reuse the existing cold-history nonblocking preparation slot on leased Unix
stores. The request-local organization candidates have a separate limit of
800 directory entries, 4096 bytes per record, and 1 MiB cumulative read work
(including failed reads and overflow detection). Prepare only eligible regular
single-leaf records through the validated anchored `session-state` directory;
keep weak store identity and release state locks and strong lease references
before scanning. Empty, established, unavailable, busy, unleased and non-Unix
paths retain ordinary behavior.

The current organization store, workspace, metadata root and reader must still
match. Current directory discovery and stat-cache admission remain authoritative;
otherwise open and read the current bounded bytes under the existing projection
fence. Reuse the prepared decoded value only after exact byte and record identity
comparison, retaining ordinary fallback and creation-time matching. Errors,
organization/runtime authority, action-token encoding, archival, favorite,
cleanup and write-back ordering are unchanged. No new schema, cross-refresh
cache, permissions, or other reader behavior. Rollback is a code revert and
owner-controlled restart; no file repair or migration. Live input and CPU
qualification remains separate.

## Amendment 2026-12-10: plain accepted-input directory sync

The owner accepted [the narrow directory-sync exception](../superpowers/specs/2026-12-10-plain-input-directory-sync-design.md)
after a synthetic phase study showed parent sync was the largest median
individual operation for a plain submitted line. See the corresponding
[ADR 0075 amendment](0075-responsive-pty-input-delivery.md).
Only positively eligible last-input-only publication may defer the exact
owned-directory sync outside shared guards, while the original input owner
continues to await durability settlement. Attention, label, summary, reset,
other callers and unsupported profiles retain their original ordering.
Owner approval of the visible-before-sync interval does not establish
implementation, descriptor binding, a performance improvement or live
rollout. Keep #1222 open for the specified deterministic and measured proof.


The source candidate and synthetic confirmation are recorded in the
[implementation timing receipt](../validation/terminal-input-bookkeeping-timing.md).
The original runtime owner waits for settlement; the paired eligible-line
probe reduced the median shared hold, but increased median owner settlement.
No live responsiveness or release claim follows; #1222 remains open.


## Amendment 2026-12-11: deferred organization action-token settlement

The owner accepted the
[exact cache-miss-only boundary and synthetic prototype](https://github.com/Rambolarsen/orkworks/issues/1222#issuecomment-7611538729)
with “approved”; the [scoped claim](https://github.com/Rambolarsen/orkworks/issues/1222#issuecomment-7611629834)
records that acceptance. See the
[implementation and timing evidence](../validation/organization-action-token-timing.md).

List and stream projection keep organization discovery, stat/cache
admission, authoritative bounded reads, exact candidate comparison,
creation/runtime authority, revision/state/cleanup decisions and all
archive, resume and warning effects under the existing fence. Reuse exact
token-cache hits inline; missing or unreadable organization data retains
its ordinary projection behavior. Only a successful cache miss captures
a private, one-shot token receipt for the row and exact organization
store. Its immutable tuple includes store instance, session and creation
identity, revision, state, runtime key and cleanup status. It holds no
strong workspace lease.

The same blocking projection job releases all shared guards and the cold
preparation slot before settling each receipt. Use the identical existing
JSON/hash encoding and exact tuple cache match; no new storage read or
authoritative write occurs after release. Never publish incomplete rows.
The captured token describes precisely the captured organization snapshot.
A concurrent mutation can make it stale, but command admission still
recomputes and compares the current precondition synchronously. A late
derived cache entry cannot authorize a stale action or modify durable state.

If the exact captured organization owner or workspace has changed, discard
the result with the existing workspace-change error; full projection also
retains its final location and workspace checks, and streams retain their
existing owner/generation/location checks before publication. All command
projection and admission paths remain synchronous. No credential, token
format, storage schema, retention, or lifecycle change. Rollback is a
revert, with no migration or repair. Live qualification remains open.
