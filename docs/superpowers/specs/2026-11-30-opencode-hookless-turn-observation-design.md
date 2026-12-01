---
type: Design
title: OpenCode hookless turn observation
description: Proposes qualifying session-scoped turn events before changing hookless startup attention.
tags: [orkworks, opencode, attention, runtime]
status: draft
---

# OpenCode hookless turn observation

[Issue #884](https://github.com/Rambolarsen/orkworks/issues/884) tracks startup
attention for fast hookless responses. This proposal starts with one OpenCode
profile. A successful qualification would show that OrkWorks can observe the
owning root's actual turn start and finish inside the existing two-second
startup grace, while keeping a boot redraw idle. A desktop status snapshot
may arrive after a very short turn finishes. Success is correct state
ordering in the sidecar, without a minimum Working display duration.

## Evidence and limits

- At OrkWorks `ca5d86e0`, a synthetic initial editor fixture drove bracketed
  paste and Enter through successful PTY writer acknowledgements. A reply
  and a delayed redraw represented by the same visible bytes both stayed
  idle during grace. Simulating a bypass promoted both. Prompt echo,
  control-only output and later qualifying output served as controls.
  The PTY acknowledgement proves delivery of bytes to the writer, while
  the native turn remains unobserved.
- The [owned OpenCode reporter](../../agents/harness-integration-contracts.md#opencode-server-isolation)
  uses session-scoped step and execution events when active. Built-in launches
  use `--standalone`. The
  [OpenCode API reference](https://opencode.ai/docs/api#event)
  documents an experimental `GET /api/event` subscription across server
  locations. It can miss events on disconnect or overflow. Current public
  docs establish a candidate surface. The pinned 2.2.5 launch shape, stream
  transport and event ordering still need evidence.
- The [exact-session fixture](../../validation/harness-workspace-signals.md#opencode-exact-session-api-fixture)
  established authenticated reads, exact roots and child distinctions on
  OpenCode 2.2.5/macOS arm64 against an independently started private server.
  The [launch-scoped instruction design](2026-11-04-launch-scoped-worktree-instructions-design.md)
  also qualified a caller-selected fresh ID with `--session`, under its
  installed reporter and helper profile. Neither result establishes a
  plugin-free observer attached to the current TUI's own private server.
  In particular the instruction selector currently depends on owned assets.
- The [pinned OpenCode 2.2.5 standalone source](https://github.com/anomalyco/opencode/blob/9bbb8ce18c80f099e0e448775f59d965ead40a21/packages/cli/src/services/standalone.ts)
  starts a server on an OS-selected port, reads readiness through the TUI's
  private child stdout pipe and generates the credential inside the TUI.
  The [CLI launch handler](https://github.com/anomalyco/opencode/blob/9bbb8ce18c80f099e0e448775f59d965ead40a21/packages/cli/src/commands/handlers/default.ts#L35-L63)
  consumes that endpoint internally. The documented stock launch has no
  supported handoff to OrkWorks. The CLI chooses a fresh root at first
  prompt if the given ID is absent, so root read-back can gate publication
  after admission while subscription readiness must precede prompt release.
- The [pinned execution publisher](https://github.com/anomalyco/opencode/blob/9bbb8ce18c80f099e0e448775f59d965ead40a21/packages/core/src/session/execution.ts#L110-L145)
  identifies the session in its start and settlement payloads. The
  [coordinator](https://github.com/anomalyco/opencode/blob/9bbb8ce18c80f099e0e448775f59d965ead40a21/packages/core/src/session/run-coordinator.ts#L55-L140)
  serializes busy periods per session and can drain additional queued work
  within one period. Those facts support ordering inside the publisher.
  They leave the exact initial-admission join unproven at the observer.
- Codex publishes `turn/started` and `turn/completed` over its
  [app-server](https://learn.chatgpt.com/docs/app-server). The
  [OrkWorks native observer](../../agents/architecture.md#harness-configuration-and-provider-projection)
  has an empty production compatibility table. Codex stays outside this
  proposed slice.

## Proposed boundary

Start with a source-owned built-in **new** OpenCode 2.2.5 session on macOS
arm64 with an initial prompt. That platform and version reuse the existing
evidence baseline. Exact and latest resume, custom commands, other platforms,
and Codex continue through their current startup paths. An active OpenCode
reporter keeps its established authority. This proposal adds no desktop or
public API and retains the metadata schema.

Use one bounded read-only observer owned by the live sidecar runtime. Give it
an independently selected fresh root ID from launch intent, with a matching
`--session` argument on the qualified command. Reuse the existing
launch-scoped design's root-ID construction and exact parentless read-back
requirements. Qualify a plugin-independent bridge to that identity before
sharing any selector code. A candidate ID is runtime-only and does not set
durable resume identity. Ignore child, peer and previous-generation events,
including a native switch to a different root.

Require a supported handoff for the exact listener owned by that private
launch. Prove listener ownership on each connection used for authenticated
reads or subscription before sending a credential. Loopback, a reported port, a successful API
shape, or a child PID alone cannot prove ownership. No port scanning,
shared-server discovery, auth weakening, connection to a guessed endpoint,
or reading session logs for identity. If the existing standalone launch
cannot supply the required handoff, stop this proposal at qualification.
A separately managed server and attached TUI would be a different launch
architecture and would need a separate decision.

Start observation early enough to witness the first transition, without
holding prompt delivery for an observer that is unavailable. Before publishing
any early Working transition, require the exact parentless root read-back,
the live workspace and runtime generation, a fresh native start, an
uninterrupted subscription and positive ordering checks. The preferred
signal is `session.execution.started`, paired with the matching succeeded,
failed or non-shutdown interrupted terminal event. Qualify whether the native
profile exposes an execution correlation key or an equivalent proven ordered,
single-execution boundary. A session ID alone cannot correlate a late
completion with a newer execution. Require the same join from initial
request admission through execution and completion in both acknowledgement
race orders. Do not use arrival time or echoed text as a substitute.
Missing correlation disables the entire proposed slice.

The sidecar projects only existing attention states. A qualified start may
mark Working during grace. A matching terminal event restores the existing
quiet-state behavior only if this observation still owns the Working effect.
User overrides, active reporter authority, permissions and questions keep
their existing priority. No permission or question state is inferred from
the new stream. Recheck generation, authority and observation ownership at
publication. A start and finish received before publication must never
publish a later stale Working transition.

Disconnect, overflow, unsupported framing, late subscription, or a generation
change invalidate the observation. Prevent publication from incomplete
history. If an observation already wrote Working, revoke only that same
effect through an existing conditional transition. Qualification must
identify a way to do that without clearing newer attention or leaving stale
Working. There is no first-slice reconnect or replay. When evidence is
unavailable, prompt delivery, PTY replay and ordinary hook/terminal attention
continue. The observer retains only bounded typed transition evidence in
memory, without credentials, prompt text or raw event payloads in logs or
storage.

## Qualification and delivery plan

1. **Qualify the private launch and event contract.** Begin with static
   review of the pinned executable's supported launch contract and upstream
   source or versioned protocol. Identify how the exact stock TUI privately
   hands off the listener endpoint and how the observer can prove that the
   connected socket belongs to that launched server. A documented inherited
   connection or a verified same-socket OS ownership check would qualify.
   Show that binding and subscription can complete under normal prompt
   delivery scheduling. Check the source contract for the admission-to-
   execution join, delivery order, and observable overflow or disconnect.
   Current result: unavailable for the stock 2.2.5 launch. Stop before
   credential transfer or native launch. The existing idle-timeout path
   fences on generation and current status but does not identify a specific
   observer revision. A later proposal needs a conditional ownership check
   and sidecar fixtures for both completion and invalidation races.

   With separate approval and a supported handoff, run one owner-operated,
   isolated native launch outside the active coding session. Use the pinned
   executable, a disposable store, a local deterministic fixture provider,
   one initial prompt, and a 90-second total bound. No external requests.
   Compare the plugin-free selected ID to the exact parentless root read.
   Confirm the short turn starts and completes under normal prompt delivery
   timing with no fixture-only pause to wait for subscription. Record only
   relative ordering for launch, subscription readiness, prompt release and
   write acknowledgement, native admission, root visibility and execution
   start and finish, alongside derived identity and correlation facts. Offline
   controls cover the pre-acknowledgement race, queued input, child and peer
   rejection, burst delivery and stream loss. They verify observer behavior
   using the supported protocol contract. A single native trace cannot prove
   provider ordering or expose silent drops. Stop with an unavailable result
   if exact binding, first-turn ordering or conditional recovery cannot be
   established.
2. **Approve the behavior and ownership contract.** If qualification succeeds,
   amend the authoritative [MVP attention policy](../../../specs/orkworks-mvp.md#deterministic-harness-supplied-signals)
   and record the verified transport and runtime ownership in a proposed ADR.
   Require agreement on the exact supported profile, event join, byte and
   time bounds, and conditional recovery before implementing the observer.
3. **Implement and verify the approved slice.** Keep the adapter under the
   Rust runtime owner and reuse its conditional attention transitions.
   Test the actual prompt and attention seams with a synthetic provider or
   fake server. Include a completed in-grace turn, echo, late redraw and
   post-grace fallback. Add rejection checks for sibling IDs, wrong listener,
   cross-generation effects, stale completion, interruption during shutdown,
   stream loss and preemption by an active reporter or manual override.
   Test both publication orders. If completion arrives before publication,
   coalesce without publishing stale Working. If Working is already visible,
   finish or invalidation must clear only that observer revision. Verify
   full repository checks, applicable current-code review and the exact
   approved installed-profile evidence before any activation.

Review disposition is **Investigate**. Dependencies are moderate (3) because
the sidecar and one pinned vendor profile must agree. The proposed blast
radius is low (1) because activation is confined to one launch profile.
State changes are moderate (3) because they affect existing live attention
without a schema change. Reversibility is low risk (1) if disabling the
profile restores the current launch and attention path with no durable
selector state. Uncertainty is high (5) because the listener handoff and
execution join are unverified. Total 13/25. The pinned stock launch fails
the static feasibility check. Revisit qualification if upstream supplies a
supported handoff. Owning a separate server and attaching the TUI would
require a separately approved design. Runtime implementation and release
activation remain separate decisions.
