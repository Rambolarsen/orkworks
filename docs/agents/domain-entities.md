---
type: Domain Reference
title: Session state model
description: Persisted session metadata, runtime state, terminology, and workflow-observation domain concepts.
tags: [domain-model, sessions, metadata, peon, taskmaster]
status: stable
---

# Session State Model

This document describes the current Rust session state model in `crates/orkworksd/src/`.

There is no separate `domain/`/`application/` DDD layer in this crate. Session
state uses `SessionMetadata` for persisted records and `SessionHandle` /
`SessionInfo` for live runtime and API state, with mutations coordinated by
`SessionApplication`. The historical typed scaffold and its integration remain
under the assessment described below.

## Scope

Today the state model is centered on **agent sessions**.

The code uses:

- `SessionMetadata` (`metadata.rs`) as the persisted record for one session
- `SessionInfo` (`session_types.rs`) as the in-memory/API DTO built from metadata plus live runtime state
- `Harness` for the internal coding-tool integration abstraction
- `provider_id` for the inference-service identity when it is known

The user-facing UI may call the selected CLI application a **Coding tool**, but the internal data still stores that concept as harness-related fields.

## SessionMetadata

`SessionMetadata` in `metadata.rs` describes the persisted fields in both
formats. `SessionApplication::open_workspace_with_identity` prepares the store
and `open_workspace_inner` selects one `SessionStorage` under the workspace
lease, before writing metadata. The selection holds for the life of the store.

- **Format 1 (`LegacyJson`).** `session_store/legacy_admission.rs` admits JSON
  only when it can rule out all cutover and restore evidence. Under
  `~/.orkworks/workspaces/<hash>/`, `sessions/<id>.json` holds metadata and
  `session-state/<id>.json` holds organization.
- **Format 2 (`ActivatedSql`).** With `sqlite-activation` and a compatible
  client, the activated opener validates an already switched workspace and
  prepares the SQLite worker. SQLite owns metadata and organization. The old
  files can be stale, so `JsonRecordDir::path` calls `SessionStorage::require_json`
  to reject both reads and writes with `Unsupported`. Replay, events and
  images keep their external files.

If the sidecar cannot open a switched workspace or finds incomplete cutover
evidence, it refuses the open. Falling back to JSON could show obsolete or
empty history. See [activation and rollout](../../specs/session-storage.md#activation-and-rollout)
for how the owner switches a workspace.

`labelContextRefined` defaults false and records one successful contextual Peon
title refinement per topic. Bootstrap handoff, conversation reset and explicit
restoration of automatic naming clear it. Manual title operations use existing
`labelSource: user`, preserve activity/attention/native identity, and invalidate
queued label work. Native Codex title refresh remains available on subsequent
authenticated exact-identity reports. See [ADR 0098](../adr/0098-contextual-session-titles.md).

The following fields include persisted values and related API projections.

- `id`, `workspace`, `task`, `cwd`
- `label` — the session's display title, with persisted `labelSource` provenance, not the turn-by-turn activity in `summary`. New sessions begin with a placeholder, bootstrap prompt, or terminal-input source; Peon may refine its automatic topic, and authenticated Codex reports may replace automatic sources when the native thread provides a name/title. An explicit user rename wins until automatic naming is restored. Sessions written before `labelSource` existed deserialize as `legacy` and are preserved from native replacement because their provenance is unknown (ADR 0063). A descriptive New Session dialog prompt is an immediate bootstrap fallback; the first later descriptive terminal input may replace that fallback once (ADR 0047).
- `harness: String` (serialized `harnessId`, aliased from legacy `harness`)
- `model: String` (serialized `modelId`, aliased from legacy `model`)
- `status: String` — process/terminal state (see vocabulary below)
- `work_phase: String` (serialized `workPhase`) — `ideation` | `implementation` | `review` | `debugging` | `unknown`, normalized on read via `normalize_work_phase`
- `lifecycle_phase: String`, `lifecycle: String` — see vocabulary below
- `attention: Option<String>`, `plan_path: Option<PlanReference>` (serialized `planPath`), `connectivity: String`. Legacy string values remain readable; newly persisted references retain `worktreeRoot`, `relativePath`, and a source (`user_selected`, `hook_reported`, or `terminal_fallback`). `plan_path` is advisory agent context; only a revalidated existing Markdown file in the session repository's worktree family projects the non-persisted `hasOpenablePlan` API flag.
- `terminal_outcome: Option<String>`, `pending_terminal_status: Option<String>`
- `observed_status: Option<String>` plus `ending_observed_status_snapshot` / `final_observed_status_snapshot` (`ObservedStatusSnapshotMetadata { value, source, confidence, observed_at }`)
- `summary`, `next_action`, `needs_user_input`, `detected_question`, `suggested_options`, `blocker_description`, `failed_command`, `failed_test`, `capacity_hints`, `peon_last_inference` — Peon-inferred fields
- `provider_id`, `provider_label`, `provider_model`, `provider_state`
- `created_at`, `last_activity`, `last_output_at`, `metadata_source`, `metadata_confidence` — `last_activity` records meaningful situation changes; `last_output_at` records the latest non-empty PTY frame and is coalesced before persistence.
- `handoverCheckpoint.headOid` — optional Git commit ID observed by the sidecar for an explicit or agent-reported success checkpoint at the ordinary workspace root. `headChanged` is a projection-only comparison for capped sessions. Missing evidence means unverified. A matching commit says nothing about uncommitted edits.
- `repo_root`, `branch`, `dirty`, `changed_files`, `is_worktree` — Git context, projected fresh on every `GET /sessions` response from `session_view::resolve_effective_cwds`'s priority chain (persisted `SessionMetadata` keeps the launch-time/last-known semantics unchanged; only the API projection reflects the live chain below):
  1. **Harness-reported cwd** (ADR 0032) — the harness's own logical working directory, forwarded from its hook JSON payload (currently Claude Code only, via `report-harness-event.sh`/`.ps1` → `POST /sessions/:id/attention`'s optional `cwd` field → `PeonState.reported_cwd`). Authoritative when present, since command-template harnesses (Claude Code, Codex, OpenCode) run as the PTY child directly and track "current directory" as their own internal state rather than calling `chdir()` on themselves — so the pid probe below can't see it.
  2. **Pid-probed live cwd** (ADR 0031) — the PTY child process's actual OS-level cwd, resolved via a cross-platform batched probe (`procfs::live_cwds`, backed by the `sysinfo` crate — Linux/macOS/Windows alike). Correctly tracks bare shell sessions (where the PTY child *is* the shell a `cd` mutates) but not harness sessions without hook support.
  3. **Frozen launch-time `cwd`** — the fallback when neither of the above is available.
  Codex and OpenCode sessions currently only get tiers 2–3 — Codex's generated/local hooks capture `harness_session_id` and deterministic turn attention but do not report `cwd`; OpenCode's plugin reports session ID plus attention events (idle/permission/busy, issue #104) but not `cwd` (remaining gaps tracked as issues #103/#104).
- `resume`, `resume_options`, `resumed_from`, `harness_session_id_source/confidence/captured_at`.
  Desktop resume choices retain each option's `strategy` through the controller
  and optional `{ strategy }` request body. The sidecar revalidates that choice;
  no selected-strategy field is added to persisted session metadata. Bodyless
  legacy requests retain backend default selection. Exact resume preserves the
  captured native ID. A confirmed non-exact run clears the old ID, last-seen
  time and native-ID source/confidence/capture timestamp until the conversation
  actually opened reports its identity. Cancellation before spawn restores the
  prior ID and its provenance through the existing admission rollback.
- `lineChanges` is an optional **API-only** Git-context projection containing
  `additions` and `deletions` for live uncommitted text changes against `HEAD`,
  including staged/unstaged changes and non-ignored new files (empty-tree
  baseline before the first commit). It is not persisted in `SessionMetadata`.
  Binary files contribute no lines; failed statistics are omitted rather than
  presented as zero. Listings reuse Git context per discovered worktree root,
  including sessions in different subdirectories, and refresh it next listing.
  These are worktree totals, shared across sessions, not session authorship.
- `usageLimitEvidence` is an optional **API-only** capacity-latch projection
  (`{ pattern, matchedRow, source, observedAt? }`) populated only for a
  session's own usage-limit latch (`line_snapshot` or `raw_scan_buffer`).
  `matchedRow` is ANSI-stripped and bounded. It updates on recheck
  reconfirmation, clears when the latch clears or resets, is never persisted
  in `SessionMetadata`, and is omitted for inherited peer displays and
  debug-injected `capped` attention. The runtime retains the scope of an
  OpenCode free-message latch with its own evidence. That session's cap and
  reset hint are excluded from sibling and provider-wide capacity projection.
- `attentionReason` is an optional **API-only** live wait-reason projection
  (`"approval"` | `"question"`) populated only for live `needs_you` waits
  backed by a verified coding-tool signal (Codex/Antigravity OSC 7501
  `kind=permission`/`kind=question`, Claude/Copilot `permission_prompt`/unambiguous
  elicitation hooks, or OpenCode V2 permission-only/question-only waits). It is
  never persisted in `SessionMetadata`, omitted for remembered/historical
  sessions and unverified/mixed/auth/legacy waits, and cleared on wait
  resolution, wait replacement, session end, or runtime replacement.
- `managedWorktree` is an optional organization-owned projection
  (`{ root, branch, baseRef, cleanupStatus, cleanupNote?, hookNote? }`) backed
  by organization state in SQLite or by the format-1 `OrganizationStore`
  ([ADR 0125](../adr/0125-opt-in-worktree-launch-for-new-sessions.md)).
  `cleanupStatus` is one of `active`, `removed`, `retained_dirty`, or
  `removal_failed`, and is bound into `sessionActionToken`. While a session
  owns an active managed worktree, `worktreeBinding` is pinned to `root` and
  cannot be overwritten or cleared by agent metadata patches.
- `last_user_input`
- `handoverCheckpoint` is an optional session-local snapshot with text, kind, observation time and branch. An accepted summary with a failure or review signal can refresh the automatic snapshot. An authenticated agentMetadata patch can send checkpointBoundary (testsPassed or commit) with a fresh safe summary and no concurrent failure. The checkpoint stores reportedBoundary separately from observed changedPaths (up to three filtered tracked paths, 80 bytes each). A structured agent handover takes precedence until replaced by another structured note or explicitly cleared via a null agent summary. The optional failures list retains the three latest distinct agent failure reports (384 UTF-8 bytes each), newest first. Successful checkpoints and explicit notes preserve that history. Clearing the agent summary removes it. Routine summary changes and runtime input keep the snapshot. Capped sessions show it as historical context for review before Start.
- `continuationLineage` (optional; omitted when absent) — `{ lineageId, predecessorSessionId, continuationIndex, handoverDigest }` recording a manual fresh-session continuation created via explicit Start ([ADR 0146](../adr/0146-bounded-fresh-session-continuation.md), [#3530](https://github.com/Rambolarsen/orkworks/issues/3530)). Existing sessions without lineage remain unchanged. Lineage does not grant worktree ownership. Ordinary session creation checks the local predecessor's binding and managed record before setup and again at admission. A worktree record, changed workspace or replaced predecessor stops the launch. A missing local predecessor can still describe detached history. [Manual worktree transfer](runtime-contracts.md#manual-worktree-transfer) uses a separate desktop-authorized request.

`normalize_session_metadata` runs on every read to backfill defaults and reconcile `lifecycle`/`lifecycle_phase` drift between old and new records.

## Session startup diagnostics

`startupFailure` is an optional sidecar-owned `{code, operation, occurredAt}`
record shared by `SessionMetadata` and complete `SessionInfo` projections.
It records one admitted startup failure, including terminal I/O setup; ordinary
process exit is separate. Its closed safe vocabulary displays fixed text, never
executable output. Invalid/unknown persisted objects are ignored without losing
the session. Agent patches and Peon inference cannot write it; legacy local JSON
access can forge a known code but cannot inject display text or execution authority.

Admission clears the previous record with `creating`; uncommitted resume rollback
restores it. Current-generation error publication and finalization preserve it
through remembered history; stale/cancelled attempts cannot overwrite a newer
attempt. Metadata I/O failure retains live detail when possible without promising
restart durability. See the [approved contract](../superpowers/specs/2026-11-07-startup-diagnostics-design.md)
for the catalog and exact bounds. Format-2 activation remains separately gated.

`GET /sessions/:id/startup-diagnostics` exposes a bounded, allowlisted bug-report
diagnostics view (`codingToolId`, `codingToolName`, `codingToolVersion`,
`startupFailure`) for an existing session. Built-in tools resolve to code-owned
names (custom harnesses map to `"custom"` / `"Custom coding tool"`), and
`codingToolVersion` returns only a numeric `major.minor.patch` token parsed via
`harness::detect::parse_version_token` from the cached `--version` probe — never
raw CLI output, paths, prompts, session labels, or credentials. The desktop
combines this with validated Electron build/platform metadata (explicitly
marking missing version metadata as `Unavailable`, including in packaged builds)
to render an inline editable report before local clipboard copy.

## Status vocabulary

Unlike a typed domain enum, `status`/`lifecycle`/`lifecycle_phase`/`attention`/`connectivity` are plain strings, and the vocabulary has grown organically across the HTTP and runtime layers rather than being centrally enumerated. Known values in current use:

- `status`: `creating`, `running`, `killed`, `ended`, `error`
- `lifecycle`: `creating`, `alive`, `stopping`, `dead` (ADR 0023 canonical form); `ending` also appears as an intermediate value in places
- `lifecycle_phase`: `creating`, `active`, `ending`, `ended` (`default_lifecycle_phase_for_status` derives this from `status` when absent)
- `attention` (raw observed values, before `canonical_attention` collapses them): `unknown` (explicit uncertainty in the [Claude development trial](harness-integration-contracts.md#try-native-claude-attention-in-development)), `working`, `idle`, `blocked`, `failed`, `capped`, `waiting_for_input`, `stale`, `done`; canonicalized to `needs_you` / `idle` / passthrough for the UI-facing attention model
- `connectivity`: `online` (default) and other values set via `connectivity_for_status`
- `terminal_outcome`: `ended`, `killed`, `error`

Because these are untyped strings threaded through many call sites rather than a single enum, adding a new status value does not get compiler-checked exhaustiveness — grep for the field name across `http/` and `runtime/` before assuming a closed set.


## Transition ownership and observation windows

New internal lifecycle intents validate their status using `TransitionStatus`
and their finalization fallback using the terminal-only `TerminalStatus` in
`metadata/lifecycle_mutations.rs`. The application rejects invalid new intents
before changing live or durable state. Persisted and wire fields remain strings;
legacy normalization, pending-outcome precedence, and independent SQL command
validation are unchanged.

`SessionApplication` owns production application of lifecycle and attention
changes. `runtime/observed_status.rs` supplies the shared attention field
operations and `ProcessTransition` decisions described by ADR 0027. Hook/debug
attention, idle timeout and ordinary process-attention writes arbitrate against
the latest metadata in the retained store's session transaction lane before
publishing a live mirror. Caller-specific runtime generation, source priority,
prompt authority and lifecycle checks remain at the application boundary.
Committed terminal input keeps its generation/freshness bookkeeping and attention
update in the same critical section.

The private runtime prompt kind distinguishes permission waits, generic
elicitations, a sole Claude MCP/URL elicitation and ambiguous Claude elicitations.
Repeated or mixed unresolved prompts involving elicitation retain ambiguity until
committed input, submission or lifecycle clearing. A matching sole elicitation
may clear from its mapped notification; ambiguous waits cannot clear from an
unsubmitted key or an uncorrelated notification. Reset-held prompts retain this
same bounded kind. It is runtime-only, so no metadata schema or API vocabulary
changes; existing attention ownership and SQL observation-currentness checks
continue to fence stale writes.

Physical lifecycle changes have a different order. A terminal status first
marks the owned live runtime `ending`, then attempts its durable transition;
failed persistence cannot undo the physical process event or prevent its
finalizer from being scheduled. Finalization writes `ended` metadata before
updating the live handle. During that latter window, `session_view::is_live_session`
must honor the durable terminal signal even if the handle still says `running`
with phase `ending`; resume admission separately rejects an ending live handle.
This reconciliation remains required rather than being a disposable workaround.

A failed finalization write reports failure and retains `ending`; the same
runtime generation can retry after storage recovers. That is retryability of the
existing application operation, not a promise of automatic retry or successful
durability during an I/O failure. Idle sweeps must not mutate either side of an
ending/ended window: production candidates carry the selected runtime generation,
and the apply boundary rechecks current lifecycle and authority before touching
metadata revisions or live attention.

## Terminology boundary

Current intended interpretation:

- `harness`: internal coding-tool integration identity
- `provider_id`: inference-service identity when known
- `model`: selected model when known
- a session is one running or remembered agent session, identified by `id`

This means:

- a harness is not a model provider
- a model provider is optional
- a model is optional
- a session may legitimately know only the harness and not the provider/model

Where provider/model identity cannot be determined, code should preserve `None`/empty rather than invent values.

## Session metadata revisions

Format-1 session replacements persist an opaque string `metadataRevision` in the
canonical session JSON. Storage reads that request a revision return legacy
records at `"0"` without rewriting them. Successful replacements advance the
checked counter, including identical writes and owned native replacements;
failed writes and rejected transactions do not advance it. `SessionMetadata`
remains the legacy field model; the storage `RevisionedSession` envelope owns
revision serialization so snapshot callers cannot select the next revision.

`MetadataStore::try_update_session` checks an expected revision and holds the
owning store's per-session lock through read, mutation, and replacement. It
rejects stale revisions and identity changes and distinguishes missing or
malformed records from revision conflicts. Callers must use the workspace's
retained store; separately constructed readers do not share its process-local
locks or attention ownership. Internal sidecar writers use scoped mutations of
the latest record; attention writes invalidate native ownership even when their
values are identical, while descriptive work, summary, and plan writes preserve it.

The isolated SQLite adapter reuses the same attention-owner identity/counter
rules for conditional hook writes. Its opaque proof binds the worker, session and
creation identity, survives descriptive writes and is revoked by accepted
attention writes. It is published only after commit and is never restored from
database fields after reopen. Shared lifecycle and hook reducers cover durable
metadata decisions; live runtime/source reservations and qualification remain
application-owned.

The SQL Peon application owner also retains a per-session lane and
workspace lease through commit and publication. Its execution claim is serialized
with short runtime/input ownership checks; SQL is released only after shared
guards are dropped. Changed runtime context after commit suppresses live
publication and yields an internal committed-but-detached result, never a
rollback claim or a new persisted session state.

The private SQL identity application captures runtime/control, creation and
the native binding independently of input/attention snapshots.
Its opaque process-local identity epoch changes on binding/reset transitions,
so equal native values after counter exhaustion cannot revive an old continuation.
A committed identity changes live resume metadata only after current capability
and ownership checks. It grants no native attention proof.
Hook execution observations stay in the existing
workspace-owned external file. A process-local clear epoch binds original SQL
report receipt authority and is retained across mailbox retry/cancellation. A
constant-size overflow epoch bounds untracked receipt authority; after its clear,
that relay suppresses further observations while still delivering identity. A
short application claim checks that owner plus runtime/capability identity;
file I/O retains its workspace lease outside application guards. An external
failure can follow a committed identity and never implies a SQL rollback. Codex
Settings actions retain the same external owner and exact workspace lease after
short admission checks, with one fail-fast action slot per owner. Cancellation
after admission retains definitive configuration/clear completion on the original
workspace; it cannot authorize a replacement workspace. Observation-clear failure
can follow committed hook configuration and is reported separately from rollback.
The legacy JSON identity observation follow-up also captures its original clear
epoch, workspace/creation and optional runtime/control identity. A valid original
bearer must remain valid at file claim; existing bearerless telemetry stays
bearerless and grants no native proof. Claimed writes retain the original lease
outside application guards. Best-effort file failures leave the identity result
intact and remain logged after waiter cancellation. Mailbox receipt ownership
continues until definitive unlink, including failed/cancelled removal; reuse of
changed packet bytes never inherits the retained receipt.
 The optional
SQL native-label follow-up retains the publishing runtime/native context and a
process-local refresh epoch before lookup. Invalidation, cooldown reservation and
clear/recreation rotate that epoch independently of its legacy numeric counter.
A typed native label changes only automatic display title/provenance, preserving
attention/work freshness, summary and activity. A detached committed title cannot
be published into a newer runtime or a revoked refresh. Manual and unknown title
ownership remain protected.

Attention has separate `attentionSource`, `attentionConfidence`, `attentionOrigin`,
and `attentionUpdatedAt` fields. `metadataSource` and `metadataConfidence` describe
work metadata, whose freshness uses `workMetadataUpdatedAt`. Legacy reads hydrate
both scopes from the old fields and file modification time without rewriting the
record; unknown age preserves authority. Ending snapshots retain attention
provenance. Summary snapshots atomically set or clear `summary`, `summarySource`,
`summaryConfidence`, and `summaryObservedAt`. Agent-reported plan references use
the sidecar-assigned `agent_reported` source and cannot replace a `user_selected`
reference.

Codex UI program status uses `attentionSource: backend_inference` and
`attentionOrigin: codex_terminal`. It is best-effort terminal evidence, not
native approval authority. A runtime-local activation flag prevents late hooks
and competing inference from replacing it; a fresh runtime resets that flag.
Explicit user/agent attention remains higher priority. See [ADR 0093](../adr/0093-codex-terminal-program-status.md).

The Antigravity profile uses the same priority and ownership rules with
`attentionOrigin: antigravity_terminal`. Its limited launch profile admits
stable CLI releases `>= 1.5.16` on macOS arm64 following owner acceptance of the retained limits. Peon preserves the whole Antigravity attention tuple before and after
native activation; descriptive metadata continues. See [ADR 0120](../adr/0120-antigravity-native-terminal-attention.md).

Authenticated live-session metadata GET/PATCH operations expose the revision and
strict field-scoped updates. Validation-only PATCH does not mutate the record or
ownership. Producer migration remains pending under
[#789](https://github.com/Rambolarsen/orkworks/issues/789); these operations do not
enable native clearing or coordinate external JSON replacements. See the
[approved metadata design](../superpowers/specs/2026-10-08-codex-native-attention-layer-design.md).

## Mapping to the API/UI layer

```text
SessionMetadata (metadata.rs, JSON or SQLite) + live SessionHandle (main.rs) when present
  -> SessionInfo (session_types.rs)
  -> HTTP JSON DTO (http/session_handlers.rs)
  -> apps/desktop/src/api.ts SessionInfo
  -> renderer components
```

The live projection can include a short-lived `promptSuggestion` after native
turn completion. It belongs to the runtime, never to persisted `SessionMetadata`.
A later Peon observation replaces it even if the new response omits the field.
The renderer checks the completion timestamp and offers one clickable sentence
below the terminal. Peon-enabled terminals reserve the row before fitting the
grid so a suggestion cannot resize the running tool. The user can edit and
copy the draft or dismiss it. The renderer never converts legacy `nextAction`
into a draft or sends text to the terminal.

For local diagnostics, filter the renderer debug console for `[Next Prompt]`.
Each terminal counts selected native idle timestamps, valid suggestions received
and rows displayed. Codex can report idle at startup, so the idle count includes
events that lack a completed turn. Sidecar debug events distinguish candidate
validation, observations started with completion evidence and drafts made
available for projection. These events contain no prompt text or session IDs.
Measure the 95% target on a sample of confirmed completions with a concrete
follow-up and a focused, ready terminal. Exclude startup, permission waits and
turns with no remaining work. Report missing observations separately from
missing candidates and candidates that never reached the screen.

Renderer helpers such as `sessionSort.ts` operate directly on the API DTO.
There is no separate renderer session model or attention vocabulary.

## Prior DDD scaffold (removed)

An earlier `domain/session/` + `application/session/` +
`infrastructure/session_*` scaffold was removed in PR #182. Its historical
integration state, deletion context, and useful recoverable types are being
reassessed in [#181](https://github.com/Rambolarsen/orkworks/issues/181); removal
alone does not establish that typed modeling failed or was rejected. The
current consistency assessment in [#402](https://github.com/Rambolarsen/orkworks/issues/402)
keeps the existing application/metadata/runtime owners. A recovered or adapted
typed boundary still requires its own reviewed production integration and
compatibility/recovery design before implementation.

## Workflow observation feedback loop

The durable `WorkflowObservation` contract and Peon/Taskmaster feedback loop
are implemented. `SessionMetadata` already stores the current summary and its
dedicated source, confidence and observation time. [ADR 0126](../adr/0126-preserve-activity-history.md)
defines their unified write and compatibility contract, with runtime
consistency tracked in [#313](https://github.com/Rambolarsen/orkworks/issues/313).
Activity retains its separate chronological entries in the session event
file. The session title keeps independent `labelSource` provenance.

A new, independent record type, `WorkflowObservation`, answers "what made
this work harder than necessary?" rather than "what is happening now?":

```text
WorkflowObservation
  id, sequence, sessionId, observedAt
  kind        repetition | obstacle | missing_context | assumption |
              correction | workaround | verification_gap
  description (<= 500 Unicode scalar values)
  evidence    (<= 2,000 Unicode scalar values)
  reportedImpact  low | medium | high
  source      agent (fixed confidence 0.9) | peon (own confidence)
  confidence, fingerprint, idempotencyKeyHash (not API-exposed)
```

Observations are immutable while retained, workspace-scoped but
session-segmented on disk, and never participate in the `SessionMetadata`
source-priority overwrite rules above — an agent report and a Peon
observation coexist rather than competing. See the "Workflow observations and the current-summary snapshot (partially implemented)"
section of [architecture.md](architecture.md) for storage
paths, routes, and the recording module's interface.

### Private SQL observation origin data

The accepted [origin contract](../superpowers/specs/2026-11-08-sql-observation-origin-capture.md)
adds private tagged observation/tombstone data, without changing public
WorkflowObservation fields. OriginData binds original database epoch/workspace,
exact session creation and the canonical complete observation-value digest.
The new strict codec and bounded descriptor reader return parsed data only;
they do not validate current SQL rows, establish an original claim or grant I/O.
Legacy observations remain explicit unqualified data.

`ObservationSource` is immutable, non-deserializable checked SQL data for one
original creation and workspace/epoch. `CapturedSqlObservation` additionally
retains the actual `CapturedEnding`, worker, root, lease and memory-only
revocation permit. It can obtain checked read admission or compose the private
grounded final-scan batch producer. The captured constructor runs before inference;
parsed records, model values and caller-selected current IDs cannot mint it.
`SqlObservationRead` retains a bounded snapshot and original owner after actual
read settlement releases the session lane and file-operation exclusivity.
`SqlObservationWorkspace` is a checked read-only opening candidate; it changes
no AppState and supplies no producer, deletion or assessment authority.

Canonical shared admission and legacy SQL-evidence refusal are implemented.
Pure retry resolution and eviction now preserve qualified scope and original
receipts across observation/tombstone data. Legacy collisions refuse and legacy
evictions remain unqualified. These data transformations establish no write grant.
`SqlWriter` is a distinct non-cloneable admitted file-operation owner. It retains
the canonical candidate/descriptor, original source and claim deadline until its
physical persistence operation settles. Read admission cannot mint it. Its
sealed write-token type is private to the checked application subtree and has
a minting path only through the private original captured producer.
`SqlEvidenceWrite` reports detached/current settlement and indexed
`SqlCandidateResult` values (ungrounded, receipt or candidate/storage error),
without scheduling evaluation. The file layer persists only through this separate
boundary. `SqlCleanup` is the distinct one-shot admitted Workflow deletion
owner: it retains its original canonical candidate/store and captured
`SqlDeletionIdentity` through file removal, identity-checked progress and result
delivery. Read grants cannot mint it. Progress advancement alone is not a new
job identity, and Workflow completion sets only `0x02` without finalizing the
row/job. Runtime assessment composition remains pending. Production keeps its
existing JSON authority.

### Private assessment input classification

`CapturedInputSet` owns complete ordered input membership and an original
selected scope. Its value/origin/scope fields are private and non-deserializable;
only trusted test utilities construct Qualified claims in the current slice.
Unknown is distinct from a Qualified zero-pair input. The pure classifier refuses
any Unknown member, checks original scope/creation consistency and independent
1 MiB envelope, 128-source and 16 KiB packet bounds, then returns existing
SqlAssessmentSources data. This is neither OriginalInputs nor an operation grant.
The additional encoded cap leaves the observation reader, prompt and assessment
record limits unchanged. No production capture owner or routing calls it.

### Recommendation origins: analysis vs observations

Taskmaster produces `ImproveWorkflow` recommendations through two distinct
pipelines with distinct dedupe-key prefixes (the renderer classifies origins
with `recommendationOrigin` in `apps/desktop/src/taskmaster.ts`, mirroring
`is_brain_workflow_recommendation` in `crates/orkworksd/src/taskmaster/mod.rs`):

- **Analysis** (`Proactive`/`rollup` recommendations; `proactive:v1:` and
  `rollup:v1:` dedupe keys) — proposals from the model-analysis pipeline
  (`taskmaster/evaluator.rs`), which compare the workspace's agentic setup
  against signed reference knowledge and repository facts to find missing
  workflow capabilities. The background discovery poll and the
  user-requested `POST /taskmaster/analyze` run the same pipeline; on the
  current data model there is no recorded trigger provenance, so all of
  these recommendations surface as one "Analysis" category (origin badge
  and panel filter in `RecommendationsPanel`). Provenance caveat:
  `rollup:v1:` parents are model-assisted groupings of exact recommendation
  families, which may themselves derive from recorded workflow
  observations — an Analysis rollup reflects observed friction as much as
  knowledge-derived best practices, and the sidecar clears the parent's
  repository/knowledge evidence in favor of member evidence.
- **Observations** (deterministic `ImproveWorkflow` recommendations with
  `improve_workflow:v1:` dedupe keys) — proposals the deterministic
  evaluator (`evaluate_workflow_improvements`) builds by grouping accepted
  `WorkflowObservation` records by fingerprint, requiring recurrence (two
  distinct qualifying observations) before proposing.

### Manual workflow assessment

An assessment attempt has its own workspace-local ID and report; it is separate
from ordinary analysis. Running attempts expose only fixed `discovering`,
`reading_evidence` and `assessing` phases. These phases do not confer execution
authority and contain no discovery prose. A format-2 input manifest binds the
permitted catalog, seed/follow-up evidence identities and discovery selection.
Completed proposals retain the existing `proactive:v1:` recommendation family
and optional assessment provenance. Restart interrupts queued/running attempts
without replaying inference; pending publication uses the existing recoverable
recommendation transaction. See [the assessment architecture](architecture.md)
and [ADR 0086](../adr/0086-repository-led-taskmaster-assessment.md).

### Brain-guided improvement investigation

The accepted [Brain-guided design](../superpowers/specs/2026-11-12-brain-guided-improvement-design.md)
and [ADR 0114](../adr/0114-brain-guided-improvement-investigation.md) define a
separate manual improvement attempt. One final result contains fourteen nullable
readiness rows, up to five opportunities, a preferred opportunity or explicit
no-proposal reason, exact cited repository ranges, signed guidance and limits.
Unknown ratings remain unknown; only complete coverage permits the existing
equal-weight score. Observations are optional evidence rather than an admission
gate. Production activation requires compatible signed guidance and paired
usefulness qualification; the existing primary action remains in use meanwhile.

The version-1 workspace-local improvement record is separate from legacy
assessment storage. Attempt states are queued, running, pending recommendation,
succeeded, failed, interrupted and access redacted. Running phases describe
collecting evidence, reading evidence and assessing. Pending recommendation means
publication can recover from the saved final result without repeating inference.
A cancellation request does not release ownership before provider cleanup settles.

An improvement-derived recommendation retains normal explicit acceptance and
adds optional `assessment.improvementReference` provenance with `version: 3` and
`intent: implementation | investigation` for the new unverified-advice producer.
Versions 1/2 retain their validation/handoff behavior; unknown versions are
unsupported. Both version-2/3 handoffs use fixed ID-only instructions and reject
client prompt overrides and completion packets. An investigation requests
read-only findings, without speculative implementation authority. Legacy
recommendations without this reference retain their existing Fix with AI scope.
The [unverified-advice contract](../superpowers/specs/2026-11-17-unverified-improvement-advice-design.md)
defines consistent producer, history and report identities; command-shaped
advice stays reference data, never a typed executable action.
Producer-3 public advice has code-owned `verificationStatus: unverified` and
requires protocol-3 presentation. This status is not a session lifecycle state,
an execution result or proof that checks ran. A history snapshot retains
`improvementVersion: 3` through privacy redaction. Mutation receipts contain
only recommendation ID, lifecycle status and target session; completion cannot
promote advice into verified evidence.
Report and recommendation identities bind the same selected opportunity and
input evidence. Access narrowing redacts the complete source-derived result;
stale or missing origin identity cannot authorize recommendation actions.

### Recommendation audit vocabulary

The recommendation audit adds a third `RecommendationType` discriminant,
`Cleanup` (serde `cleanup`, dedupe key exactly `cleanup:v1`). A cleanup card
is `ImproveWorkflow`-shaped (it still carries the required
`workflowImprovement` placeholder, `targetSurface: documentation`) plus an
optional `AuditCleanup` projection: `entries` (each `{ id, title, criteria }`
with criteria from the `AuditCriterion` set `under_eligible | noise |
duplicate | stale`, in canonical order), `scanned`, `healthy`, and
`staleAfterDays`. `AuditCleanup` exists only on `cleanup`-type records.

When a fresh audit finds no entries, any active proposed cleanup card becomes
`superseded` and remains as terminal history; its audited recommendations are
unchanged. A subsequent non-empty audit creates a new generation linked to
that terminal predecessor.

`DismissalWatermark` gains an additive optional `reason`. The ordinary user
dismiss route never writes it; the cleanup-accept batch writes
`audit:<first-criterion>@<cleanup-card-id>` so a bulk dismissal is auditable
from either side. The renderer surfaces a third origin, `cleanup`, in
`recommendationOrigin` (exact key `cleanup:v1`, or that prefix with a
generation suffix), shown as its own panel filter chip and as the audit
block on the card.

## Related files

These paths are relative to `crates/orkworksd/src/`.

- `metadata.rs` defines `SessionMetadata`. `metadata/session_storage.rs` guards
  legacy record directories. See `every_json_session_method_refuses_without_touching_a_file`
  in `metadata/session_storage_tests.rs`.
- `session_application.rs` selects storage. Trace format 1 through
  `an_ordinary_format_1_directory_is_admitted` in `session_store/legacy_admission.rs`
  and format 2 through `open_ends_orphans_in_sql_and_leaves_the_json_records_alone`
  in `session_application/sql_writes/opening/activated/tests.rs`.
- `main.rs` defines `SessionHandle` and `AppState`.
- `session_types.rs` defines `SessionInfo`.
- `http/session_handlers.rs` serves the session API.

See also the [metadata protocol](architecture.md#metadata-protocol).

## Session organization

The accepted [archive design](../superpowers/specs/2026-10-18-session-archive.md),
[staged retention design](../superpowers/specs/2026-11-28-auto-archive-favorites-retention-design.md),
[ADR 0088](../adr/0088-session-archive-state.md), and
[ADR 0124](../adr/0124-staged-session-retention-and-favorites.md) define Active,
Closed, and Archived as organization states plus an orthogonal `favorited` flag,
independently of runtime status and attention. In format 1 the sidecar owns bounded
identity-bound `session-state/<id>.json` version-2 records (`favorited`,
`archivedAt`, `restoredAt`, and reserved optional `managedWorktree`). Missing
legacy records derive Active or Closed; `version: 1` `archived` records
auto-promote on read to `favorited: true` with `archivedAt = changedAt`;
unreadable or unknown-version state disables mutations and protects retention.
Active Archive and Delete close the exact captured runtime and await cleanup
plus persisted ending first. Restore returns to Closed, clears `archivedAt`,
and stamps `restoredAt` without rewriting `last_activity`; unfavoriting an
Archived session resets `archivedAt = now`. Favorited records, non-removed
managed worktrees, and unreadable records are exempt from automatic retention
and startup workspace GC. Idle-Active warning state (`autoArchiveWarning`) and
interactive activity (`last_interactive_at`) live in memory on `SessionHandle`.
This is OrkWorks organization only; native archive synchronization is outside
this increment.

In `ActivatedSql` schema v4 workspaces ([ADR 0103](../adr/0103-sqlite-session-storage.md#amendment--2026-12-28-ordinary-schema-4-worktree-transfer-fences)),
durable manual worktree transfer fences live in `transfer_fences`
(`predecessor` and `successor` roles with `ON DELETE RESTRICT`), are exempt
from automatic retention and startup workspace GC, block resume, archive,
delete, tombstoning, and worktree-binding agent patches on fenced sessions
(allowing only `UpdateManagedWorktreeHooks` on a `'successor'` fence), and
survive restart without auto-spawning. Shared `root-<sha256>.owner` claims in
`claim_dir` are released when a SQLite managed worktree commits
`ManagedWorktreeCleanupStatus::Removed` (explicit removal, clean archive or
auto-archive, clean delete, fallback custody cleanup, or non-transfer startup
rollback) or immediately after `begin_delete` commits for a bound-worktree
successor with no protected managed worktree; dirty or failed cleanups
(`RetainedDirty` / `RemovalFailed`) retain the root claim, and fenced
predecessors remain fenced.

## Session image context

[Image context](../../specs/session-image-context.md) is a private local bundle,
not a new attention or session lifecycle state. Its ownership manifest binds it
to the generated session ID under workspace metadata `session-images/<id>/`.
Image bytes never enter SessionInfo, summaries, or Peon input. A complete bundle
precedes the creating metadata record. Runtime exit and renderer detachment keep
it available for remembered-session resume; Forget/retention removes it only
before deleting the owning record, while retaining the cleanup lease through
metadata deletion. Failed image removal preserves that record for retry. Recovery
retains uncertain metadata or ownership.

## Session task-worktree binding

Design/specification and implementation-plan selections are shared by canonical
Git common-directory identity and full branch ref within the workspace owner.
Additive `branch-documents/<key>.json` version-1 records retain two anchored
references, source, observation time, establishing HEAD evidence and explicit
pin state. Automatic `git_history` and `git_worktree` sources supplement existing
reports. They do not establish session authorship, attention or workflow approval.
`SessionInfo.planDocuments` projects ordered sanitized steps and sharing context;
`hasOpenablePlan` remains the compatibility aggregate. Legacy `planPath` records
without branch provenance stay session-local. See [ADR 0102](../adr/0102-branch-document-association.md).

`SessionMetadata.worktreeBinding` is an optional sidecar-resolved `{ root, commonDir }`
record written through revisioned `agentMetadata.worktreePath` reporting. It is
independent of launch/resume `cwd`, survives end/restart, and is authoritative
until explicitly changed or cleared. Git enrichment and Changes validate and
use this binding before hook/process/launch directories; unavailable bindings
do not fall back. `SessionInfo.gitContextSource` and capture provenance expose
agent, harness, process or launch origin. See [ADR 0094](../adr/0094-explicit-session-worktree-binding.md).

### Repository readiness snapshots

A readiness attempt is a manual selected-workspace evaluation with an immutable
server-generated ID. Its fixed phases are collecting evidence, reading evidence
and scoring readiness; restart interrupts unfinished work without inference
replay. A completed snapshot retains fourteen nullable maturity ratings, separate
confidence and exact cited evidence. The sidecar computes an equal-weight 0–100
score only at complete coverage. Run history is workspace-local and distinct
from workflow assessment recommendations and their completion provenance.
Historical input identity supports freshness; stable comparison identity permits
meaningful deltas across repository changes. Permission narrowing redacts an
affected snapshot's entire source-derived payload, including its score.
The [readiness specification](../../specs/repository-agent-readiness.md) defines
bounds, identities, retention and publication eligibility.
