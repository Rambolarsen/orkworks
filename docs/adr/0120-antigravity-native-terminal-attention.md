---
type: Architecture Decision
title: Antigravity native terminal attention
description: Reuse native terminal UI status for qualified Antigravity input waits without Peon prompt inference.
tags: [orkworks, architecture, antigravity, attention]
---

# Antigravity native terminal attention

- Status: accepted; limited 1.5.16/1.5.17 macOS arm64 source activation approved 2026-11-26; 1.5.18 added 2026-11-27; >= 1.5.16 stable release profile and built-in `--continue` (`latest_cwd`) resume approved 2026-12-06; Windows x64 >= 1.5.16 profile approved 2026-12-07
- Deciders: Lars-Erik, Codex
- Date: 2026-11-24
- Extends: ADR 0093's terminal-status approach; Codex behavior remains unchanged.

## Context

Antigravity hooks report model-start and idle boundaries, not a qualified
human-prompt lifecycle. The owner rejected Peon prompt inference as unstable.
Antigravity documents native OSC 7501 UI state, but the installed artifact's
question/answer and working/done sequence is retained. Manual tool denial and
question cancellation were initially unverified. Later native traces and owner
acceptance of narrowed coverage are recorded below.

## Decision

Implement the approved [native terminal attention design](../superpowers/specs/2026-11-24-antigravity-native-attention-design.md).
Reuse a bounded, profile-selected live PTY parser and the existing generation-
and provenance-fenced attention application. Qualify exact platform/version
and built-in launch routes before enabling Antigravity emission/consumption.
Hashes identify retained experiments rather than enforce executable integrity.

Hooks retain identity capture and non-emitting Working/Idle fallback. After
native status activation they cannot overwrite terminal attention. Peon
preserves Antigravity's attention tuple while continuing descriptive metadata;
there is no rollout bulk clear. Explicit user/separate-agent attention wins.
No permission decisions, native request ownership, ACP connection or history
replay authority is introduced.

## Consequences

A qualified native blocked state can report Needs You for structured questions,
permissions or authentication, without reading conversational prose. Typing or
silence does not clear it; only recognized native updates or existing authorized
lifecycle operations do. Missing/spoofed frames and nonaggregate displayed-thread
state remain accepted presentation limits. Prose questions with no native wait
are unsupported. The owner accepted limited activation for exactly macOS arm64
1.5.16 on 2026-11-26 after the retained strict-session trial. A later
[qualification follow-up](../validation/antigravity-native-status.md#explicit-rejection-and-automatic-command-follow-up-2026-11-26)
retains explicit native rejection and one independently witnessed automatic
command without a prompt block. Human-visible confirmation, installed OrkWorks
UI behavior and complete descendant cleanup remain unverified.
Other profiles retain the qualification gate. Reverting source and relaunching restores prior
behavior without migrating stored attention or changing installed hooks.


## Amendment: additional 1.5.17 profile, 2026-11-26

After [qualification PR #2081](https://github.com/Rambolarsen/orkworks/pull/2081),
the owner directed continued implementation in response to the concrete request
to admit exactly macOS arm64 CLI 1.5.17 alongside 1.5.16 with the retained limits.
The 1.5.17 trials establish question answer/cancel, explicit No rejection and one
independently witnessed automatic command without a prompt block. Both root
exits and unchanged artifact hashes were confirmed. Human-visible/installed UI
qualification and complete descendant cleanup remain unverified. This accepts
limited best-effort UI coverage for the additional exact version; it changes no
architecture, permission ownership or eligibility of other versions/platforms.
The experimental strict setting and update-suppression override are not added
to production launches. Existing sessions and installed hooks are unchanged.


## Amendment: additional 1.5.18 profile, 2026-11-27

After [qualification PR #2121](https://github.com/Rambolarsen/orkworks/pull/2121),
the owner directed continued implementation in response to enabling exactly
macOS arm64 CLI 1.5.18 with its [retained evidence and limits](../validation/antigravity-native-status.md#owner-accepted-1518-source-activation-2026-11-27).
The two agent-operated trials retain question answer/cancel, explicit No rejection
and one independently witnessed automatic command. Both root exits and unchanged
binary hashes were confirmed. Human-operated confirmation, OrkWorks UI/installer
behavior for 1.5.18 and complete descendant cleanup remain unqualified, along
with the other recorded limits. This accepts limited coverage for an additional
exact-version profile without changing architecture, permission ownership,
launch checks or parser semantics. Diagnostic strict-permission and updater
suppression are not applied in production. Other versions/platforms, existing
sessions and installed hooks are unchanged.


## Later desktop question evidence, 2026-11-27

The [source-build 1.5.18 UI check](../validation/antigravity-native-status.md#source-build-desktop-1518-question-check-2026-11-27)
observed Needs You during a structured question, then Working/Idle and no
attention item after the answer, with Peon disabled. This adds agent-observed
question UI evidence without changing eligibility or architecture. It does not
qualify 1.5.18 command-permission UI, a published installer, human-operated
confirmation or complete descendant cleanup. Historical approval limits above
retain their original context.


## Later desktop command evidence, 2026-11-27

The [source-build 1.5.18 command UI check](../validation/antigravity-native-status.md#source-build-desktop-1518-command-rejection-2026-11-27)
observed Needs You and Attention 1 during a native permission dialog, then Idle
and Attention 0 after selecting No. The command marker remained absent and saved
permission policy was unchanged. This adds agent-observed rejection UI evidence
without changing eligibility or architecture. Published installers,
human-operated confirmation, complete descendant cleanup and the other retained
limits remain unqualified. Earlier evidence sections retain their original scope.


## Later desktop cancellation evidence, 2026-11-27

The [source-build 1.5.18 cancellation UI check](../validation/antigravity-native-status.md#source-build-desktop-1518-question-cancellation-2026-11-27)
observed Needs You and Attention 1 while a structured question waited, then Idle
and Attention 0 after the operator used its Escape/Skip control. No answer was
submitted and Peon was disabled. This adds agent-observed cancellation UI
evidence without changing eligibility or architecture. Published installers,
human-operated confirmation, complete descendant cleanup and the other retained
limits remain unqualified. Earlier evidence sections retain their original scope.


## Amendment: minimum 1.5.16 release profile, 2026-12-06

Following recurring auto-update drift beyond 1.5.18 (observed installed CLI
1.5.25; [#3050](https://github.com/Rambolarsen/orkworks/issues/3050)), the owner
directed admitting stable macOS arm64 Antigravity CLI releases `>= 1.5.16`
through the existing bounded launch check instead of maintaining a per-patch
exact-version allowlist. Compatible stable upgrades inherit the qualified macOS
arm64 route backed by the retained 1.5.16–1.5.18 native and source-built desktop
trials. The version probe continues to require clean exit status, empty stderr,
and an entire trimmed `MAJOR.MINOR.PATCH` stable version token, rejecting
versions below 1.5.16, prereleases, build metadata, and noisy banners. Built-in
launch, exact-resume, canonical executable pinning, parser bounds, ownership,
generation fencing, Peon preservation, and non-macOS-arm64 platform gates remain
unchanged. This amendment does not claim per-release live qualification for
1.5.19+, published-installer verification, human-operated confirmation, or
complete descendant cleanup.


## Amendment: built-in `--continue` (`latest_cwd`) resume admission, 2026-12-06

Following [#3077](https://github.com/Rambolarsen/orkworks/issues/3077), the owner
directed admitting built-in Antigravity `--continue` (`ResumeStrategy::LatestCwd`)
resumes into the macOS arm64 `>= 1.5.16` native terminal-status launch path
alongside fresh launches and exact resumes (`--conversation=<id>`). Previously,
`build_resumed_session_runtime` gated `terminal_status_request` on having an
exact `resume_native_session_id`, leaving built-in `--continue` resumes without
forced `AGY_CLI_OSC7501=on` emission or live OSC 7501 parsing.

The launch guard now checks an explicit `LaunchIntent` (`Fresh`, `ExactResume`,
or `ContinueResume`) against the unmodified built-in Antigravity definition and
generated argv. `worktree_instruction_request` remains strictly gated on exact
resumes with a bound native session ID. `LatestRepo`, `None`, custom
definitions, overridden `resume` definitions, and modified argv remain
rejected. A bounded two-start live sidecar check on macOS arm64 CLI 1.5.25 with
Peon disabled ([validation record](../validation/antigravity-native-status.md#source-built-continue-resume-native-attention-check-2026-12-06))
confirmed `working` → `needs_you` (`attentionReason: "question"`, persisted
`attentionOrigin: "antigravity_terminal"`) → Escape → `working` → `idle` on a
`latest_cwd` resume. Rendered desktop UI confirmation for `--continue`,
human-operated confirmation, continue-resume answering/command rejection, prose
questions, non-macOS-arm64 platforms, published installers, and complete
descendant cleanup remain unqualified.


## Later desktop continue-resume startup-approval evidence, 2026-12-06

The [source-build 1.5.25 `--continue` desktop check](../validation/antigravity-native-status.md#source-built-continue-resume-desktop-startup-approval-check-2026-12-06)
observed **Resume latest in folder** (`latest_cwd` / `agy --continue`) move
from `Resuming…` / `Attention 0` through `Idle` / `Attention 0` to rendered
`Needs approval` (`Needs you — approval`) and `Attention 1`, backed on disk by
`attentionOrigin: "antigravity_terminal"` with Peon disabled and no hooks
installed. Because workspace trust was not accepted for the disposable fixture,
rendered desktop UI in-conversation question/approval clearing (`Attention 1` →
`0`) on `--continue`, human-operated confirmation, published installers,
non-macOS-arm64 platforms, and complete descendant cleanup remain unqualified.
No runtime behavior or source eligibility changed.


## Later desktop continue-resume question cancellation evidence, 2026-12-06

The [source-build 1.5.25 `--continue` desktop question check](../validation/antigravity-native-status.md#source-built-continue-resume-desktop-question-cancellation-check-2026-12-06)
observed **Resume latest in folder** (`latest_cwd` / `agy --continue`) move
from `Resuming…` / `Idle` / `Working` (`Attention 0`) to rendered `Question`
(`Needs you — question`) and `Attention 1` (held 3.5s, with persisted
`attentionOrigin: "antigravity_terminal"`), then clear after Escape through
`Working` (`Attention 0`) to `Idle` (`Attention 0`) with Peon disabled.
Continue-resume question answering/command rejection in the desktop UI,
human-operated confirmation, published installers, non-macOS-arm64 platforms,
and complete descendant cleanup remain unqualified. No runtime behavior or
source eligibility changed.


## Amendment: Windows x64 >= 1.5.16 profile, 2026-12-07

Following [#3121](https://github.com/Rambolarsen/orkworks/issues/3121), the owner
directed admitting stable Windows x64 (`windows` / `x86_64`) Antigravity CLI
releases `>= 1.5.16` into the native OSC 7501 terminal-status launch path
(fresh launches, exact resumes, and built-in `--continue` resumes) alongside
macOS arm64. Previously, `terminal_status_launch::prepare` hardcoded
`macos`/`aarch64`, leaving Windows Antigravity sessions without
`AGY_CLI_OSC7501=on` emission or live OSC 7501 parsing (so structured questions
and permission prompts could never surface `Needs You`).

Direct Windows 11 (`10.0.26300`) `CreatePseudoConsole` / `portable-pty` ConPTY
checks confirmed that both BEL- and ST-terminated OSC 7501 frames pass through
ConPTY intact and parse cleanly through `terminal_status::Reader`, and the
installed Windows `agy.exe` (`1.5.25`) contains `AGY_CLI_OSC7501` / `7501;`
support and satisfies the bounded `--version` probe. On Windows, canonicalized
local-drive executable paths (`\\?\C:\...`) are normalized back to ordinary
`C:\...` launch paths only after verifying identical non-reparse file identity
(matching [#3074](https://github.com/Rambolarsen/orkworks/issues/3074)).

Versions below `1.5.16`, prereleases, build metadata, noisy version banners,
custom definitions, modified argv, other platforms (such as Linux, macOS x64,
and Windows arm64), prose questions, per-release live qualification for
`1.5.19+`, rendered Windows desktop UI confirmation, published installers,
human-operated confirmation, and complete descendant cleanup remain unqualified.
