---
type: Qualification Packet
title: Prepared parent native continuation canary
description: Stdio MCP canary inputs, five unverified attempts, most recently the expected session entry with additional listing entries.
tags: [orchestration, copilot, continuation, qualification]
status: draft
workflow_status: corrected-startup-attempt-spent
---

# Prepared parent native continuation canary

[#1573](https://github.com/Rambolarsen/orkworks/issues/1573) prepares the next
native research step under [#742](https://github.com/Rambolarsen/orkworks/issues/742).
The [plan](../superpowers/plans/2026-11-08-parent-native-packet.md) reuses the
[offline peer](parent-continuation-fixture.md) without changing it. Preparation
uses only Python fake clients and the fixture stdio server. No Copilot process,
discovery command, SDK/ACP server, model or credential discovery has run for this
packet during preparation. Five separately owner-approved batches later stopped
[unverified](parent-native-canary.md) on 2026-11-09, each with raw-root deletion confirmed.
#740 stays closed; all three native checks remain **unverified**.

## Exact packet

Sources live in
[the test-only packet directory](https://github.com/Rambolarsen/orkworks/tree/main/crates/orkworksd/tests/fixtures/parent-native-packet).

| Artifact | Meaning |
| --- | --- |
| proposal.json | Exact requested model/native identities, argv, settings, tools, prompts, startup/graph-skill content, environment and proposed budget/risks. |
| manifest.json | Closed SHA-256 set for proposal, observer, MCP server, selected static schemas and unchanged peer. It contains no approval. |
| source-contracts.json | Selected cached 1.0.90 schema definitions for stdio MCP configuration and native start/resume/tool metadata; unresolved references remain, and this is not runtime evidence. |
| mcp_server.py | Three fixture-only tools, unpredictable result nonces, current snapshot handles and fixed duplicate/gap/resume oracles. No network or production authority. |
| observer.py | Source/configuration guards, lexical metadata projection, native/helper joins, finite owned process supervisor and separately gated live entry point. |
| test_packet.py | Synthetic clients and denial tests; no coding harness launches. |

The one candidate route is standard stdio MCP 2025-06-18. Missing native negotiation,
raw-name tool mapping or correlation ends the batch without alternate names,
transport, model or retries. Static help/schema supports a candidate only.
Inline graph-skill delivery is supplied content; it does not qualify full #741
role/source delivery or grant tools.

The fixture exercises report, approval, blocker and capacity hints, duplicate
acknowledgement without another effect, overflow refresh/cursor adoption and
exact native resume. Its second server reconstructs the fixed retained fake state;
this does not demonstrate production persistence. Fresh host generation/PID and
new native session.resume must join the original exact-ID session.start/history
with an unchanged prefix. ResumeData itself contains no native session ID.

## Proposed live budget and remaining decision

The owner approved the exact proposal/manifest for one batch on 2026-11-09.
Its [receipt](parent-native-canary.md) is unverified; that one attempt is spent.
The current authorized live budget is **zero**. Another attempt needs a new exact
owner decision. The guard binds the SHA-256 of the proposal and manifest,
decision approve-one-batch and maxNativePrompts 2; missing, changed or extra fields
stop before any subprocess. This procedural research guard is not a product
credential boundary. Historical #740 decisions grant no new attempt.

The proposal allows two sequential native prompt invocations, each at most 240
seconds, four source-discovery commands at most 30 seconds each (two per phase),
600 seconds total, 24 observed tool calls and 32 observed turn/usage events. The
successful synthetic sequence uses 23 tool calls. These are **not two billable
model calls**: provider iterations, hidden requests/retries and billing remain
unknown. There is no retry, provider fallback or transport fallback.

Native Copilot uses existing HOME for normal authentication; the observer never
reads/copies credentials. Private disposable native history may contain assistant,
reasoning and synthetic tool data. The observer lexically skips those values
before JSON decoding and retains only bounded counts, booleans and digests.
Capture is requested off; effective managed capture and remote/provider retention
remain unknown. Owned-root deletion is not remote deletion or OS containment.

The fixture helper starts with env -i and explicit owned HOME/TMPDIR, PATH and
LC_ALL. macOS injects __CF_USER_TEXT_ENCODING during Python startup, so the packet
sets it to synthetic 0x0:0:0 explicitly; no inherited value is forwarded. Unknown
helper environment names fail. One owned process group is stopped on failure or
deadline; raw roots are removed by a cleanup process limited to ten seconds.
Cleanup failure makes the batch incomplete. Raw data caps are 1 MiB per file and
8 MiB total; retained summary cap is 256 KiB.

## Model-free verification

```bash
python3 -I -B -m unittest discover -s crates/orkworksd/tests/fixtures/parent-native-packet -p test_packet.py -v
```

The focused suite includes real newline stdio exchange with an
owned Python fake client, a second fresh fake process, nonce/tool/turn joins,
retained state, source drift, missing approval, identity/resume denials, private
payload decode sentinels, observed caps and owned process cleanup. POSIX process
tests are explicitly skipped on Windows; the live packet targets macOS arm64.
The docs check runs this suite before the parallel validation fixtures so
they do not compete with its owned processes. The wrapper keeps its 30-second
timeout. LF attributes preserve pinned bytes under autocrlf. No native success
is inferred from these synthetic checks or from eventual model statements alone.

Historical attempted packet identities, from source db4d33412e31ffaaecc0b7462fd5fcd7e761f22b:

- Proposal SHA-256: e84b24ab002afc8fe45ecca2a2be6976ad8d1a5fc1f53aa1e5663fe31ec4f297.
- Manifest SHA-256: 1d850a7a88a8bc098e4726c66eab1d95746331df7668c0cc3a8b812e0a2da3e8.

The code review caught missing-history resume counts, expired/deferred process
deadlines and failed-discovery accounting. Each received a failing regression
before its fix. Exact count matching uses the pinned ResumeData definition.

Local verification also completed formatting/builds, all six Rust integration
targets, 31 reporter tests, desktop type-check/native ABI check and 1,709 desktop
tests (three skipped), 1,204 docs tests/build/links and whitespace/doc/worktree
checks. The full verifier's Rust unit run had 3,282 passes, 18 ignored and one
failure in the unchanged oversized Codex help fixture: expected CodexHelpOversized,
observed CodexHelpFailed. That exact synthetic test passed in isolation; the
underlying head command produced the expected 65,537 bytes. The transient cause
remains unverified. Remaining verifier steps passed separately; the initial
nonzero result is retained rather than described as an entirely green run.
Existing Rust unused-code and bundle/circular-chunk warnings concern unchanged
surfaces and do not require packet edits. Passing current-head CI is required
before merge. Fresh medium code review approved the corrected code and final
POSIX test guard; neither the preparation writer nor reviewer ran a Copilot command.

## Model-free stop reporting revision — 2026-11-09

[#1586](https://github.com/Rambolarsen/orkworks/issues/1586) fixes the reporting gap
exposed by the [stopped attempt](parent-native-canary.md). The old receipt and its
SHA-256 stay unchanged. Nothing in this revision identifies its failure cause.

The revised observer adds optional failure and cleanupFailure objects to its
version-1 summary. They contain only a fixed phase (0 before phases, 1 new, 2
resume), an allowlisted enclosing operation stage, a fixed failure category and
a numeric OS error when available. Categories are check-failed, invalid-json,
os-error, process-timeout, process-error and unexpected-error. Unknown stages
become unknown; exception messages, class names, paths, argv, IDs and process
output are never copied into these fields.

The process projection contains started, a signed 32-bit exitCode or null, and
terminationStepsCompleted. An exit observed before termination raises is retained.
Completion means the existing TERM/wait/KILL/wait steps returned; it is not a
proof of OS confinement or absence of every descendant. A subprocess exception
can supply its numeric return code without retaining its command or output.
The stage describes the enclosing operation: an error during a native prompt
can still concern host cleanup rather than model/provider behavior.

If raw-root cleanup raises, cleanupFailure describes that separate failure and
the original failure remains intact; outcome still becomes incomplete-cleanup.
Execution limits, tool/model/source inputs, approval checks, no-retry policy and
termination/deletion behavior are unchanged. Tests use only Python fake processes
and synthetic errors, including private sentinels and a serialized summary.

Historical reporting-revision manifest SHA-256: 787dc852dc9e64d5333112fc175f96cf7e992c1b86dbbfdc38fb4cda643bdfdd.
Proposal SHA-256 remains e84b24ab002afc8fe45ecca2a2be6976ad8d1a5fc1f53aa1e5663fe31ec4f297.
The initial approval did not match the revised manifest. A later exact owner
decision covered one revised batch; its [receipt](parent-native-canary.md#revised-packet-attempt--2026-11-09)
is also unverified, with an observed native-process exit code of 1 in phase 1.
That separate attempt is spent and there is **no ongoing live authorization**.
The reporting code change itself was model-free; its later native execution is
recorded separately and does not identify the initial attempt's cause.


## Offline UUID correction — 2026-11-09

The [source audit and correction](parent-native-canary-offline-audit.md) found
that the old fake-peer ID is rejected by the pinned CLI's new-session UUID check.
The current peer/packet/argv consistently use
00000000-0000-4000-8000-000000000001, with a pure early compatibility guard.
This does not identify either historical stop or qualify native behavior.

Current corrected proposal SHA-256: 39bea8c908bb15f3d53ed8a8cd6fdbc38db341f0f30b53f0617b47929fdd027b.
Current corrected manifest SHA-256: e2cb9c9c41d2b0137aad51bd25fa12f367426fe2dcc9bdb075fc7a5ec95471ec.
Model, tools, permissions, source/retention policy, limits and no-retry behavior
are unchanged. Historical receipts and their source commitments remain unchanged.
At correction time, both old approvals were spent and did not match these bytes;
a new exact owner decision was required. The subsequent decision and attempt are
recorded below.


## Corrected batch spent — 2026-11-09

A new exact owner decision authorized [#1613](https://github.com/Rambolarsen/orkworks/issues/1613)
using the corrected proposal/manifest above. The unchanged runner attempted two
discovery commands and one prompt, then stopped unverified in native-history with
observed process exit zero. Its [retained receipt and limits](parent-native-canary.md#uuid-corrected-packet-attempt--2026-11-09)
establish raw-root deletion, not a successful capability check or exact failure
cause. No resume or retry ran. That new approval is now spent; ongoing live budget
is zero and source/model/transport changes or another attempt need a new decision.


## Offline history-check reporting — 2026-11-09

The [offline history audit](native-history-source-audit.md) found no proven static
path/event mismatch and did not identify the historical stop. It adds optional,
allowlisted checkCode only for native-history failures so a later approved batch
can distinguish the failed check group. All guards, parser rules, model, tools,
limits, supervision and retention behavior are unchanged. Thirty fake-only packet
tests pass; no Copilot command or vendor module ran for this correction.

Current reporting manifest SHA-256: 809bcb6f61df6803e6fe4d080072d45b1d739a1d8a69ec4e41d9ecc3d2e0d7a2.
Proposal remains 39bea8c908bb15f3d53ed8a8cd6fdbc38db341f0f30b53f0617b47929fdd027b.
At reporting-correction time, all three earlier batch approvals were spent and
the new manifest required a new exact decision. The subsequent diagnostic
decision and spent attempt are recorded below.


## Diagnostic batch spent — 2026-11-09

A new exact owner decision authorized [#1626](https://github.com/Rambolarsen/orkworks/issues/1626)
using the reporting manifest above. The unchanged packet attempted two discoveries
and one prompt, then stopped at native-history/history-session-layout with observed
exit zero. The [diagnostic receipt](parent-native-canary.md#history-diagnostic-packet-attempt--2026-11-09)
identifies the exact-session entry/symlink check but not its actual inputs or which
scan failed. Raw roots and disposable controls were removed. No resume/retry ran.
All four batch approvals are now spent; ongoing live budget is zero. The exact
packet remains unqualified for the three native capabilities.


## Offline startup/layout correction — 2026-11-09

The [startup correction](native-history-startup.md) reproduces premature rejection
of a synthetic empty root between root creation and exact-session creation. It
waits only during pristine phase1 nonfinal scanning, while retaining final/resume,
post-history, wrong/extra-entry and symlink rejection. This is not proof that the
historical native stop was a race. Layout failures may retain only four fixed
boolean/null flags; no names or paths. All35 fake-only packet tests pass.

Current manifest SHA-256: e89cd3cf0ba4c9b91f7a752edecd6a59f815d02d087503a4ac577959f90f7c9a.
Proposal remains 39bea8c908bb15f3d53ed8a8cd6fdbc38db341f0f30b53f0617b47929fdd027b.
The earlier reporting manifest above is historical. No native execution ran for
this correction; all four prior approvals remain spent, with ongoing budget zero.


## Corrected startup batch spent — 2026-11-09

A new exact owner decision authorized [#1637](https://github.com/Rambolarsen/orkworks/issues/1637)
with the startup-corrected manifest above. The unchanged packet attempted two
discoveries and one prompt, then stopped at history-session-layout with observed
exit zero. Its [receipt](parent-native-canary.md#corrected-startup-packet-attempt--2026-11-09)
records expectedPresent true, exclusiveExpected false and empty false; additional
entry names/types and scan timing are unknown. expectedSymlink null means not checked in that failed scan.
Raw roots and disposable controls were removed. No resume/retry ran. All five
approvals are spent; ongoing live budget is zero and native capabilities remain
unverified. This does not retroactively identify any earlier failure.


## Offline owned cleanup correction — 2026-11-18

The owner approved the offline correction for
[#1741](https://github.com/Rambolarsen/orkworks/issues/1741), following the
[owned cleanup design](../superpowers/plans/2026-11-17-packet-owned-cleanup.md).
A synthetic client reproduced fast foreground exit between an alive observation
and cap handling: group TERM returned Darwin EPERM and masked the original
file-cap error. This establishes a current synthetic mechanism, not the cause
of a historical native attempt.

The supervisor retains its original child without consuming exit status until
all group actions finish. It uses non-consuming waitid observation, including
the verified Darwin Python 3.9 native binding. ECHILD, already-reaped or invalid
status loses numeric signaling authority. Darwin EPERM is accepted only after
original-child exit and the bounded native membership query establish no member
other than that original leader. A live leader, unknown/extra membership or
failed proof is not accepted. No signal follows reaping or ownership loss.

TERM and KILL are attempted at most once each. Their cooperative endpoints are
cleanup start plus two and four seconds; confirmation and final reap share
those endpoints. Native calls cannot be preempted into hard wall-clock bounds.
Existing operation deadlines, raw caps, argv, environment and exact source/
approval matching remain unchanged.

The original cap/deadline/callback/nonzero-exit error takes precedence over a
cleanup error. Optional process cleanupDisposition is signaled,
exited-leader-confirmed, unconfirmed or not-started. Optional cleanupFailure
contains only an allowlisted cleanup stage/category and bounded numeric errno.
Exception text, class names, paths, argv, environment, process lists and output
are excluded. terminationStepsCompleted now means accepted group cleanup plus
confirmed original-child reap; exited-leader-confirmed records the explicit
Darwin proof instead of claiming a signal succeeded. Unconfirmed started-process
cleanup makes the batch incomplete even when raw-root deletion succeeds. Raw
cleanup retains its separate failure report.

All verification uses synthetic Python clients. The suite includes the real
fast-exit cap boundary, an unrelated owned sentinel, deadline/status/membership
refusals and safe receipt checks. The 30-second docs wrapper remains unchanged.
No native tool, model, discovery command or new canary attempt is authorized.
The live budget remains zero; historical receipts and manifest commitments
above remain historical and unchanged.

Current offline-correction manifest SHA-256: `086874e32fac16c65f7de747b57f9fc5a86bdbd90c4aa9951e3876aac0c210d9`.
Proposal SHA-256 remains `39bea8c908bb15f3d53ed8a8cd6fdbc38db341f0f30b53f0617b47929fdd027b`.
The changed manifest matches none of the spent live approvals. A future native
attempt needs its own new exact decision; this offline implementation approval
provides none.


## Offline first-prompt progress reporting

A phase-one native prompt that exits nonzero may retain a `promptProgress`
object with two booleans. `sessionStartObserved` means the observer validated
the initial session identity from native history. `firstNativeMcpCallCompleted`
means native history contained a recognized fixture MCP tool start with a
matching successful completion for the same call and turn. A pending call
leaves the second flag false. These flags describe events validated by the
existing scanner. They do not join a fixture helper receipt, establish child
result delivery, or explain the process exit.

No additional history, stdout, stderr or helper reads are required. The
observer retains neither the native event contents nor call identifiers.
Historical receipts, tool and launch inputs, limits and cleanup are unchanged.
This model-free change creates no live authorization.

Current progress-reporting manifest SHA-256: `ea04659424846d1dd4d835d169b63a190fee8d5814e9e7518f06ce6b9aeed823`.
The proposal SHA-256 remains `39bea8c908bb15f3d53ed8a8cd6fdbc38db341f0f30b53f0617b47929fdd027b`.


## Offline startup stderr classification

For a phase-one nonzero exit with no validated session start, the observer
retains one `startupDiagnostic` label. With process cleanup confirmed, it accepts
existing private stderr captures of at most 16 KiB and compares only their
initial bytes to fixed messages in the pinned Copilot 1.0.90 app. The labels
are `auth-missing`, `auth-validation-failed`, `permission-argument-rejected`
or `unclassified`. Unmatched, prefixed-by-other-output, missing, oversized
or unsafe inputs and unconfirmed cleanup yield `unclassified`.
The regular-file check uses a nonblocking open so a special file cannot delay
classification before being rejected.

The label records a matching native message. It does not establish the
underlying authentication, network or permission failure. No stderr bytes,
exception text, paths or credentials are retained. The primary receipt and
owned-root deletion logic remain in place. Synthetic tests check the three
known labels, omitted fields after startup and discovery failure, and the
unclassified cases. No native run is authorized by this change.

Current startup-classification manifest SHA-256: `46cede04a0673cd8fe53d7711da1af1d8e3c3cc5db8bb125b7cf2cf8aa00f99c`.
The proposal SHA-256 remains `39bea8c908bb15f3d53ed8a8cd6fdbc38db341f0f30b53f0617b47929fdd027b`.


## Offline post-start checkpoints

A phase-one nonzero exit after a validated session start can report three
more booleans in `promptProgress`. `assistantTurnStarted` and
`firstNativeMcpCallStarted` come from already validated history after session start. The fixture
records its first successful `tools/list` reply after MCP initialization
and a flushed response. After confirmed process cleanup the observer checks
the bounded helper receipt against the current phase, launch generation,
PID and approved helper environment using complete JSONL records.
`fixtureToolsListed` requires that
matching checkpoint. Missing or malformed evidence and unconfirmed cleanup
leave the flag false.

These booleans describe observed checkpoints. They do not establish provider
request success, client consumption of the tool list, or the spelling
accepted by the CLI tool filter. No raw stderr, event messages, identifiers
or tool payloads enter these fields. Synthetic tests exercise both fixture
phases, repeated list requests, and mismatched launch bindings. This
model-free change creates no live authorization.

Current post-start-checkpoint manifest SHA-256: `40843ebea80d9f041d94cfeee43d46b2783b289de9b5969494b445248298710b`.
The proposal SHA-256 remains `39bea8c908bb15f3d53ed8a8cd6fdbc38db341f0f30b53f0617b47929fdd027b`.
