---
type: Validation Plan
title: Copilot live status observer qualification
description: Bounded diagnostic packet for interactive Copilot event observation, without product activation.
tags: [copilot, attention, qualification, windows]
status: draft
---

# Copilot live status observer qualification

Issue: [#3165](https://github.com/Rambolarsen/orkworks/issues/3165).
[Owner-reviewed diagnostic scope](https://github.com/Rambolarsen/orkworks/issues/3165#issuecomment-7582078126):
prepare and test an inert, read-only extension fixture. Native execution and
production signal eligibility remain separate gates.

## Evidence and candidate

The [Windows observation](https://github.com/Rambolarsen/orkworks/issues/3165#issuecomment-7581937383)
did not reproduce persistent root Working after an ordinary turn. It did reproduce
a visible native `ask_user` choice while OrkWorks remained Idle. The native
retained event history contained no recorded notification invocation, and two
of five `assistant.turn_end` events preceded another assistant turn without a
user message. No OSC 9;4 frame appeared in the retained sample. An absent
asynchronous event in retained history is not proof it was never emitted.

The running executable's PE version is 1.0.124 and its SHA-256 is
`A8D28111E64CE3B79748D5CA600DBAFD870F7AC847C61EE8AE2B4922B365C3DD`.
Adjacent package metadata identifies 1.0.54; do not substitute the manifest
version for the running image. The clean source checkout at `ca0027d2` has
current pinned Copilot APM dependencies and no stale Ponytail hooks. Its
tracked Claude Stop groups remain a separate compatibility concern.

The [SDK agent-loop documentation](https://docs.github.com/en/copilot/how-tos/copilot-sdk/features/agent-loop)
defines `session.idle` as ephemeral root-loop settlement, not semantic task success.
The [event reference](https://docs.github.com/en/copilot/how-tos/copilot-sdk/features/streaming-events)
describes user input, permission and elicitation request/completion pairs.
The [CLI extension tutorial](https://docs.github.com/en/copilot/tutorials/create-an-extension)
and [extension SDK architecture](https://github.com/github/copilot-sdk/blob/main/nodejs/docs/extensions.md)
describe an experimental foreground-session connection through `joinSession`.
Those documents are not version-pinned native evidence. Do not assume the
extension is passive or that every documented event is delivered in the CLI.

## Packet boundaries and checks

- [Observer and exclusive receipt writer](copilot-live-status-observer.mjs)
  subscribe only to fixed event types, compare the joined session identity in
  memory, and correlate bounded request IDs by kind. No raw event, identifier,
  question, permission content, prompt, result or exception is persisted.
- [Inert extension entry](copilot-live-status-extension.mjs) calls the bundled
  SDK with empty options. No registered tools, slash commands, hooks, request
  responses, send, resume, abort, status writes, environment-variable requests,
  or network/file access beyond one exclusive local receipt. SDK internal
  behavior is not proven by model-free tests.
- One receipt with a successful-subscription ready row, at most 128 observed
  event rows, at most 32 pending correlations, and a terminal stop row where
  observable. Eight-minute deadline includes joining. A replaced session,
  unexpected replay, unmatched/duplicate request, idle with a pending request,
  missing identity, bounds, or error invalidates continuation. A missing or
  partial receipt is inconclusive, never Idle.
- [Synthetic tests](copilot-live-status-observer.test.mjs) exercise actual
  filtering, correlation, bounds, lifecycle, failure containment and exclusive
  receipt behavior, with a fake subscription owner. Run
  `node --test docs/validation/copilot-live-status-observer.test.mjs`
  from the checkout. No SDK import or native invocation occurs in the tests.

## Owner-operated native qualification (not yet executed)

The following is a proposed finite test, not an automatic launcher. Review
the exact fixture bytes and executable identity before staging. Never install
a user-level extension or change other sessions or their configurations.
Use one fresh user-operated interactive Copilot session in the isolated checkout,
with the normal OrkWorks integration enabled by its existing approval mechanism.
Use only synthetic prompts. If the executable differs from the witness above,
stop and reconcile the version before running. The CLI extension approval is
required; do not enable global experimental settings or bypass approval.

Stage only the two reviewed files in a new, empty project directory
`.github/extensions/orkworks-status-observer/` in the owned checkout:
`copilot-live-status-extension.mjs` as `extension.mjs`, and
`copilot-live-status-observer.mjs` unchanged. The receipt is created exclusively
as `receipt.ndjson` beside them. No existing extension or receipt is overwritten.
If the approval, startup or subscription does not settle, stop; no retries.
The extension subscribes after joining, so absence of earlier events has no
meaning. Confirm the ready row before the first test prompt.

| Owner-operated scenario | Required observation |
| --- | --- |
| Ordinary reply, then another message | Idle occurs only after the native loop settles; new work does not inherit idle. |
| Held interactive Red/Blue question, then answer | Requested precedes the visible prompt; matching completion follows the answer; idle does not precede completion. |
| Harmless permission prompt, resolved once | Request and completion are attributable and distinguish actual visible wait from an automatic decision. |
| Interrupt a turn | Distinguish idle with an aborted flag from normal completion; no success inference. |
| Queue a harmless follow-up during work | No premature idle between queued turns. |
| Optional background or blocked stop (only if it can be exercised within the same finite session without new configuration or authority) | Distinguish root from background work and pre-final stop. Otherwise explicitly unverified. |

Stop before any question involving real data, unattended approval, unintended
activity, identity change, unsupported subscription or receipt failure. The
owner ends only the disposable test session and removes the two staged files
and the receipt after reviewing the redacted rows. If cleanup is uncertain,
do not launch another test. No raw transcript or request data becomes a
durable artifact. The observer does not send any result to OrkWorks.

## Disposition

The local offline packet passed all 13 focused tests, the documentation build (1 bootstrap test and 2,377 validation tests), and 22 OKF regressions on the available Node 24.22.3 runtime. The repository requires Node 22 for CI; pinned-runtime CI is still pending. Independent review found an unbounded join wait and misrouted callback acceptance; both regressions failed before correction and passed afterward. An expired join is abandoned by the observer, not cancelled inside the SDK; the disposable session must still be ended by its owner. No native result is claimed.

The candidate is **Investigate**. Isolated synthetic qualification can establish
only the local diagnostic behavior. Native callback availability, replay and
foreground identity, request semantics, side effects of joining, prompt/permission
ordering, queue behavior, and platform/version boundaries remain unknown.
A supported passive source must be demonstrated before proposing deterministic
status mapping under the existing
[MVP integration contract](https://github.com/Rambolarsen/orkworks/blob/main/specs/orkworks-mvp.md).
A separately approved spec and implementation design must preserve existing
provenance, prompt precedence, runtime generations, stale-event fencing, reset,
and session-end behavior; no product code or activation belongs in this packet.