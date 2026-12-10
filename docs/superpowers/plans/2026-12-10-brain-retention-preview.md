---
type: Implementation Plan
title: Brain report retention preview
description: Deliver the accepted #2173 preview-only sidecar and Settings slice.
tags: [orkworks, taskmaster, retention, preview, privacy]
status: draft
workflow_status: implemented-preview-only-verification-pending
---

# Brain report retention preview implementation plan

Goal: an explicit read-only selected-workspace preview of eligible and
protected current Brain snapshots. [Accepted design](../specs/2026-12-10-report-diagnostic-retention-preview-design.md).

Owner approval: “i approve” after merged #3207. Keep deletion and saved
settings unchanged. No real user corpus or native coding tool required.

## Delivery units

- [x] **Predicate and wire contract:** add `taskmaster/retention_preview.rs`
  with a fixed typed `off` / `available` / `unavailable` result and bounded
  rows. Use one captured UTC instant, validated exact IDs and records, latest,
  previous, scored baseline, current-run, all forward and reverse pins. Test
  boundary ages, links, malformed state, off and duplicate IDs first.
- [x] **Owner-bound capture:** observe `RecommendationStore`'s idle
  operation epoch without claiming its exclusive guard, and reuse existing Unix
  descriptor-relative readers. Refuse if any owner operation occurs; keep Windows
  unavailable pending native read-sharing qualification. Capture actual selected workspace instance, lease,
  and store owner under short memory guards; release before file I/O. Refuse
  running/draining Brain work; capture report and complete canonical
  recommendations, reject SQL markers, nonempty journals and unknown entries,
  bound all reads/enumeration/re-reads. Revalidate exact bytes/identities, owner
  and currentness. Do not acquire Brain write lock across I/O: start holds
  application/registry guards before saving, so a write-blocking preview would
  create contention. One admitted worker per sidecar with the approved
  deadline; timeout retains its slot until exit. No mutation-capable
  recovery APIs. Add owned synthetic fixture, redirect, journal, cutoff,
  concurrent owner and boundary regressions; unsupported native profiles deny.
- [x] **HTTP and Electron:** narrow authenticated POST preview request with
  independent integer days 0–999; no body-selected path or sidecar URL. Main
  owns one IPC path and current generation/workspace fences; fixed bounded
  response, no settings or inference calls. Test auth, malformed/extra input,
  timeout/slot, scope changes, and typed output.
- [x] **Settings:** render separate transient Preview control in Session
  retention, proposed days 30, independent of autosave controls. Show off,
  available, fixed protected/unavailable reasons, recoverability unknown,
  no promised freed bytes and unqualified legacy/diagnostics. Drop stale
  results when threshold or workspace changes. Test explicit action and no
  writes, stale responses, counts/rows and failure; update source user docs.
- [ ] **Verify:** focused Rust and desktop regressions, native containment on
  supported platforms, full repository checks, current-diff review and CI.
  Keep unsupported or unqualified platform paths unavailable; do not infer
  packaged support. Record remaining expiry/recovery and diagnostic gates.

## Review disposition

Architecture/data authority is the approved design; implementation is bounded
and reversible (no stored data changes). Risk lies in false completeness,
blocking store/publication under workspace locks, unsupported platform root
binding, and stale output. Non-mutating capture and generation revalidation,
strict typed projection, native evidence and the independent preview request
are acceptance gates. Review exact implementation, not just test names.

Focused local verification: final source Rust preview tests (12), synthetic
Brain publication regression (1), and desktop IPC/decoder/component tests (18)
passed. The owner guard was replaced by an optimistic monotonic operation epoch
after independent review identified publication contention. The follow-up review
found no remaining material issues. Windows is intentionally unavailable pending
native qualification; full repository validation and the PR review gate remain
separate.
