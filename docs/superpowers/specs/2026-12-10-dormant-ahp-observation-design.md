---
type: Design
title: Dormant read-only VS Code Agent Host observation
description: Proposed synthetic-only implementation boundary for a future workspace-bound Copilot attention observer.
tags: [orkworks, copilot, agent-host-protocol, attention]
status: stable
---

# Dormant read-only VS Code Agent Host observation

Issue [#2495](https://github.com/Rambolarsen/orkworks/issues/2495) asks whether
OrkWorks can show that an Agent Host-backed Copilot session in the current
workspace is working or needs the user. The owner supported implementing
against documented assumptions before native qualification, with activation
withheld. The owner accepted these synthetic-only implementation choices
on 2026-12-10 ([receipt](https://github.com/Rambolarsen/orkworks/issues/2495#issuecomment-7588289320));
see [ADR 0134](../../adr/0134-dormant-agent-host-observation.md). This is not
native evidence or approval for a native trial.

## Decision and evidence

The [source and synthetic qualification](../../validation/ahp-observation-source-qualification.md)
models AHP 0.3.0 with pagination. The separate
[pinned VS Code source receipt](https://github.com/Rambolarsen/orkworks/issues/2495#issuecomment-7289428417)
predicts AHP 1.1.0 and an unpaginated root catalogue for VS Code 1.145.2,
commit `c4453f8ea430795f941c1b2ff6c9321135a74a02`
(Copilot SDK `1.0.27-unstable.41379698026.g3219c66`). Neither fixture proves
native negotiation. Preparation inspection on December 10 found installed
VS Code 1.149.0, not the pinned candidate. Do not silently substitute it.

Preserve the existing generic fixture as historical evidence. Build a
separate transport-independent Rust observer for only the pinned 1.1.0 source
profile. Compile it in the sidecar test configuration: no production caller,
feature flag, setting, endpoint, connection or UI. This offers reusable
tested source without a speculative network client or duplicate general
protocol simulator. A later live adapter needs its own verified profile.

## Proposed dormant contract

- One explicitly supplied synthetic host identity and one verified selected
  synthetic workspace. A row belongs to the observer only if provider is
  Copilot, the session resource is an `ahp-session:/` URI, and exactly one
  local `file:` working directory is independently verified as that
  workspace. Tests supply a bounded trusted URI-to-workspace mapping.
  The module never opens host-supplied filesystem paths. Matching titles,
  guessed paths, missing/multiple roots and remote URIs do not qualify.
- Identity is the host and resource, not title or a managed session ID.
  Changing host or workspace clears all state. A new connection generation
  invalidates outstanding responses. No joining or writing PTY sessions,
  metadata, history, recommendations, or Peon/hook attention.
- The synthetic request generator admits only JSON-RPC `initialize` with
  `protocolVersions: ["1.1.0"]` and root-only initial subscription,
  `listSessions` with `channel: "ahp-root://"`, and root
  `unsubscribe`. Model connection setup and teardown without a socket.
  Require exact negotiated version before listing; require one complete
  `{items}` response with no paging cursor. Do not send credentials,
  dispatch, prompt, tool, approval, terminal, chat, resource or
  session-control messages; reject unexpected reverse requests.
- Accept a list reply only for its exact connection generation and request
  ID. Disconnect invalidates the view immediately. A root catalogue change
  invalidates a current or refreshing view; a fresh complete quiet list
  restores it rather than patching partial rows. Stale replies cannot restore
  attention. Malformed, incomplete, duplicate-resource, unsupported-version
  and over-budget replies fail closed. No automatic transport retry.
- Status bit 3 means working; bits 3 and 4 together mean generic Needs You.
  Input-needed alone is malformed. Preserve unrelated bits; do not infer
  approval, question, prompt readiness, successful completion or turn
  identity. Other valid statuses carry no attention indicator.
  View is a level only, not an alert producer. Disconnection can hide a wait
  that resolves and reopens; never infer a request identity or new alert.
- Proposed synthetic limits (not host capacity claims): 1 MiB encoded
  message, 256 catalogue rows, 1024 bytes per resource URI, 4096 bytes per
  directory URI, one outstanding list, five-second deadline supplied by
  the caller/test clock. Reject beyond limits before projecting; retire the
  pending request instead of retaining notification bodies. Keep only
  matching resource keys and projected states in memory. No raw payload, title, change
  summary, chat data, credential or nonmatching row in retained state,
  logs, or output.

## Qualification and activation gates

This slice must not discover installed VS Code processes, read native
profiles or token files, register a harness, construct a network connection,
expose HTTP/IPC, add a Settings toggle, or display external sessions.
Existing ordinary behavior and schemas remain unchanged. Passing tests do
not authorize production use.

The next native qualification packet must pin the actual host/backend,
adapter and version; prove profile isolation, loopback identity, token scope,
local path attribution, real working/wait/resolution, fresh catalogue after
disconnect, and owned cleanup in an explicitly approved disposable
environment. A VM is one option, not the requirement: another local
environment must demonstrate equivalent separation from existing sessions,
credentials and data. A different profile, live network or credential
handling, product projection, user selection or integration lifecycle needs
separately reviewed concrete scope. Unknown evidence remains unavailable.

## Concise delivery plan

**Accepted scope:** owner accepted this contract, including test-only module,
version, dirty-refresh rule and numerical limits. ADR 0134 records that
decision and its indexes before implementation. No live trial is included.

- [x] Add `crates/orkworksd/src/harness/ahp_observation.rs`, included through
  a test-gated module in `crates/orkworksd/src/harness.rs`. Reuse existing
  serde/serde_json and standard library. No new dependency. Define the
  bounded synthetic message shapes and projection state.
- [x] TDD exact 1.1.0 outbound allowlist; rejection of 0.3.0 and unknown
  versions; two roots and hosts; invalid/duplicate resources; nonlocal and
  ambiguous directories; status distinctions; omitted fields; stale
  generation/id; dirty refresh; timeout; disconnected resolved, removed and
  continuing waits; and every numerical limit. Prove invalid or stale
  messages cannot restore a view. Preserve generic JavaScript fixture.
- [ ] Implement and run focused Rust tests, formatting, Clippy and
  `bash scripts/verify-repo.sh`. Verify production compilation has no
  transport, caller, attention writer, routes or settings. Complete
  current-diff review and required CI.
- [x] Update the validation receipt with exact source assumptions and
  synthetic results. Keep #2495 open and native and product gates unverified.

### Review disposition

| Dimension | Assessment |
| --- | --- |
| Dependencies | 2: existing Rust/serde and pinned proposed protocol; no live dependency. |
| Blast radius | 1: test-only, no ordinary session wiring. |
| State changes | 1: ephemeral synthetic state, no persistence. |
| Reversibility | 1: revert test module and proposal without migration. |
| Uncertainty | 4: actual host/adapter protocol, token scope and runtime behavior unqualified. |

Total 9/25 for this synthetic slice only. **Accepted for synthetic implementation,
not live activation.** The fixture cannot answer whether the real host
exposes promised status and workspace URI consistently. Leaving external
authority and path resolution outside the module prevents this assumption
from becoming a runtime capability. Reassess risks before product work.

## Verification-only WebSocket transport follow-up — 2026-12-10

The owner elected to continue with a simulated host rather than prepare
a Windows test account. See the [accepted ADR amendment](../../adr/0134-dormant-agent-host-observation.md)
and [scope receipt](https://github.com/Rambolarsen/orkworks/issues/2495#issuecomment-7601164376).
This slice adds actual WebSocket framing over an in-memory duplex stream,
not a network connection. The previous synthetic state machine remains
unchanged.

- Add a private child module `harness/ahp_observation/transport.rs` with
  a concrete `DuplexStream` WebSocket driver. Use the existing dependency
  to handshake with a fixed synthetic request and forward only generated
  root messages and inbound texts to the observer. Bound frame/message
  size and handshake/read/write/close waits with existing limits.
- First run failing tests, then implement the smallest driver. Exercise
  exact request sequence, synthetic upgrade rejection, fragmented text,
  ping/pong, notification-vs-list ordering, disconnected/reconnected
  catalogue, unsupported replies, binary or oversized messages, stalled
  handshake/read/write and close/drop invalidation.
- Verify focused tests, Rust formatting/Clippy/full verifier and required
  review/CI. Retain source-level and native-qualification limits in the
  existing validation receipt. Do not introduce an endpoint, native
  connection, credential, new dependency, runtime caller, or UI.
