---
type: Architecture Reference
title: Runtime implementation contracts
description: Scoped architecture constraints, approval gates, and metadata-path contracts retained from the agent guide.
tags: [architecture, runtime, metadata, agents]
status: stable
---

# Runtime implementation contracts

Read the relevant section when changing runtime, metadata, or integration
behavior. These contracts preserve the approved boundaries and verification
gates; lighter repository planning does not grant product execution authority.

## Architecture constraints

Packaged desktop updating requires `electron-updater` as a production dependency.
Preserve the platform verification and shutdown guards described in
[desktop update architecture](architecture.md#packaging-and-release).
Electron workspace history uses the native `fs-ext` advisory lock on a retained
lock file; never evict it by age or delete its inode. Desktop dev/build/dist
rebuild native dependencies for Electron. Run `pnpm rebuild fs-ext` before Node
tests after an Electron build. See [architecture](architecture.md).

Short discovery probes follow the [approved native ownership contract](../superpowers/specs/2026-11-07-probe-process-ownership-design.md)
and its [shared runtime owner](architecture.md#short-probe-runtime), including
cleanup on success, original-child identity and bounded reaping/admission.

Provider process cleanup uses Windows Job APIs through the existing
`windows-sys` dependency; preserve suspended-child assignment and bounded cleanup
when changing inference transports. See [provider process ownership](architecture.md)
and the [ADR 0055 amendment](../adr/0055-json-taskmaster-inference-adapters.md).

The current Electron + React/TypeScript frontend (`apps/desktop/`) communicates with a Rust sidecar (`crates/orkworksd/`) over a dynamic localhost HTTP/WebSocket port. The source shell uses fixed React/CSS Grid regions with Sessions, Terminal, and one optional inspector (ADR 0082). Narrower widths use temporary utility pages while the terminal runtime remains attached; Review and Actions destinations remain follow-up work. The sidecar manages PTY sessions, Git context, the metadata protocol (under `~/.orkworks/workspaces/<hash>/`), Peon observation, and Taskmaster recommendation state. The desktop `pnpm dev` command builds the debug sidecar before launching Electron so development runs use the current Rust implementation.

The accepted ADR constraints below are retained from the root guide. Detailed
prose lives in [architecture](architecture.md), [harness contracts](harness-integration-contracts.md),
and the [ADR index](../adr/README.md). Keep this list limited to accepted
implementation constraints without a separate prose summary; collapse entries
to their canonical reference when that reference gains the full explanation.

- ADR 0022: PTY lifetime is session-runtime-owned in the sidecar; renderer terminal attachment is detachable and does not own process lifetime.
- ADR 0028: Harness version-probe results are cached with bounded TTLs and generation-aware invalidation, preserving the integration action's post-probe identity revalidation.
- ADR 0120: Antigravity native terminal attention admits built-in fresh launches, exact resumes (`--conversation=<id>`), and `--continue` (`latest_cwd`) resumes for stable CLI releases `>= 1.5.16` on macOS arm64 with owner-accepted limited coverage; versions below 1.5.16, prereleases, `LatestRepo` / custom routes, and other platforms retain legacy hook Working/Idle. Peon preserves Antigravity attention while continuing summaries. See [Antigravity terminal status](harness-integration-contracts.md#antigravity-terminal-status).
- ADR 0051/0093: Codex hooks retain identity and legacy-runtime attention. Once a runtime emits valid OSC 7501, best-effort terminal status supersedes its attention hooks while preserving explicit user/agent writes; see [Codex terminal status](harness-integration-contracts.md#codex-terminal-status). Native/completion gates remain closed.
- ADR 0037/0102: Plan/spec reports retain the dedicated path-only route and unchanged attention semantics. Shared branch design/implementation slots add bounded Git discovery alongside reports and conservative terminal fallback; explicit selections pin one slot. See [branch document association](../adr/0102-branch-document-association.md). This does not qualify a new native Codex hook signal.
- ADR 0025, 0026, 0031, 0032, 0042, 0072: prose lives in [`docs/agents/architecture.md`](architecture.md).
- ADR 0038: prose lives in [`docs/agents/harness-integration-contracts.md`](harness-integration-contracts.md).
- ADR 0052: one `orkworksd` process owns a workspace's metadata at a time through an OS advisory lease; workspace open/switch returns conflict before orphan reconciliation when another sidecar holds it. The Brain run guard retains the admitted lease through blocking publication, including retirement during that worker, under the [ADR 0052 amendment](../adr/0052-single-writer-workspace-lease.md#amendment-2026-12-12-for-brain-publication-custody).
- ADR 0060: independent OrkWorks instances each own at most one workspace and sidecar; installation-scoped history is path-only, with no peer registry or cross-instance attention/focus authority. Crash-surviving cleanup and replacement adoption remain blocked on native ownership proof in #545.
- ADR 0080: prose lives in [orchestration architecture](architecture.md#proposed-ordinary-child-orchestration).
- ADR 0065: hard-wrapped terminal rows are reassembled into logical lines at PTY ingestion, before the shared `output_buffer` (row-local chaining on `SessionRuntime::last_cols`, one held pending row flushed at `handle_runtime_exit`); raw physical rows stay authoritative in terminal history, `scan_buf`, and evidence grounding on `raw_persist_lines`, and read-time snapshot rejoins share the same row-local rule.
- ADR 0068: Codex CLI subagents remain within the owning OrkWorks session; identity replacement requires an authenticated root `SessionStart(source=clear)` after a recorded reset, and resume remains exact-ID-only.
- ADR 0074: alternate-buffer pixel wheel input is accumulated per live terminal through xterm's public wheel handler; the first movement is immediate, later events require a rendered line of movement, and normal scrollback and line/page wheel input keep their existing behavior. The xterm 6.0.0 patch remains required in both shipped bundles.

The approved Codex approval runtime extension is routed through
[ADR 0076](../adr/0076-codex-owned-native-approval-observer.md) and its
[written design](../superpowers/specs/2026-10-03-codex-native-approval-status-design.md).
The #690 serial capture gate passed and the owner approved implementation on
2026-10-05; the new launch and attention behavior remain disabled until their
version-specific production verification gates pass. Native startup and the
installed diagnostic also remain closed pending the owned-listener contract
in [#763](https://github.com/Rambolarsen/orkworks/issues/763).

The owner-approved [completion mitigation](../superpowers/specs/2026-10-23-codex-hook-completion-mitigation-design.md)
extends the written API-only eligibility contract to independently qualified
non-native Codex launches. The correlation/storage core remains dormant with
no production caller, capability, marker or qualified launch. Its conditional
mutation checks ownership and edits the latest record under the same storage
lane as revisioned patches, preserving unrelated descriptive updates. This
does not relax native startup/clearing or the producer/child-context gates.

The [ordered completion transport](../superpowers/specs/2026-10-24-ordered-completion-relay-design.md)
is an additive dormant protocol inside the private hook relay, not a metadata
mailbox. It has no production stream creator, preserves legacy reports, and
cannot adopt queued effects after consumer/runtime state loss. Source ordering
of published records does not prove complete upstream hook invocation.

## Metadata protocol

The accepted [ordinary-session storage contract](../../specs/session-storage.md)
describes an implemented SQLite (format 2) adapter behind the `sqlite-activation`
Cargo feature. Storage authority is per workspace and per build:

- **Default and signed builds:** the feature is off, so ordinary sessions stay on
  format-1 JSON (`sessions/`, `session-state/`). A sidecar without the feature
  refuses a workspace already switched to SQLite.
- **Development and personal builds:** `pnpm dev:sqlite` and the personal
  packaging channel enable the feature, which only makes SQLite *available*. An
  untouched workspace stays on JSON.
- **Switched workspace:** only the owner's offline `workspace-storage` command
  moves a workspace to SQLite, under separate owner approval. Once switched, the
  SQLite store is authoritative for that workspace.

Signed-release activation is pending the
[rollout gates](../superpowers/plans/2026-12-22-sqlite-activation.md#10-roll-out).
[ADR 0103](../adr/0103-sqlite-session-storage.md) keeps the original approval
history and native/hierarchy, content and retention gates. Format-1 paths below
remain current for any workspace not switched.

The detailed paths, bounds, lifecycle, authentication, and ADR reference are in the [architecture concept](architecture.md#metadata-protocol).

- Metadata is workspace-scoped under `~/.orkworks/workspaces/<hash>/`; global harness definitions and stable hook reporters live under `~/.orkworks/`.
- Current source priority: user > agent > peon > backend_inference > process > unknown > debug. The written sidecar-mediated metadata contract for native-enabled Codex sessions is owner-approved: active metadata mutations use versioned sidecar writes serialized with native clears while preserving the Peon staleness rule. The sidecar implements the transactional API and split provenance; #789 producer migration and child-context verification remain pending. #761 supplied design approval, and native clearing remains disabled pending those dependencies and the independent #690/#763 verification gates. See [ADR 0076](../adr/0076-codex-owned-native-approval-observer.md) and the [mediated metadata design](../superpowers/specs/2026-10-08-codex-native-attention-layer-design.md).
- Peon reads terminal output and writes inferred metadata; it never types into terminals.
- Peon synchronously prepares attempts and repairs idle-timer origins under the
  existing projection fence shared with forgetting and retention. Only owned
  attempts escape it; reassembly, provider work/waits and idle-transition
  application run outside it. Deletion invalidates prior attempts, so late
  settlement cannot recreate their tracking. See [ADR 0104](../adr/0104-peon-scheduling-deletion-fence.md).
- On successful eligible plain last-input-only publication in an adopted leased Unix JSON store, the input owner retains its per-runtime gate until exact-directory sync settles; shared guards are released after descriptor-bound file sync and atomic replacement. All attention, label, summary, reset and unsupported paths keep synchronous ordering. No resends, post-release path reopen or retained lease. See [ADR 0075](../adr/0075-responsive-pty-input-delivery.md).
- List/stream organization action-token cache misses capture the exact current tuple under the existing projection fence, then settle outside shared guards without holding a workspace lease or reading storage. Exact cache hits stay inline; owner replacement invalidates the result, and action admission still synchronously checks the current token. See [ADR 0102](../adr/0102-terminal-projection-input-fence.md).
- Capacity analysis computes outside the input fence and commits only current runtime/capability/control observations; continuous output preserves newer counters. Password observations over 64 KiB or changed before enqueue conservatively suppress input-derived metadata without dropping terminal bytes. See [ADR 0102](../adr/0102-terminal-projection-input-fence.md).
- Within one independent instance, detached runtimes keep draining terminal output, persisting history, and feeding Peon while `orkworksd` remains alive; losing a renderer terminal attachment alone must not end a session. A workspace switch closes that instance's runtime before opening another workspace; it does not create a peer-runtime registry.
- Taskmaster proposes cross-session transitions, but ordinary v1 recommendations require explicit user approval for every action. `improve_workflow` may display without approval, but cannot focus a terminal, edit a file, or start a session; a user may dismiss it or accept it to send a scoped fix prompt to their active session. The proposed ordinary-child orchestration extension is separately gated: its UI-created run can prepare proposals, but each exact plan revision needs user approval before any plan-owned branch/worktree or child is created. Research completion retains planning authority, not execution approval; final completion revokes run authority. Child edits stay in approved worktrees for manual integration. The initial slice has no automated cleanup; any later separately reviewed removal must be clean, quiescent and plan-owned. Scope is accepted; detailed contract review, verified coding-tool profiles and scoped implementation-plan approval remain required; see [orchestration architecture](architecture.md#proposed-ordinary-child-orchestration).
The current metadata paths and behavior are also summarized below for quick
operational reference; the architecture concept remains authoritative for the
full protocol detail.

- `~/.orkworks/workspaces/<hash>/sessions/<id>.json` — session state, including the current-summary snapshot (`summary`, `summarySource`, `summaryConfidence`, `summaryObservedAt`, all four updated or cleared together by the metadata API — ADR 0042). Broader summary handoff work remains tracked in #313
- `~/.orkworks/workspaces/<hash>/events/<id>.ndjson` — append-only event log with durable, exact consecutive-deduplicated summary checkpoints and accepted provenance
- `~/.orkworks/workspaces/<hash>/events/<id>.terminal` — recent raw terminal replay, bounded on append to the newest 1,000 lines and 1 MiB; existing oversized dormant files remain unchanged until their next append
- `~/.orkworks/workspaces/<hash>/events/<id>.terminal-size` — the PTY's `cols`x`rows`, used to render dead-session terminal replay at its recorded size instead of the current panel width. Written authoritatively at the moment a session reaches a terminal status (`killed`/`ended`/`error`), and best-effort after a successful live resize when the requested grid differs from the known durable grid. This also persists an initial grid when a successful same-size resize occurs before that grid is durable, so a daemon restart mid-session can leave a usable last-known size for orphan reconciliation (`metadata::reconcile_orphaned_session`), which has no in-memory runtime handle to read a size from and never reaches the terminal-status transition itself. Still absent for sessions that ended before this file existed and for sessions that never lived long enough to make a grid durable before an untimely daemon restart — both cases fall back to fit-to-container replay, which can misrender recorded output that used absolute-column cursor addressing computed for a different width than the container happens to fit to.
- `~/.orkworks/workspaces/<hash>/workflow-observations/<session-id>.ndjson` and `~/.orkworks/workspaces/<hash>/workflow-observations/sequence` — bounded (1,000 records/2 MiB per session), sequenced `WorkflowObservation` evidence recorded through one shared module (`workflow_observations.rs`) from the authenticated `POST /sessions/:id/workflow-observations` agent-report route (`http/workflow_observation_handlers.rs`); durable improvement evidence for Taskmaster, deliberately separate from the current-summary snapshot above (ADR 0042). The route authenticates with a per-session `ORKWORKS_REPORT_TOKEN` bearer capability, generated from OS randomness (`getrandom`) at session start/resume and never persisted, logged, or serialized; session creation/resume fails closed if OS randomness is unavailable rather than spawning with a weak or empty token. Peon-inferred recording and Taskmaster's `improve_workflow` correlation are implemented. Peon's generation-scoped idempotency keys would otherwise store one observation per scan re-detection, so the 5-minute retention loop also runs an anti-spam trim (`observation_spam_cleanup_once`): per session it groups Peon-origin records only (agent reports are deliberate durable evidence and are never trimmed), keeps each fingerprint's first and latest occurrence plus re-occurrences spaced >30 minutes after the previous kept hit, drops closer-gap re-detections (tombstoned like bounded-storage eviction; backward clock steps are exempt), and never removes an observation cited by an Accepted/Executing/RolledUp recommendation (Proposed cards are regenerated by the evaluator from stored observations each pass and carry their evidence as embedded snapshots, so their citations must not pin spam records forever).
- `~/.orkworks/workspaces/<hash>/capacity/<id>.json` — capacity per model/harness
- `~/.orkworks/workspaces/<hash>/recommendations/<id>.json` — Taskmaster recommendation state and history, including the audit-derived `cleanup` cards (`POST /taskmaster/audit/recommendations` builds the proposed bulk-dismissal card; type-dispatched accept executes it atomically — see the "Recommendation audit" section of `specs/taskmaster.md`)
- `~/.orkworks/workspaces/<hash>/workspace.json` — workspace memory, including the last active session
- `~/.orkworks/workspaces/<hash>/.sidecar.lock` — retained lock file whose OS advisory lock identifies the sidecar currently owning workspace metadata; lock ownership releases automatically when that sidecar exits (ADR 0052)
- `~/.orkworks/workspaces/<hash>/origin.json` — the canonical filesystem path that produced this workspace's hash, written once when the directory is first created. `workspace_hash` is a one-way SHA-256 of the canonical path, so this is the only way to trace a directory back to its source; it lets sidecar startup garbage-collect directories whose source path (e.g. a removed git worktree) no longer exists, while leaving directories without one (created before this file existed) untouched rather than guessed at. A directory currently held by another sidecar's `.sidecar.lock` is never removed regardless of path existence. A `NotFound` error on the source is not by itself removal evidence — an unmounted external drive, disconnected network share or locked encrypted volume reports exactly that for the source itself, so removal requires the source's *immediate parent directory* (the nearest existing ancestor) to be verifiably present, meaning only the leaf is missing; when the nearest existing ancestor is further up the path, the medium carrying the source is treated as unavailable and the directory is kept. A directory whose bounded `session-state/` organization records include a protected class — `favorited: true` records, non-removed `managedWorktree` (`active`, `retained_dirty`, `removal_failed`), legacy `version: 1` `archived` records, non-terminal `active` records, or unreadable/oversized/unknown-version records — is also kept even for a verifiably deleted source (the retention-protection classes of the staged cleanup loop, applied to durable records; ordinary non-favorited v2 `closed` or clean `archived` history may be removed). A directory containing any storage cutover or restore evidence (`format.json`, `format.json.tmp`, `session-store`, `restore-fence.json` or `restore-fence.json.tmp`, valid or not) is likewise kept, because its JSON records are no longer known to be current; ordinary workspace open refuses the same evidence with a 500 response after taking the lease and before writing any metadata. Each removal is logged with the removed directory path and its durable session-record count (`sessions/` entries) before deletion, so any history loss is diagnosable. Residual limit: an unavailable network mount whose persistent mount-point directory survives unmounting still satisfies the parent-present check; distinguishing it from a genuine deletion would need a separately adopted mount-table probe.
- `~/.orkworks/workspaces/<hash>/codex-hook-observation.json` — the last Codex hook fingerprint observed executing; Settings reports Codex activation only when it matches the currently installed hook definition
- `~/.orkworks/harnesses.json` — global harness definitions
- `~/.orkworks/hook-scripts/` — stable copies of harness reporter scripts (e.g. the Claude Code Notification hook), installed hook commands always point here rather than at the packaged/dev source, so they keep working across app updates and packaging schemes whose own paths aren't stable at runtime (Linux AppImage's per-launch mount point, in particular). The workspace-local harness hook configuration that invokes these reporters is gitignored and must not be committed.
- `GET /sessions/:id/summary-log` serves Activity in append order from the
  existing event file. Entries carry timestamp, summary, source, nullable
  confidence and an optional recommendation ID. Missing data returns
  `{ "entries": [] }`. [ADR 0126](../adr/0126-preserve-activity-history.md)
  retains the readers and producers during current-summary consolidation.

The owner-approved [explicit helper proxy transport](../superpowers/specs/2026-10-24-sandbox-metadata-proxy-design.md)
permits a caller-selected trusted loopback HTTP relay for the metadata helper.
The relay can observe its bearer token. Direct mode still ignores ambient proxy
variables except the narrow owner-approved worktree command: the qualified
Codex managed-runtime marker and strict loopback URL select its relay, with no
failure fallback. General metadata commands and all metadata/attention
qualification gates remain unchanged. See the [helper proxy contract](harness-integration-contracts.md#explicit-metadata-helper-proxy).

## Session organization

Session title ownership is independent of attention source priority. Desktop
title set/restore operations require the existing desktop token and expected
canonical workspace. Manual titles persist until explicitly restored to automatic
naming, including across conversation resets; late Peon/native work cannot
replace them. Output activity summaries never become live titles. Native Codex
refresh and one bounded contextual Peon refinement follow [ADR 0098](../adr/0098-contextual-session-titles.md).

The accepted [archive design](../superpowers/specs/2026-10-18-session-archive.md),
[staged retention design](../superpowers/specs/2026-11-28-auto-archive-favorites-retention-design.md),
[opt-in worktree launch design](../superpowers/specs/2026-11-28-new-session-worktree-design.md),
[ADR 0088](../adr/0088-session-archive-state.md),
[ADR 0124](../adr/0124-staged-session-retention-and-favorites.md), and
[ADR 0125](../adr/0125-opt-in-worktree-launch-for-new-sessions.md) define Active,
Closed, and Archived as organization states plus an orthogonal `favorited` flag
and optional `managedWorktree` lifecycle ownership, independently of runtime
status and attention. The sidecar owns bounded identity-bound
`session-state/<id>.json` version-2 records (`favorited`, `archivedAt`,
`restoredAt`, and `managedWorktree`). Missing legacy records derive Active or
Closed; `version: 1` `archived` records auto-promote on read to `favorited: true`
with `archivedAt = changedAt`; unreadable state disables mutations and protects
retention. Active Archive and Delete close the exact captured runtime and await
cleanup plus persisted ending first. Restore returns to Closed and stamps
`restoredAt` without rewriting `last_activity`; unfavoriting an Archived session
resets `archivedAt = now`. Sidecar automatic retention fails closed
(`retention_applied = false`) until Electron pushes authoritative v2 retention
settings via `POST /settings/retention`. Favorited sessions, non-removed managed
worktrees (`active`, `retained_dirty`, `removal_failed`), and unreadable records
remain exempt from automatic Stage 2 deletion and workspace GC. Opt-in
managed-worktree creation (`POST /sessions` with `worktreeMode: "new"`) and
retry removal (`POST /sessions/:id/managed-worktree/remove`) require the
Electron desktop token; managed worktrees live under
`~/.orkworks/worktrees/<workspace-hash>/<worktree-id>/`, run clean-only removal
without `--force` on Archive/Delete (preserving the branch), and fail closed on
Resume/Changes/Review once removed. This is OrkWorks organization only; native
archive synchronization is outside this increment.

## Peon evaluation capture control

Under [ADR 0135](../adr/0135-defer-peon-capture-writes-until-commit.md),
`POST /sessions/:id/peon-evaluation-capture` requires the privileged Electron
main desktop token. Request JSON is limited to 2 KiB. `reserve` creates an
inert, server-ID reservation; `arm`, `status`, `preview`, `consumeForExport`,
`revoke`, and `renew` require its opaque `captureId`; renew also requires the
next `leaseSequence` (starting at 1). Unbound arm is refused. Reserve derives
scope from the live session and current admitted Peon grant; exact-ID arm
revalidates that scope and records the actual attempt fence. Renew returns
204 only on successful continuation and cannot activate or re-create an
expired slot. Status is content-free; preview
and atomic consume return at most the existing 64 KiB exact packet as JSON
with `Cache-Control: no-store`. Consume never writes a file. Every access
rechecks original grant, route, workspace, creation/runtime identity and expiry;
local grant removal and bounded maintenance revoke stale slots. Transient
application-lock contention denies access without discarding a capture. No
renderer or session-report token HTTP access, extra provider dispatch, normal
store write or raw diagnostic logging is added.

Electron's `peonCaptureIpc.ts` main owner is wired to the real native
confirmation and lifecycle invalidation hooks but its qualification gate is
closed in production. It denies foreign windows/frames/documents and disabled
debug settings, accepts only a selected workspace/session/creation identity,
requires affirmatively active runtime and organization state before and after
confirmation, and keeps the sidecar's opaque ID main-only. Reads have bounded
responses. After reserve acknowledgement the ID can be revoked even before
arm acknowledgement. Only an acknowledged current arm starts one serialized
renewal every two seconds, with no retries. Discard/selection/window/workspace
loss immediately clears local access, stops renewal, and requests exact-ID
revoke. A lost reserve response never enables capture; failed arm/renew
acknowledgement stops continuation. An eight-second monotonic sidecar lease
caps remote eligibility to sixteen seconds after renewal issuance stops
(including one already-in-flight renewal); expiration rejects redelivery,
claim/complete/read/consume even if remote revoke failed. The running expiry
tick releases retained content; the existing five-/ten-minute absolute
deadlines remain independent. This is not instantaneous remote deletion under
transport loss or scheduler suspension.
The narrow `window.orkworks.peonCapture` preload exposes selection, arm,
content-free status, explicit preview, discard, export and a content-free
main-to-owning-frame invalidation notification. Capture IDs, grants, protocol
tokens and paths stay in trusted processes. In the expanded debug
Session info inspector, only the exact selected active session/creation in
a ready workspace can register; unqualified selection hides the control
without sidecar traffic. Preview is opt-in, inert JSON text with literal
controls visibly escaped, not HTML or Markdown. Status is polled serially
while a capture is active, with a three-second local status deadline.
Selection, disclosure closure, Activity navigation, lifecycle loss, timeout
or discard clear the renderer view and cancel or deselect; epoch guards
refuse late responses. Main also rechecks ownership at the actual status and
preview send boundary. Export takes no renderer arguments. Main opens native
Save, preflights the selected destination with the private macOS worker, then
consumes the exact capture. The worker holds validated packet bytes in
memory and acknowledges ready with an empty stage. Main rechecks local
ownership immediately before dispatching the one-shot commit. The worker
writes only after accepting that commit. A missing postcommit receipt
produces a content-free unknown outcome without automatic retry.
See the [capture inventory and qualification evidence](../validation/peon-capture-export-qualification.md)
for stage custody and the remaining activation gates.

## Explicit task-worktree reporting

The owner-approved [worktree binding](../adr/0094-explicit-session-worktree-binding.md)
extends the authenticated revisioned metadata API with `agentMetadata.worktreePath`
(absolute same-repository directory or null to clear). The sidecar persists the
canonical binding and preserves it across legacy snapshot replacements. While a
session owns an active OrkWorks-managed worktree ([ADR 0125](../adr/0125-opt-in-worktree-launch-for-new-sessions.md)),
`worktreeBinding` is pinned to the managed worktree (agent `worktreePath` patches
are rejected with `409 Conflict`, `ORKWORKS_MANAGED_WORKTREE=1` and
`ORKWORKS_MANAGED_WORKTREE_ROOT` are exported to the PTY, and the sibling-worktree
instruction prompt is suppressed). Invalid or missing bound worktrees are
unavailable; launch `cwd` never changes. The narrow `session-metadata.py worktree`
command and worktree-only startup context for Codex, Claude Code and Copilot are
independent of the general API-only marker. This does not enable general metadata
commands, native observers, or completion authority.

### Launch-scoped instruction delivery (qualified source)

Owner approval on 2026-11-05 covers the [concrete design](../superpowers/specs/2026-11-04-launch-scoped-worktree-instructions-design.md).
A private launch selector admits only source-owned OpenCode commands with current
owned assets and qualified 2.2.5/macOS arm64 evidence. Its context hook checks the
selected ID and absent parent through exact native read-back, then renders the
shared narrow helper with fixed argv and bounded time/output. New-launch argv
and env select the same OS-random ID; exact resume preserves its requested argv;
latest/custom/unqualified launches remain unscoped. Inherited selector names
are stripped case-insensitively. Legacy identity/attention capture, public APIs,
durable metadata and Git fallback contracts remain unchanged. The separately
owner-authorized actual-source fixture passed on 2026-11-05;
source preparation is enabled for this qualified profile. See the
[qualification record](../validation/harness-workspace-signals.md#actual-source-native-qualification-2026-11-05).
Source changes alone do not update installed assets or existing session environments.

## Manual worktree transfer

[Issue #3879](https://github.com/Rambolarsen/orkworks/issues/3879) applies the
manual stop and predecessor fencing rules from [ADR 0146](../adr/0146-bounded-fresh-session-continuation.md)
to ordinary Codex sessions. Automated orchestration stays disabled.

1. The desktop keeps the editable note in memory. Stop uses the active row's
   close token. Close waits for process and terminal shutdown. It never runs
   archive or deletion. The operator checks for background writers after exit.
2. Electron posts the confirmed closed-row token, workspace, linked root,
   branch, framed note and lineage to the protected session transfer route.
   The sidecar fixes the destination to Claude Code, verifies the digest and
   requires the next continuation index. It rechecks workspace identity, Git
   common directory, branch, HEAD, session state, owner and competing sessions
   before admission. The closed token must still match.
3. Admission serializes against resume, cleanup, and worktree-binding patches
   under a single storage authority per workspace:
   - **`LegacyJson`:** the workspace lock serializes admission, and exclusive
     local `session-state/<id>.handover` files fence the predecessor and block
     the successor during startup.
   - **`ActivatedSql` (schema v4, [ADR 0103](../adr/0103-sqlite-session-storage.md#amendment--2026-12-28-ordinary-schema-4-worktree-transfer-fences); `sqlite-activation` is on only in development and the owner's personal builds, off in signed releases):**
     admission holds `org.reserve` and dual session lanes before final
     re-inspection, revalidates runtime identity, live peers, and caller
     liveness inside `ExecutionRequest`/`ExecutionGrant` without holding
     application locks across `.await`, and commits the successor `sessions`
     row, optional `organization` managed-worktree custody (omitted for
     bound-only transfers), and both `predecessor` and `successor`
     `transfer_fences` rows (`ON DELETE RESTRICT`) in one atomic SQLite
     `IMMEDIATE` transaction with zero writes to `sessions/` or
     `session-state/`. Concurrent live `AgentPatch` worktree-binding writes
     revalidate root ownership at execution-grant `recheck`, and SQLite
     transfer admission rejects competing active `worktreeBinding` rows in the
     same transaction.
   - **Shared root claim and sibling SQLite inspection:** both storage modes
     record the successor session ID in `root-<sha256>.owner` inside shared
     `claim_dir` (preventing conflicting bindings and resume beneath the linked
     root) and acquire sibling `WorkspaceLease` locks during admission.
     Sibling workspaces with SQLite cutover evidence are inspected strictly
     read-only (`session-store/v1.sqlite`, resolving the expected workspace
     from `format.json` when `origin.json` is absent) and fail closed on
     competing active managed worktrees, corrupt or wrong-version stores,
     unsettled sidecars, tombstones, or pending deletions, releasing the
     tentative root claim on rejection.
   The old session remains fenced after successful launch. Managed cleanup
   metadata follows the successor.
4. `worktree_transfer::start` keeps admission through detached startup handoff
   cancellation-safe, and `StartupManagedRollback` stays `None` for transferred
   checkouts. Confirmed launch removes only the successor startup fence (in
   SQLite, deleting only the `'successor'` `transfer_fences` row). A partial
   claim, failed launch, or crash preserves the checkout, root claim, and
   written fences. Restart never spawns a replacement. Runtime SQLite openers
   strictly require schema 4 and never auto-upgrade schema 3 at startup;
   explicit closed-app v3 -> v4 upgrades run through `workspace-storage
   upgrade` after verifying a schema-3 rollback backup. Recovery requires
   inspecting the recorded owner and checking for writers. This protocol does
   not control external tools or prove that the OS has no remaining background
   processes.
