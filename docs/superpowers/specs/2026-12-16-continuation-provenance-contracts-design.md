---
type: "Design"
title: "Continuation provenance for #742 report streams and #744 assignment evaluations"
description: "Version-2 #742 report stream keys, #744 result candidate and finalized manifest producer provenance, predecessor fencing and rotation superseding, v1 backward compatibility, and #745 descriptive continuationCount."
tags: ["orkworks", "taskmaster", "orchestration", "continuation", "provenance", "design"]
status: draft
workflow_status: proposed
---

# Continuation provenance for #742 report streams and #744 assignment evaluations

- Status: proposed v2 contract extension and offline Rust verification module; **no live runtime endpoints or gate relaxation**
- Date: 2026-12-16
- Tracking: [#3532](https://github.com/Rambolarsen/orkworks/issues/3532) (Follow-up 3 of 5 from [#3509](https://github.com/Rambolarsen/orkworks/issues/3509)), under [#610](https://github.com/Rambolarsen/orkworks/issues/610) and [#738](https://github.com/Rambolarsen/orkworks/issues/738)
- Related contracts: [ADR 0146](../../adr/0146-bounded-fresh-session-continuation.md), [bounded fresh-session continuation design](2026-12-16-bounded-fresh-session-continuation-design.md), [orchestrator preparation (#742)](2026-10-04-orchestrator-preparation-design.md), [assignment evaluation (#744)](2026-10-04-assignment-evaluation-design.md), [configuration learning (#745)](2026-10-04-configuration-learning-design.md)

## Scope and non-goals

This contract specifies the version-2 additive provenance extensions required by [ADR 0146](../../adr/0146-bounded-fresh-session-continuation.md) so ordered continuation sessions (`continuationIndex = 0..=4`) under one logical task reservation (`reservationId` + frozen `assignmentTaskVersion`) share one logical `#742` report stream and one logical `#744` evaluation subject while preserving exact producer provenance and full v1 backward compatibility.

### Non-goals and preserved gates

- Authorizes **no** live HTTP endpoints, database migrations, or adapter launch activation.
- Preserves `#744`'s existing evaluation criteria (`Meets requirements` / `Needs rework` / `Unassessed`), completeness percentage formula, 0–3 quality ratings, and retention/custody rules unchanged.
- Preserves all existing v1 canonical schemas, digest domains, and historical records without rehashing or in-place migration.

## Shared producer provenance and continuation fence

Every version-2 `#742` report version, `#744` result candidate, and finalized `#744` result carries sidecar-derived immutable producer provenance:

| Field | Type / Bounds | Meaning |
| --- | --- | --- |
| `continuationIndex` | Integer `0..=4` | Ordered continuation slot within the logical reservation (`0` = initial launch; hard server ceiling `4` per ADR 0146). |
| `childSessionId` | `ID` (ASCII `[A-Za-z0-9._-]`, 1..=128 bytes) | Exact OrkWorks child session that authored the record. |
| `launchGeneration` | `Digest` (64 lowercase hex chars) | Exact active child launch generation at submission time. |

Producer provenance is derived exclusively from the authenticated active continuation slot and never trusted from caller-selected overrides.

### Predecessor fencing on rotation

Within a logical reservation, rotating from slot `k` to `k + 1` (`k + 1 <= 4`) with a fresh distinct `childSessionId` and `launchGeneration`:

1. Permanently fences every predecessor slot `<= k` and every prior `(childSessionId, launchGeneration)`.
2. Rejects any late or replayed `#742` report submission or `#744` result candidate submission from a fenced predecessor before compare-and-swap or idempotency writes, leaving report heads, candidate counts, pending candidates, and accepted result heads completely untouched.
3. Preserves previously accepted `#742` report versions and previously finalized `#744` result revisions as immutable historical evidence with their original producer provenance.

## Version-2 `#742` research report streams

### Logical stream key (`ResearchReportStreamKeyV2`)

Version-2 report streams drop `childSessionId` from the stream key so all continuation slots of one approved logical reservation share one stream and one head:

| Field | Type / Bounds | Stability across continuations |
| --- | --- | --- |
| `workspaceId` | `ID` | Invariant |
| `runId` | `ID` | Invariant |
| `planId` | `ID` | Invariant |
| `planRevision` | Integer `1..=64` | Invariant |
| `taskId` | `ID` | Invariant |
| `reservationId` | `ID` | Invariant |
| `configurationDigest` | `Digest` | Invariant |

- Canonical stream-key digest domain: `orkworks.research-report-stream-key.v2\n` + canonical JSON.

### Version-2 report descriptor and shared 8-version cap

A version-2 `ResearchReport` descriptor (`schemaVersion: 2`) retains every v1 field and bound (including the 32 KiB canonical byte cap, sorted unique `questionIds` and `evidenceReferences`, finding/aggregate bounds, and sidecar-derived `author`), and records immutable producer provenance:

- `continuationIndex` (`0..=4`), `childSessionId`, and `launchGeneration` (plus `sidecarGeneration`).
- Canonical descriptor digest domain: `orkworks.research-report.v2\n` + canonical JSON excluding `contentDigest`.
- `EvidenceSource` referencing a v2 report uses `schemaVersion: 2`, `sourceKind: "research-report"`, `reportIdentity` (v1 `ReportIdentity` fields plus `continuationIndex`), `sizeBytes`, and `contentDigest`, digested under `orkworks.assignment-evidence-source.v2\n`.

Stream head and cap rules across continuations:

1. **Shared 8-version cap:** All continuations (`0..=4`) and user corrections on the logical stream share the existing `reportVersion` ceiling of **8** (`1..=8`). Version 9 is rejected without mutating the head or wrapping.
2. **Head CAS across rotations:** The first accepted report fixes `reportId` (`expectedReportHead: null`, `reportVersion: 1`). A successor continuation (`continuationIndex > 0`) updating the stream supplies the exact prior `ResearchReportHead { reportId, reportVersion, contentDigest }`, preserves `reportId`, and advances `reportVersion` by exactly `+1`.
3. **Immutable provenance:** Each stored version keeps the exact `(continuationIndex, childSessionId, launchGeneration)` that produced it. Rotating or resuming never rewrites prior versions.
4. **Idempotency vs. fencing:** Current-slot exact retries under the same idempotency key return the stored receipt without consuming another version; conflicting payloads under the same key fail closed. Fenced predecessor submissions are rejected before idempotency/CAS and never mutate the stream head.

## Version-2 `#744` result candidates and finalized manifests

### Logical `AssignmentIdentity` anchor

`AssignmentIdentity` (child variant) remains anchored to the single logical reservation (`workspaceId`, `runId`, `planId`, `planRevision`, `taskId`, frozen `taskVersion` = `assignmentTaskVersion`, `reservationId`, `parentSessionId`, initial `childSessionId` from `continuationIndex = 0`, `configurationId`, `configurationDigest`). It is **not** modified or rehashed across continuations.

### Version-2 `AssignmentResultCandidate` and `AssignmentResult`

- **`AssignmentResultCandidate` v2 (`schemaVersion: 2`):**
  - Exact fields: `schemaVersion: 2`, `assignmentIdentity`, `predecessor` (`ResultPredecessor`), `authorityGeneration` (`AuthorityGeneration` with `kind: "child-launch"`), `producerProvenance` (`ContinuationProducerProvenance`), and `outputs` (sorted unique `OutputEntry[]`, at most 32 declarations).
  - Invariant: `producerProvenance.launchGeneration == authorityGeneration.generation`.
  - Canonical digest domain: `orkworks.assignment-result-candidate.v2\n` + canonical JSON.
- **Finalized `AssignmentResult` v2 (`schemaVersion: 2`):**
  - Exact fields: all v2 candidate fields (preserving `assignmentIdentity`, `predecessor`, `authorityGeneration`, and `producerProvenance`, with sidecar-confirmed missing outputs recorded as `missing` without mutating present bytes) plus `resultRevision` (`1..=32`), `candidateDigest` (the v2 candidate digest), and `timeCostEvidence` (sorted descriptive elapsed/cost records).
  - Canonical digest domain: `orkworks.assignment-result.v2\n` + canonical JSON.

### Shared 32-candidate / 32-revision caps and rotation superseding

1. **Shared limits:** Across all continuation slots (`0..=4`) and exact resumes of one logical assignment, at most **32** candidate submissions may be accepted (counting candidates later rejected or superseded) and at most **32** finalized result revisions may be published (`1..=32`). Exhaustion fails closed without wrapping or resetting.
2. **Superseding unfinalized path-backed candidates on rotation:** When a logical assignment rotates from continuation `k` to `k + 1`, any pending (unfinalized) `#744` candidate from a predecessor continuation whose outputs include at least one `workspace-path` source (`path-backed`) is atomically marked `superseded_on_rotation` (recording the superseding `continuationIndex`).
   - Subsequent attempts to finalize a superseded candidate fail closed without mutating the accepted result head or advancing `resultRevision`.
   - The successor continuation must submit a fresh candidate under its own `(continuationIndex, childSessionId, launchGeneration)` provenance.
   - Already-finalized results from predecessor continuations remain valid immutable history and can serve as `ResultPredecessor` for successor candidates.
   - Pending artifact-only candidates (whose declared outputs are exclusively immutable `server-artifact` references) do not depend on mutable worktree paths and are not invalidated by worktree handoff, though any new submission from a fenced predecessor remains blocked.
3. **Late/fenced predecessor rejection:** Candidate submissions from any fenced predecessor (`continuationIndex < active`, wrong `childSessionId`, stale `launchGeneration`, or mismatched `sidecarGeneration`) fail closed without consuming candidate quota or mutating pending/accepted heads.

## Version-1 backward compatibility (no historical rehashing)

Existing v1 single-session records remain fully valid and retain their exact original digests:

- **v1 `#742` report streams (`schemaVersion: 1`, `orkworks.research-report.v1\n`):** Project cleanly to the v2 7-tuple logical stream key and `ContinuationProducerProvenance { continuationIndex: 0, childSessionId, launchGeneration }` with the original v1 `contentDigest` preserved byte-for-byte.
- **v1 `#744` result candidates and finalized results (`schemaVersion: 1`, `orkworks.assignment-result-candidate.v1\n` / `orkworks.assignment-result.v1\n`):** Project cleanly with `ContinuationProducerProvenance { continuationIndex: 0, childSessionId: assignmentIdentity.childSessionId, launchGeneration: authorityGeneration.generation }` and preserve their original v1 digests with zero historical rehashing.

## Descriptive-only `continuationCount` for `#745` configuration learning

For `#745` repository-scoped configuration learning, each logical assignment observation records a descriptive-only unsigned integer:

- `continuationCount`: integer `0..=4` representing the number of continuation rotations performed within that logical assignment (`0` for single-session v1 or unrotated v2 assignments; `N` when continuation slots `0..=N` were activated).
- **Strict scoring isolation:** Like `timeCostEvidence`, `continuationCount` is descriptive metadata only. It must **never** alter `#744` overall verdict (`Meets requirements` / `Needs rework` / `Unassessed`), completeness percentage, quality ratings, or `#745` role/skill scoring, ranking, or eligibility decisions.

## Offline verification scope

The dormant Rust module `crates/orkworksd/src/taskmaster/continuation_provenance/` encodes these closed schemas, domain-separated canonical digests, stream/evaluation state transitions, rotation superseding, predecessor fencing, v1 compatibility projection (verified directly against retained v1 bytes in `docs/validation/child-source-vectors.json`), and `#745` descriptive-only `continuationCount` scoring-invariance checks. It exposes no live HTTP routes and grants no runtime activation authority.
