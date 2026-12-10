---
type: Validation Evidence
title: Windows Git Changes serial capture stage profile
description: Aggregate native timing evidence separating worktree I/O and Git object lookups for issue 2989.
tags: [orkworks, windows, git, performance, validation]
status: stable
---

# Windows Git Changes serial capture stage profile

[Issue #2989](https://github.com/Rambolarsen/orkworks/issues/2989)
remains open. This is evidence, not a production optimization design or
release claim. It follows the failed [open-batching qualification](https://github.com/Rambolarsen/orkworks/pull/3182)
and [timeout-only candidate](https://github.com/Rambolarsen/orkworks/pull/3008).
Both prior draft heads were left unchanged.

## Summary

Two storage-dependent I/O costs dominate the measured ordinary serial capture:
native pinned worktree opens and old Git object header reads (with a small indexed-control contribution).
On large local-clone first-touch fixtures these stages together consumed roughly
87–90% of the entire elapsed capture, before the five-second limit stopped
the comparison. The actual byte-equality comparison, metadata and bounded
worktree content read were small contributors in these fixtures.

The old-object header cost was negligible with packed objects in a matched
standalone API probe and in a supplemental module-level capture. Native
worktree opens still exhausted the first-touch capture budget on large packed
fixtures. All four large packed fixtures completed on their third pass, after
earlier passes had warmed portions of the worktree. This does not qualify any
new implementation or establish that packing a user's repository fixes
first-touch capture.

## Method and boundary

- Windows x64, reported OS version 10.0.26300.0; Rust 1.100.0, Git
  2.56.1.windows.2, locked git2 0.20.4. Refreshed baseline commit
  [2cdcaaba](https://github.com/Rambolarsen/orkworks/commit/2cdcaaba327d9baa16b020be1da43984b06ba8f6).
- Actual optimized sidecar unit-test capture entry, with temporary
  aggregate timing wrappers only. The wrappers time the existing pinned
  open, metadata, bounded read/close, line-ending clean, descent/prepare,
  expected-mode and visit callbacks. Nested scopes separately measure
  existing old-blob header/load/copy and comparison calls, and
  line-ending attribute/config retrieval. Nested timings are inclusive
  and must not be added again to their enclosing callback.
- Generated local Git fixtures contained 400, 2,995 or 4,403 tracked
  files across directories of up to 80 files, varied text sizes,
  explicit text/line-ending attributes and an ignore rule. A clean clone
  and a separate dirty clone per size had known expected zero or three
  changes (staged then unstaged final text, another modified file, a new
  file, and an ignored file). Complete results checked exact paths,
  statuses and line totals. Fixture Git commands ran only during setup.
- The full sidecar fixtures used local clones without object hardlinks,
  intended to retain loose objects; their packfile count was not recorded.
  Below, “Loose” designates that local-clone setup, not independently
  verified all-loose storage in those full captures. A separate
  standalone probe checked the pack directory and used two alternating
  loose/packed clone pairs, reading 400 known distinct generated blobs.
  It timed obtaining the object database handle, header lookup and
  find-blob separately; the size/type and bytes of every object were
  verified. Packed clones were created by local transport (not network).
- Supplemental optimized test harness included the exact three capture
  modules and copied the existing canonical Git path helpers and
  serialization-only location enum. It ran the same capture fixture
  with a verified packfile in each clone; it was not the full sidecar
  router or an HTTP/session-binding qualification.
- Each fixture was captured three times: first-touch, second profiled
  pass, third pass with timing aggregation disabled. No cache or
  antivirus settings were changed, and no original workspace was
  mutated. A stopped first pass only touches a prefix, so the later
  passes are not guaranteed fully warm. Cache state and other host
  activity were not experimentally controlled. The third pass is a
  directional instrumentation control, not a matched overhead estimate.

All tests were deliberately ignored/manual and used disposable directories.
Instrumentation and both temporary probe source files were removed after
measurement; the tracked Rust source was restored exactly to the baseline.
Only aggregate timings and this evidence record remain in the proposal.
The prior five-second and bounded-authority contract is unchanged.

## Actual capture outcomes

Times are full capture elapsed milliseconds, rounded; C = complete,
P = explicit partial, U = unavailable. The 400-file control establishes
that the fixture can return known correct complete results rather than
merely satisfy a timer. The larger observations are censored at the
existing deadline and not speedup ratios.

| Tracked | Changes | Loose first | Loose second | Loose third | Packed first | Packed second | Packed third |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 400 | clean | 3,463 C | 172 C | 151 C | 2,411 C | 153 C | 133 C |
| 400 | dirty | 1,073 C | 153 C | 151 C | 745 C | 167 C | 150 C |
| 2,995 | clean | 5,089 P | 5,013 P | 5,054 U | 5,027 P | 5,035 U | 2,172 C |
| 2,995 | dirty | 5,208 P | 5,049 U | 5,049 U | 5,067 U | 2,217 C | 641 C |
| 4,403 | clean | 5,129 P | 5,045 U | 5,039 P | 5,052 U | 5,038 U | 3,859 C |
| 4,403 | dirty | 5,027 P | 5,048 U | 5,022 P | 5,049 P | 5,037 U | 1,678 C |

All six small-capture observations per clone setup completed with the
known expected results. None of the 12 large loose-object observations
completed; 5 of 12 large packed-object observations completed, none on
first touch. Both diagnostic tests exited successfully because they
collected the observations, not because all captures met the budget.

## Stage attribution

Large first-touch passes (milliseconds, rounded). Counts are calls
attempted, not completed files from the entire repository. Open includes
ancestor/directory/control opens and failed control-file lookups.
Header includes the existing object database handle acquisition and
size lookup. During per-leaf comparison, header and find-blob are nested in Visit;
their aggregate totals also include other calls, such as indexed control
blobs. Expected includes per-leaf line-ending/attribute work, whose
counters can include multiple lookups. Do not add the nested totals
to their enclosing callbacks.

| Representation | Tracked / changes | Native opens (calls) | Blob header (calls) | Find-blob | Expected | Visit | Metadata | Bounded read/close |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Loose | 2,995 clean | 2,716 (798) | 1,856 (712) | 81 | 201 | 1,939 | 12 | 26 |
| Loose | 2,995 dirty | 2,677 (882) | 1,883 (753) | 99 | 238 | 1,987 | 15 | 47 |
| Loose | 4,403 clean | 2,691 (732) | 1,855 (615) | 75 | 184 | 1,932 | 11 | 35 |
| Loose | 4,403 dirty | 2,580 (899) | 1,831 (803) | 87 | 217 | 1,922 | 13 | 38 |
| Packed | 2,995 clean | 4,501 (1,213) | 6.7 (1,118) | 20 | 321 | 33 | 19 | 53 |
| Packed | 2,995 dirty | 4,346 (2,154) | 7.3 (2,006) | 22 | 478 | 40 | 27 | 74 |
| Packed | 4,403 clean | 4,491 (1,721) | 5.3 (1,610) | 16 | 374 | 28 | 22 | 58 |
| Packed | 4,403 dirty | 4,394 (2,061) | 5.6 (1,912) | 18 | 425 | 33 | 25 | 71 |

On the large local-clone second profiled passes, native opens took
2,152–2,401 ms and old headers 2,009–2,173 ms; expected callbacks took
309–389 ms. Across first/second large local-clone passes, the configuration
handle operation took under 0.5 ms in aggregate per run; configuration
value queries took 24–58 ms, while attributes took 158–327 ms. None
accounts for the main exhaustion. The old/new byte-equality operation
took under one millisecond per profiled large local-clone pass. The 400-file
clean first-touch loose control measured 1,811 ms native opens and
1,333 ms old headers within a 3,463 ms complete capture.

Packed large second profiled passes measured 4.1–7.9 ms old headers.
Native opens ranged from about 1,505 to 4,254 ms, and the one complete
second pass (2,995 dirty) took 2,217 ms. A third unprofiled pass
completed on each packed fixture. These are sequential observations on
different clones and not an attribution of the entire elapsed difference
to packing alone.

## Standalone object-database probe

Each row read and validated 400 generated blob headers and contents.
Elapsed milliseconds, rounded to three decimals; ODB = handle acquisition,
Header = header read from that handle, Blob = repository find-blob.
Measured on alternating pairs of disposable clones, with zero packfiles
for loose and one packfile for packed. No changes to capture behavior.

| Pair | Storage | Pass | ODB | Header | Blob | Full loop |
| ---: | --- | --- | ---: | ---: | ---: | ---: |
| 0 | loose | first | 0.426 | 1,318.498 | 47.075 | 1,366.590 |
| 0 | loose | second | 0.020 | 23.546 | 24.813 | 48.536 |
| 0 | packed | first | 0.277 | 8.087 | 0.914 | 9.365 |
| 0 | packed | second | 0.013 | 0.086 | 0.806 | 0.969 |
| 1 | packed | first | 0.447 | 10.514 | 1.325 | 12.407 |
| 1 | packed | second | 0.015 | 0.120 | 1.138 | 1.378 |
| 1 | loose | first | 0.308 | 364.185 | 36.700 | 401.500 |
| 1 | loose | second | 0.016 | 16.223 | 19.804 | 36.161 |

The measured bottleneck is the header lookup operation, not repeated acquisition
of the database handle. Storage representation was verified for this probe;
the first-touch filesystem state was not independently cold.

## Next decision

Do not increase the deadline, change the user's object storage, remove the
old-object size/read validation, use timestamps instead of content, or
activate the prior concurrent-open candidate. The existing header lookup
enforces the input bound before old content is loaded; its cost is not
evidence that the check can be discarded.

A future test-only optimization proposal should deal with both native
worktree-open and object-header costs while retaining the existing
read-only, no-follow, object/input validation, candidate and output
limits and explicit incomplete results. It should first establish
representative verified loose/packed fixtures, controlled first-touch
and subsequent-pass profiles, and keep known complete/partial outcomes as
the primary oracle. The object-storage comparison is directional
evidence until paired native qualification on the actual affected
worktrees is possible. Source behavior, security bounds and production
activation remain unchanged; a concrete new architecture requires owner
review.
