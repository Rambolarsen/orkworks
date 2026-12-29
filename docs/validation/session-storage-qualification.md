---
type: Validation Record
title: SQLite session storage on macOS arm64 and Windows x64
description: Measured budgets, recovery and failure evidence for the SQLite session storage in feature builds, and what was not proven.
tags: [orkworks, sessions, sqlite, performance, recovery, qualification]
status: stable
---

# SQLite session storage on macOS arm64 and Windows x64

Tracking: [#1247](https://github.com/Rambolarsen/orkworks/issues/1247) and, for Windows,
[#3950](https://github.com/Rambolarsen/orkworks/issues/3950). This is the
evidence for steps 8a and 9 of the
[activation plan](../superpowers/plans/2026-12-22-sqlite-activation.md), against the
budgets of the [accepted design](../superpowers/specs/2026-11-01-sqlite-session-storage-design.md).

Except in the [Windows section](#windows-x64), the numbers come from
[workflow run 51953125004](https://github.com/Rambolarsen/orkworks/actions/runs/51953125004)
of 2026-12-26 at commit `5b5d3a62`: GitHub's `macos-15` arm64 runners, a release build
with the `sqlite-activation` feature, and synthetic sessions in temporary folders. No
personal workspace was read or switched.

## Session list response size

For [#3401](https://github.com/Rambolarsen/orkworks/issues/3401), the storage
benchmark measures the raw JSON body of `GET /sessions` without a selected
session. The first sample is the first refresh during typing, after the five
synthetic tools start. The report also shows peak bytes during typing and
during concurrent search. HTTP headers and history pages are separate.

| Runner and storage | 724 past sessions | 10,000 past sessions |
| --- | ---: | ---: |
| [macOS JSON](https://github.com/Rambolarsen/orkworks/actions/runs/51953125004) | 1,866,498 | 25,623,397 |
| macOS SQLite | 12,256 | 12,256 |
| [Windows JSON](https://github.com/Rambolarsen/orkworks/actions/runs/52109346132) | 1,858,793 | 25,517,348 |
| Windows SQLite, run 1 | 12,213 | 12,222 |

These are peak bytes from the earlier `refresh.responseBytes` artifacts.
JSON includes past sessions. Every SQLite sample must contain exactly the
five running IDs once each. The fixture fails above 32 KiB, leaving more than
twice the measured size for variation. This check applies only to the fixed
workload. It sets no size limit on real workspaces or selected-session reads.

## Budgets

Five running sessions that keep printing, and 724, 10,000 or 100,000 past ones. Each
cell is the worst of three runs, in milliseconds unless it says otherwise.

| Measure | Budget | 724 | 10,000 | 100,000 |
| --- | ---: | ---: | ---: | ---: |
| History page, cold, p95 | 250 | 112 | 186 | 125 |
| History page, warm, p95 | 100 | 2.3 | 2.3 | 4.3 |
| Selective search, p95 | 250 | 1.7 | 3.9 | 22.5 |
| Broad search, p95 | 250 | 2.5 | 4.4 | 25.1 |
| Typed key until shown, p95 | 50 | 1.6 | 1.3 | 1.0 |
| Typed key until shown, p99 | 100 | 11.0 | 5.1 | 1.7 |
| The same while searching, p95 | 50 | 2.9 | 2.8 | 1.5 |
| The same while searching, p99 | 100 | 11.3 | 12.9 | 3.3 |

Growth from 724 to 100,000 past sessions:

| Measure | Budget | Measured |
| --- | ---: | ---: |
| Sidecar memory | 32 MiB | 12.1–12.5 MiB |
| Typed key, p95 and p99 | 5 and 10 ms | None |
| Renderer: loaded rows and memory | 200 rows, 10 MiB | Asserted by `pagedHistoryMemoryElectron.test.mjs` |

The JSON storage on the same kind of runner, measured once, for comparison:

| Measure | JSON, 724 | JSON, 10,000 | SQLite, 100,000 |
| --- | ---: | ---: | ---: |
| Refresh of the session list, p95 | 9.4 s | 125 s | 0.12 s |
| Size of its response | 1.9 MB | 25.6 MB | 12 KB |
| Sidecar memory | 37 MiB | 136 MiB | 42 MiB |

Two costs have no budget. Switching a workspace took 5 seconds at 724 sessions, about
one minute at 10,000 and 21 to 28 minutes at 100,000. Opening a switched workspace took
0.2 seconds at 724 sessions and up to 8.5 seconds at 100,000.

## Data, recovery and failures

`scripts/prove-session-storage.py` ran on macOS arm64 and Linux against the real
sidecar. It showed that:

- a switch killed at four different moments can be recovered;
- all 305 imported sessions, their organization choices and saved output equal their
  JSON sources;
- a session of Claude Code, Codex, OpenCode, Antigravity and Copilot can be started, renamed,
  ended, archived, restored and deleted, and all but Copilot resumed, without a change to
  any JSON session file;
- a backup restores after damage, including sessions made after the switch;
- a busy database, a damaged one and a full disk give a visible error while typing
  goes on;
- the text of a deleted session leaves the database file.

## Windows x64

Measured on 2026-12-26 and 2026-12-27 on GitHub's `windows-2022` runners with the same
script, budgets and kind of data. Each cell is the worst of eleven runs at 724 sessions, six at
10,000 and five at 100,000, from workflow runs
[52009877684](https://github.com/Rambolarsen/orkworks/actions/runs/52009877684) (cancelled later),
[52020374273](https://github.com/Rambolarsen/orkworks/actions/runs/52020374273),
[52050113820](https://github.com/Rambolarsen/orkworks/actions/runs/52050113820),
[52074170465](https://github.com/Rambolarsen/orkworks/actions/runs/52074170465),
[52094815948](https://github.com/Rambolarsen/orkworks/actions/runs/52094815948) and
[52109346132](https://github.com/Rambolarsen/orkworks/actions/runs/52109346132).

| Measure | Budget | 724 | 10,000 | 100,000 |
| --- | ---: | ---: | ---: | ---: |
| History page, cold, p95 | 250 | 125 | 133 | 174 |
| History page, warm, p95 | 100 | 1.4 | 1.6 | 2.1 |
| Selective search, p95 | 250 | 1.5 | 3.1 | 29.5 |
| Broad search, p95 | 250 | 1.7 | 3.2 | 26.1 |
| Typed key until shown, p95 | 50 | 13.4 | 13.2 | 14.1 |
| Typed key until shown, p99 | 100 | 18.9 | 18.9 | 19.3 |
| The same while searching, p95 | 50 | 13.4 | 12.8 | 14.4 |
| The same while searching, p99 | 100 | 18.6 | 18.0 | 21.0 |

From 724 to 100,000 sessions the sidecar's memory grew by at most 2.7 MiB, the p99 of a key
by at most 1.5 ms, and by at most 5.2 ms during a search. With JSON files on the same kind of
runner, a refresh of the list took 5 to 6 seconds at 724 sessions and 65 at 10,000.

| Cost without a budget | 724 | 10,000 | 100,000 |
| --- | ---: | ---: | ---: |
| Switching a workspace | 36–76 s | 9–14 min | 86–154 min |
| Opening a switched workspace | 0.2–0.4 s | 2–3 s | 21–41 s |

One of the five runs at 100,000 sessions missed a budget: one of its 20 cold pages waited
longer than a second for the disk and was stopped with an error, where no failed page is
allowed. [#3973](https://github.com/Rambolarsen/orkworks/pull/3973) now reads such a page a
second time. No page waited that long in the two runs after it, so they do not show that this helps.

On 2026-12-27 the owner accepted these speeds for Windows, with the slow switch. A workspace
of 100,000 sessions is not supported there. The workflow therefore measures Windows up to
10,000 sessions.

`scripts/prove-session-storage.py` passes on Windows with everything listed above except the
full disk, which it cannot produce there. In the last run above it stopped at first
because one key took 119 ms after a session was resumed. The script allows 100 ms for its
slowest key, which is stricter than the p99 budget. The cause is not known, and a rerun of the job
passed. The script now
names the tool and the time of every key when that happens.

## SQLite version

ADR 0158 moved the bundled SQLite to 3.54.0. Databases written by SQLite 3.46.0, with and
without a leftover `-wal` or journal, kept their data. Codex and OpenCode lookups work. The
advisory scan of 2026-12-26 no longer reports RUSTSEC-2026-0459. It has one vulnerability,
RUSTSEC-2026-0620 in `curve25519-dalek`, which concerns nightly AVX-512 builds that
OrkWorks does not make.

## Problems found on the way

| Problem | Fixed in |
| --- | --- |
| The check for later JSON changes held the whole import manifest in memory: 111 to 121 MiB at 100,000 sessions | [#3948](https://github.com/Rambolarsen/orkworks/pull/3948) |
| Broad searches passed the read limit | [#3944](https://github.com/Rambolarsen/orkworks/pull/3944) |
| The first page of a cold database failed when the disk was slow | [#3949](https://github.com/Rambolarsen/orkworks/pull/3949) |
| The text of deleted sessions stayed in free space of the file | [#3946](https://github.com/Rambolarsen/orkworks/pull/3946) |

## Not proven

- **Real coding tools.** Stand-in programs took their place. Copilot's resume needs its
  installed hook and was not exercised.
- **A signed package.** The build came from source.
- **Very slow disks.** One cold page at 10,000 sessions took 1.16 seconds. A read that
  waits longer than one second is stopped with an error, and the list then has to be
  loaded again. That happened in one of three later measurement runs of the same storage
  code, [run 51972665741](https://github.com/Rambolarsen/orkworks/actions/runs/51972665741).
  The other two met every budget.
- **An empty terminal on macOS.** In three later runs of the proof on 2026-12-26, a new
  session showed no output for 30 seconds. At least two of them were in a workspace that
  still used JSON files. The cause is not known. It did not come back in the six runs
  that completed after [#3951](https://github.com/Rambolarsen/orkworks/pull/3951) made the
  test driver read the sidecar's log.
- **A macOS runner that stops.** About half of the full macOS suites that ran for more than
  a few minutes on 2026-12-26 and 2026-12-27 ended because GitHub lost the runner, on
  several branches. No test failed in them, and no log is left. Since the
  build has a step of its own, all of them stopped in the test step. Two reported their progress
  outside the runner, one of which was cancelled after it had been silent for 20 minutes. Both
  went silent within half a minute after the build ended. The last report of the other named
  [a group of 12 tests](https://github.com/Rambolarsen/orkworks/actions/runs/52146736890),
  two of which start a suspended process and kill it. On ten other runners those tests then ran
  9,000 rounds, apart and together, without a loss. The cause is not known. Neither OrkWorks nor
  the hosted runners are ruled out. One place in the code can in theory signal a stranger:
  `finish_child` in `providers.rs` can end a process group by its number after its leader was
  reaped, when the system may have given the number to another group. Nothing shows that this
  happened here.
- **Typing during a search.** In
  [run 51999568676](https://github.com/Rambolarsen/orkworks/actions/runs/51999568676), one of three measurement jobs was over a
  budget: with 10,000 sessions the p99 delay of a key during a search grew by 11.86 ms,
  where 10 ms is allowed. The other two jobs met every budget.
- **Three timing tests on macOS.** #3951 corrected them, and the full suite then passed
  twice. In the first run it had 4,631 passes and three failures:
  `admit_publication_serializes_result_publication_with_revocation`,
  `process_runner_waits_briefly_for_exit_after_prompt_write_fails` and
  `output_within_startup_grace_is_replayed_without_marking_attention_working`. They are
  outside the storage code and depend on how fast the runner is.
- **Windows.** A full disk. The owner's personal build was installed and proved on a hosted
  runner only. No released build has the feature on any platform.
