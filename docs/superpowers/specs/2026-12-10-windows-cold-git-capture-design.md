---
type: Design
title: Qualify bounded Windows worktree capture opens
description: Proposed test-only qualification of bounded concurrent file opens within the existing uncommitted capture contract.
tags: [orkworks, windows, git, performance, qualification]
status: draft
workflow_status: proposed
---

# Qualify bounded Windows worktree capture opens

Proposal for [#2989](https://github.com/Rambolarsen/orkworks/issues/2989).
The existing five-second capture budget and read-only, no-follow authority in
[session Git changes](../../../specs/session-git-changes.md) remain binding.
No runtime behavior, product specification, or accepted ADR changes in this
proposal. Owner approval is required before candidate implementation; native
qualification and a separate activation decision are required for production.

## Evidence and decision

The earlier timeout-only approach ([closed PR #3008](https://github.com/Rambolarsen/orkworks/pull/3008))
did not meet the ordinary-worktree requirement. The issue records cold
Windows captures of 2,995 and 4,403 files exceeding five seconds, and a
2,995-file release capture of roughly 18.1 seconds; warm release captures
were under five seconds. The current walker already pins ancestors and
compares tracked file content rather than assuming equality from timestamps.

On 2026-12-10, two disposable Windows x64 Rust 1.100.0 stand-ins used the
existing native open settings and 2,995 generated files of 2 KiB each.
No original repository files were read or changed by these stand-ins.
First-pass measurements came from distinct newly generated fixtures;
second passes were warm on the respective fixture. No operating-system
cache eviction or antivirus changes were performed.

| Experiment | Serial first pass | Four-worker first pass |
| --- | ---: | ---: |
| Open, metadata and read | 2,076 ms | 672 ms |
| Open only in batches; sequential metadata and read | 2,165 ms | 922 ms |

The second experiment measured 1,978 ms of serial open time and 187 ms of
sequential validation/read time. Four-open warm timing was 239 ms on the
serial-first fixture; serial warm timing was 212 ms on the batch-first
fixture. The measurements are directional, not paired cold-cache benchmarks,
and exclude Git comparison, ignore processing and rendering. They do not
establish that real captures meet the five-second limit.

Qualify the narrower candidate: bounded opens only, with all other
processing sequential. Duplicate metadata elimination alone is unlikely
to address the measured cost. Parallel content processing adds shared
budget and comparison complexity without evidence it is necessary.
Do not increase the timeout, skip content verification using timestamps
or index metadata, or introduce a persistent cache.

## Candidate boundary

- Initially compile the strategy only in tests and select it explicitly
  for an Uncommitted Windows capture. Preserve the existing production
  serial path, branch-document traversal, non-Windows implementation and
  committed comparison. No new dependency or externally exposed switch.
- Retain the existing admitted capture worker and all root/ancestor
  directory custody and authority checks. Within a pinned directory,
  use no more than four scoped standard-library open workers across the
  capture, with at most four outstanding candidate opens/handles and no
  unbounded queue. Reuse the existing pinned open operation unchanged.
- Enumeration hints may group consecutive apparently ordinary leaves;
  they never establish type, authority, or equality. Charge each candidate
  once against the existing enumeration limit before admission. Process
  authoritative handle information, callbacks, ignore/attribute decisions,
  content reads, equality and rendering serially in traversal order.
  If a group cannot safely continue, settle its outstanding opens and
  release unused handles before the existing sequential path handles the
  remaining entries without charging them again. Preserve the serial prefix: an
  enumeration or listing error found by look-ahead must not discard earlier
  eligible entries or be attributed to them. If time expires, stop rather
  than extend processing to recover that prefix. Do not retain speculative
  sibling handles across directory descent or read content speculatively.
- Share the existing capture and traversal budget boundaries, including setup,
  rather than starting a new budget for each batch. Measure full elapsed
  capture time from entry through final cleanup separately from traversal time.
  Stop accepting opens at exhaustion or a terminating error; settle and
  join all admitted calls, release unused handles and retain the admitted
  capture slot until cleanup completes. Native calls are cooperative,
  not forcibly interruptible. Never report a complete/clean result
  from unfinished work. Preserve established partial/unknown behavior
  and every candidate, input, streaming, patch and rendered-text limit.
- Retaining multiple sibling handles temporarily can interfere with
  ordinary editing; measure this cost and do not broaden sharing flags
  to hide it. The candidate does not grant path or process authority,
  invoke Git commands during capture, or write to the registered worktree.

## Qualification plan (not authorized for implementation yet)

1. After approval, isolate the smallest test-only seam in the Windows
   walker and Uncommitted capture adapter. Add deterministic tests first:
   reference-serial equivalence (including ignore/attributes and line
   endings), callbacks in each run's own enumeration order, bounded opens,
   cleanup on stop/error, unexpected classification, deadline/candidate
   exhaustion and accurate
   incomplete results. Retain the existing authority regression suite
   and default serial behavior. Confirm the test seam cannot be selected
   in a normal build.
2. Run the actual Git capture on disposable ordinary repository fixtures
   of about 2,995 and 4,403 tracked files with representative nested
   directories, content sizes, ignore rules and attributes, and known
   clean, modified and untracked results. Compare status, normalized
   entries, totals and patch notices against independently known expected
   results and the serial reference; do not require identical native
   enumeration order or opaque snapshot identifiers across runs. Also
   cover bounded incomplete results with a known enumeration sequence.
   Repeat serial/candidate first-touch and warm passes in both debug and
   release builds on Windows, alternating fixture order and recording
   file counts, capture duration, stage timings, peak open handles and
   stop reasons without recording file content. Report cache state as
   observed, not as independently verified cold if it cannot be established.
3. Require the previously failing workload to reproduce under the serial
   path and the candidate to complete correctly within five seconds in
   both builds for both representative sizes. Repeat at least three
   independent first-touch pairs per size/build, retaining all results;
   require all candidate runs to meet the bound. Compare warm medians
   against serial (proposed maximum extra 100 ms). Record environmental
   limits and editing interference. Demonstrate that no handles persist
   after capture, compare held-handle duration and ordinary save/rename
   outcomes with serial on disposable fixtures, and obtain owner acceptance
   of any increased editing interference before activation. If the failure
   cannot be reproduced, the bound is missed, or the safety/equivalence checks fail, do not
   recommend activation. Run the scoped Rust tests and repository checks.
4. Publish evidence for a separate owner decision. Until qualification
   and approval, retain the serial implementation as the only production
   path. If evidence is inconclusive, leave #2989 open rather than trading
   authority or accuracy for a timing improvement.

## Review boundary

The proposed change has localized state but nontrivial concurrency,
resource-lifetime and native-I/O uncertainty. This plan deliberately stops
at a test-only investigation; no rollout, schema migration, authority
change or user-facing claim follows from the stand-in measurements.