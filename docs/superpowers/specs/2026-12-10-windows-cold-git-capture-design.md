---
type: Design
title: Qualify bounded Windows worktree capture opens
description: Proposed test-only qualification of bounded concurrent file opens within the existing uncommitted capture contract.
tags: [orkworks, windows, git, performance, qualification]
status: draft
workflow_status: accepted
---

# Qualify bounded Windows worktree capture opens

Proposal for [#2989](https://github.com/Rambolarsen/orkworks/issues/2989).
The existing five-second capture budget and read-only, no-follow authority in
[session Git changes](../../../specs/session-git-changes.md) remain binding.
No runtime behavior, product specification, or accepted ADR changes in this
proposal. The owner approved test-only candidate implementation and benchmarking on 2026-12-10; native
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

## Approved test-only qualification plan

1. Isolate the smallest test-only seam in the Windows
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

## Native qualification result — debug

**No-go for production activation.** The opt-in candidate and known-change
regression ran on Windows x64 with the actual capture code (Rust 1.100.0).
The focused Git Changes/handler suite passed 31 tests, with the explicit
native qualification fixture ignored by default. The red test first failed
on zero candidate opens against serial; it then passed with the candidate
selected. Cleanup, ordinary directory fallback and per-admission stop
tests passed. No changes to the production path were selected.

The diagnostic fixture cloned local disposable repositories with nested
directories and 2,995 or 4,403 tracked files, varied text sizes, ignore and
line-ending rules. Pair 0 was clean; pairs 1–2 contained predetermined
staged/unstaged and new changes. First-touch refers to capture immediately
after fixture setup, not an independently verified cold NTFS cache.

| Tracked | Pair | Serial first-touch | Serial warm | Batch first-touch | Batch warm |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 2,995 | 0 | 5,155 P | 5,047 U | 5,006 U | 5,007 U |
| 2,995 | 1 | 5,154 U | 5,104 U | 5,009 U | 5,008 U |
| 2,995 | 2 | 5,108 P | 5,058 U | 5,007 U | 5,011 U |
| 4,403 | 0 | 5,092 P | 5,055 U | 5,007 U | 5,010 U |
| 4,403 | 1 | 5,221 U | 5,059 U | 5,008 U | 5,010 U |
| 4,403 | 2 | 5,080 P | 5,016 P | 5,008 U | 5,012 U |

Elapsed milliseconds, rounded; P = explicit partial, U = unavailable.
All 24 debug passes failed the complete-result gate. All 12 candidate
passes reported traversal-budget exhaustion, not a clean result. Peak
outstanding opens and held candidate leaf handles were four. First-touch
candidate batches opened 1,067–1,467 leaves before stopping and spent
1.47–1.58 seconds waiting for the opens; warm batches opened
1,867–2,599 leaves and spent 0.99–1.17 seconds waiting for opens. The
remaining traversal work still consumed most of the available time.
Observed maximum batch lifetime upper bounds ranged from 23.2 to 59.0 ms.
The diagnostic test returned success because it collected all observations;
that is not a performance pass. Post-capture ordinary rename checks passed.

Independent source review and scoped tests do not resolve enumeration
limit look-ahead equivalence or the editing-interference acceptance gate.
The full repository verifier stopped at its prerequisite check: Node 22
is pinned but the available Node is 24.22.3. No production activation or
complete-result timing improvement is established. The five-second
contract remains unchanged; the test-only work is evidence for #2989.

## Native qualification result — release

The optimized build passed the same 31 focused tests, with the benchmark
ignored by default. Its independent fixture pairs produced:

| Tracked | Pair | Serial first-touch | Serial warm | Batch first-touch | Batch warm |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 2,995 | 0 | 5,180 P | 5,040 U | 5,006 U | 5,007 U |
| 2,995 | 1 | 5,138 U | 5,038 U | 5,022 U | 5,016 U |
| 2,995 | 2 | 5,107 P | 5,025 P | 5,007 U | 5,010 U |
| 4,403 | 0 | 5,225 U | 5,046 U | 5,009 U | 5,009 U |
| 4,403 | 1 | 5,182 U | 5,042 U | 5,008 U | 5,009 U |
| 4,403 | 2 | 5,101 P | 5,040 U | 5,008 U | 5,011 U |

Elapsed milliseconds, rounded; P = explicit partial, U = unavailable.
All 24 release passes failed the complete-result gate. Ten candidate
passes reported traversal-budget exhaustion; two reported overall
capture-budget exhaustion following partial work. No result was complete.
Candidate first-touch opens ranged from 1,319–1,559 leaves and their open
wait from 1.47–1.60 seconds; warm opens were 2,527–2,787, with
1.06–1.21 seconds of open wait. The peak bound remained four and the
maximum batch lifetime upper bounds ranged from 20.2–30.2 ms. All
post-capture ordinary rename checks passed.

## Decision

Across both build profiles, none of the 48 representative captures
returned a complete result. This is a failed qualification, not a speedup
claim: the elapsed times are censored by the five-second budget and the
large-fixture complete-result/patch equivalence oracle was not reached.
Do not select the candidate in production or enlarge the budget. Keep
the prototype and its reproducible fixture only on the draft review
branch, with the issue open. Further investigation should measure the
remaining sequential validation/comparison stages on disposable fixtures
before proposing another change. Unresolved boundary and editing
interference qualifications are explicit additional no-go conditions.

## Review boundary

The proposed change has localized state but nontrivial concurrency,
resource-lifetime and native-I/O uncertainty. This plan deliberately stops
at a test-only investigation; no rollout, schema migration, authority
change or user-facing claim follows from the stand-in measurements.