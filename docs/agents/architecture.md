---
type: Architecture Reference
title: OrkWorks architecture
description: Electron, Rust sidecar, runtime, API, and metadata-protocol architecture.
tags: [architecture, electron, rust, sidecar, metadata, api]
status: stable
---

# Architecture

When changing runtime behavior, also read the relevant [runtime contracts](runtime-contracts.md).
Load the sections that constrain the task; this reference is not a whole-file reading requirement.

```text
orkworks/
├─ apps/desktop/          # Electron + React/TypeScript + CSS Grid + xterm.js
├─ crates/orkworksd/      # Rust sidecar (Axum HTTP/WS, PTY via portable-pty)
├─ docs/
│  ├─ adr/                # Architecture Decision Records
│  └─ agents/             # Agent-facing docs (this file, domain-entities, apm)
├─ skills/                # Repo-level agent skills
└─ specs/                 # Authoritative product specs
```

## Electron ↔ Rust sidecar communication

`electron/main.ts` spawns `orkworksd` as a child process and discovers its port by reading stdout for the line `ORKWORKSD_PORT=<n>`. The app icon is platform-aware: macOS uses `icon.png`/`icon-dark.png` (squircle background baked in) via `app.dock.setIcon()`; Windows uses `icon.ico`/`icon-dark.ico` (transparent background, multi-resolution) via `BrowserWindow.setIcon()`. Both swap on `nativeTheme` change. The port is dynamic — there is no fixed localhost port. The frontend gets the URL via the preload bridge: `window.orkworks.getBackendUrl()`.

In unpackaged Apple silicon development launches, [ADR 0166](../adr/0166-development-claude-diagnostics.md)
adds seven fixed Claude comparison records on stdout after port discovery.
The Electron main process discards raw stderr in every build and only
prints allowlisted labels from the current ready sidecar.

### Sidecar lifecycle and runtime recovery

`electron/workspaceRuntime.ts` composes sidecar process lifecycle (`electron/sidecarLifecycle.ts`),
restoration (`electron/backendRestoration.ts`), and serialized workspace switching
(`electron/workspaceSwitchCoordinator.ts`) behind a single runtime facade with one
generation/abort fence (`runReady`) for sidecar-bound IPC handlers in `electron/main.ts`.
`electron/sidecarLifecycle.ts` owns sidecar process startup, port discovery, and
failure recovery. Each launch is a monotonically numbered generation with its
own readiness promise. Only the current generation may publish a port, change
the active lifecycle state, or notify the renderer; exits, errors, timers, and
stdout from a replaced generation are ignored. Spawn errors, exits before the
port line, and the 10-second readiness timeout reject that generation's
readiness and clear the active port. Once a process has announced a port, a
later process failure invalidates the port and reports the failure to the main
process instead of leaving API callers waiting on a stale promise.

Sidecar readiness is followed by a separate generation-owned restoration gate
in `electron/backendRestoration.ts`. After the port is known, Electron main
restores the selected workspace as the critical prerequisite for readiness.
Once that succeeds, `get-backend-url` resolves and the renderer receives the
`ready` lifecycle event; the renderer can therefore adopt the restored
workspace and recover its sessions even if a secondary settings replay is
unavailable. Persisted retention and provider settings are then applied as
abortable best-effort steps in the same generation. Provider replay shares the
Electron settings mutation queue with user saves, so a slow startup catalog
request cannot overwrite newer settings. Their failures are logged without
invalidating workspace readiness, and replacement/disposal aborts any
in-flight step. A restoration timeout or workspace-restoration failure still
rejects readiness and publishes an unavailable state. Initial startup remains in
the picker with no sidecar, health probing, or backend recovery UI, even when
history contains remembered workspace paths. Those paths are choices for an
explicit open, not authority to restore a runtime automatically. A workspace
path is remembered only after restoration publishes readiness. Stale
restoration work is aborted so an older workspace cannot become ready afterward.

Installation history uses `fs-ext` for a bounded, nonblocking OS advisory lock
on a retained `.workspace-memory.lock` file in Electron `userData`. Never unlink
or rename this lock file: contenders must lock the same inode. Process exit
releases ownership; time alone cannot evict a live writer. Under the lock,
mutations reread history, reject revision overflow, flush a bounded temporary
record, atomically replace the target, and verify it by read-back. Corrupt input
is preserved and history-write failures do not roll back a ready workspace.
`pnpm build:native` runs the native dependency installer and verifies this addon
in the installed Electron runtime before dev/build/dist. A failed load forces a
targeted rebuild against the installed Electron version and a second load check;
a stale rebuild marker alone cannot establish ABI compatibility. After those
commands, `pnpm rebuild fs-ext` restores the host Node ABI for tests. The separate
`pnpm test:native` regression exercises host-built addon reuse with a stale
Electron marker, actual advisory locking, and repeated startup; it restores the
host ABI before the ordinary Node tests and must not run concurrently with them.

Recovery is explicit through the serialized workspace coordinator. A startup
failure reports its readiness/restoration diagnostic; Retry uses the same
cleanup-and-open path. An unexpected sidecar exit cancels restoration and
generation-bound requests, advances the backend fence, and marks the workspace
unresolved. Cleanup timeout/failure remains sticky and blocks replacement;
process exit alone cannot prove descendant cleanup. Crash-recovery adoption and
replacement remain subject to ADR 0060's native ownership evidence gate;
closing #545 did not establish that proof. There is no automatic sidecar
relaunch in the current source.

Process launch, restoration candidate, and workspace-operation generations have
different lifetimes and need not share numeric IDs. Main advances its request
fence and aborts old work when admission closes, a launch starts, or an
unexpected exit occurs. Restoration callbacks additionally require the current
unaborted candidate; the workspace coordinator rechecks its operation generation
after readiness and awaited history persistence before publishing ready.
Provider replay checks cancellation when its queued settings write begins and
after catalog decoding before persisting. Rejected-workspace history cleanup
checks cancellation after its await before changing the current path or history
diagnostic. These checks also cover operations that finish despite abort.

The preload bridge exposes `onBackendLifecycle` and `retryBackend`. Lifecycle
events are the narrow union `picker` (no backend), `starting`, `retrying`, `ready` (with a validated
port), `failed` (with a stable failure message), and `exhausted` (with a stable
failure message). Preload canonicalizes exact event shapes and replays the
latest main-process snapshot for late subscribers, while preserving live-event
ordering and returning an unsubscribe function. The renderer maps these events
to its backend status, stops session polling unless the backend is connected
and workspace restoration is complete, and shows a Retry panel for
unreachable or exhausted states without discarding existing workspace/session
state.


`workspaceSessionController` owns session-list publication. Each refresh captures
request, foreground, admission, source and polling identities and uses one local predicate
for both successful lists and unavailable status; disposal invalidates publication.
A new stream snapshot invalidates pending REST publication even when the stream
was already healthy. Those identities remain independent. App's polling gate additionally covers the
renderer switch attempt before a backend lifecycle event reaches the controller,
and requires a connected backend and restored workspace. Controller admission
checks therefore do not replace that gate. Creation rechecks its foreground and
admission identities after backend discovery and before sending the request, so
a pending lookup cannot dispatch into a replacement workspace or disposed
controller. The same identities still guard response publication; requests
already sent are not treated as canceled. Review-document, model-refresh and
Settings-save guards retain their own selection/request/lifecycle semantics.

React render exceptions are handled in the renderer by `ErrorBoundary`.
Electron main has an independent fallback for main-frame `did-fail-load` and
`render-process-gone` events, with bounded, sanitized console diagnostics. It
loads a resource-free inline recovery document for those failures; the
document has one user-triggered Retry action that returns to the captured
development URL or exact packaged `file:` document. A recovery-load guard
prevents repeated automatic fallback navigation and resets when the original
document begins or finishes loading, or when recovery navigation fails. This
path does not depend on React or the preload bridge, so it remains available
when the normal renderer document is not.

## Packaging and release

Packaged desktop updates use the production `electron-updater` dependency via
`electron/electronUpdateEngine.ts` in Electron main. Main explicitly flags packaged preload through a window argument;
development update methods remain IPC-inert. The updater's own network session
blocks cross-channel metadata fallback. Release identity excludes the public
download event's local `downloadedFile` completion path. Both macOS and Windows
installation fail closed before verification, session queries, confirmation,
shutdown, installer invocation, or recovery. NSIS schedules quit before asynchronous
spawn failure is known and offers no supported latch reset/retry handshake; macOS
cannot prove native verification without arming installation. Windows signature
verification accepts the release pipeline's exact certificate SimpleName, while
rejecting mismatch or skipped verification. The adapter retains fresh metadata
revalidation; neither matching metadata nor signature proof enables installation.
A sidecar stopped for installation remains owned until its exit is confirmed,
including after timeout. See [desktop updates](../user/updates.md) for limitations.

Taskmaster's independently updated reference knowledge and separate analysis
model follow [ADR 0054](../adr/0054-taskmaster-honors-managed-cli-policy.md) and the
[knowledge specification](../../specs/taskmaster-knowledge.md). Electron main
owns feed/cache/starter verification and sends retained signed activation proof;
the sidecar independently verifies that proof and owns bounded analysis and
evidence validation. Knowledge cannot change execution authority.
Brain-backed analysis requires server-owned, reverified durable knowledge proof
under [ADR 0081](../adr/0081-signed-taskmaster-knowledge-activation-proof.md).
Current source packages the generated `brain-4` signed starter with the complete readiness
rubric, improvement playbook and unchanged public pin from the approved production publication. Admission checks
manual requests, scheduling and worker entry before provider preparation, context
collection or usage reservation. Missing, corrupt, unsupported or mismatched proof
remains unavailable; unsigned policy fields, legacy snapshots and executable
approval cannot enable it. Manual admission and scheduling still retry
lease-protected stale run-status recovery, and queued workers whose proof becomes
unavailable are interrupted without dispatch. Production regressions cover the
actual starter, authenticated activation, all four native/custom manual/background
dispatch paths, offline restart and corruption revocation. Deterministic observation
recommendations and explicit Fix with AI remain available independently.
See [knowledge publication operations](taskmaster-knowledge-publication.md) for
public artifact identities, promotion and trust rotation.
CLI analysis reuses installed logins through fixed recommendation profiles and
honors administrator-managed policies; required hooks/context/routing are not
bypassed. OrkWorks' context limits constrain its own collection and request.

`GET/POST /settings/taskmaster` and `POST /settings/taskmaster/knowledge` use
the existing Electron-only sidecar authority. Taskmaster settings and durable
evaluation accounting are global under `~/.orkworks/taskmaster/`, with explicit
workspace overrides; Peon settings remain independent. The Recommendations
settings panel uses narrow preload methods rather than receiving that authority.
Electron sends exactly `activationFormatVersion`, `bundleEnvelopeBase64`, and
`manifestEnvelopeBase64`, retaining the original signed envelope bytes. The
knowledge route reads bounded raw bytes before strict JSON/signature validation;
its body limit and Electron's knowledge request limit are 6 MiB inclusive.
Other resource and response limits are unchanged. Each decoded envelope remains
bounded at 2 MiB. A standalone signed bundle or decoded bundle is ineligible.

The sidecar derives its namespace from the embedded trusted key's SPKI SHA-256
and atomically persists the proof at
`~/.orkworks/taskmaster/knowledge/<fingerprint>/activation.json` under the existing
persistence locks. Legacy `knowledge.json` and other keys' namespaces remain
untouched and cannot set its sequence floor. Startup and durable reload bound,
reread and independently reverify the proof; an unreadable, missing or invalid
record clears its in-memory authority even without a generation change. Lower
sequences and equal-sequence different identities are refused. A matching bundle
attested by another valid manifest is idempotent and does not advance generation.
Changed knowledge durably advances generation before publishing the proof, so a
crash between writes invalidates old work. Unique synced temporary files use the
existing platform-safe atomic replacement primitive.

The packaged resources are `knowledge/starter.json` (an activation record retaining
both original signed envelopes) and `knowledge/public-key.pem`. The Rust verifier
embeds that same public key. The generated starter is independently eligible
without contacting the feed; a key rotation ships its signed starter and trust pin
together. This describes current source, not older published installers.

The custom inference foundation follows [ADR 0055](../adr/0055-json-taskmaster-inference-adapters.md).
`harness/inference.rs` validates inert JSON capabilities;
`taskmaster/inference_trust.rs` and its `identity` submodule resolve executable
identity without running it and persist fingerprint-bound grants separately in
`inference-trust.json` beneath the Taskmaster global root. Grant operations
share Taskmaster's process and filesystem persistence locks, reject stale
revisions, and fail closed on malformed data. `taskmaster/inference_approval.rs`
holds the harness mutation lock while re-resolving identities and changing
grants. Dedicated `GET/POST /settings/taskmaster/inference` handlers require
Electron-only authority and strict revision-bound requests. Electron's
`inferenceTrust.ts` re-inspects before native confirmation; its narrow preload
methods expose inspect, approve, and revoke without exposing credentials or
arbitrary URLs. Recommendations settings lists these capabilities independently
of Peon.

The separate [GDPR provider authorization design](../../specs/gdpr-provider-controls.md)
adds the separate `privacy_authority` store. It binds explicit purpose,
workspace identity and effective route, with bounded durable publication,
revision-checked revocation and fail-closed recovery. On every platform a check
waits up to 100 ms for another owner of the store lock, then refuses. `ProviderManager` shares
one store across its clones; desktop-main-only `GET/POST /settings/privacy/authority`
allow stored-grant inspection, exact revision-bound removal, explicit empty
recovery, and single-use reviewed Peon grant approval. The API does not enforce
live inference admission. The source-only `privacy_authority/ollama_route.rs` owner
qualifies a fixed canonical direct Ollama origin and rejects configured proxy
candidates, even with `NO_PROXY`. The owner-approved v2 transport
(`ollama_route/direct.rs`) uses one explicitly driven Hyper HTTP/1 connection,
no spawned connection writer, retries, redirects or pooling; HTTPS uses the
reviewed ring/WebPKI trust and disables early data and resumption. A synchronous
driver poll (including actual underlying writes/flush) is admitted by the
outer gate and innermost current grant, with no locks across waits. Denial or
completion drops the owner without draining buffered ciphertext; response
bytes require final admission. The changed fingerprint invalidates v1 route
bindings and the native synthetic HTTP/TLS tests and dependency guard require
the reviewed graph; no actual provider account is tested. Bytes already
accepted by the OS cannot be recalled. Execution classification remains
unknown. Workspace adoption retains its exact native `WorkspaceIdentity` in
`WorkspaceState`; `privacy_authority/peon_route.rs`
joins that retained workspace/instance with the matching saved and applied
Peon route (direct Ollama HTTP with canonical origin endpoint, or resolved
CLI executable with a default exact `peon-cli-v1` SHA-256 fingerprint,
`endpoint: null` and `Execution::Unknown`), and detects changed scope or route
on revalidation without holding the workspace lock over filesystem work.
Desktop-main-only `GET /settings/privacy/peon-disclosure` returns the read-only
current route and versioned content limits from the same Peon prompt builders
(including bounded PR-reference metadata beyond the raw excerpts), with neither
raw prompt material nor an approval token or grant. Desktop-main-only
`POST /settings/privacy/peon-disclosure/review` prepares the same disclosure
with a single-use, TTL-bounded, memory-only review token and observed authority
revision; `POST /settings/privacy/authority` (`action: "approvePeon"`) consumes
that token once and atomically writes the Peon grant under the
workspace-adoption fence (`projection_lock`) and provider mutation owners
(`operation_state` then `settings`) with the authority store as the innermost
lock. Desktop-main-only `GET /settings/privacy/taskmaster-disclosure` returns
the read-only independent manual and background Ollama disclosures for the
current adopted workspace using `PreparedTaskmasterRoute` and the version-1
code-owned Taskmaster observation, recommendation, rollup, catalog, and
repository-context bounds (`taskmaster/context.rs` and
`privacy_authority/taskmaster_route.rs`),
with neither raw prompts/files nor fingerprints, approval tokens, or grants.
`POST /settings/taskmaster` runs Taskmaster preference-revocation ordering
inside `replace_settings_with_durable_reconcile` (under `PERSISTENCE_LOCK`,
`.evaluation.lock`, and runtime data lock, with `privacy_authority::Store`
innermost) before assessment-access redaction or writing `evaluations.json` and
`settings.json`: unchanged effective settings preserve grants, background-only
trigger/cadence changes (including `backgroundBrainAnalysis`) revoke only
`TaskmasterBackground` (preserving
`TaskmasterManual` and `Peon`), effective route/context/exclusion changes or
missing/unreadable `settings.json` atomically revoke both `TaskmasterManual`
and `TaskmasterBackground` (`Store::revoke_taskmaster`, preserving `Peon`), and
failed revocation returns `503` while retaining the local denial fence without
mutating durable Taskmaster state. Input validation failures (`422`) occur
before revocation; any post-revocation reconciliation or persistence failure
returns `503` and leaves authority revoked rather than reauthorized.
Desktop-main-only `POST /settings/privacy/taskmaster-disclosure/review`
prepares a single-purpose (`taskmaster_manual` or `taskmaster_background`),
single-use, TTL-bounded, memory-only review challenge bound to the current
`PreparedTaskmasterRoute` and observed authority revision; `POST
/settings/privacy/authority` (`approveTaskmasterManual` /
`approveTaskmasterBackground`) consumes that token once and atomically commits
the single-purpose grant under `projection_lock -> HarnessStore ->
PersistenceGuard -> TaskmasterRuntime.data -> innermost Store`. Harness catalog
mutations (`POST /harnesses`, `PUT /harnesses/:id`, `DELETE /harnesses/:id`,
`POST /harnesses/:id/remove-profile`) run
`HarnessStore::mutate_at_with_before_publish` under `projection_lock ->
HarnessStore -> innermost Store`, revoking scoped Peon and/or Taskmaster
grants (`privacy_authority::catalog_revocation`) before writing
`harnesses.json` or updating `harness_catalog` (mapping failed revocation to
`503` while preserving non-inference/non-Peon edits). Custom inference trust
mutations (`POST /settings/taskmaster/inference`) revoke Taskmaster grants
under `HarnessStore -> PersistenceGuard -> innermost Store` before writing
`inference-trust.json` (preserving `Peon`), and
`ProviderManager::reconcile_harness_provider_settings` revokes `Peon` before
mutating an established saved selection or selected-provider availability.
[Verified Claude Code updates](../adr/0150-verified-claude-code.md)
share the per-purpose admission and publication checks below. The dedicated
[release catalog](../adr/0151-claude-catalog.md) has its own URL, key, scope,
cache and retry clock. Match byte count and SHA-256, verify the Apple product
on a private copy and check its version before accepting a review or launch.
Only the stock Apple silicon Homebrew Claude launcher can qualify.
Both review endpoints accept `trustVerifiedClaudeUpdates`. Reject simultaneous
Codex and Claude choices or a change of provider during review. Previews
negotiating `x-orkworks-claude-policy: 1` receive matched Claude policies and
a distinct verification failure when a saved update permission cannot be
verified. Older clients see unavailable for that failure.

[Verified Codex updates](../adr/0148-verified-codex-grants.md) are an
optional alternative for the stock Homebrew CLI on Apple silicon. Each
private review endpoint accepts `trustVerifiedCodexUpdates`. A fresh checked
review binds Peon disclosure version 2 or Brain disclosure version 3 to a
stable product identity, the exact launcher and the other route fields.
Confirmation verifies a fresh copy against the reviewed image identity.
The Peon gate also holds the harness snapshot across its provider checks.
The private previews report the [matched policy](../adr/0149-codex-permission-display.md)
for each authorized Codex use when requested. Settings keeps that saved
policy separate from the unchecked choice in a new review.
`privacy_authority/codex_policy.rs` can reuse a recent status for display
only. Within one Taskmaster preview, matching manual and automatic routes
can share a verified private Codex package. Each purpose still checks its
own eligibility, binding and grant revision. Reuse requires current source
and snapshot identities and fresh catalog evidence. The preview releases
the package before returning and never advances trust.

At launch the sidecar verifies a private package, compares the document and
grant revisions and commits any release advance before spawning. Both
launch and publication use the verified admission with the authority owner
innermost. The exact admission paths below remain the default.

If automatic observation starts with no applied provider, the scheduler
records a failed check with reason `provider_not_applied`. Peon health and
the repeated failure notice exclude that reason from inference failures.
Settings reads the transient `peonSelectionRestoring` flag while the saved
selection is being restored. The applied selection read waits for that
restore to settle and supplies the current provider state.

Source-level live Peon callers (`runtime/peon_runtime.rs` title and
output inference, plus `runtime/terminal_runtime.rs` + `final_scan.rs` final
ending scan) route through `privacy_authority::peon_dispatch` for both direct
Ollama HTTP (`QualifiedRoute::execute_guarded`) and CLI Peon providers
(`ProviderManager::run_peon_cli_guarded` with `Store::with_admission` innermost
around `command.spawn()`), revalidating `PeonAdmissionReceipt::revalidate_for_publication`
before persistence, never falling back silently on denial, discarding results if
authority or route changes before persistence, and reporting typed non-failure
`PeonSchedulerState::Blocked` (`"blocked"`) diagnostics instead of
`"provider_exhausted"`. The Desktop session inspector
(`SessionDetailPanel.tsx` + `labels.ts::peonPrivacyBlockedNotice`) surfaces
those blocked reasons outside debug metadata as a non-error `role="status"`
notice with direct navigation to Settings -> Model providers. Following [ADR 0133](../adr/0133-simplified-read-only-brain-analysis.md), legacy
Taskmaster model evaluation was removed so `taskmaster/brain_analysis.rs`
(read-only Codex/Claude CLI; Ollama excluded) is the sole live Taskmaster LLM
engine, and unreferenced legacy Taskmaster invocation helpers in `providers.rs`
are restricted to `#[cfg(test)]` so no unguarded production Taskmaster
inference path remains there. `PreparedTaskmasterRoute` (`taskmaster_route.rs`)
now qualifies both direct Ollama HTTP routes (disclosure version 1) and read-only
Brain analysis CLI routes (`codex` / `claude-code`, default exact disclosure version 2,
`endpoint: null`, `taskmaster-brain-cli-v1` fingerprint binding both
`invocation_path` and `canonical_path` plus optional Windows registered Codex
identity). Live manual (`TaskmasterManual`) and background
(`TaskmasterBackground`, gated by `backgroundBrainAnalysis`) runs in
`taskmaster/brain_analysis.rs` route through `privacy_authority::taskmaster_dispatch`:
pre-checking admission before reserving background budget or recording `Running`,
guarding `command.spawn()` under `projection_lock -> HarnessStore ->
PersistenceGuard -> TaskmasterRuntime.data -> innermost Store::with_admission`,
executing snapshot and recommendation publication inside
`TaskmasterAdmissionReceipt::admit_publication` (holding the same lock chain
via `tokio::task::spawn_blocking`, discarding stale output as non-failure
`BrainAnalysisRunState::Blocked` with `privacy_discarded_after_send`), and
surfacing non-error `role="status"` blocked notices in `RecommendationsPanel.tsx`
(`labels.ts::brainPrivacyBlockedNotice`) with direct navigation to Settings ->
Model providers alongside CLI disclosure preview/review in
`PrivacyAuthoritySettings.tsx`. `privacy_authority/storage.rs` safely creates a
missing immediate `~/.orkworks` parent on fresh macOS/Linux and Windows NTFS
installs while failing closed on symlinks or deeper missing ancestors;
`apps/desktop/scripts/qualifyPackagedPrivacyRecovery.mjs` qualifies the packaged
Electron app (`app.asar` + `fs-ext`) and `--release` sidecar on macOS and
Windows in PR CI and `release.yml`, and sidecar/Desktop endpoints report
`dispatchIntegration: "active"`.
This does not replace custom adapter trust.

`providers/custom_inference.rs` implements the isolated command transport:
single-pass literal argv expansion, private stdin/file input ownership, inherited
CLI login configuration with OrkWorks capabilities stripped, and strict bounded
UTF-8/JSON response validation. It reuses the existing process runner with opt-in
strict stdout decoding; existing Peon and native transports retain their decoding.
The runtime's captured-identity invocation now calls this transport, but the
scheduler does not activate that path yet. `taskmaster/provider_catalog.rs`
projects selection availability independently of Peon; privileged settings and
the pre-context evaluator gate share that projection. Custom definitions report
approval required, unavailable, or ready after current executable approval, including
when they override a built-in ID. An explicit inference clear cannot fall back
to the legacy native profile. The Recommendations picker preserves unavailable
stored selections, shows provider-specific model suggestions, and allows
manual IDs. Codex and Ollama load live suggestions when Settings opens, the
provider changes, or the draft Ollama URL changes; explicit refresh retries the
request. Claude Code uses its built-in static catalog. Taskmaster's model-list
response retains the compatibility `models` ID list and adds `modelOptions`
metadata. Electron validates the IDs and display names separately and supports
older ID-only responses. The picker shows both when they differ and saves the
canonical ID; manual entries remain literal and are marked unverified by the
current suggestions. Neither provider readiness nor discovery proves successful
model execution. Taskmaster refresh uses
the Taskmaster draft provider and Ollama URL, a separate Electron-authorized
route, and the shared provider-discovery implementation where safe. It never
calls Peon's HTTP discovery endpoint, performs inference, applies settings, or
changes Peon state. Custom Taskmaster providers keep static suggestions and
manual entry; Taskmaster does not execute custom model-list commands. Peon's
existing model refresh remains unchanged. Taskmaster discovery selects a typed,
code-owned operation from the validated built-in provider: Codex always uses the
fixed app-server model-list operation and Ollama queries the supplied draft URL.
Neither path resolves a mutable provider definition to choose a model-list
command, including when a built-in ID has a user-defined `models` command
override. The model-refresh and run-status protocol decision is recorded in
[ADR 0071](../adr/0071-taskmaster-model-refresh-and-run-status.md).
Native readiness permits presentation/discovery metadata overrides but rejects
launch or Peon execution overrides unless an explicit custom inference command is
declared and trusted. Ollama does not advertise reasoning-effort support; a stored
unsupported effort is not ready for evaluation. Settings reject unsupported effort
instead of silently discarding it. Model and effort string bounds are shared with
the custom transport: nonempty, at most 256 UTF-8 bytes, no control characters,
and no model trimming or prefix rewriting.
Ordinary Taskmaster analysis uses the latest 16 observations whose evidence
contains Unicode letters or numbers. Filtering precedes the bound, and prompt
construction and knowledge retrieval share that window. The prompt includes
kind and observation time without treating historical friction as unresolved.
The stored observation history remains unchanged. Assessment applies the same
filter with a newest-128 window. Each mode uses its selected window for prompt
construction, Brain retrieval and repository relevance signals. The bounded
repository collector ranks current root/scoped guidance and manifests before
historical plans/reports, then uses signal overlap and deterministic path order.
It selects a contiguous relevant excerpt within the existing bounded file read;
access exclusions and the evidence hash of the bounded bytes remain unchanged.

Taskmaster status exposes the latest analysis outcome per workspace separately
from provider/configuration availability. Recommendations shows queued or
running state and the latest result; Settings includes provider/model,
timestamps, and useful failure details. Outcomes persist across restarts, with
an abandoned running attempt reported as interrupted. A later success clears or
supersedes the workspace's prior analysis error; knowledge-update errors remain
separate. Each workspace run record contains an optional `activeAttempt` and
the `latestOutcome`; the status projection shows the active attempt first, then
the latest outcome, then idle. Background checks that do not dispatch inference
do not replace the last outcome. Evaluator exits either finalize dispatched
work or clear the active attempt for pre-evaluation skips; context collection
and prompt-construction failures are failed outcomes even if the provider was
not invoked. Recovery clears queued attempts and marks running attempts
interrupted only after acquiring the same installation-wide analysis lease used
by evaluators; if another instance holds the lease, recovery waits for the next
workspace open or evaluation admission. Status queries are read-only. Each
workspace retains its active attempt, latest terminal outcome, and optional
latest manual-request disposition; total record count grows with the number of workspaces used, with
global retention and cleanup outside this increment. The workspace run record
is the sole displayed source for analysis outcomes; the legacy installation-wide
`lastError` remains readable for old ledger files but is no longer written or
displayed as an analysis error. Both UI surfaces call the narrow
`getAdviceRunStatus(workspacePath)` preload method, backed by Electron-authenticated
`GET /taskmaster/run-status`; Settings polls every five seconds and on window
focus, and Recommendations polls alongside its recommendation list. The status
does not enumerate or coordinate other OrkWorks instances.
New ordinary success outcomes include fixed-category created/suppressed proposal
counts. A separate `latestManualRequest` records confirmed cache hits or
pre-dispatch skips without overwriting the last actual outcome; background work
does not replace that disposition. Legacy count-less outcomes remain generic.

Manual workflow assessment uses separate `taskmaster/assessment.rs` scheduling,
`assessment_model.rs` strict decoding, `assessment_report.rs` publication, and
`assessment_store.rs` capped atomic workspace storage. The narrow
`requestAdviceAssessment(workspacePath)` preload call reaches authenticated empty-body
`POST /taskmaster/assess-workflow`. It shares the installation analysis lease and
selected provider/context, requires signed assessment capability, and bypasses
background quota/cooldown. Its separate run-status projection exposes only a
currently revalidated report. Manual assessment first supplies repository-led
workflow seeds and a permitted catalog, then decodes one strict discovery selection
before at most one final call through the same captured provider/model/effort.
`assessment_context.rs` owns bounded prefixes, component-by-component safe opens,
aggregate evidence limits and manifest reconstruction. Manifests and CI lead seed
selection; scoped instructions accompany selected targets rather than independently
consuming the seed budget. Discovery considers grounded problems or opportunities,
then the final assessment challenges the hypothesis before a proposal. Every selected target
includes its governing ancestor AGENTS.md/CLAUDE.md chain under those same limits;
inaccessible or incompletely enumerated instructions prevent a proposal. Workspace
and native relative paths must be valid UTF-8 and reconstruct without replacement
characters or normalization. `assessment_discovery.rs`
rejects arbitrary paths and unknown references. Progress exposes only fixed
`discovering`, `reading_evidence` and `assessing` phases.
One explicitly decoded format-1/2 `assessment.json` beneath workspace metadata
holds at most 64 KiB, including any pending recommendation upsert. Format 2 stores
a bounded input manifest with catalog digest/completeness, seed/follow-up prefix
and excerpt identities, exact selection and discovery digest, without uncited
contents, catalog listings, discovery prose or full prompts. Every consumer
re-enumerates current permission data and reconstructs that selection; stale
uncited inputs and catalog changes fence reuse and recommendations. Legacy reports
are not reusable, legacy proposed recommendations are superseded on state-changing
admission, and accepted/executing legacy records block new assessment until resolved
through existing authorized lifecycle routes. Ordinary analysis is unchanged.
Startup and immediate commit-error recovery replay the stable upsert before
publishing success; pending consumers fail closed.

`assessment_access.rs` shares current-input checks across list/detail, manual
admission, acceptance, and terminal handoff. Access-setting writes reconcile all
known affected workspace stores before persisting the narrower policy. Request
and startup reconciliation use the same settings-persistence/workspace lock order
and validate the selected workspace identity before reading or replacing metadata.
Redacted
completion packets keep audit IDs, fingerprints, approvals, and lifecycle history
while losing source-derived display text; their provenance rejects new actions
and packet mutations. The authenticated target session can still record completion
of an already-delivered accepted fix, with a generic completion event that cannot
restore redacted prose; an existing packet's matching completion retry remains
idempotent. Other input changes retain audit snapshots. A terminal
handoff reserves queue capacity before revalidation through synchronous enqueue,
then awaits delivery acknowledgement without configuration/workspace locks.
Already-delivered prompts finalize their audit outcome after a policy change;
undelivered redacted reservations roll back and become superseded. Assessment
handoff events use fixed text rather than retaining a generated title.
See [ADR 0085](../adr/0085-taskmaster-assessment-and-analysis-outcomes.md).

`taskmaster/runtime/inference.rs` now captures an immutable identity containing
the approved definition/path, trust generation, runtime generation, selected
settings, workspace key and full verified knowledge identity. Its short
synchronous action guard re-resolves and
revalidates those values while holding the harness document lease and Taskmaster
persistence/runtime locks. `PersistenceGuard` lets trust inspection reuse the
held persistence lease without recursively acquiring its mutex. The guard offers
a stable cache identity. `invoke_custom_inference` prepares only from captured
fields and supplies the process runner's fallible spawn callback; the guard
remains held through actual `Command::spawn`, then releases before prompt I/O,
output capture and process waiting. Native/Peon calls retain their direct-spawn
wrapper. Private prompt files remain owned through denial, failure or completion.
The invocation itself does not reserve usage or commit recommendations.
The evaluator now binds the custom identity to its snapshot before collecting
context; its internal catalog transport kind prevents failed custom capture from
falling through to native dispatch. Versioned SHA-256 cache keys include settings,
generation, prompt and the captured trust identity or native profile/revision.
Native catalog entries carry a closed code-owned Codex, Claude or Ollama profile
and the inspected harness-document revision. Production Taskmaster invocation
uses that bound profile's fixed definition, never a mutable Peon provider lookup;
existing CLI policy, login handling, version probes and response decoders remain
unchanged. Native profiles are not deserializable from user JSON. The accepted
[installed-Codex design](../superpowers/specs/2026-12-02-taskmaster-installed-codex-design.md)
under #2769 proposes verified Windows Store package reuse only after a confirmed
native lookup miss, with exact executable and qualification identity bound to
native evaluations and readiness comparisons. Its package/file custody and
functional trial gates remain pending; the existing bare-command and stable
version behavior is unchanged in source until qualified activation. Binding,
reservation, diagnostics and final commit reject changed revisions while holding
the harness lease. This deliberately invalidates native evaluations even for
unrelated document edits. Immediately before native dispatch, the sidecar also
holds the harness lease and Taskmaster persistence/runtime locks while it checks
the captured evaluation generation, effective settings, reverified full proof
identity and native document revision; for a manual run it nests the current workspace and
active-recommendation check before starting the provider. Process dispatch keeps
that admission through child setup and spawn. Ollama revalidates on every
synchronous poll of the HTTP send future until response headers arrive, releasing
the locks between pending polls and before reading the response body. A snapshot
with neither identity fails closed.
An explicitly defined custom `ollama` harness shadows the native HTTP catalog
entry; it follows custom readiness/trust rules and never falls back to HTTP.
`reserve_snapshot` checks
custom trust and writes usage under the same mutation locks, reusing the native
ledger rules without recursively locking. `with_current_evaluation` checks that
the identity belongs to the supplied settings/generation/workspace, then guards
the existing live workspace-instance, current-evidence and recommendation writes.
Evaluation diagnostic updates use the same identity checks, so revoked output
cannot replace or clear the current error status. Reservations, native/custom
spawn and HTTP polling, cache/recommendation acceptance and rollup continuations
all compare the full verified identity: exact bundle-envelope digest, format,
signed policy, version, sequence and trusted-key fingerprint. Prompt page ranking
and truncation keep this identity separate from selected pages; full signed
hierarchy, applicability, provenance and manifest attestation remain in the proof.
Manual reservation admission takes the workspace lock inside the existing
harness → persistence/runtime-data boundary and retains it through the write.

`HarnessStore::with_locked_snapshot` and mutations share a retained
`harnesses.json.lock` OS file lease, not just an instance-local mutex, so a
second OrkWorks store/process cannot edit the definition during a guarded action.
Lock order is store mutex → harness file lease → Taskmaster process/file locks
→ runtime data. The lease coordinates cooperating OrkWorks mutations; it does
not freeze arbitrary direct filesystem edits or updates to an installed executable.
Do not wait for model completion inside this guard: revocation must remain able
to proceed while a model call is running.

Approval records executable trust; custom scheduling additionally requires enabled
analysis, a selected model, compatible effort, and a usage reservation. Approved
custom entries now report ready and use the integrated guarded evaluation path.
Native Rust process fixtures cover custom transport, activation and revocation
without requiring a shell. A focused Windows PR CI job exercises transport,
activation and trust. Native Windows verification remains a release requirement
and has not been performed in this checkout; locally passing portable fixtures
are not a substitute for that run. Guarded-spawn lock stress fixtures remain
Unix-only; the portable activation fixture covers revocation during a live call.
Built-in Codex/Claude CLI process fixtures also remain Unix-only; this job is
custom-adapter coverage, not a claim of complete native CLI validation on Windows.

Desktop packaging lives under `apps/desktop/`. `electron-builder.yml` defines the product metadata and `extraResources` layout, while `scripts/package-release.mjs` maps the current host platform/arch to the matching Rust target triple, stages the built `orkworksd` binary into `crates/orkworksd/target/release/`, and invokes `electron-builder` with the matching CLI arch flag. CI runs the same path from `.github/workflows/release.yml`, with separate macOS x64 and arm64 jobs so the packaged sidecar always matches the bundled Electron arch. In development, `pnpm dev` builds the debug sidecar before starting Electron, preventing the app from launching a stale Rust binary after sidecar changes.

The tag-driven release workflow uses the protected GitHub `release` environment.
For a credential-backed run, electron-builder signs the macOS app and nested
Rust sidecar, notarizes and staples the macOS artifacts, and signs the Windows
NSIS output with Authenticode. The workflow then verifies the generated
metadata/checksums and performs native platform checks before upload. Signing
credentials are injected only in the trusted release jobs; they are not stored
in source control or packaged into the application. The base64 App Store
Connect Team Key is decoded to a mode-600 file under the macOS runner's
temporary directory, passed to electron-builder by path, and removed after
packaging. Windows signing currently uses base64 `.pfx`/`.p12` secrets;
managed signing requires separate workflow integration and is not wired here.

Runtime updater network/download and restart operations remain Electron-main
work owned by issue #511. The signing wiring here does not implement or claim
installed older-build update testing.

## Preload bridge (security boundary)

The [selected-session Git changes viewer](../../specs/session-git-changes.md)
uses session-scoped authenticated `git-change-bases`, `git-changes` and opaque
snapshot/file routes in `http/git_changes_handlers.rs`. `git_changes.rs` owns
bounded comparison captures in private temporary Git storage; original
repositories are never written. Type conversions retain one file entry while
rendering deletion/addition patches from those same captured trees and computing
net line totals from the captured blobs; their text
shares the existing per-file and aggregate display budgets. `git_changes_fs.rs` anchors worktree traversal
without following symlinks. Built-in EOL policy in `git_changes_eol.rs` resolves
only bounded control copies in the private repository, preserving index fallback;
source attribute/ignore files never enter libgit2 filesystem readers. The Git-context cache owns ephemeral snapshot and
capture-admission handles; workspace adoption replaces them to invalidate old
requests, independently of ordinary Git-context polling. Electron main exposes
only the Changes-specific preload request and retains the desktop credential
and backend-generation fence. See [ADR 0091](../adr/0091-read-only-session-git-changes.md).
The renderer presents Changes in the central utility host with a filterable file
list and unified/split diff under [ADR 0101](../adr/0101-main-window-git-changes.md).
It reuses transient destination state; persisted Terminal/Review navigation and
the terminal runtime lifetime remain unchanged.

Electron runs with `nodeIntegration: false` and `contextIsolation: true` (ADR 0009). The renderer cannot call Node APIs directly. All privileged operations go through `electron/preload.ts`, which exposes `window.orkworks` with backend discovery, workspace memory, layout memory, menu-command, panel-visibility, and app-settings methods. Adding new capabilities requires extending the preload, not relaxing context isolation. `titleBarStyle: 'hiddenInset'` is set on macOS so the web content extends into the title bar area; the renderer reads `window.orkworks.platform` (exposed synchronously by the preload) to apply a `data-platform` attribute on `<html>`, which CSS uses to add traffic-light clearance (`padding-left: 80px`) on darwin only.

The shell derives Needs You alerts from ready, live session snapshots and resets
the comparison when the workspace or backend changes. Electron main owns the
desktop opt-in and accepts notification requests from the main renderer
while the backend is ready. An opaque request ID links an operating-system click
to the session in the renderer. The notification shows fixed text. Main clears
outstanding notifications when the workspace changes or the renderer is
replaced, and the renderer checks that the wait still exists before navigating.

Leaving `sandbox` unset on `webPreferences` means Electron runs `preload.ts` under its sandboxed preload loader, which only resolves Node/Electron built-ins — a plain per-file `tsc` require of any other local `electron/*.ts` module fails at runtime (`module not found`) even though it type-checks and compiles cleanly. `scripts/build-preload.mjs` (config in `scripts/preloadBuildConfig.mjs`) runs esbuild after `tsc` in the `dev`, `build`, and `dist` npm scripts to bundle `electron/preload.ts` and its local imports into a single self-contained `dist-electron/preload.js`, keeping `electron` external so Electron's own binding still resolves it. The rest of `electron/*.ts` (main-process code, not sandboxed) keeps its plain per-file `tsc` output and may freely `require()` sibling modules.

`electron/layoutMemory.ts` retains the legacy Dockview `layout.json` compatibility API in the Electron user data directory. The fixed-shell renderer neither reads nor writes this record and does not restore the old panel graph.

The fixed shell uses Electron-owned `shell-layout.json` and
`workspace-navigation.json` records through `electron/shellLayoutMemory.ts`
and `electron/workspaceNavigationMemory.ts`. The layout record stores only
validated Sessions/inspector widths, Sessions visibility, density, and an optional
inspector pin preference (missing means unpinned). The fixed right inspector
overlies central content with a subtly translucent background until pinned;
pinning reserves width and uses an opaque background. Narrow windows retain
the temporary page. See [ADR 0083](../adr/0083-inspector-overlay-and-pin.md). The
workspace record stores only the last central Terminal or Review surface for
each retained canonical workspace key; Electron derives that key and its
workspace generation from the ready sidecar lifecycle. Both records use the
retained `.shell-memory.lock`, bounded revisions, atomic replacement and
read-back verification. Failed or stale writes leave the current UI usable;
reset and deletion are ordered barriers, and failed navigation deletion can
be retried through the exact saved canonical key. Workflow presentation state
remains outside these records until its separately gated issue is accepted.
The existing Dockview `layout.json` is retained untouched for downgrade
safety. Issue #779 removed the renderer's legacy layout replay when it installed
the fixed shell.

`electron/settingsMemory.ts` owns app-level settings in Electron `userData`, including hotkey validation, default hotkeys, a persisted `debug.showSessionIds` flag for gating internal session identifiers in the Details panel, persisted menu accelerators, and durable provider settings (`ProviderSettings`). In user-facing copy these provider settings are model provider settings; internal code keeps the existing `ProviderSettings` name. `getSettings()` and successful `saveHotkeys()` responses include a renderer-facing `defaultHotkeys` copy sourced from the main process, so the settings UI can restore defaults without duplicating canonical accelerators. Backend restoration pushes saved retention and provider settings into the sidecar after port discovery. Explicit retention saves return sidecar application status. `electron/providerSettingsSync.ts` handles the `POST /settings/providers` push during startup and workspace-switch restoration. Peon Apply tests and applies a provider selection through its transaction; Save persists the matching applied selection and returns the updated settings without a provider application status. Provider model lists are fetched on demand from `POST /settings/providers/:id/models` and cached in memory; the renderer reads them via the `getProviderModels` preload method. The discovery response and IPC cache preserve optional `modelOptions` metadata alongside model IDs. Antigravity CLI model discovery runs `<resolved-launch-command> models` with bounded reads and timeout, parses two-column `<id>  <displayName>` rows from stdout while ignoring stderr progress, and falls back to Antigravity's static catalog (with Orchestrator display names) when the CLI is unavailable or fails. Antigravity remains non-Peon (`peon: null`, so Orchestrator models are not used for Peon inference), and Orchestrator planner/executor pairing remains native in `agy` (`/model` and `~/.gemini/antigravity-cli/settings.json`). The New Session picker displays `modelOptions[].displayName` while submitting the canonical model ID, orders Antigravity Orchestrator options first, and shows a subtle pairing hint when an Antigravity Orchestrator model is selected. Ordinary Codex session creation accepts optional `reasoningEffort` with an explicit model, revalidates it against the actual launch executable’s live model catalog, and appends its native CLI override before spawn. Image-session normalization preserves the same option; omission preserves tool defaults. Interactive effort discovery is independent of background-inference model commands. Peon verification preserves the compatibility `models` ID list and also returns `modelOptions` metadata. Codex populates that metadata from the installed CLI's `app-server --stdio` `model/list` response, including model-specific reasoning-effort choices and defaults; if a refresh cannot provide a catalog after provider verification, Electron reuses the last successful catalog and marks it stale, while Codex can still apply its default model without an explicit model. Draft provider verification in Settings bypasses that cache through the `verifyPeonProvider` preload bridge and the Peon verification transaction, so unsaved Ollama URLs can be checked before persistence. Provider selection is persisted through `savePeonSelection`; provider labels come from the runtime catalog. The preload contract exposes `saveActiveHarnessesWithIntegrations(ids)` as the typed renderer entry point for the Tools subsection's combined active-tool persistence and integration reconciliation flow. That operation is deliberately an Electron-main orchestration seam, not a renderer-to-sidecar mutation shortcut: the renderer submits only the requested active-tool IDs, Electron main persists them first, plans which coding tools need install/repair/uninstall, and — before making any of those changes — shows one batched native confirmation dialog (`dialog.showMessageBox`, main-process only) listing every planned mutation's tool name, operation, and affected paths, escalating to a warning-styled dialog if any of them execute code automatically. Declining leaves the active-tool selection persisted but skips every planned mutation (reported per-tool as a `confirmation_declined` failure); confirming reconciles each coding tool independently through the existing integration routes as before. The call returns one structured `ActiveHarnessSaveResult` containing the active-harness outcome plus a per-tool partial result for install, repair, uninstall, unsupported skip, failure, or `stale_workspace`. Electron main rejects old-generation results as `stale_workspace` when the workspace path or sidecar generation changes mid-save — including while the confirmation dialog is still open — so a replaced workspace cannot report a successful save for the old one. A second preload entry, `enableHarnessIntegrationImmediate(ids, adapterId, targetId)`, backs the Settings coding-tools card's off-to-on toggle transition: it calls `enableHarnessImmediate` in `electron/activeHarnessIntegration.ts`, which composes the same `persistActiveHarnesses` step with the existing single-group `reconcileGroupedIntegration` pipeline (the same one `saveActiveHarnessesWithIntegrations` uses per group) so flipping one tool on persists and installs/repairs only that tool's integration group immediately, without waiting for the modal-wide Save and without touching any other tool's group. Because this path reuses the shared `confirmMutations` Electron-main step, flipping a tool's toggle off→on pops the native OS confirmation dialog listing the install or repair it is about to perform (tool name, operation, and affected paths) at toggle time rather than deferring that prompt to a later Save click — but only when the immediate reconcile plans a mutation; already-healthy, unsupported, and failed status lookups exit before confirmation with no dialog. This is intentional, not a regression, and prompts to defer it to Save should be rejected. Turning a toggle off remains draft-only; its cleanup mutation and retry both wait for Save. See `docs/superpowers/specs/2026-08-29-active-coding-tool-hook-toggle-design.md` for the full rationale, including why the per-row Reconcile button introduced right before this change was removed again in favor of the toggle itself.


The separate `workspace-interest` request lets the main frame read or
change the OrkLore preference for the ready checkout. Electron serializes
requests with settings writes. `electron/orklorePreference.ts` compares
the current path, runtime generation and checkout metadata before saving.
The marker stays in `userData` outside the general settings projection.
Its only use is to display the switch in Privacy. It grants no access to
sessions or permission to collect data.

Peon Save uses independently owned `PeonSelectionSaveResult` IPC contracts on
each side of the Electron boundary. Success carries the settings projection,
including main-owned `defaultHotkeys`; transaction rejection carries only
`ok: false` and `error`. Invalid selections and persistence exceptions reject
the IPC call. The transaction's `PeonSelectionPersistResult` reports persistence
only; the main handler explicitly supplies projected settings after success.
`integrationContract.test.mjs` checks wire-type equality and rejects settings
drift; `peonSelectionSaveIpc.test.ts` exercises the registered handler's
projection and error paths.

The Settings modal merges successful responses into their owning section, so a
late response cannot restore another section's older snapshot. Independent
section save scopes fence UI status by latest request and committed settings by
latest successful request; an earlier success still commits when its successor
fails. Closing or unmounting invalidates those scopes. Hotkey draft revisions
preserve edits made during a pending save. Peon Apply/Save also check their
mutation, verification and modal identities before publishing UI state or
releasing busy state; Electron's existing Peon transaction serializes Apply/Save
mutations independently of these renderer checks.

Electron-main denies renderer popup and navigation requests, delegates valid HTTP(S) links to the OS default browser, and keeps same-origin Vite reloads inside Electron during development. xterm's OSC-8 terminal links use the narrow `openExternalLink` preload bridge, so they bypass renderer `window.open()` while still receiving Electron-main URL validation. Renderer load/process failures log bounded diagnostics and show a resource-free local recovery document; its retry returns to the captured original app URL, with only that exact packaged `file:` target allowlisted.

Electron checks ChatGPT, Claude and VS Code protocol registrations once at
startup. Preload exposes the flags and Claude platform support as `sessionApps`.
The Open in… menu uses these hints and existing session and coding-tool data.
Selecting a session or opening the menu requires no sidecar reads or CLI probes.
Restart OrkWorks to refresh the menu after installing an application.

Only a click invokes `openSessionApp(workspacePath, sessionId, destination?)` for desktop
opening with a fixed `native` (default) or `vscode` selector. VS Code is a
project-folder destination: Electron detects its registered URL handler,
validates the current session's task-worktree root (or cwd without a binding),
rechecks that directory after probing, and opens an encoded `vscode://file/` URL.
The renderer cannot provide a path, URL or command. Electron reads current session/tool data from its own ready sidecar;
`electron/sessionAppOpener.ts` validates the exact native UUID and built-in tool,
checks app registration and Claude capability/lifecycle/directory, and revalidates
identity and lifecycle after asynchronous probing before dispatch. Main binds
requests to workspace generation and aborts stale work. Claude uses fixed argv with a 15-second timeout, a 256 KiB output bound and an
environment without `ORKWORKS_` capabilities. Unix executes the tool directly;
Windows uses the absolute OS command interpreter with only a fixed Claude help
or UUID-validated handoff command, with AutoRun/delayed expansion disabled, to
support npm command shims. General links remain HTTP(S)-only. See the
[native application contract](harness-integration-contracts.md#native-application-opening).

### Desktop skill management

[ADR 0097](../adr/0097-desktop-skill-management.md) places skill discovery and
qualified APM execution in Electron main. `skillInventory.ts` inventories known
Workspace/Personal roots; `skillInstall.ts` owns private previews, input
fingerprints, single-use review IDs and per-destination install exclusion. Narrow
preload operations expose inventory/detail, native local-source selection,
preview, confirmed install and a validated APM executable-path save operation.
Desktop settings retain the optional path; automatic resolution uses desktop PATH.
Inventory includes bounded version-probe status. Configuration revisions participate
in review fingerprints and are rechecked after native confirmation. The renderer never receives a general filesystem
or command-execution API. Source and installed-profile coverage is recorded in
[skill management qualification](../validation/skills-management.md). Installed
skills do not establish native loading/use or change session lifecycle authority.

## Frontend → backend API

[ADR 0092](../adr/0092-workspace-update-stream.md) defines the workspace-scoped
read-only update socket owned by `workspaceSessionController.ts`. An initial
complete status snapshot establishes the instance/workspace cursor; gaps and
reconnects require a new snapshot. Legacy clients receive complete rows. Clients
negotiating `status-enrichment-v1` receive a freshly captured status baseline,
then typed status and enrichment groups under that same cursor. The
`snapshot=status-first` opt-in allows pending enrichment in the first snapshot.
Earlier desktops receive checked enrichment in that snapshot. Connecting requests
status without invalidating
the workspace's shared Git and document data. One workspace-owned publisher shares inspection
across negotiated subscribers; two-second status updates do not inspect Git or
documents. Enrichment runs every five seconds when an existing row has changed
its output timestamp in the past ten seconds, otherwise every 30 seconds. These
passes retain independent fresh location and publication validation, cannot
overlap, and cannot replace newer status. Explicit refresh and known mutations
bypass the periodic wait; output events never postpone the start clock.

Metadata watches trigger status capture; changed location/plan inputs invalidate
enrichment. A successful selection write notifies recommendation subscribers.
Successful attention reports notify status subscribers only. Workflow-observation
writes notify both status and recommendation subscribers, because observations
are inputs to the guarded recommendation projection. Changed reported directories
or session plan references fence in-flight
projection work and recheck the affected row keys. Other rows retain their
enrichment revisions. Requests rejected before a known write attempt add no
invalidation. Unknown or potentially partial effects still invalidate
conservatively. Thirty-second reconciliation and watcher rearming recover
missed metadata events.
Pending/stale/unavailable enrichment is explicit and never authorizes an action;
selected document reads/actions and full REST queries retain their fresh checks.
Slow consumers reconnect; incomplete status queries never imply removal. Stream
failure restores existing polling. No terminal ownership or format-2 activation
changes. Source behavior does not establish published-installer availability.

`recommendationSource.ts` shares one workspace-scoped recommendation list across
the shell Actions overview and mounted recommendations panel. Stream invalidation
and local actions refresh that source; disconnected compatibility mode has one
five-second fallback timer. The lifecycle inbox runs its own guarded read once
per source invalidation rather than again on actionable-list settlement; only
the unsupported-route fallback waits for the actionable result. During a
same-view refresh, last-loaded counts are labelled as non-current; protected
card evidence remains concealed and mutations disabled until the guarded read
succeeds. Failed reads and workspace/view changes discard the old projection.
The panel refreshes authenticated analysis status independently of list failures. Terminal sockets and PTY ownership are unchanged.

`apps/desktop/src/api.ts` defines TypeScript types and fetch wrappers for the REST API. `workspaceSessionController.ts` owns the single renderer polling loop, workspace switching, session refresh/merge, pending-create reconciliation, active-session restoration, session lifecycle actions, terminal pruning, and stale/disposed operation rejection. `App.tsx` retains React state and view wiring, passes controller callbacks into the UI, and enables or disables polling with the application lifecycle. `SettingsModal.tsx` owns its own durable snapshot versus draft, subsection-local save/revert behavior, provider verification, and partial-save status directly via component state; the Coding tools subsection saves through the Electron-main orchestration seam above, Hotkeys owns its own Save/Cancel/Restore lifecycle, Providers keep Apply/Save, and Retention plus Debug stay immediate or field-local. `settingsController.ts` itself is now scoped to `mergeIntegrationOperationFailures`, the pre-grouped-to-grouped result merge for coding-tool integration operation failures. Electron remains authoritative for defaults and persistence. Session state flows: Rust structs → JSON API → `SessionInfo`/`WorkspaceInfo` TS types → controller callbacks → React state → components. The payload exposes canonical `harnessId`, `modelProviderId`, and `modelId` fields alongside legacy fields during the migration window. Its session state is the canonical `creating → alive → stopping → dead` lifecycle, with alive-only attention (`working`, `idle`, `needs_you`, `blocked`, `failed`, or `capped`); `connectivity`, `terminalOutcome`, `lastActivityAt`, `lastOutputAt`, and `resumeOptions` provide supporting runtime and history context. `lastActivityAt` tracks meaningful situation changes for task history, while `lastOutputAt` tracks raw PTY output; live rows use valid activity time so terminal focus redraws cannot change their age or order. Other rows use the newest valid output or activity time. A live Antigravity session with its own quota cap uses the valid detection time instead, keeping focus redraws from moving the row until recheck or clear (#3685). PTY lifetime is session-runtime-owned in the sidecar; the terminal WebSocket is an attach/detach transport rather than the thing that keeps the PTY alive.

Key endpoints: `POST /workspace`, `POST /workspace/active-session`, `PUT /workspace/active-harnesses`, `GET/POST /sessions`, `DELETE /sessions/:id`, `DELETE /sessions/:id/forget`, `POST /sessions/:id/title`, `POST /sessions/:id/attention-override`, `POST /sessions/:id/resume`, `POST /sessions/:id/harness-session`, `POST /sessions/:id/attention`, `POST /sessions/:id/plan-path`, `POST /sessions/:id/debug-injection`, `GET /sessions/:id/plan-content`, `POST /sessions/:id/request-plan-review`, `POST /taskmaster/analyze`, `POST /taskmaster/recommendations/:id/accept`, `POST /taskmaster/recommendations/:id/complete`, `POST /taskmaster/recommendations/:id/completion-packet`, `GET /workspace/integrations/:harness_id/status`, `POST /workspace/integrations/:harness_id/install`, `POST /workspace/integrations/:harness_id/uninstall`, `GET /sessions/:id/terminal-output`, `GET /sessions/:id/summary-log`, `GET/POST /sessions/:id/workflow-observations`, `GET /providers`, `GET /providers/:id/models`, `POST /settings/providers`, `POST /settings/providers/ollama/verify`, `POST /settings/retention`, `GET/POST /harnesses`, `POST /harnesses/:id/duplicate`, `POST /harnesses/:id/remove-profile`, `PUT/DELETE /harnesses/:id`, and `WS /sessions/:id/terminal`.

A workspace keeps its sessions either in JSON files or, only in a build with the
off-by-default `sqlite-activation` feature, in SQLite. `POST /workspace` returns
`sessionReadProtocol` (1 for JSON, 2 for SQLite), and the desktop sends
`x-orkworks-session-read-protocol: 1,2` on every sidecar request. In a SQLite
workspace `GET /sessions` and the split update stream list running sessions only,
plus one past session named by `selected`; `GET /sessions/live`,
`/sessions/history` and `/sessions/:id` serve the paged **All sessions** view.
`GET /workspace/storage` reports what the last open left behind. In the same
builds, `orkworksd workspace-storage` is the owner's offline command to inspect,
switch, recover, back up and restore one workspace. It exits without starting the
sidecar, and the app never runs it. The
[activation plan](../superpowers/plans/2026-12-22-sqlite-activation.md) records the
contract and the remaining rollout steps.

An authenticated harness list advertises the optional terminal launch-color
protocol. Create and resume can request a mode. The sidecar binds an accepted
mode to the live runtime and sends it on its initial replay marker. The
[launch-color ADR](../adr/0127-runtime-terminal-launch-color.md) records the
protocol and its empty production qualification list.

[ADR 0128](../adr/0128-live-pty-color-reply-ownership.md) accepts a separate
managed OSC color-reply path. The authenticated launch request and terminal
attachment negotiate reply support independently. A qualified Unix Shell test
runtime binds the mode and Phosphor palette before spawn. Its initial replay
marker enables renderer foreground and background report suppression. An
incompatible renderer receives a refusal before claiming the live attachment.
The fixture driver scans original PTY reads and makes one bounded write for
each admitted reply. Replay and recovery never reach that scanner.
Production qualification remains empty.

### API access

Every route except `GET /health` requires a credential
([ADR 0117](../adr/0117-authenticated-sidecar-listener.md)). The renderer and
ordinary Electron-main requests send `x-orkworks-renderer-token`; renderer
WebSockets offer `orkworks.v1` plus `orkworks.token.<token>` as subprotocols.
Privileged desktop routes additionally check `x-orkworks-open-plan-token`,
which never reaches the renderer. Coding tools authenticate their reporting
and recommendation routes with `Authorization: Bearer $ORKWORKS_REPORT_TOKEN`.
[Codex hook diagnostics](../adr/0165-codex-diagnostics.md) use separate
desktop control and session reporter routes. The preload bridge carries
a selected subject and bounded actions. Electron main owns confirmation
and the client nonce. The sidecar binds the volatile slot to a live writer
and workspace, rejects reporter reads and drops expired previews.

Coding tools the sidecar launches outside a session (version and image probes,
usage checks, model discovery, provider and Peon runs) and managed-worktree Git
commands, including repository hooks, receive no `ORKWORKS_*` variables.
A browser `Origin` other than the packaged renderer (`null`, or `file://` on
WebSocket handshakes) or loopback HTTP
is rejected with `403`. Renderer code calls the sidecar through
`apps/desktop/src/backendAccess.ts`, not bare `fetch` or `WebSocket`.

The stored provider authority bridge in `electron/privacyAuthority.ts` uses
only the fixed desktop-private sidecar routes (`/settings/privacy/authority`,
`/settings/privacy/peon-disclosure`, `/settings/privacy/peon-disclosure/review`,
`/settings/privacy/taskmaster-disclosure`, and
`/settings/privacy/taskmaster-disclosure/review`).
Narrow preload methods inspect stored grants and read-only Peon or Taskmaster
disclosure previews, prepare single-use Peon or single-purpose Taskmaster
reviewed-disclosure challenges, or submit revision-bound
approval/removal/recovery actions through the ready-runtime and settings-write
owners (keeping Peon desktop settings recovery scoped strictly to Peon review
and `approvePeon`). Main validates bounded requests and responses, omits
unknown response fields, rejects redirects and stale generations, and does not
expose credentials or a generic privileged fetch. Model providers shows per-purpose current workspace permissions
before profile-wide grant management, with separate review and confirmation.
[ADR 0139](../adr/0139-provider-authorization-status.md) keeps the exact
comparison private. A workspace notice groups missing or changed permissions
and opens Model providers. The internal Peon Save
transaction also uses the fixed bridge to revoke Peon grants at the observed
authority revision before persisting a changed selection, under the existing
ready-generation and settings-write owners. The Rust provider manager orders
revocation before changing established saved or applied Peon selections.
The renderer cannot invoke the internal purpose-wide action. The main
settings owner reads primary, backup or default candidates without publishing;
non-current-primary input (including migration) leaves recovery pending and
blocks desktop settings writes and Peon review/approval/mutation. The existing
provider restore/ready queue obtains a durable Peon-only denial before
publishing recovered preferences, rechecks the generation and candidate, then
pushes provider settings and restores the applied Peon route. Catalog-driven
route/availability changes also revoke before saving. Failure leaves the
original source in place across restart; the Settings retry action uses the
same queue. Provider synchronization has a separate generation-scoped pending
status: a failed push after committed recovery still offers retry and blocks
Peon mutation/approval, without disabling unrelated desktop preference writes.
Authority inspection/removal/recovery remains available while pending.
The cross-language native recovery fixture in
`privacy_authority/tests/native_recovery.rs` calls the real Node desktop
owner and authenticated router using only disposable settings and authority
profiles. Linux, Windows and macOS CI exercise stale revision, injected
post-denial publication failure, fresh-process retry, native create/replace
and ordinary restart with an existing synthetic grant without another
revocation. Test-only response-release middleware verifies native
denial/unrelated grant identity and still-unpublished settings before
the desktop receives each successful revoke. Remaining preference writers,
packaged recovery and live admission remain separate activation gates.

### Startup failure responses

An admitted resume startup failure returns HTTP 500 JSON with
`error: "session_startup_failed"`, catalog-derived `message`, and `startupFailure`
(code, launch/resume operation and UTC timestamp). Generic internal errors still
have empty bodies. Superseded/cancelled admitted resumes return empty HTTP 409.
New creation retains asynchronous `creating` admission; complete session rows
carry its eventual safe failure. The desktop bounds failure-body reads, validates
the object and renders its local catalog, then refreshes the failed resume row.
It keeps the diagnostic in the selected Terminal surface without repeated
poll/reconnect toasts. See the [startup diagnostics contract](../superpowers/specs/2026-11-07-startup-diagnostics-design.md).

From that notice, `prepareStartupBugReport` (Electron preload/main IPC backed by
`GET /sessions/:id/startup-diagnostics` with the desktop token) assembles a
strictly allowlisted, editable local bug-report draft containing desktop build
and packaging mode, platform, built-in coding tool (or `Custom coding tool`),
parsed numeric coding-tool version when known via bounded sidecar probing, and
validated `startupFailure` fields. Missing metadata (including packaged builds
without version metadata) is marked explicitly as `Unavailable`, and local
paths, prompts, session titles/IDs, raw CLI output, and credentials are excluded.

### Harness configuration and provider projection

The sidecar persists `~/.orkworks/harnesses.json` as version 3. The document
contains declarative `custom` definitions and sparse built-in `overrides`; the
compatibility-profile map is sidecar-owned state and is never accepted from
editable harness JSON. Registry resolution produces an immutable snapshot with
the effective definition, origin, stored override, and read-only compatibility
metadata. The renderer flattens the nested wire entry into
`HarnessConfigEntry`; Electron main keeps its own `ElectronHarnessConfig` and
integration contract types at the preload boundary.

`GET /harnesses` returns an opaque `documentRevision` with the resolved entries.
`POST /harnesses/:id/duplicate` returns a proposed ID/name and editable,
server-resolved definition without persisting it or installing a hook. Create,
replace, built-in patch, profile removal, reset, and delete operations carry
`expectedRevision`; stale writes return `409` with
`harness_config_revision_changed`. Custom JSON is strict, bounded to 256 KiB,
rejects duplicate or unknown fields, and cannot name integration/session-signal
bindings, hook paths, reporter commands, or executable assets. The sidecar is
authoritative; the Settings editor performs matching local diagnostics and
keeps an invalid draft visible rather than sending it.

Harness-backed model providers are projected dynamically from the same resolved
registry. A custom coding tool therefore gets a stable provider ID and keeps
its provider settings independently from the source tool. Removing a custom
tool also removes its projected provider and clears a removed Peon selection
without redirecting to another provider.

The editor does not own integration lifecycle. It shows compatibility profiles
and derived signals outside editable JSON, while the existing Electron-main
confirmation boundary still owns active-tool persistence and hook install,
repair, and removal. Shared integrations are keyed by adapter/target, so a
Copilot hook remains installed while any active compatible coding tool consumes
it; a custom copy can be disabled while its parent remains active, or vice
versa.

`GET /sessions/:id/summary-log` provides append-ordered Activity entries from
the session event file. Entries contain timestamp, summary, source, nullable
confidence and an optional `recommendationId` that links a completion to its
recommendation. Internal event types and status fields are excluded. See the
[Activity read contract](runtime-contracts.md#metadata-protocol).

`GET /sessions/:id/workflow-observations` returns `{ "observations": [{ "id", "sequence", "observedAt", "kind", "description", "evidence", "problemArea?", "reportedImpact", "source", "confidence" }] }`, ascending by `sequence`; a missing workspace or unknown session returns `{ "observations": [] }`. In a SQL workspace, storage or evidence files that cannot answer return `503`. This exposes the raw evidence records the `POST` route on the same path writes into `workflow_observations::WorkflowObservationStore` (see "Metadata protocol" above); it has no request body or auth requirement since it is a read of already-workspace-scoped data. `apps/desktop/src/api.ts`'s `getSessionWorkflowObservations` fetches it, and `SessionDetailPanel` renders it as a "Workflow observations" list gated behind the existing `showDebugMetadata` debug setting, alongside "Peon diagnostics" — this is the only viewer for individual observation records; `RecommendationsPanel`'s "Evidence diagnostics" only shows aggregated parse/validation diagnostics, not the underlying accepted evidence.

For Codex, an identity report that also carries `ORKWORKS_REPORT_TOKEN` triggers a bounded, read-only lookup of `$CODEX_HOME/state_5.sqlite` (or `~/.codex/state_5.sqlite`), selecting `threads.name` then `threads.title` by exact native ID and storing the result as a Codex label when the current label is still automatic. Missing or unsupported data preserves the current label.

Codex runtime startup probes the configured executable's `--help` with bounded
output and a three-second deadline. When it advertises `--no-daemon`, both new
launches and exact resume receive that flag before their existing arguments.
This avoids Codex 0.159.2's shared app-server retaining the first launch's
OrkWorks environment across conversations. Successful older help output without
the option preserves the original arguments; failed or oversized probes abort
startup. Existing sessions require relaunch. Global Codex configuration and
its shared daemon are untouched. See [ADR 0072](../adr/0072-codex-session-process-isolation.md).

The approved [native approval design](../superpowers/specs/2026-10-03-codex-native-approval-status-design.md)
([ADR 0076](../adr/0076-codex-owned-native-approval-observer.md)) adds a gated
runtime path. Its exact version/platform compatibility table is empty, so
current sessions retain the direct isolation above. Before any enabled native
launch, argument and executable checks must succeed; the runtime then owns a
private authenticated app-server, remote TUI and separate bounded passive
observer. `futures-util` and `tokio-tungstenite` support that production client.
The observer cannot answer approvals or start turns. Renderer detachment does
not end ownership; native child exit or session shutdown tears down the owned
runtime. A fixed two-second hook grace and fresh, complete singleton-root
observations feed conditional attention effects without adding public schemas.

Native startup and the installed diagnostic have a closed listener-ownership
gate before bearer delivery. Child liveness and an expected initialize shape
do not attest a listener after a released-port race.
[#763](https://github.com/Rambolarsen/orkworks/issues/763) tracks the required
reviewed handoff/identity contract; controlled fake fixtures cannot enable it.
The owner-approved dormant macOS arm64 `listener_identity` helper proves an
already-connected IPv4 stream against the retained owned leader's exact accepted
socket. Its SDK adapter, bounded inventory, blocking worker, and same-stream
guard do not activate startup or qualify the native TUI's independent reconnects.
All-client support and installed evidence remain required.

Native clearing has a separate unfenced-writer gate. The current MVP contract
permits direct agent JSON writes, which sidecar revisions and completed-file
identity checks cannot serialize with a final check/rename. The contract
approved in [#761](https://github.com/Rambolarsen/orkworks/issues/761) routes
active metadata mutations for native-enabled Codex sessions through a
versioned sidecar API. The launch adapter advertises that protocol only for a
migrated integration. Direct JSON reads remain available; active direct JSON
writes would be unsupported for those sessions. The sidecar keeps separate
work-metadata and attention source/confidence fields, records
`attentionOrigin`, rejects stale revisions, persists an attention-specific
update time, and serializes the full
read/check/modify/write transaction with native clears against the single
session record. This changes the current write contract for eligible sessions.
The approval covers the written contract only; it does not authorize runtime
changes under #761. Producer migration, installed behavioral verification,
and the separate #690/#763 gates remain required, so production clearing stays
disabled. [#788](https://github.com/Rambolarsen/orkworks/issues/788) owns the
transactional API/writer boundary and behavioral tests; dependent [#789](https://github.com/Rambolarsen/orkworks/issues/789)
owns Codex producer migration and handshake verification. See the
[approved mediated metadata design](../superpowers/specs/2026-10-08-codex-native-attention-layer-design.md)
and [verification record](../superpowers/verification/2026-10-05-codex-native-approval-status.md).

Codex session identity stays bound to the conversation OrkWorks launched:
differing Codex hook IDs are ignored, except for an authenticated root
`SessionStart` with `source=clear` after OrkWorks records that explicit reset.
Internal Codex CLI subagents remain within their parent OrkWorks session and
receive no separate OrkWorks session ID. The report token authenticates the
OrkWorks session but is inherited by child processes, so it does not verify
operating-system process identity. Resume requires the exact ID and a matching
`threads` row whose `rollout_path` exists in the supported local Codex store.
Missing or unsaved IDs never fall back to `codex resume --last`; see
[ADR 0068](../adr/0068-codex-subagents-share-owning-session-identity.md).

Every spawned PTY session receives `ORKWORKS_SESSION_ID` and `ORKWORKS_PORT` in its environment, so an in-session hook can address the sidecar without any config look-up. Harness-native session IDs are reported through `POST /sessions/:id/harness-session`, which writes `resume.harnessSessionId` plus source/confidence/captured-at metadata. Deterministic supported sources such as the installable OpenCode plugin (issue #110; reads the same two env vars via `process.env` inside OpenCode's plugin host) and Claude hook JSON outrank Peon inference; interactive status probes remain user-triggered. Attention is deterministic where the harness exposes a needs-input-shaped event: `POST /sessions/:id/attention` accepts hook-reported statuses (hook-authoritative `working` only when the binding grants the Attention capability). OpenCode's plugin reports `permission.asked` and `question.asked` as `waiting_for_input`; `permission.replied`, `question.replied`, and `question.rejected` resolve a matching request ID and report the effective state, which remains waiting while another request is pending and otherwise returns to the latest turn state. `session.status` busy and `session.idle` update that turn state but cannot clear pending requests (issue #104).

Other harness native IDs use the HTTP route above. For each Codex runtime, the
sidecar creates a private temporary mailbox and passes that path to the Codex
hook process. The reporter publishes native-ID reports there when the mailbox
is available, for cases where Codex's command network sandbox blocks loopback;
it does not enable network access. The runtime validates reports through the
existing in-memory report token (re-checked immediately before each report is
applied), hook fingerprint, and Codex identity-reset rules, then removes them,
draining once more before terminal cleanup so a short-lived session doesn't
lose a report queued right before exit. It pins the mailbox directory and uses
handle-bound operations on Unix; on Windows, a retained directory handle
prevents path replacement while reports are processed. The mailbox directory
itself is only ever removed on Windows, where the held handle makes that safe;
on Unix, removing it by path would be a TOCTOU against a child that controls
that path for the mailbox's whole lifetime, so it is leaked instead. The
report token is not written into mailbox files, and the mailbox path is
stripped from every other child's forwarded environment so it cannot leak
across sessions.
On Windows, one shared nonrecursive directory watcher coalesces report-file
notifications into owning-driver wake hints. Quiet healthy mailboxes reconcile
every 250 ms; retries, retained scan pages and reported watch failures
(including registration errors) use 100 ms polling. Missed notifications and
silent native watch losses are covered by reconciliation rather than detected
as failures. Notifications never validate or apply reports. The owning driver
keeps the initial reconciliation, bounded serial consumption and final exit
drain. Unix scheduling is unchanged.

Child processes inherit the mailbox capability, so it does not prove process
identity. See [ADR 0069](../adr/0069-codex-session-id-hook-report-mailbox.md).

`POST /sessions/:id/attention` accepts `{status, message?, planPath?, cwd?}` from a harness's own notification mechanism. `planPath` is optional: a string sets it, `null` clears it, and omission preserves it. When no harness path is present, sidecar output persistence may associate a validated printed path beneath `docs/superpowers/plans/` or `specs/`. `GET /sessions/:id/plan-content` returns the validated Markdown content only to Electron main; `POST /sessions/:id/request-plan-review` accepts only the selected session ID and injects the fixed, user-approved prompt after PTY acceptance. A terminal plan link uses the narrower authenticated `POST /sessions/:id/select-terminal-plan` handoff: renderer passes only that session ID plus the exact clicked terminal text, while Rust resolves and persists an anchored reference in the launch worktree or a linked worktree from the same Git family. Electron generates a per-sidecar secret for these endpoints, passes it in the sidecar environment, and excludes it from PTY child-process environments. The renderer never receives filesystem paths or supplies arbitrary terminal text; see [ADR 0025](../adr/0025-authenticated-session-plan-handoff.md), [ADR 0034](../adr/0034-user-approved-session-review-prompt.md), and [ADR 0039](../adr/0039-terminal-plan-link-selection.md).

`GET/POST /workspace/integrations/:harness_id/{status,install,uninstall}` back both the explicit per-tool Settings affordance and Electron main's combined Tools Save orchestration. The renderer never calls those mutation routes directly for the combined save path: it invokes `saveActiveHarnessesWithIntegrations(ids)`, and Electron main performs the ordered `PUT /workspace/active-harnesses` plus per-tool status/install/uninstall sequence. The retired Gemini handler remains available to read and preserve existing owned settings, but Gemini is no longer offered as a coding tool for new sessions. Antigravity CLI's owned artifact is one named definition in the shared workspace `.agents/hooks.json`; its `SessionStart`/`PreInvocation`/`Stop` hooks report the native conversation ID and working/idle turn boundaries through the shared reporter with report-token authority, as in [harness integration contracts](harness-integration-contracts.md). Installation writes an idempotent, ownership-marked artifact into the tool's own workspace-local config (e.g. `.claude/settings.local.json`, never `settings.json`) and never runs at session spawn; see [ADR 0026](../adr/0026-resolved-harness-capability-registry.md). OpenCode is the first integration whose owned artifact is a whole file rather than a JSON fragment merged into a shared document — `.opencode/plugins/orkworks-session-reporter.js` reports the native OpenCode session ID via a `session.created` plugin hook (issue #110) plus attention events mapped per the evidence register (issue #104) — so its ownership check compares the file's bytes directly instead of a JSON marker field. The shared reporter script (`report-harness-event.sh`/`.ps1`) is copied to `~/.orkworks/hook-scripts/` on install, so installed commands remain stable across app updates and AppImage mount changes. For the `claude-code` marker specifically, it also extracts `cwd` from Claude Code's hook JSON payload (alongside the `session_id` it already captures) and forwards it on the same attention POST — see [ADR 0032](../adr/0032-harness-reported-cwd-via-hook-payload.md).

`POST /sessions/:id/debug-injection` accepts `{attention, message?}` from the dev-only Details-panel picker (gated behind `showDebugMetadata`) and writes through the same merge path as `report_attention`, tagged `attentionSource: "debug"`, `attentionConfidence: 0.0`. Both merges gate through the shared `source_priority::can_overwrite` ladder (see [ADR 0005](../adr/0005-metadata-source-priority.md)): a `debug`-sourced write is ignored if the session currently carries `user`- or `agent`-sourced metadata (the live-signal tiers), and is otherwise accepted — including over `process`/`peon` state, which is what keeps debug injection usable on live sessions; any subsequent real signal reclaims the session on its next update. Rejects with 400 if the session's `lifecycle` isn't `alive`. `capped` injections route a non-empty `message` to the in-memory `usageLimitResetHint` handle field rather than the persisted `summary`, matching how the `Capped · <hint>` badge reads it; omitting `message` leaves any existing hint untouched.

`POST /sessions` also accepts optional `initialImages` (`name`, `mimeType`,
`dataBase64`) and `expectedWorkspacePath`. Nonempty images require the main-only
secret and a matching workspace identity. Electron's generation-bound
`create-session-with-images` IPC validates bounds and positively negotiates
`GET /session-image-context` version 1 before forwarding. The sidecar decodes
supported images with bounded allocation, publishes private session-owned files
before metadata admission, and retains them until Forget/retention. Unix and
Windows image stores use retained directory handles. The Windows sidecar binds
publication and cleanup to the active workspace lease. Native Codex image starts
pass both image paths and the text in argv, and skip PTY prompt submission because
Codex automatically submits startup images. Other qualified image readers receive
explicit file references through the existing readiness-gated prompt owner.
The qualified macOS arm64 routes accept stable Codex 0.163.0 and newer when
the installed CLI advertises native `--image` support, stable Antigravity CLI
(`agy`) 1.5.25 and newer when stock startup arguments are configured and strict
bounded single-stream version/help probes advertise `--prompt-interactive`
(delivering explicit image path references through
`--prompt-interactive=<prompt>` with queued PTY submission disabled), and
stable Claude Code (`claude`) 2.1.332 and newer when stock startup arguments
are configured and strict bounded single-stream version/help probes advertise
`Usage: claude ... [prompt]` (delivering explicit image path references through
`-- <prompt>` with queued PTY submission disabled), and stable OpenCode 2
(`opencode`) 2.4.5 and newer when stock startup arguments (`--standalone`
and/or `--model {model}`) are configured and strict bounded single-stream
version/help probes advertise `--prompt` (delivering explicit image path
references through `--prompt=<prompt>` with queued PTY submission disabled). On
Windows x64, image context requires fixed local NTFS and a pinned native Codex 0.172.0 or
newer executable advertising `--image <FILE>...`, a pinned native Antigravity
CLI (`agy.exe`) 1.5.20 or newer advertising `--prompt-interactive`, or a pinned
native Claude Code (`claude.exe`) 2.1.332 or newer advertising `Usage: claude
... [prompt]` (delivering explicit image path references through `-- <prompt>`
with queued PTY submission disabled, same as macOS). Unqualified
tool and platform routes remain disabled. For already-running interactive
sessions across all coding tools and shells, `CenterPanel` accepts local file
drops (resolved via Electron `webUtils.getPathForFile` in preload) and clipboard
image pastes (`Cmd+V`, `Ctrl+Shift+V`, Edit → Paste, right-click Paste),
preserving normal text paste (including rich-app text+image clipboards) and
macOS `Ctrl+V` passthrough. In-memory clipboard images route through main-only
IPC (`attach-live-session-images`), the zero-probe capability check
`GET /session-image-context?scope=live`, and main-only authenticated
`POST /sessions/:id/images` (`BODY_LIMIT` = 28 MiB) into the existing
`session-images/<session-id>/` bundle store (`live-<canonical-uuid>.<ext>`, up
to 64 images and 100 MiB per session) before pasting quoted local paths into the
PTY without pressing Enter. See
[image context](../../specs/session-image-context.md),
[live terminal image attachments](../superpowers/specs/2026-12-06-live-terminal-image-attachments-design.md),
and [ADR 0089](../adr/0089-new-session-image-context.md).

`POST /sessions` now accepts `{ harnessId, model, initialPrompt }`. The renderer's inline New agent session composer uses a model dropdown populated by the selected coding tool's resolved model capability, with a coding-tool-default option when no explicit model is selected or discovery is unavailable. Saved IDs absent from that catalog fall back to the coding tool default; pending or late results from another tool cannot supply its model selection. It labels harness choices as coding tools, can fall back to the default shell session if harness metadata is temporarily unavailable, and still sends the selected harness config id so session rows and remembered-session resume behavior remain compatible. The response returns as soon as the `"creating"` metadata record is persisted, before the harness has actually spawned — the PTY spawn runs as a detached background task, mirroring how `POST /sessions/:id/resume` and daemon-restart reconciliation already leave a session observable in `"creating"`. A spawn failure surfaces asynchronously as `status: "error"`, observed via the existing `GET /sessions` poll, rather than as a synchronous error response (issue #302).

If the initial metadata write fails, creation returns an error before startup or
label inference is scheduled and removes the provisional in-memory session.
This applies to text-only and image-backed requests; the composer retains its
draft on synchronous creation failure. The historical missing Codex launches
remain under investigation in [#1009](https://github.com/Rambolarsen/orkworks/issues/1009).

For a new Codex, OpenCode, or Claude Code session with an initial prompt, the runtime waits
for the TUI to enable bracketed paste (`ESC[?2004h`) and for a per-harness
quiet-time settle before writing the prompt as one bracketed paste. Codex
keeps a 200ms settle. OpenCode requires 1.5s since paste-enable: its TUI
enables bracketed paste ~0.1s after spawn but starts reading input only with
its first real render ~1.1s in, and input written in between is silently
discarded (opencode v2.0.32). Claude Code likewise drops input for roughly
the first 0.5s after paste-enable (measured on 2.1.292) and uses the same 1.5s
floor. In an untrusted folder Claude first shows a trust chooser (default
"No, exit") that also enables bracketed paste; the runtime recognizes it and
holds all delivery, including the hard timeout, until it tears down
(`ESC[?2004l`) and the editor re-enables paste. The runtime sends Enter
separately, 200ms after the paste write completes, ahead of later queued input.
This avoids cooked PTY newline conversion, startup input loss, and Codex's
paste-burst Enter suppression. Resize and kill controls bypass waiting prompt
input. Hookless activity tracking is armed after accepted submission, so a
slow startup cannot exhaust its work-signal window before delivery. A response
that arrives before write acknowledgement retains its echo-filtered activity
evidence until acceptance; terminal output itself continues normally. This
retains the existing two-second post-spawn banner grace for hookless activity
inference: a response completed entirely during that grace can leave attention
idle. The separate status-inference policy follow-up is tracked in
[issue #884](https://github.com/Rambolarsen/orkworks/issues/884). Stop and
child exit still cancel pending delivery. Failed initial-prompt writes stop the runtime with an error; a failed paste
never sends the automatic Enter. Queued output is processed before a quiet-time
deadline can dispatch input. Both readiness and quiet waiting have a hard
10-second bound; overrides that never enable paste mode then use plain
prompt-plus-Enter. New sessions using the default Antigravity launch pass
nonblank text as one `--prompt-interactive` argument, so Antigravity owns the
first submission and the PTY input queue skips it. Other harnesses retain plain
input delivery.

`electron/workspaceMemory.ts` persists the last workspace path and recent workspace directories to the Electron user data directory, enabling workspace restore on relaunch. The sidecar persists workspace-scoped state to `~/.orkworks/workspaces/<path-hash>/workspace.json`.

## Metadata protocol

Peon scheduling and deletion share the existing projection fence for synchronous
attempt preparation and idle-timer origin repair. Prepared attempts retain the
existing runtime/attempt identity; provider work, hard-wrap reassembly and idle
transition application execute after the fence is released. Forget invalidates
admitted attempts and clears runtime plus conversation tracking through
`SessionApplication::clear_forgotten_session_tracking`. Ordinary end retains
conversation label work. This ordering prevents locally selected IDs from
recreating forgotten tracking without another lifecycle authority; see
[ADR 0104](../adr/0104-peon-scheduling-deletion-fence.md).

The owner-approved [ordinary-session SQLite contract](../../specs/session-storage.md)
and [ADR 0103](../adr/0103-sqlite-session-storage.md) replace session/organization
file authority and complete-history projection after qualified format-2 cutover.
At workspace open, `SessionApplication` selects one store for session metadata
and organization. Format 1 uses the JSON paths below. Format 2 routes reads
and writes through the private SQLite worker and refuses legacy record access.
Replay, events and images remain external files in both formats. See the
[session model](domain-entities.md#sessionmetadata) for the selection and
refusal checks. The [delivery plan](../superpowers/plans/2026-11-01-sqlite-session-storage.md)
tracks producer, backup, recovery and performance gates.

An already switched workspace opens only in a build with the `sqlite-activation`
Cargo feature. No release enables it; the owner's own unsigned builds do. Its owners are prepared before
the projection fence and adopted under it; every blocked state keeps the current
workspace. See [activation and rollout](../../specs/session-storage.md#activation-and-rollout)
for the separate build and workspace decisions. Earlier implementation notes
below describe JSON as the production path at the time of each change. Use the
workspace's selected format to identify the current storage owner.

Format-1 metadata replacement uses a unique, exclusively created staging file
in the destination directory. It writes and syncs the file before the final
admission check, then replaces the destination and syncs its directory on Unix.
Windows reuses the archive writer's native write-through replacement because
Unix directory fsync is unavailable there. Existing creation permissions and
record codecs are unchanged. A failed file sync leaves the destination intact;
a failed directory sync is reported even though replacement has already become
visible. Attention writers retire the prior ownership token at replacement,
including that latter error path. Callers must reread rather than infer that
an I/O error means no publication occurred.

Session mutations retain their per-session lanes, branch documents their
per-key locks, workspace memory its edit owner, and hook observations their
workspace-owned claim. Production transcript append/trim retains the workspace
lock and runtime drain ordering. Unique staging prevents temporary-file
collisions; it does not serialize noncooperating legacy agent edits or enable
the gated native clearing/producer migration. Unchanged session/document
projection still performs no replacement or durability sync. Mutations that
actually publish keep their existing locking and incur the durability I/O.

The accepted [branch document extension](../../specs/session-plan-review.md#branch-document-extension)
replaces single-session display with design/specification and implementation-plan
slots shared by canonical repository and branch identity. [ADR 0102](../adr/0102-branch-document-association.md)
records the additive branch-store and authenticated document-kind design.
The owner approved architecture and implementation on 2026-11-01 under
[#1230](https://github.com/Rambolarsen/orkworks/issues/1230). `branch_documents.rs`
owns validated identity, bounded discovery and sanitized projections;
`branch_documents_store.rs` owns additive version-1 records and short-lived
scan caches. Session projection captures location-only inputs and live runtime
identity under its input fence, then resolves effective roots, Git identities,
document content/history and slot availability outside it. Fresh per-pass root,
binding and branch caches coalesce shared history without reusing initial
identity during final validation. Branch reconciliation prepares under its
existing lock outside the input fence; publication tries that lock without
waiting and checks the prepared store generation before bounded selection writes.
Busy/changed selections withhold prepared slots. Final validation compares fresh
Git context and current location/runtime/workspace ownership; output/title churn
alone does not invalidate the location observation. Metadata/organization reads
retain their existing fenced ordering. See the [responsive refresh design](../superpowers/specs/2026-11-10-session-refresh-lag-design.md).
`branch_documents_application.rs` owns document reads and handoffs through
the existing `SessionApplication`; `session_location.rs` supplies the shared
validated root resolver. The thin `http/branch_documents_handlers.rs` extends content/review access with
the closed optional `kind` selector and adds authenticated pin reset. The
existing `planPath` metadata and bodyless legacy APIs remain compatible.
The [approved recovery amendment](../../specs/session-plan-review.md#branch-document-recovery-amendment)
adds an opaque `recoveryId` for safely readable invalid records. It binds the
store instance/generation, exact bytes, Git identity, worktree and row location
inputs. Authenticated `POST /sessions/:id/plan-document-reset` accepts only that
ID. The application retains the actual writer lease, stages a unique preserved
copy and empty record outside the input fence, and admits only the native
replacement under nonblocking owner/location checks. Backup copies are private
on Unix, ordinary durable files on Windows, excluded from discovery and never
automatically expired. Directory-sync failure after replacement is uncertain,
not rollback authority. Reads/reports never reset, and already-committed patch
acknowledgements remain successful while projection exposes the record error.


Session title operations are separate from attention/work metadata. The renderer
uses `window.orkworks.sessionTitle` through Electron main's generation-bound
transport. `POST /sessions/:id/title` requires the desktop token and canonical
`workspaceIdentity`, and accepts `action: read | set | automatic` (`set` also
requires `title`). SessionApplication's `titles` module owns validation,
transactional persistence, label epochs and the live mirror. User titles survive
conversation resets; restoring automatic naming re-enables Peon/native updates.
No coding-tool title is written back. See [ADR 0098](../adr/0098-contextual-session-titles.md).

Peon input naming uses a dedicated topic prompt through the existing provider
runner. After concrete work evidence, one contextual pass can refine an automatic
topic with at most 40 current-runtime output rows (500 characters each), reduced
to the latest 4,096 characters in the prompt; the instruction is bounded to 4,096
characters. The persisted `labelContextRefined` marker prevents later output
from churning the topic. Activity scans mirror the canonical title instead of
copying their summary into live state. Codex keeps its exact-ID read-only adapter
and five-second report-driven refresh cooldown, including after a native name
was already accepted. Reports within the cooldown coalesce into one deferred
refresh for the same runtime and native thread. At the deadline the job must
still pass the original workspace, report capability, identity and title
generation checks. Identical native title/source values do not rewrite metadata.

The independent ordinary-storage producer mode accepts
`ORKWORKS_SESSION_STORAGE_PROTOCOL=sidecar-v1` and shares the authenticated
revisioned API bootstrap. No production launch emits it; installed and actual
agent-context qualification remains tracked in the
[producer matrix](../validation/session-storage-producers.md). It does not grant
native eligibility or change current JSON authority.

The source-owned `session-metadata.py` producer also prepares API-only agent reporting
for #789. With `ORKWORKS_SESSION_METADATA_API_VERSION=1`, it requires authenticated
GET, validation-only PATCH, and follow-up GET with the same revision before a
revisioned mutation, preserves the caller's revision, and fails without direct-file fallback. Codex integration reconciliation
installs the helper beside its reporters; a marked `SessionStart` emits the
instructions as native additional context. The agent must run bootstrap through
its actual sandboxed tool context; the host hook does not prove that reachability.
The closed `sessionMetadataWriteProtocol` definition field accepts only
`sidecar-v1` on the source-owned Codex definition; custom definitions and overrides
cannot add it. The embedded definition still omits it, the launch marker is not
advertised, and inherited copies of that marker are filtered. This preparation
changes no current attention mapping and supplies no native-clear eligibility.


The helper also accepts explicit `--http-proxy http://127.0.0.1:<port>` after
bootstrap/get/patch for an owner-selected trusted sandbox relay. It pins the
sidecar origin, ignores ambient proxy variables in direct mode, rejects redirects
and never falls back after a selected proxy fails. The proxy receives the bearer
capability; loopback validation is not identity proof. Automatic callers do not
select this transport. See the [approved proxy design](../superpowers/specs/2026-10-24-sandbox-metadata-proxy-design.md).

Internal Peon/harness/provider merges and user-title selection share pure
`metadata/internal_mutations.rs` rules between the current JSON callers and the
isolated SQLite worker. Typed SQL commands check creation identity, optional
revision and scope decisions against the latest record. Production remains
JSON-backed. Shared lifecycle transition/finalization and conditional Codex hook
completion reducers also feed isolated SQL commands; process-local attention
proofs preserve scoped ownership without surviving reopen. Native observer wait/
clear metadata also has shared reducers and isolated SQL intents with exact
attention proofs and the existing monotonic freshness check at commit admission.
The source-only native application boundary now reserves the same worker/session
lane, rechecks issued effect/runtime/ownership context at execution and publication,
and acknowledges only current committed effects. Its conservative SQL revision
precondition rejects concurrent durable changes. The optional source-only observer backend now reads SQL outside runtime guards,
binds pre-RPC ownership, revalidates returned observations and uses that emission
boundary; its separate storage-error watch cannot signal PTY termination. The
production observer still selects JSON. The optional SQL approval-hook path now
shares validation and pure activation/boundary/fallback rules with the JSON owner,
retains original receipts and application identity across reserved writes, and
rechecks execution/publication without shared guards spanning SQL waits. Its
mailbox drain exposes typed storage failures and detached commits. Its private
Codex identity packets now use the same bounded SQL execution owner, shared
scalar/lifecycle validation, exact creation/revision checks and recorded-root
reset authority. Identity publication updates live resume metadata while leaving
input and attention independent; an opaque identity epoch fences actual binding
changes even after counter exhaustion. Identity and approval retries retain their
original packet bytes before SQL awaits. Production relay routing remains JSON.
After a current SQL identity publishes, its automatic-title follow-up captures
that exact runtime/native epoch and an opaque refresh reservation before any
native lookup. The bounded read-only exact-ID Codex adapter runs outside shared
guards; accepted names/titles use a typed SQL display-only intent and the same
claim/publication lane. User/unknown titles stay protected, unchanged native
titles are no-ops, and reset/replacement/capability/refresh changes reject late
results. The legacy refresh gate is only tried under application guards, never
awaited there; its opaque epoch also fences counter exhaustion and recreation.
The optional SQL identity path now records valid hook fingerprints through the
existing workspace-owned external observation file, without session JSON reads.
Its original file-clear epoch is retained before mailbox I/O and travels with
validated immutable relay receipts across retries and cancelled drains. One
constant-size overflow epoch prevents untracked packets from renewing authority;
a later clear conservatively suppresses that relay's remaining observations. Short application checks admit one external file claim;
lease retention and blocking file I/O then run outside shared application guards.
File errors remain typed and retryable even after an identity SQL commit. They do
not imply rollback. Clear/install and legacy writes share the file owner, and a
clear revokes work captured before it while following an already claimed write.
Codex Settings mutation and unreferenced cleanup now capture one owned action at
that integration's existing post-probe validation cutoff. The exact workspace
path, metadata owner and lease must still match, including same-path replacement;
grouped actions retain their document/active-selection revision checks. Adapter
configuration, reporter reconciliation, observation-clear exclusion and resulting
status run in one blocking task outside projection/workspace guards. The action
retains its original lease through definitive completion after caller cancellation;
replacement workspaces receive no publication or file effects. A second action
for that file owner fails fast with a revision conflict rather than queuing behind
a stalled filesystem. A clear failure is reported even after configuration has
committed, without implying rollback. Unchanged installation still preserves
observed trust. Other harnesses retain their prompt-revocation sequencing.
The identity route's first target-record lookup uses a typed owned JSON reader.
It captures workspace/reader and optional runtime/control/creation identity before
I/O, retains the original lease where present, and admits at most eight outstanding
reads per metadata owner without a waiting queue. File decoding and legacy corrupt
record quarantine run on a blocking task outside application guards. Quarantine
shares the existing per-session transaction lane and rechecks the parsed bytes
before renaming, so it cannot move a replacement committed by a writer in that
lane. Legacy direct file writers bypass that lane and remain a separate producer
qualification gate. The task keeps
its slot and lease until completion after waiter cancellation. The continuation
rejects a replaced workspace, reader, lease or runtime before identity handling;
admission overload returns a retryable 503, and local relays retain the original
packet/clear receipt rather than unlinking it. This qualifies only the first target
lookup. Transactional merging and remaining reset/observation validation reads
retain their existing synchronous owners. The merge now returns its exact committed
identity fields; live resume publication and Codex label reservation consume that
result without rereading session JSON. Their private completion binds the original
application, workspace/reader/lease, runtime/control and creation before the existing
transaction. Detached results cannot update a replacement runtime or reserve its
label work. The original bearer is checked again inside the label reservation
gate; latest native-ID and manual-title checks still apply at label persistence.
The legacy JSON identity route now captures that external owner's original clear
epoch before its first metadata lookup. After identity merging it rechecks exact
workspace/lease/file owner, creation and optional runtime/control identity, plus
the original valid bearer when present, and tries one file claim without waiting
behind file exclusion under application guards. The owned blocking write retains
its old workspace lease through definitive completion after waiter cancellation.
File errors remain best-effort diagnostics and do not change the HTTP identity
result or imply identity rollback; the owned writer logs a definitive failure even
if its waiter has disappeared. Legacy reports without a bearer retain their
existing telemetry eligibility and do not gain native authority. The existing
optional label continuation is scheduled before the new file await so it cannot
adopt a replacement runtime after that wait.
JSON and SQL mailbox identities now retain original clear epochs and immutable
bytes in the same bounded receipt book before mailbox I/O. Failed or cancelled
unlink retains receipt authority until an owned deletion completes; the existing
constant-size overflow epoch prevents renewal after a clear while identity remains
deliverable. Production session/label/relay routing remains JSON. Ordinary JSON
identity validation/merging, generic inspection, lifecycle/input bookkeeping and
other external events still need their complete async integration before SQL
selection; native eligibility gates remain unchanged.

The source-only Peon SQL application boundary prepares bounded writes before
waiting for a per-session lane shared by that worker. It retains the workspace
lease, revalidates runtime/input/attention/attempt context at an atomic execution
claim, releases shared guards before waking SQL, and rechecks live publication.
Queued cancellation competes with that claim; later cancellation retains the
definitive result. Other producer/lifecycle/native writers must join the same
admission protocol before production SQL routing is selected.

Dormant lifecycle transition/finalization metadata now uses that same lane through
`SessionWrites::lifecycle`. Its typed requests capture original workspace/reader,
runtime/control/creation, phase/resume and metadata source/provenance; claim and
publication recheck those owners without holding application guards around SQL.
The close-intent organization reservation remains separate so a waiting Close
cannot block its own finalizer. The explicit source-only
`SessionWrites::finalize_with_history` operation additionally confirms the final
grid before SQL, appends the exact committed status event and then publishes only
to the original live owner. A retained blocking job keeps file I/O and worker waits
outside application guards and Tokio workers; completion resources span the event
and publication. Replay, SQL and event stages expose partial failures without
rollback or blind retries. This does not route production lifecycle or own process
exit/cleanup, resume/spawn or close-first archive/deletion. See the
[lifecycle boundary evidence](../validation/session-store-adapter.md#dormant-lifecycle-application-lane)
and [SQL history stages](../validation/session-store-adapter.md#dormant-sql-finalization-history).
The runtime history-completion boundary now returns the backend's typed result.
Its explicit SQL capture retains original application/workspace/runtime/control,
creation and source authority before a final-scan wait, then consumes that owner
without recapturing a replacement. Direct SQL callers use the same capture and
immediate completion. The production runtime still selects JSON, including its
existing unknown-JoinError diagnostic. Full production SQL selection remains gated; the explicit source-only final-scan
composition now routes provider/evidence/history through qualified owners. This completion alone does not prove physical cleanup or
satisfy close-first organization. See the
[runtime completion evidence](../validation/session-store-adapter.md#runtime-history-completion-boundary).
A captured SQL ending owner can now persist final-scan provider context through
an ending-scoped command in that same worker/session lane. The shared provider
reducer changes only provider fields with no attention/activity/title projection;
its transaction skips a record that is no longer ending. Typed receipts distinguish
unchanged, committed-current and committed-detached outcomes; cancellation retains
definitive work and the original lease. Default JSON provider writes remain on
their existing owner, and workflow evidence retains its independently qualified file-store
deletion/idempotency owner. See the
[captured provider evidence](../validation/session-store-adapter.md#captured-ending-provider-context).



The versioned agent API uses `metadata/session_transactions.rs`: checked, durable
revisions are stored in the canonical session JSON, and scoped mutations hold the
retained store's per-session lock across read/check/modify/replace. Internal
sidecar writers mutate the latest record in that lane. Legacy reads hydrate
provenance and age without a write. Separate reader stores share no write locks
or native ownership. Projection I/O and parsing failures return an explicit error.

`GET /sessions/:id/metadata` returns the canonical record and opaque
`metadataRevision`. `PATCH /sessions/:id/metadata` accepts
`{metadataRevision, patch:{attentionState?, agentMetadata?}}` using the live
session report bearer token. Attention and work fields are complete snapshots;
summary and relative plan path are independent scopes. The sidecar owns provenance,
timestamps, and plan resolution. Stale revisions, losing source checks, and
agent changes to user-selected plans return conflict; invalid fields return 400.
`?validateOnly=true` performs the same authentication, revision, schema, and path
checks without a write or source mutation.

Attention provenance and age are independent of work metadata. Every accepted
attention write revokes prior native ownership; work/summary/plan-only writes
preserve it. Peon arbitrates attention and work independently, retaining the
strict greater-than-15-second agent freshness boundary. Live native-owned and
validated Codex permission waits remain protected while their runtime ownership
is current. Session details attribute the attention tuple to its own source.
Producer migration in [#789](https://github.com/Rambolarsen/orkworks/issues/789)
remains pending, and all native approval rollout gates remain closed.

- `~/.orkworks/workspaces/<hash>/sessions/<id>.json` — session state, including the current-summary snapshot (`summary`, `summarySource`, `summaryConfidence`, `summaryObservedAt`, all four updated or cleared together by the metadata API — ADR 0042). Broader summary handoff work remains tracked in #313
- `~/.orkworks/workspaces/<hash>/events/<id>.ndjson` — append-only event log with durable, exact consecutive-deduplicated summary checkpoints and accepted provenance
- `~/.orkworks/workspaces/<hash>/events/<id>.terminal` — recent raw terminal replay, bounded on append to the newest 1,000 lines and 1 MiB; existing oversized dormant files remain unchanged until their next append
- `~/.orkworks/workspaces/<hash>/events/<id>.terminal-size` — the PTY's `cols`x`rows`, used to render dead-session terminal replay at its recorded size instead of the current panel width. Written authoritatively at the moment a session reaches a terminal status (`killed`/`ended`/`error`), and best-effort after a successful live resize when the requested grid differs from the known durable grid. This also persists an initial grid when a successful same-size resize occurs before that grid is durable, so a daemon restart mid-session can leave a usable last-known size for orphan reconciliation (`metadata::reconcile_orphaned_session`), which has no in-memory runtime handle to read a size from and never reaches the terminal-status transition itself. Still absent for sessions that ended before this file existed and for sessions that never lived long enough to make a grid durable before an untimely daemon restart — both cases fall back to fit-to-container replay, which can misrender recorded output that used absolute-column cursor addressing computed for a different width than the container happens to fit to.
- `~/.orkworks/workspaces/<hash>/workflow-observations/<session-id>.ndjson` and `~/.orkworks/workspaces/<hash>/workflow-observations/sequence` — bounded (1,000 records/2 MiB per session), sequenced `WorkflowObservation` evidence recorded through one shared module (`workflow_observations.rs`) from the authenticated `POST /sessions/:id/workflow-observations` agent-report route (`http/workflow_observation_handlers.rs`); records contain an optional `problemArea` in addition to the existing `kind`, `description`, `evidence`, impact, source, confidence, and fingerprint fields. New explicit problem areas use sidecar-owned v2 identity; omitted values preserve the legacy v1 description-based fingerprint. This evidence is durable improvement input for Taskmaster and deliberately separate from the current-summary snapshot above (ADR 0042). The route authenticates with a per-session `ORKWORKS_REPORT_TOKEN` bearer capability, generated from OS randomness (`getrandom`) at session start/resume and never persisted, logged, or serialized; session creation/resume fails closed if OS randomness is unavailable rather than spawning with a weak or empty token. Peon-inferred recording and Taskmaster's `improve_workflow` correlation are implemented. Peon's per-scan idempotency keys are generation-scoped, so re-detecting the same friction each scan cycle would otherwise accumulate one stored observation per scan; the retention loop's `observation_spam_cleanup_once` pass therefore trims same-session, same-fingerprint Peon-origin scan spam every 5 minutes (agent reports are deliberate durable evidence and are never trimmed, nor do they participate in the Peon spam grouping): within each session segment it keeps each fingerprint's first and latest occurrence plus re-occurrences spaced more than 30 minutes after the previous kept hit, drops the closer-gap re-detections in between (tombstoning them like bounded-storage eviction so the 15-minute retry window survives trimming; backward clock steps are exempt), and never removes an observation cited in evidence of an Accepted/Executing/RolledUp recommendation — Proposed cards are regenerated by the evaluator from stored observations each pass and carry their evidence as embedded snapshots, so their citations must not pin spam records forever; only acted-on cards constrain the trim. A trim pass also never strands the workspace: one session segment that cannot be rewritten is logged and skipped while the remaining segments are processed.
- `~/.orkworks/workspaces/<hash>/capacity/<id>.json` — capacity per model/harness
- `~/.orkworks/workspaces/<hash>/recommendations/<id>.json` — Taskmaster recommendation state and history, including rollup parents and `rolled_up` member records. A parent stores sorted member IDs/dedupe keys, generation, bounded projected evidence, target surface, and an optional `proposedChange` (null for exact cards, legacy records, and pre-v2 parents); a member stores its current `rolledUpBy` parent ID. An optional `completionPacket` is a versioned, revision-bound evidence projection for one source session and one workspace-local change subject. Packet fingerprints, approvals, idempotency keys, and supersession lineage are validated at the store boundary; replacing a packet clears approval and returns the recommendation to `proposed`, while orphaned target sessions are recoverable without discarding evidence. The sidecar owns validation and writes parent/member transitions as a recoverable graph transaction under the workspace lock. It stages replacements and durable backups in a fsynced manifest, rolls back uncommitted manifests, completes committed manifests during startup/read recovery, and withholds recommendation reads with a diagnostic if neither complete graph can be established.
- `~/.orkworks/workspaces/<hash>/workspace.json` — workspace memory, including the last active session
- `~/.orkworks/workspaces/<hash>/codex-hook-observation.json` — the last Codex hook fingerprint observed executing; Settings reports Codex activation only when it matches the currently installed hook definition
- `~/.orkworks/harnesses.json` — global harness definitions
- `~/.orkworks/hook-scripts/` — stable copies of harness reporter scripts (e.g. the Claude Code Notification hook), installed hook commands always point here rather than at the packaged/dev source, so they keep working across app updates and packaging schemes whose own paths aren't stable at runtime (Linux AppImage's per-launch mount point, in particular). The workspace-local harness hook configuration that invokes these reporters is gitignored and must not be committed.
- `~/.orkworks/hook-scripts/report-harness-event-diagnostic.json` is a legacy account trace. Current POSIX and PowerShell reporters leave it, its lock and temporary files untouched. Older writers may retain turn and tool identifiers across workspaces indefinitely. Workspace cleanup excludes these files.

Metadata source priority is `user > agent > peon > backend_inference > process > unknown > debug`. Peon reads terminal output and writes inferred metadata; it never types into terminals. Detached runtimes continue draining terminal output, persisting history, and feeding Peon while `orkworksd` stays alive, so losing a renderer terminal attachment alone must not end a session.

Activity keeps its event log and existing reader during current-summary
consolidation. [ADR 0126](../adr/0126-preserve-activity-history.md) records the
compatibility decision.

Taskmaster consumes normalized metadata and proposes cross-session transitions; v1 requires explicit user approval for every action. The passive `improve_workflow` recommendation needs no approval to display, but cannot focus a terminal, edit a file, or start a session. A user may dismiss it or explicitly accept it to send a generated fix prompt to their active session, scoped to the recommended target surface (ADR 0042, ADR 0048).

[ADR 0173](../adr/0173-orklore-session-trial.md) describes a disabled
session trial. In tests and debug builds with `orklore-session-trial`,
a desktop-authenticated POST to `/orklore/session-trial` holds one local
stream per open recommendation store. Dropping the response releases its
transient matches and totals. The desktop keeps activation disabled.
The observer runs after successful operations and never initiates work.

## Workflow observations and the current-summary snapshot (partially implemented)

[ADR 0042](../adr/0042-workflow-observations-replace-summary-checkpoints.md)
establishes workflow observations as independent Taskmaster evidence.
[ADR 0126](../adr/0126-preserve-activity-history.md) preserves Activity
history and defines how the existing summary text and provenance fields
form one logical current snapshot. Runtime consistency across inputs,
resets, summary producers and legacy summaries remains tracked by
[#313](https://github.com/Rambolarsen/orkworks/issues/313).

Implemented separately: `workflow_observations.rs` owns `WorkflowObservation`
records (`id`, `sequence`, `sessionId`, `observedAt`, `kind`, `description`,
optional `problemArea`, `evidence`, `reportedImpact`, `source`, `confidence`, `fingerprint`,
`idempotencyKeyHash`) behind a small interface — `record_observation`,
`workspace_observations`, `delete_session_observations`. The authenticated
explicit-report HTTP adapter (`http/workflow_observation_handlers.rs`) and Peon
inference adapter are live. Records
persist as bounded, session-segmented NDJSON under
`~/.orkworks/workspaces/<hash>/workflow-observations/<session-id>.ndjson`
(newest 1,000 records/2 MiB per session), ordered by a durable
`~/.orkworks/workspaces/<hash>/workflow-observations/sequence` counter;
workspace reconstruction reads the newest 10,000 records across segments.
`DELETE /sessions/:id/forget` and retention delete a session's segment and
every recommendation derived from it.

Peon output observation in source normally waits for the configured quiet
interval (five seconds by default). Pending logical output is also eligible
after 30 seconds, or the configured interval when longer, even if redraws keep
arriving. The maximum wait belongs to the current runtime, input generation,
and unconsumed output boundary; resume, new input, or a consumed range cannot
inherit an older deadline. In-flight inference remains exclusive per session.
This scheduling bound changes neither evidence grounding nor recommendation
eligibility, and does not guarantee that every pass produces an observation.

The workflow-observation and Taskmaster routes this design introduces or repurposes:

- `POST /taskmaster/assess-workflow` — implemented in source. Authenticated manual assessment returns one grounded report or an explicit no-proposal outcome, with stable identity-only admission responses.
- `POST /taskmaster/analyze` — implemented. A user-requested Brain analysis bypasses the background workspace cooldown and installation-wide daily allowance; it returns an active Brain recommendation instead of scheduling another evaluation while one is proposed, accepted, or executing.

- `POST /sessions/:id/workflow-observations` — implemented. Harness-neutral explicit report, authenticated with a per-session, non-persisted `ORKWORKS_REPORT_TOKEN` bearer capability (alongside the existing `ORKWORKS_SESSION_ID`/`ORKWORKS_PORT` env vars, generated from OS randomness at session start/resume and never persisted, logged, or serialized) and an `Idempotency-Key` header; body limited to `kind`/`description`/optional `problemArea`/`evidence`/`reportedImpact`, 8 KiB total, rate-limited to 30/session/60s ahead of the store's own 60/session/minute acceptance cap. Missing `problemArea` preserves v1 identity for compatibility; explicit malformed optional fields are rejected without discarding an otherwise valid legacy report.
- `GET /taskmaster/recommendations` and `GET /taskmaster/recommendations/:id` — implemented; list responses include persisted observation diagnostics. The list contract returns active rollup parents and proposed exact families without an active parent, never a `rolled_up` member. Detail responses retain parent/member relationship fields for audit and handoff; actions against a rolled-up member return the existing invalid-transition response.
- `POST /taskmaster/recommendations/:id/dismiss` — implemented. `improve_workflow` exposes no `refresh` action, since Taskmaster's five-second correlation debounce drives its own reevaluation.
- `POST /taskmaster/recommendations/:id/accept` — implemented (ADR 0048). Takes a caller-supplied `sessionId` (the desktop's current `activeSessionId`, never the backend's best-effort-persisted last-active value) and an optional `prompt` override, and sends a generated fix prompt into that session's live PTY via the accepted-input bookkeeping shared with `request_plan_review`, with its runtime identity and control sender captured during approval. No session is created, resumed, or reconfigured. The recommendation is reserved (`proposed` → `executing`) synchronously before the PTY write, so two concurrent accept requests for the same recommendation can't both write to the terminal; on delivery success `executing` resolves to `accepted` with `targetSessionId` set, on failure it rolls back to `proposed`, and `dismiss` also accepts `executing` as a manual recovery path if a crash ever leaves one stuck there.
- `POST /taskmaster/recommendations/:id/complete` — implemented by the recommendation-aware handoff. It accepts only an optional summary with a bearer `ORKWORKS_REPORT_TOKEN`; the sidecar reverse-resolves the token to the live session, requires that session to equal `targetSessionId`, transitions `accepted` to `completed`, and records the recommendation ID in session history. Packet-backed completion additionally requires the current packet revision, evidence fingerprint, and idempotency key. Repeating the same call is idempotent; callers cannot supply a different session or status.
- `POST /taskmaster/recommendations/:id/completion-packet` — implemented. A bearer-authenticated source session may attach the initial packet or submit a superseding revision for that existing recommendation. The route enforces one matching source session and workspace-local packet validation; it does not create sessions or perform coordinator actions.
- `POST /taskmaster/audit/recommendations` and the type-dispatched accept — implemented. The audit pass classifies every `proposed` exact-family card (`improve_workflow:v1:` dedupe keys only — Brain-created assessment proposals are deliberately outside its scope; `under_eligible` below the two-qualifying-citation floor, `noise` as all-unscoped-Peon citations, `duplicate` against a newer proposed or unextended terminal sibling in the same dedupe family, `stale` beyond the fixed 14-day evidence window) and proposes one `cleanup` card (dedupe key `cleanup:v1`, `requiresApproval`, optional `audit` projection) in place, or returns `null` when everything is healthy. Cleanup accepts require no `sessionId` and execute the audited bulk dismissal — each still-`proposed` entry dismissed with the same watermark transformation `store::dismiss` uses plus an `audit:<criterion>@<card>` reason, changed entries skipped and reported, the card itself completed in the same atomic graph transaction that rolls back whole on failure; `improve_workflow` accepts keep requiring the caller-supplied `sessionId` exactly as above. See "Accept execution and immutability" in `specs/taskmaster.md`.

Taskmaster correlates accepted observations five seconds after the latest
accepted one: a fingerprint cluster of at least two observations, each at
confidence ≥ 0.6 (high-impact observations additionally require confidence
≥ 0.8), produces one `improve_workflow` recommendation embedding immutable
snapshots of its cited observations, deduped as
`improve_workflow:v1:<target-surface>:<observation-fingerprint>` and
resurfaced past a dismissal watermark only on higher impact or two
newly-qualifying observations including a new session. See
`specs/taskmaster.md`'s "Workflow-improvement recommendations" section for
the full eligibility, kind-to-target mapping, and dismissal-watermark rules.

Exact recommendations remain deterministic audit units. After that pass, the
sidecar may run one bounded model rollup over currently proposed exact-family
snapshots: at most 32 families, three representative observations per family,
96 observations, eight source sessions per family, and 128 KiB input. The
model may return at most eight two-to-eight-family clusters with bounded title
and summary text plus one required `proposedChange` (summary, one to three
file targets, and a verification note); the sidecar rejects unknown,
duplicate, overlapping, or cross-target clusters. A parent uses the
stable `rollup:<sha256-hex>` identity over sorted member IDs, while generated
prose and `proposedChange` cannot alter evidence-derived counts or claims or
the identity. `proposedChange` is non-evidence: target paths are validated
against the workspace under the workspace lock, `sensitive` is sidecar-computed,
and the Fix with AI handoff places it inside the untrusted reference block. A
rollup validation failure discards the rollups section as a whole (no partial
rollup) while the rest of the combined response still applies, and the run
status records a rollup-degraded reason. See `specs/taskmaster.md` "Rollup proposed change" and
the ADR 0057 amendment. Exact recommendations remain available when the model
is unavailable.

The recommendation graph is recovered before reads are served. Parent/member
updates are staged and published through the fsynced manifest transaction
described above, so recovery produces either the complete old graph or the
complete new graph. The API exposes `rolled_up`, optional observation
`problemArea`, and `rollupMemberIds`, `rollupMemberDedupeKeys`,
`rollupGeneration`, `rolledUpBy`, and optional `proposedChange`; terminal parent/member history is kept
for audit while only active parents and unparented proposed exact families
appear in the normal actionable list.

## Proposed ordinary-child orchestration

[ADR 0077](../adr/0077-taskmaster-orchestrated-child-sessions.md) and the
[#610 scope alignment](../superpowers/specs/2026-10-04-taskmaster-orchestration-scope-design.md)
describe a proposed replacement for the confined master-runner architecture.
The existing coordinator records and store are data-only. The separate private
[`taskmaster/orchestration.rs`](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/taskmaster/orchestration.rs)
models [one research attempt](../superpowers/plans/2026-12-27-research-orchestrator.md)
from supplied evidence. Reservation consumes the slot. A result can end the
plan while the child is still running. Only an observed child end frees that
slot here. The decision model performs no I/O.

The [private trial](../superpowers/plans/2026-12-27-research-challenge.md)
under [ADR 0162](../adr/0162-one-file-research-qualification.md) checks
[one-file preparation](../adr/0174-one-file-preparation.md) before spawn.
It compares supplied ordinary lineage and hierarchy evidence against the
original assignment. Only a one-use handoff from the same trial can apply
the staged decision, and the grant must still be current. A lost reply
keeps the slot occupied. A lookup requires the current reader’s scope to
match the workspace, run, assignment and paired view. Under
[ADR 0176](../adr/0176-one-file-storage.md) a committed lookup also
checks the original manifest, lineage, records and charges against
independent expectations. The owner still supplies authority, original
projections and continuity of both stores. Missing proof leaves the
outcome unavailable. No lookup can issue a handoff.

The trial holds a disposable directory and its assigned file. It checks
the original running child before one read and checks the same file again
before accepting the
[first report](../validation/first-report-producer-contract.md#exact-first-report-request-and-acceptance-order).
The trial validates the complete canonical request against the assignment,
question, captured line and disclosed answer. It retains the request in
memory for exact retries by the running child. Event hints and snapshots
carry references. A separate authorized read pairs the verified 32 digits
with the original parent's current snapshot. Ordinary child exit retires
the child's retry data and can supply readiness for this read.

The [one-file result](../superpowers/plans/2026-12-27-research-challenge.md#private-implementation)
uses the complete canonical parent request. To report completion the parent
must return those digits as the summary for the current task version.
Acceptance replaces the trial's pending answer with the bounded request
for exact parent retries. Parent loss, workspace loss, a changed host
binding or run closure retires this record.

The trial derives a citation from the verified report for the original
parent's [research summary](../superpowers/specs/2026-11-15-research-completion-design.md#immutable-bounded-synthesis-proposed).
It accepts one summary of up to 8 KiB for that report, the completed plan
and the current input. Main reviews the selected text and exact finish
request together. A changed request, a review from another trial or a
stale run version cannot close the run. Only Main can recover the exact
finish receipt after closure. Finish preserves a live child's slot.
Tests supply the identities and authority. Neither component has a
production caller, issues grants, opens session storage or launches a child.

The private [ordinary research bridge](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/session_application/research_bridge.rs)
uses a test owner's reservation, linked worktree and disposable program.
It checks the reviewed Codex definition, prompt, pinned model, arguments
and direct executable path. Before saving the session and each time it
checks the launch generation, the bridge verifies the file's SHA-256
against the approval. It rejects empty files and files over 1 GiB and
checks the directory and file identities around the read. After waiting
for the workspace and session locks, it checks the name and file stamp
again before registering the child in either store. A failed binding
consumes the admission. These checks cannot establish which image
a future process loads or qualify a tool build for launch.

For the [retained-input trial](../validation/research-startup-components.md),
the bridge rebuilds the approved instructions and ordered source captures.
The complete startup, including automatic instructions and framing, must
fit in 256 KiB. The bridge checks the original session and runtime before
handing those bytes to a disposable peer. The peer hashes its own buffer
and replies on a channel used only for that attempt. The bridge releases
the assignment and generation only after a matching reply and a second
ownership check. Cancellation, timeout or a mismatch spends the admission.
Only tests can supply a peer. This checks delivery inside the sidecar.
Delivery to Codex and the separate one-file trial remain unqualified.

For retained inputs, the model requires verified delivery before recording
spawn intent. It checks the current grant, review, parent, plan, prepared
assignment and fresh launch generation at intent and again at start. The
bridge checks the workspace lease and original runtime at both steps.
Only a separate start observation from the same runtime can move the
child to running. Only tests can supply that observation. An interrupted
spawn holds the slot and blocks late success, reports, readiness and retry.

Before first publication or receipt replay, the retained-input model
rechecks the original running session, runtime, workspace and executable.
The bridge builds the [session body](../validation/first-report-outcome-inventory.md#first-submission-from-the-ordinary-child)
once at the confirmed start. Before counting a request or looking up a
receipt, it checks that the run's cancellation handle and the report
observation both belong to the original active waiter. Each decision
borrows the assignment, launch generation and body together. A proven
loss of the original session or lease retires that observation even
inside the same callback. A busy lock denies the check and allows a
later attempt. A current UI cancellation closes that waiter's report
path without releasing the child's slot. A stale cancellation leaves
the path open.

The [first-report cutoff](../validation/first-report-producer-contract.md#ordering-a-reserved-candidate-against-stop-and-cancellation)
applies to one staged in-memory outcome. Natural exit after reservation
allows that outcome to settle. If stop or cancellation wins the later
atomic decision, the bridge discards the report. Installation has its own
atomic step under the original runtime guards. If waiter or driver loss wins
that step, the bridge restores the previous run before releasing it. Only an
installed report can be replayed. The bridge checks delivery again before
returning a new or replayed receipt. Closure after installation
preserves the report and withholds the reply. Only tests attach the waiter
and follow a synthetic report through parent coordination and research-only
finish. Live authentication, durable publication and recovery remain separate.

The retained-input bridge and the separate one-file trial model
[collection by the original parent](../superpowers/specs/2026-10-04-orchestrator-preparation-design.md#automatic-event-delivery)
in memory. Each installed change advances the event cursor once. A rolled-back
report leaves no hint. An installed report emits one head reference even if
the child loses its reply. Replaying the receipt emits nothing. The last 256
hints carry counters, kinds and opaque references. A gap returns
`refresh_required` with the current run version and no partial history.
At the run or cursor limit, the last change remains readable and a wait
for another change returns `Exhausted`.

The owner supplies monotonic time and current identity evidence for each wait
and poll. One parent can have one pending wait for up to 30 seconds and start
up to 60 requests per rolling minute. Dropping the ticket releases the wait.
Closure or loss of authority withholds queued hints. The parent reads the
current run to obtain its cursor, readiness and committed report. A new result
requires that same owner's current read and the matching task version.
Completion also checks the report head and value. An authorized exact retry
returns the original receipt after versions advance. Tests supply these
observations. No native parent receives events or resumes through this model.

Both private paths apply separate [request limits](../superpowers/specs/2026-10-04-orchestrator-preparation-design.md#bounds-and-record-behavior)
using monotonic time supplied by the owner. Proposals, results and research
summaries share ten authenticated parent requests per run in a rolling
minute, including refusals and retries. Reads, waits and UI decisions
do not spend this allowance.

Each child has ten report requests per rolling minute. After checking
the current child, the model counts the attempt
before checking report fields, looking up a receipt or verifying the file.
An exact retry and a rejected report each use one request. Neither changes
the saved run. A full window rejects further reports without extending the
wait or blocking cancellation. This window belongs to one live attempt.
The model cannot recover it after restart or enforce an HTTP limit.

The private `taskmaster/orchestration/strategy.rs` model implements
[ADR 0163](../adr/0163-native-delegation.md) for offline planning. It selects
an ordinary session or a native subagent from supplied research requirements
and qualification evidence. Rechecking a selection can invalidate it but
cannot change its route. The ordinary trial remains separate. No production
caller supplies native qualifications or acts on a selection.

[ADR 0168](../adr/0168-native-research-adapter.md) assigns execution to
the harness and approval, capacity and result validation to Taskmaster.
It is accepted for offline qualification only. The
[adapter checks](../validation/native-controls.md#adapter-qualification)
leave both Codex and Claude ineligible for native research.

[ADR 0090](../adr/0090-workspace-hierarchy-sqlite-transactions.md) separately
records the accepted one-workspace SQLite/private-worker DELETE/EXTRA direction
for further hierarchy design and qualification only. Detailed storage contracts
and numerical limits remain proposed; enforcement evidence, producer agreement,
capability qualification and approved executable plans retain their gates.
This acceptance supplies no hierarchy runtime or migration.

Repository-family identity is accepted separately in [ADR 0080](../adr/0080-repository-identity-across-worktrees.md)
and its bounded sidecar registry substrate is implemented under [#810](https://github.com/Rambolarsen/orkworks/issues/810)
in `crates/orkworksd/src/repository_identity/` (macOS `apfs` and Linux `ext4`
qualified in [repository identity platform qualification](../validation/repository-identity-platforms.md);
Windows and unverified filesystems fail closed with `identity_unsupported`).
That registry supplements the path-only workspace history and lease in ADR
0060; it does not represent a workspace, peer instance, or permission. Each
future run must retain both repository-family and exact source-worktree
bindings. #810 adds no HTTP route, `AppState` wiring, or ordinary-child launch;
consumer integration remains gated on `#740`, `#741`, `#742`, and `#610`.

Children would reuse the parent's selected-workspace sidecar, metadata store
and ordinary PTY lifecycle, with approved worktree launch directories. There
are no child sidecars, extra selected workspaces or peer registries. Electron
main retains the existing UI authority, while the verified parent integration
receives a volatile run planning bearer. Only a separate server-held exact-plan
grant permits launch. Research completion revokes its grant and permits the
same parent to synthesize/propose execution; final execution or version-bound
UI research-only/decline-execution finish ends run authority.
All live prior-plan children and unattached reservations count toward the run
cap. Events are bounded hints; adapter proof of same-parent continuation is
required, and a live PTY alone is insufficient.

Allocation intent/reservations are durable before mutation/spawn. Turn readiness
and an explicit version-bound parent result coordinate declared dependencies;
they do not prove quality or user acceptance. Recovery never relaunches a child.
Parent end, workspace changes and sidecar replacement fence volatile authority;
exact UI resume and plan reapproval precede further launches. Children remain
manageable through ordinary controls and edits stay for manual integration.
The initial slice does not automate cleanup. Same-user API/environment replay
and ordinary host access remain limitations; native confinement and
crash-surviving orchestration process ownership are not claimed. ADR 0060's
independent-instance cleanup/replacement proof remains unchanged.

The [baseline handoff](../superpowers/plans/2026-09-26-taskmaster-orchestrated-child-sessions.md)
splits later work into reviewable units. Scope is accepted in PR #747;
component review and version-specific coding-tool permission/delivery/event evidence must pass
before scoped execution plans authorize code.

The source also carries dormant optional evaluation-revocation slots on ordinary
runtime/workspace records. Exact runtime snapshots close before kill or terminal
cleanup; a task-owned guard retains the cutoff across startup/driver cancellation,
and terminal Kill retains its originating attachment identity. Every production
slot is None, with no production attachment, authority-owner initialization,
source registration, claim/publication or storage activation. The
[close-only implementation plan](../superpowers/plans/2026-11-04-evaluation-lifecycle-close-plumbing.md)
records the synthetic integration evidence and remaining activation gates.

## Rust sidecar (`crates/orkworksd/src/`)

Single binary. Top-level modules:

- `main.rs` — Axum router, `AppState` / `SessionHandle` / `WorkspaceState` / `PeonState` / `RetentionConfig` struct definitions, `main()`, `health_check()`, `#[cfg(test)] pub(crate) mod test_support` (shared test helpers), and a slim `mod tests` covering route registration and core AppState invariants
- `http/` — HTTP handler submodules (`ErrorResponse` declared in `http/mod.rs`):
  - `harness_handlers.rs` — harness CRUD (`GET/POST /harnesses`, `PUT/DELETE /harnesses/:id`)
  - `integration_handlers.rs` — grouped and legacy integration HTTP adapters: strict mutation-body parsing, typed application calls, compatibility error mapping and serialization
  - `provider_handlers.rs` — provider query handlers (`GET /providers`, `GET /providers/:id/models`, `POST /settings/providers`, `POST /settings/providers/ollama/verify`) plus the Peon verification/apply adapters (`POST /settings/peon/provider/verify`, `POST /settings/peon/test-and-apply`, `GET /settings/peon/applied`). Stale-generation rejections on the verify and test-and-apply routes include the sidecar's current `currentGeneration` in the response body so the desktop transaction can resync and retry instead of staying locked out.
  - `retention_handlers.rs` — retention config handler (`POST /settings/retention`)
  - `session_handlers.rs` — session/workspace HTTP handlers (`POST /workspace`, `GET/POST /sessions`, `DELETE /sessions/:id`, `POST /sessions/:id/resume`, `POST /sessions/:id/harness-session`, etc.) and associated request/response types. `GET /sessions` is a thin blocking-task adapter over `session_projection.rs`. `POST /workspace` acquires the workspace's OS advisory lease before migration or reconciliation; a second sidecar receives `409 Conflict` and cannot mark the owner's sessions orphaned. The owning sidecar reconciles sessions orphaned by a previous daemon run via `metadata::reconcile_orphaned_session`: stale "running"/"creating" sessions are completed to `ended`, and sessions persisted mid-`ending` consume their `pendingTerminalStatus` as the final status so they cannot stay stuck in the ending phase.
  - `workflow_observation_handlers.rs` — the thin, capability-authenticated `POST /sessions/:id/workflow-observations` adapter (ADR 0042): bearer-token auth, the route's own 30-attempts/60s pre-persistence rate limit, `Idempotency-Key` validation, and fixed request-vocabulary enforcement, before mapping onto `workflow_observations::record_observation`. Merged into the router as its own sub-`Router` so `DefaultBodyLimit::max(8 KiB)` scopes to this route only.
- `taskmaster_handlers.rs` — recommendation list/detail/dismiss/accept/complete adapters. `accept` (ADR 0048) sends a user-approved generated fix prompt into a caller-specified, already-live session; it starts no session of its own and is not authorized by a reporting capability. `complete` derives the reporting session from `ORKWORKS_REPORT_TOKEN`; ordinary accepted completion retains its existing target and packet checks. The explicit indirect mode records verified eligible ordinary proposed work without terminal delivery, binding the active reporting session (ADR 0050 amendment). The separate privileged advice-v3 lifecycle inbox read projects one currentness/access-guarded snapshot and a bounded recent-history window; the actionable list used by Actions remains unchanged.
- `harness_integration_application.rs` — typed application seam for integration inspection, mutation, workspace listing, unreferenced cleanup and synchronous launch readiness. It coordinates existing adapters, probe/revalidation locks and prompt-authority snapshots without duplicating state. Inspection can demote stale authority; HTTP handlers own transport mapping. See [ADR 0030](../adr/0030-integration-lock-check-await-helper.md).
- `session_application.rs` — typed application seam for workspace opening, session lifecycle commands, attention and plan selection, and delete/forget workflows. It coordinates the existing `AppState` and runtime/metadata modules without owning a second session map; workspace opening retains the `WorkspaceLease` in `WorkspaceState` for the lifetime of the owner; `http/session_handlers.rs` remains responsible for request extraction, authorization, compatibility mapping, and serialization.
- `session_projection.rs` — stateful `GET /sessions` projection. It snapshots live and durable session state, performs capacity/provider write-back and cwd/Git/conflict enrichment, and serializes metadata/organization projection and capacity commit with workspace replacement under `AppState.projection_lock`. Pure capacity computation and settlement of immutable organization action-token cache misses run outside that fence; exact cached hits, authoritative record/runtime decisions and synchronous action admission retain their original ordering ([ADR 0102](../adr/0102-terminal-projection-input-fence.md)). The lock order is projection lock, workspace or sessions lock, then provider-manager internal locks. `input_fence_metrics.rs` records lock-free per-holder wait and hold timings (plus causal slow-wait attribution without extra lock nesting) for `AppState.projection_lock`, exposed read-only via desktop-authenticated `GET /diagnostics/input-fence`. It releases state locks before filesystem, process-cwd, or Git I/O. Its process-local Git-context cache lives in `AppState`, reuses results per resolved worktree root for five seconds from scan start, and retains at most 512 roots. Workspace adoption clears it; expired entries are pruned and a full cache evicts the oldest scan. The dedicated cache lock serializes misses without holding workspace or session locks. Session recommendations and worktree-conflict warnings are derived afresh on each full listing or negotiated enrichment pass from the newly enriched checkout root (effective CWD remains the non-Git fallback). Participant counts exclude archived/inactive sessions and unavailable Git context. Counting reuses the existing request-local root/context maps without additional repository discovery. Shared dirty-worktree advice takes precedence over linked-worktree isolation advice. `GET /sessions?archived=exclude` (#3401) removes archived rows after organization projection and before location capture, deferred token settlement, plan resolution and Git/document enrichment. The default listing and stream snapshots still include archived rows. Unknown `archived` values return 400. Electron main uses the filter when checking for live sessions before an update. The renderer still needs full history for Archived, Favorites and search pending bounded history work (#1245/#1246). `session_view.rs` remains pure and reusable for field derivation.
- `capacity_analysis.rs` — process-local capacity evidence cache, with one serialized analysis admission per application state. Overlapping listings wait outside all state locks, so ordinary contention does not become an HTTP 500 response (#1295). It shares immutable retained output, reuses unchanged line evidence by runtime/line revision and resolved capability fingerprint, and computes outside the input fence. Commit validates workspace lease/store ownership, runtime/control identity, capability fingerprint and capacity control revision; output-only counter growth preserves captured-prefix results and newer counters. Accepted input, hook clear and capacity transitions invalidate old evidence. Commit never waits on the per-runtime input-owner gate: busy sessions retain current capacity through delivery/bookkeeping. Metadata/organization retains its existing fenced ordering; session-list Git/cwd/document inspection runs outside the fence with current-input and workspace revalidation under the branch projection amendment. No history or observation-retention policy changes. See [ADR 0102](../adr/0102-terminal-projection-input-fence.md).
- `runtime/` — background-task and PTY submodules:
  - `observed_status.rs` — shared attention field operations and `ProcessTransition` decisions; `SessionApplication` owns application and persistence/live-mirror sequencing for ordinary hook/debug, idle and process-attention changes. Committed input retains its combined freshness/attention critical section. See [ADR 0027](../adr/0027-observed-status-attention-owning-module.md) and [transition observation windows](domain-entities.md#transition-ownership-and-observation-windows).
  - `terminal_status.rs` — bounded OSC 7501 parser with separate Codex and Antigravity profiles. Best-effort status uses existing transactional attention storage, preserves explicit attention, and supersedes hooks only after activation (ADRs 0093 and 0120). Antigravity launch qualification in `terminal_status_launch.rs` admits stable CLI releases `>= 1.5.16` on macOS arm64 with owner-accepted limited coverage; Peon preserves Antigravity attention while continuing summaries.
  - `codex_approval.rs` — pure bounded hook/native correlation reducer; effects carry runtime/identity/turn/input fences and require owner acknowledgement after successful persistence.
  - `codex_approval_application.rs` — private authenticated scalar callback and runtime-local attention ownership; atomic application checks use workspace→sessions lock order, and production clearing remains separately gated for unfenced JSON writers.
  - `codex_hook_report_relay/completion.rs` — dormant POSIX sender-ordered completion queue inside a private runtime relay directory. Publication and acknowledgement share one retained lock and atomic, synced queue state; in-flight/failure state cannot grant clear authority. No production stream is created or adopted after restart.
  - `codex_completion.rs` — dormant bounded hook-only completion tracker; only an exact serial invocation can produce a one-use proof to clear its acknowledged permission wait.
  - `codex_completion_application.rs` — dormant non-native application core; checks live and persisted attention ownership in the canonical storage lane. No production caller or qualified launch exists; activation requires the [approved completion gates](../superpowers/specs/2026-10-23-codex-hook-completion-mitigation-design.md).
  - `codex_native.rs` with `protocol.rs` and `launch.rs` — exact compatibility/argument eligibility, bounded authenticated passive WebSocket reads and owned server/TUI launch/cleanup. The shipping compatibility table remains empty pending live verification.
  - `peon_runtime.rs` — `peon_loop` (continuous Peon observation loop); idle sessions enter an in-memory hold and resume observation only after qualifying user input
  - `retention.rs` — `retention_cleanup_task`, `retention_cleanup_once`; `retention/sql.rs` for SQL workspaces
  - `claude_membership.rs` tracks a bounded set of agent digests and independent task presence for the [Claude job comparison](../adr/0164-claude-foreground-readiness.md). The prompt registry owns the live evidence and matches launch-scoped prompt digests against committed input at receipt. It cannot publish attention. For [qualified Claude development runs](harness-integration-contracts.md#try-native-claude-attention-in-development), SessionApplication publishes decisions through the current workspace writer. Peon supplies descriptions only.
  - `claude_jobs.rs` compares synthetic agent lifetimes and parent task snapshots in the [offline replay](../validation/claude-interactive-inventory.md#parent-and-delegated-work) and `claude_comparison.rs` tests. It has no production attention writer.
  - `claude_process.rs` samples the direct macOS child for [Claude clear diagnostics](harness-integration-contracts.md#claude-clear-comparison). The inventory probe in `claude_inventory/probe.rs` uses a signed, sandboxed image prepared by `privacy_authority/verified_claude.rs` for eligible clear pairs and [asynchronous Claude foreground comparisons](harness-integration-contracts.md#claude-delegated-work-comparison). The existing PTY waiter owns the lifetime marker and remains the only consumer of exit status.
  - `session_runtime.rs` — session-runtime-owned PTY/process startup, bounded PTY/persistence/control backpressure queues (including startup input buffering), output draining, replay state, attachment ownership, child wait/finalization. After direct-child exit, PTY output drains for a bounded grace; Unix polls a cancellable PTY descriptor, and Windows cancels a blocked ConPTY pipe read before releasing the reader. `start_session_runtime` generates a fresh workflow-observation reporting capability before spawning the child (ADR 0042), aborting startup on OS-randomness failure rather than spawning with no or a weak capability; `clear_ended_session_tracking` revokes it.
  - `terminal_http.rs` — `get_terminal_output`, `get_summary_log`, `session_terminal_handler` (WebSocket upgrade / attach entrypoint)
  - `terminal_runtime.rs` — env helpers (`terminal_env_overrides`, `session_env_overrides`, `should_forward_terminal_env`), `TerminalAction` dispatch, `set_session_status`, websocket attach/detach transport that continues observing client closure while a command is backpressured, and the process-local workflow-observation reporting-capability registry (`new_workflow_report_token`, `set_workflow_report_token`, `verify_workflow_report_token`, `workflow_report_session_for_token`, `record_report_attempt`) backing `ORKWORKS_REPORT_TOKEN` (ADR 0042)
    Input sensitivity captures immutable references before preparation, computes outside application locks and caches by exact output revision/runtime generation. Observations larger than 64 KiB or changed before enqueue fail closed for input-derived metadata; terminal bytes keep the existing delivery authority. Normal stable observations use the same password detection. Classification never moves to echoed output after delivery.
- `git.rs` — git2-based context detection (repo root, branch, dirty check and recursive changed-file count including untracked files while excluding ignored files), run against each session's *effective* cwd (see `procfs.rs` and `session_view::resolve_effective_cwds`). A single tree-to-workdir diff with index data produces optional API-only `lineChanges` totals against `HEAD`, including staged/unstaged changes and non-ignored new files, with an empty-tree baseline only for unborn HEAD. Binary files contribute no line totals; failures omit statistics. A failed status scan uses the unavailable-context path rather than clean/zero defaults; a line-statistics failure alone preserves successfully inspected status and file counts. Session listings reuse this context per discovered worktree root, including different subdirectories, and reuse the bounded five-second projection cache across listings. New-session admission still performs a fresh scan. Session creation scans on a blocking worker before admission, reusing that snapshot for its response and durable Git fields when the workspace path matches. A changed persistence workspace is scanned outside the workspace lock and revalidated before registration; canceling a pending scan admits no session. In default builds, live context scans run in the same sidecar executable's private `--git-context-scan` mode, dispatched before runtime/logging/workspace startup. The parent bounds each worker to five seconds and 64 KiB of result output, and terminates/reaps it on timeout or failure; there is no shell or coding-harness launch. This allows a blocked libgit2 control-file read (including root/nested `.gitignore` or `.gitattributes` FIFOs) to return unavailable Git facts and an explanatory recommendation instead of holding session projection indefinitely. A later scan can recover after the control file is repaired. The Changes viewer retains its separate bounded in-process reader.
  The [opt-in macOS qualification build](../adr/0155-git-scanner.md)
  uses the standalone Git scanner and rejects that private mode in the
  parent. It checks the file digest and the [suspended process identity](../adr/0156-scanner-identity.md)
  against separate build-time pins before resuming the child. It returns
  unavailable Git context on verification failure. The standard release
  does not select this build.
- `repository_identity/` — dormant crate-internal local Git repository identity substrate (`mod.rs`, `platform.rs`, `records.rs`, `discovery.rs`, `store.rs`) implementing [ADR 0080](../adr/0080-repository-identity-across-worktrees.md) (#810). Provides strict v1 records and canonical binding digests, explicit-CWD `git2` worktree discovery with bounded administrative-link verification, handle-backed macOS `apfs` / Linux `ext4` directory-object identity (Windows and unverified filesystems fail closed with `identity_unsupported`), and a bounded installation-local registry (`~/.orkworks/repository-identities/v1/registry.json` + retained `registry.lock`, 1,024 records / 8 MiB / 8 KiB limits, enrollment gated on `ElectronRunPreparationEnrollmentAuthority`). Not constructed in `AppState` and exposes no HTTP routes until `#610` consumer integration.
- `harness.rs` — neutral command and resume types plus `definition`, `registry`, `store`, `integration`, and `integrations` submodules. The versioned built-in resource and v3 user document resolve once into an immutable `ResolvedHarnessRegistry`; each runtime operation captures one snapshot. The document stores declarative custom definitions, sparse built-in patches, and a sidecar-owned compatibility-profile map. Definitions can be `retired`: they remain resolvable for historical sessions and settings, but are excluded from new-session selection and launch. `definition` owns the strict 256 KiB editable schema, duplicate-key rejection, field-path diagnostics, and compiled-binding exclusion. `integration` supplies canonical workspace confinement, component-by-component no-follow parent creation, Git-local-only checks, optimistic revision-checked configuration transactions, and the cross-platform publication helper; `integrations` is the closed compiled-handler dispatch boundary. Definitions declare launch, resume, model, Peon, capacity, signal, integration, and voice capabilities without adapter code paths. Windows uses target-only `windows-sys`: `ReplaceFileW` for an expected existing target and non-replacing `MoveFileExW` for an expected new target. The final check remains best-effort optimistic concurrency, not a portable CAS guarantee.
- `metadata/session_transactions/plain_input.rs` — narrowly eligible plain accepted-input JSON publication on adopted leased Unix stores: exact directory-bound stage/file sync/replacement under existing guards, private owned-directory sync receipt completed by the original terminal input owner outside shared guards. Ineligible paths use the original synchronous transaction. See [ADR 0075](../adr/0075-responsive-pty-input-delivery.md).
- `metadata.rs` — reads/writes session, workspace, and event files under the global metadata root (`~/.orkworks/workspaces/<hash>/`). Raw `events/<id>.terminal` replay is trimmed on append to the newest 1,000 lines and 1 MiB; existing oversized dormant files remain unchanged until append. The PTY's last known `cols`/`rows` is persisted authoritatively at the terminal-status transition and best-effort after a successful live resize when the requested grid differs from the known durable grid (including a successful same-size resize when the grid is not yet durable; writes serialize through `TERMINAL_SIZE_WRITE_LOCK`, and live-resize writes back off during `ending`/`ended`). It is cleared on resume, so dead-session replay renders at the recorded grid instead of fit-to-container; see [ADR 0046](../adr/0046-live-resize-persistence-for-terminal-size-sidecar.md). Accepted Peon inference and attention reports preserve exact summaries as durable NDJSON checkpoints with accepted provenance, omitting only whitespace summaries and exact consecutive duplicates. See [ADR 0024](../adr/0024-bounded-terminal-replay-durable-summary-checkpoints.md). [ADR 0126](../adr/0126-preserve-activity-history.md) keeps the event-file history alongside the current-summary snapshot.
- `migration.rs` — best-effort copy of legacy `<workspace>/.orkworks/` data into the global store, skipped when global sessions already have entries. Directory-creation and file-copy warnings identify the operation and I/O error kind. Source files remain intact. Warnings do not add recovery or change the existing partial-copy/skip policy.
- `peon.rs` — observer config, ring buffer, in-memory observation state, prompt building, inference parsing/validation, timer-based idle detection (`PEON_IDLE_TIMEOUT`, default 15s), summary normalization (strips "User is/wants/typed" prefixes), and usage-limit detection from terminal output. The source-priority overwrite ladder itself lives in one place: `metadata.rs`'s `source_priority` module (see [ADR 0005](../adr/0005-metadata-source-priority.md) and its 2026-09-03 amendment), which both the Peon merge and the attention merge consult.
- `procfs.rs` — `live_cwds(pids)`: cross-platform (Linux/macOS/Windows) batched probe for running processes' current working directories in one `sysinfo` scan. Backs the pid-probe tier of live session git-context tracking (issue #241, [ADR 0031](../adr/0031-live-session-cwd-via-sysinfo-probe.md)); pids that are gone, denied, or unsupported are simply absent from the result and callers fall back further down the chain. Only actually tracks bare shell sessions — see `resolve_effective_cwds` below for why command-template harness sessions need [ADR 0032](../adr/0032-harness-reported-cwd-via-hook-payload.md)'s harness-reported cwd instead.
- `providers.rs` — provider definitions, applied-settings store, persisted runtime state, fallback runner (`run_inference` skips disabled/capped providers in fallback order), and model listing. `builtin_provider_registry()` contains only ollama (HTTP-based, no harness). Harness-backed provider definitions are projected from the captured resolved registry, so Peon configuration remains with its harness definition rather than being duplicated. `ProcessRunner` starts harness providers through plain `Command::spawn()` with piped stdin/stdout/stderr; it has no Unix fork-time callback, setsid operation, or inherited-file-descriptor sweep. This module still carries the historical `Provider*` names, but today it is modeling the Peon inference tool registry rather than the user-facing coding-tool selector. It exposes `GET /providers` for live runtime state, `GET /providers/:id/models` for available models, and `POST /settings/providers` for durable settings application. The session Peon loop routes through `ProviderManager::run_inference`. Per-provider peon model is configured in Settings.
- `session_types.rs` — `SessionInfo` struct, lifecycle and attention enums, and the renderer-facing session contract
- `session_view.rs` — lifecycle-aware session projection, connectivity and terminal-outcome derivation, conflict detection, and resume-option derivation. `resolve_effective_cwds` centralizes the explicit task-worktree binding → harness-reported → pid-probed → launch-cwd fallback chain (ADR 0032 → ADR 0031 → launch `cwd`) so Git enrichment follows the selected effective location; conflict warnings group the freshly projected worktree roots, keeping nested repositories and distinct worktrees separate.
- `workflow_observations.rs` — durable, bounded `WorkflowObservation` recording (ADR 0042): validation, idempotency (15-minute replay window via tombstones), sequencing, per-session (1,000 records/2 MiB) and per-workspace (10,000 records) bounds, and a live 60-accepted/session/minute rate cap. Public surface: `open`, `record_observation`, `workspace_observations`, `delete_session_observations`, `diagnostics`. Callers never see file paths or on-disk formats.
- `taskmaster/` — canonical passive recommendation contract, deterministic workflow-improvement evaluator, five-second generation-debounced refresh, and atomic recommendation persistence with dismissal watermarks and orphan/session cleanup.
- `workspace_runtime.rs` — `iso_now`, `orkworks_global_dir` (workspace path hashing to global store location)

For the current Rust domain model itself, see [domain-entities.md](domain-entities.md).

Live terminal attachment replays the newest 256 PTY output chunks. As older
chunks leave that window, `runtime/terminal_replay_modes.rs` retains a bounded
checkpoint of screen-buffer and interaction modes. The first replay chunk
restores that checkpoint before its original bytes, preserving alternate-screen
wheel routing, mouse protocol/encoding, keyboard, focus and bracketed-paste
modes after renderer reload. Partial control sequences retain parser context;
retained mode changes and resets still execute in their original order. This
does not reconstruct evicted screen contents or scrollback, and it does not
persist PTYs or checkpoints across a sidecar restart.

On a lag signal or a live cursor jump, the sidecar catches up from the same
runtime's retained replay window before resuming live output. If the oldest
retained cursor has passed the attachment's next expected cursor, the sidecar
sends the missing range and checkpoint in a control frame before the retained
bytes. The renderer displays a notice and resets xterm before applying the
checkpoint. Saved history remains available through historical replay.
[ADR 0121](../adr/0121-live-terminal-output-recovery.md) defines the ordering and write deadline.

Delayed terminal-status transitions preserve durable `ended` metadata even
while the same live runtime remains `ending`: finalization writes metadata
before updating the live handle, so that interval must not reopen the record.
Read-side lifecycle reconciliation remains necessary, while resume admission
rejects an ending handle. Idle candidates carry their selected runtime generation;
the application rechecks live and persisted lifecycle plus live authority under
its existing locks, so a stale sweep cannot mark a terminal or replacement
runtime idle. Failed finalization writes preserve `ending` and can be retried
through the same operation once storage recovers; no automatic retry is implied.

The runtime's final persistence now runs on a retained blocking job. For an
existing record, that owner confirms the final replay grid before committing
ended metadata, then appends the status event and publishes to its original
workspace/reader and runtime/control/creation/harness context captured before
blocking-job dispatch. A replay failure
leaves the existing record ending. Private per-stage results distinguish absent
storage, failed writes, committed metadata with a failed event append, and
committed results detached from live publication. Missing storage still permits
known physical-runtime completion without claiming a record/event commit. Event
failure is logged as a partial result and is not blindly retried; these files
are not one atomic transaction. The legacy JSON owner still holds shared guards
around file I/O, so this does not complete async storage routing. See the
[ordering evidence](../validation/session-store-adapter.md#legacy-ending-history-ordering).

PTY input runs as one sequential blocking-pool write at a time, while the
session driver continues draining output and observing the independent stop
channel. Input and resize remain ordered in the bounded queue. A command
rejected during runtime exit switches the attachment to output-only draining: queued and
new commands are discarded while trailing output and the runtime's final
`Ended` or `Error` event continue to reach the renderer. Stopping rejects
queued input and signals in-flight cancellation; the native writer retains its
acknowledgement until it actually returns, because async cancellation cannot
abort a blocking OS write. Taskmaster delivery finalization retains its
reservation even if the HTTP request is canceled and checks the original
workspace path and advisory lease before updating its store. Same-workspace
reopens retain that lease; a genuinely replaced lease rejects late finalization.
Approval captures the target runtime sender and generation. A bounded per-runtime
input owner serializes preparation, delivery and bookkeeping across terminal
attachments and approved requests. It reserves channel capacity before running
preparation and enqueue in one fenced blocking-pool job, then records the
writer's result in a second job. Caller cancellation detaches the waiter;
completion and reset cleanup retain ownership. Two owner slots bound active
and waiting requests; excess terminal input uses the existing dropped-input
notice. Both jobs share the projection gate with resume admission, so an old
approval or terminal attachment cannot apply input effects to a replacement
runtime. Existing delayed reset retries likewise offload and revalidate the
captured runtime before metadata effects. See [ADR 0075](../adr/0075-responsive-pty-input-delivery.md).

The blocking input writer now produces a fixed-size direct byte/flush outcome
and returns it beside its original writer through the existing task join. The
coarse acknowledgement is projected from that outcome: a full write remains Ok
even if flush fails; no-effect/partial/unknown remains Err. The driver observes
return separately and currently discards the direct outcome. Submission accounting
remains unwired; panic or driver loss can still lose local facts. This is no
application-retained completion, native-profile or maintenance proof. See the
[accepted writer slice](../superpowers/specs/2026-11-09-terminal-writer-outcomes-design.md).

The source also includes a private optional [retained reporting bridge](../superpowers/specs/2026-11-09-retained-writer-transfer-design.md).
Its fixed monotonic byte checkpoint is separate from immutable terminal input,
preserving known prefixes/full bytes before flush. Unique validated writer/return
reporters follow the existing worker and its own awaited join; report failures
remain separate from byte truth. Rejected start returns its consumed inputs,
and early Drop/panic leaves protected loss rather than fabricated completion.
Every production start still has reporting absent; there is no production Owner
factory, application result reader, original root/resource/profile integration
or maintenance activation. The newest native-return-to-checkpoint count and
actual physical-resource ownership can still be unknown.

A private [original-scope attachment](../superpowers/specs/2026-11-09-original-input-scope-design.md)
now captures the actual strong workspace lease and exact session/runtime/channel
intent through an application adapter. Explicit finite reservations follow
capture, rejected owned inputs and the existing Entry/Core. Existing reporters
retain that same Core through the optional writer/join; known-safe retirement
removes the Entry before dropping scope resources outside the accounting mutex.
Capture validates the original target under existing projection/workspace/session
fences and refuses missing leases or stale identities. The adapter has no
production callers. This is offline lease/handle lifetime evidence, not a complete
native RootKey, application coordinator/phase/graph integration, physical/resource
profile, maintenance or restore result. Last-reference destruction is not proof
of physical completion.

A private [finite input coordinator](../superpowers/plans/2026-11-09-private-input-coordinator.md)
now retains routes, declared job charges and fixed continuation state in that
same Core/Entry. Job admission and Closing share the transition mutex. Unique job
and slot handles enforce at-most-once local admission and the original deadline;
claim/notification/final-claim slots are distinct. Retained admission bits let the
optional writer reject an unadmitted/no-effect dispatch while allowing the same
already admitted operation to report after deadline or job/ticket loss.
Lost/failed/unknown work and an
unfulfilled committed graph reservation retain protection and capacity. Removed
route handles remain charged until Drop, with scope resources released outside
the mutex. Actual optional writer/join checks keep real preparation/bookkeeping
pending. Production registration/Open and absent-producer completion adapters do
not exist; fixture registration/results are test-only. These local quotas and
transitions are not a complete production/native/resource/readiness profile.


The shared provider process runner owns a Windows Job object per invocation
(`process_job.rs`, re-exported by `providers/windows_process.rs`). It assigns the suspended child before resuming
execution, preventing descendants from escaping timeout cleanup. Termination
and pipe joins have bounded waits; external `taskkill` is unnecessary. Unix
continues using an owned process group. See the 2026-09-12 amendment to
[ADR 0055](../adr/0055-json-taskmaster-inference-adapters.md); native Windows
desktop verification remains tracked by #525.

### Short probe runtime

`probe_process.rs` owns the bounded discovery-probe service and one reaper.
It retains the original direct child and permit through cleanup/reaping, uses
asynchronous pipe reads, and never sends a delayed Unix group signal after
reaping its leader. The shared Windows Job primitive preserves provider setup
semantics. Main's termination-signal branch closes probe admission and drains
cleanup for at most one second before runtime exit; ordinary process crash
recovery/adoption remains outside this owner. Caller compatibility and practical
escape limits are in the [harness contract](harness-integration-contracts.md#short-discovery-probe-ownership).

### Coding tool quota reads

The renderer requests `POST /harnesses/usage/refresh` through the authenticated
sidecar client. The sidecar checks enabled coding tools whose launch command
matches their supported CLI (`codex`, `agy`, `copilot`, or built-in `claude` /
an absolute `claude-code` executable path override) and
captures the workspace adoption identity, enabled-tools revision, and harness
document revision. It rechecks those bindings before publishing the result.

For Codex on Unix and Windows, the sidecar uses the tool's existing managed
sign-in through a short-lived App Server on private stdio without pinning an
exact CLI version.
It validates the active ChatGPT login and billing workspace before and after
reading rate limits. For Antigravity CLI, the sidecar runs `agy usage --json`
in a private temporary directory under bounded `probe_process` ownership and
validates the structured JSON response. For GitHub Copilot CLI on Unix and
Windows, the sidecar runs a short-lived `copilot --headless --stdio` JSON-RPC exchange with
logging disabled and ambient token env vars cleared, binding a unique native
GitHub account via `account.list` when supported before and after
`account.getQuota`. On Windows both exchanges use overlapped stdio pipes and
a suspended child assigned to an invocation-owned Job before resume. For Claude
Code, the owned `statusLine` command in `.claude/settings.local.json`
(installed whenever `.claude/settings.local.json` itself has no foreign
`statusLine`) passively forwards validated `rate_limits` (`five_hour` /
`seven_day`) to `POST /sessions/:id/rate-limits`, held in memory and persisted
privately in workspace metadata (`claude-quota.json`) bound to the workspace
and a SHA-256 digest of the configured launch command, returned by
`/harnesses/usage/refresh` with expired windows filtered out (removing the file
once all windows expire), and
chains the original stdin payload to any custom `statusLine` in project
`.claude/settings.json` or user `${CLAUDE_CONFIG_DIR:-~/.claude}/settings.json`
with OrkWorks auth tokens stripped. Enabled probes run concurrently. The response exposes only validated quota windows,
the time of observation, and a stale flag for retained Codex and Copilot
readings. See the [account quota contract](harness-integration-contracts.md#coding-tool-account-quota).
The sidecar keeps at most one previous verified reading per eligible tool
for the last workspace/configuration scope, with an opaque process-local
comparison key. Only an explicit RPC internal error with matching pre/post
account proof and executable identity can reuse it. Unknown or changed scope
and cancelled or conflicting probes discard the previous reading. The
Settings component accepts a stale result only when this mounted panel
already displayed that exact reading; a failed HTTP/IPC request clears the
panel and a workspace or configuration change remounts it. The route does
not update session-level capacity or Taskmaster selection.

## Fixed desktop shell

`ApplicationShell` owns fixed React/CSS Grid regions: Sessions, one central
Terminal, Review or temporary utility page, and at most one inspector.
Recommendations and Skills use the central utility page at every width, without an
inspector or pin control; Back restores the underlying view and its invoker.
Both remain transient presentation state; Recommendations follows [ADR 0084](../adr/0084-recommendations-main-view.md). Dockview is
removed under [ADR 0082](../adr/0082-react-grid-desktop-shell.md), which supersedes
the library choice in [ADR 0078](../adr/0078-fixed-desktop-shell-and-central-navigation.md).
Pointer and keyboard separators resize bounded regions. At medium widths a
utility replaces the central content; compact widths show one page at a time.
Navigation preserves selected-session identity and restores focus to the invoker
when a temporary page closes. Review opens from the selected session's Details,
the content header or the View menu, with an explicit return to that session's
Terminal/history. Return restores an available document invoker, otherwise
terminal focus. Review and Details share one in-flight independent-review request
per session and workspace generation. Validated document bytes remain in renderer
memory with a content digest and workspace/session binding; refresh replaces that snapshot and
clears stale content on failure. Opening, refreshing, closing and restoring Review
never submit a prompt; only Request independent review does. Saved Review
presentation is revalidated through Electron before restoration. Refresh/Retry
and no-op Terminal commands leave navigation recency unchanged. Unreadable
navigation memory surfaces a diagnostic and the existing Electron-confirmed rebuild path; cancelled recovery
preserves the record. Gated Workflow navigation remains a separate delivery slice.

Details presents a compact session menu for Plan, Changes, and Activity without
repeating the selected-session summary. Plan and Changes use their existing
central views. Activity opens a checkpoint subpage inside the inspector with
an explicit Back control and focus return. Session info starts collapsed and
contains the title editor, metadata, Git facts, source/confidence and diagnostics.
Independent review remains an explicit action there; available resume controls
and actionable recovery warnings remain outside the disclosure. Changing the
visible subject resets the activity subpage and disclosure.

Actions (#805) uses the same inspector or temporary page. It groups canonical
live session attention before the existing ordered workspace recommendations,
with source labels and separate required-session-attention and recommendation
counts in the central toolbar even when Sessions and the inspector are hidden.
Remembered attention stays historical; usage-limit status remains on session
list and detail surfaces. The unfinished Capacity destination is removed; the
standalone dashboard is deferred in the MVP specification.
The current API has no live Done/Stale values, so Actions does not infer them
from ended history or inactivity. Session polling reports availability, and a
workspace/generation-fenced recommendation poll labels partial, loading and
unavailable data instead of inventing zero counts. Show next action focuses the
first current row without selection, unread acknowledgement or execution.
Inspection survives responsive host changes; changed/removed subjects lose
current details and show an unavailable explanation. Open terminal/history and
Open recommendation are separately labeled explicit navigation commands.

`TerminalPanel` hosts the active live PTY through `CenterPanel` and xterm.js.
The renderer terminal registry keeps that runtime and its WebSocket draining
when responsive navigation detaches the terminal DOM. Returning reattaches the
same runtime. Sidecar PTY lifetime remains independent of renderer attachment.
Inactive sessions need no renderer attachment to keep their PTYs running.

Electron owns bounded installation shell preferences and canonical-workspace
navigation memory. The renderer hydrates preferences without writing defaults,
debounces resize saves, and serializes reset before subsequent saves. Legacy
`layout.json` remains untouched and is not restored by the new shell. The native
View menu, sidebar navigation and context header route through the same shell commands.

The fixed sidebar places workspace switch, New session, Recommendations and Skills
above independently scrolling session history, with Settings and
connection status anchored below. A compact header above the central content
shows the selected session, Details, and a prominent Resume session action for
an ended session with an available resume option while connected. Resume is a
split button: the main action selects the preferred available strategy and the
arrow opens explicit choices. The shared header/Details chooser confirms every
non-exact choice in a modal warning before dispatch. Cancel is initially focused.
The selected strategy travels through the controller to `POST /sessions/:id/resume`
as an optional `{ strategy }` body. Bodyless legacy callers retain default
selection; supplied choices are revalidated and never silently substituted.
Only exact resume may carry the prior native ID into command interpolation or
seed a new prompt-authority generation. Non-exact resume uses the existing
fresh-launch first-binding behavior and clears stale native-ID provenance;
pre-spawn cancellation restores the original metadata snapshot, including
native-ID provenance. Codex remains exact-only. When the
sidebar is collapsed at medium and wide widths, an icon-only navigation rail
retains New session, Recommendations, Skills and Settings, and an expand
button restores its saved width using the existing visibility preference.
Compact widths omit the rail and retain the temporary Sessions page. The
central Workspace menu keeps workspace switching and the full sidebar controls
reachable whenever session history is hidden.
The titlebar retains the product name
and native window dragging/controls; active-workspace history warnings remain
visible there even when the sidebar is hidden. The no-workspace picker displays
connection progress and recovery diagnostics above the shell. At short logical
heights, the sidebar itself scrolls so workspace actions and Settings stay
reachable alongside the independently scrolling history list.
On Windows, Electron uses a hidden title bar with native window controls overlaid
on the 38px app header; CSS reserves the controls area. The application menu is
auto-hidden and remains accessible with Alt. macOS and Linux retain their chrome.

Session details retain read-only coding-tool, provider, model, and provider-state
fields, with session IDs and Peon diagnostics behind debug settings. Session
sorting and attention routing remain lifecycle-aware: only alive sessions receive
live attention, while dead sessions remain historical context.

PTY handles text I/O; native harness voice bypasses PTY entirely. Source behavior
here does not establish availability in published installers. See the
[accepted shell design](../superpowers/specs/2026-10-05-application-shell-navigation-design.md)
for the complete target and remaining accessibility/platform evidence gates.

## Update triggers

Update this file when:

- A new module is added to or removed from `crates/orkworksd/src/`
- `electron/preload.ts` exposes new or removed `window.orkworks` methods
- `apps/desktop/src/api.ts` adds or removes endpoints
- Port-discovery mechanism changes in `electron/main.ts`
- Panel layout changes (new panels, library swap)
- A major npm or Cargo dependency is added or removed

## Session organization

The accepted [archive design](../superpowers/specs/2026-10-18-session-archive.md),
[staged retention and favorites design](../superpowers/specs/2026-11-28-auto-archive-favorites-retention-design.md),
[ADR 0088](../adr/0088-session-archive-state.md), and
[ADR 0124](../adr/0124-staged-session-retention-and-favorites.md) define
Active, Closed, and Archived as organization states plus an orthogonal
`favorited` flag, independently of runtime status and attention. The sidecar
owns bounded identity-bound `session-state/<id>.json` (`version: 2`) records.
Missing legacy records derive Active or Closed; valid `version: 1` `archived`
records auto-promote on read to `favorited: true` with `archivedAt = changedAt`;
unreadable or unknown-version state disables mutations and protects retention.
Active Archive and Delete close the exact captured runtime and await cleanup
plus persisted ending first. Restore returns to Closed and stamps `restoredAt`.
Staged retention is fail-closed until Electron pushes v2 retention settings
(`autoArchiveAfterDays`, `autoArchiveActiveSessions`, `deleteArchivedAfterDays`),
auto-archiving inactive Closed sessions and (after an in-memory advance warning
with sleep-safe deadline renewal) idle Active sessions, then deleting aged
non-favorited Archived sessions unless protected by a non-removed managed
worktree. Archive and Restore preserve activity timestamps and native tool
identity. This is OrkWorks organization only; native archive synchronization is
outside this increment.

Archive publication syncs the staged file and, on Unix, the metadata parent and
state directory entries before success. Windows publishes through a same-directory
write-through replacement. A durability barrier failure is returned to the caller;
it cannot be reported as a successful archive decision.

## Repository agent-readiness implementation

Owner-approved [readiness scoring](../../specs/repository-agent-readiness.md) is
implemented separately from the one-improvement workflow assessment.
`taskmaster/readiness.rs` owns the manual two-call scheduler and input fences;
`readiness_model.rs` owns strict scoring/discovery decoding;
`readiness_rubric.rs` validates the complete signed fourteen-concept descriptor;
`readiness_store.rs` owns capped atomic snapshots, attempt recovery and redaction.
The shared safe collector has an explicit readiness purpose/version while
legacy workflow manifests retain their existing representation.
Assessment failures retain fixed provider/validation categories without raw model
output or provider diagnostics. Readiness adds the failed stage to its existing
error code; Recommendations renders only known local descriptions and keeps
legacy generic failures readable. Changed-input attempts are interrupted, and
failed reruns preserve previously completed snapshots.

Authenticated empty-body `POST /taskmaster/assess-readiness` admits a manual run;
`GET /taskmaster/readiness` projects only the selected workspace's local history
and fixed progress. The existing inference transport/trust, shared analysis
lease and context restrictions apply; no recommendations or repository commands
are generated. Sidecar-computed totals require all fourteen validated ratings.
The renderer compares compatible saved snapshots and never treats a partial
assessment as an overall number. Settings narrowing removes affected historical
scores and evidence, including unopened workspaces, through the existing policy
reconciliation owner.

Runtime eligibility still requires the complete reviewed signed format-2 Brain
rubric, generated starter proof and selected-model quality evidence. These
dependencies remain pending under [#1063](https://github.com/Rambolarsen/orkworks/issues/1063)
and [Brain PR #127](https://github.com/Rambolarsen/brain/pull/127); source wiring
does not establish released-installer availability. See
[ADR 0095](../adr/0095-repository-agent-readiness-history.md).


### Combined readiness and workflow suggestion

[ADR 0096](../adr/0096-readiness-workflow-suggestions.md) adds authenticated,
empty-body `POST /taskmaster/assess-and-suggest`. The readiness owner keeps the
installation-wide analysis lease through scoring and a fresh workflow assessment;
`assessment::run_fresh_under_lease` reuses existing current-input checks and
recommendation publication. Standalone scoring remains independent. The combined
ceiling is four calls, with no retries or wider per-stage evidence allowance.

`taskmaster/readiness_suggestions.rs` owns an atomic, source-free 8-KiB
`readiness-suggestion-run.json` with exact child and recommendation IDs. Existing
readiness history and workflow report formats are unchanged. Recovery reconciles
children first, then the parent, without replaying inference. A failed suggestion
preserves its committed score. Readiness status projects the exact linked
no-proposal report through existing current-input/access checks; standalone scores
do not inherit prior combined results. Fix with AI retains its explicit approval.

Collector version 3 prioritizes current documentation in bounded traversal and
catalog selection before large generic skill trees. Version-2 manifests remain
valid for historical display, but cannot restore as current version-3 inputs.
This changes evidence selection, not privacy permissions or collector bounds.

## Captured workflow evidence files

The older source-only ending evidence helper composes `with_workflow_evidence`
before inference; the explicit SQL final-scan runner now uses the qualified
original capture described below. It retains the exact shared workflow store and a session/creation
permit, registering outside application guards and revalidating original
SQLite/runtime ownership. Evidence batches use the existing session lane and
a separate bounded application-wide file-job budget shared with captured replay
cleanup. Record/delete serialize
through the same store mutex; deletion revokes old permits even on removal
failure. File admission races cancellation/expiry atomically, and admitted jobs
retain the original lease, lane and definitive receipts after caller cancellation.
Workflow content, sequence, idempotency and file format remain outside SQLite.
See the [approved design](../superpowers/specs/2026-11-04-ending-workflow-evidence.md)
and [validation boundary](../validation/session-store-adapter.md#captured-workflow-evidence).
Production JSON routing and legacy recording/deletion locking remain unchanged;
the explicit SQL final-scan composition is qualified separately below, while
production selection and complete SQL deletion remain gated.

## SQL final-scan runtime composition

The runtime's `final_scan` module captures the original SQL ending/evidence owner
before provider waits and composes provider metadata, workflow evidence and
history completion with separate typed results. It checks the captured owner for
output and authoritative SQL fallback, preserves inference/fallback precedence,
and never uses legacy JSON to recover SQL failures. Independent partial failures
remain observable; cancellation retains admitted stage work without admitting
later stages automatically. Both runtime entries share one runner; the normal
entry explicitly selects JSON and the SQL entry remains source-only. JSON scan
decision/file effects stay together on a blocking job with legacy guard ownership.
See the [runtime composition evidence](../validation/session-store-adapter.md#sql-final-scan-runtime-composition).
No physical cleanup, close-first SQL Archive/Delete, migration, activation or
measured responsiveness qualification follows from this composition alone.


## Captured SQL close-first organization

In a SQL workspace, `sql_actions.rs` answers the session action, forget and
remove-worktree routes with the rules and messages of `session_actions.rs`. It checks
the action token against a captured view of the saved organization, then uses the
owner below. JSON workspaces are unchanged.

The SQL organization owner composes the existing action reservation,
physical `runtime_closed` predicate and bounded worker execution grant. An exact
transactional organization read and immutable typed view preserve original
workspace/reader/creation/runtime/control authority before any stop signal. Active
Archive retains the ordinary captured-stop facade: close the exact optional
evaluation carrier off all application guards, then revalidate the original owner
before signaling its captured sender. The retained blocking close job keeps the
action reservation/lease through cancellation; it cannot signal a replacement or
proceed to SQL after its caller disappears. All production carriers remain None.
Archive leaves the SQL lane free while the exact runtime finalizes and releases
PID/control/attachment/resume ownership. Queued SQL rechecks closure and authority;
its existing transaction checks canonical finalization and organization revision.

The prepared organization receipt retains lane, lease, action reservation and
budget through definitive completion and original-owner view invalidation.
Pre-grant cancellation prevents the organization write; admitted cancellation
retains completion and stale publication is committed-detached. No JSON mirror or
production selector is introduced. Archive and Delete first try the clean-only removal
of a managed worktree and save what became of it. Close stops the session and waits
until its ending is saved. `runtime/retention/sql.rs` runs
automatic archive, cleanup and the evidence trim there. The store pages the sessions
that look expired, each is then decided from its own record, and the archive or
delete takes the same steps as one that the user asks for. See the
[organization boundary evidence](../validation/session-store-adapter.md#captured-sql-close-first-organization).


The private SQLite worker also provides bounded deletion-job discovery and exact
selected tombstone reads. Store-bound keyset continuation survives job completion;
new passes discover insertions behind the cursor. These reads return coherent
persisted identity/progress without granting external cleanup authority. Normal
session reads keep tombstones hidden, and inconsistent jobs fail explicitly.
See [recovery discovery evidence](../validation/session-store-adapter.md#sql-deletion-recovery-discovery).
Recovery scheduling and production activation remain gated.


## Captured SQL Delete admission

`CapturedOrganization::begin_delete` reuses the close-first organization owner
and bounded prepared action ticket. It preserves original workspace/reader,
lease, organization reservation, creation/runtime/control and physical closure
through revocation, stop, finalization and SQL grant. After closure it rereads
the latest canonical revision outside guards; finalization may have advanced it.
The existing Delete transaction checks exact creation, both revisions and
canonical finalization before committing the tombstone and its job. A managed
worktree goes through the existing clean-only removal first; the job records the
outcome, and the receipt names a directory that was kept.

The typed admission receipt means external cleanup is pending. Original-owner
view invalidation and committed-detached results use the same retained resource
and cancellation boundary as Archive/Restore. The receipt grants no cleanup
authority and removes no session files/evidence; the row/job remains for recovery
reads. `SessionWrites::finish_deletion` runs the captured stages and completes a
job only with every progress bit recorded and no pending recommendation journal.
`resume_pending_deletions` does the same for jobs left by an earlier process, when
the workspace opens. The delete action runs `settle_deletion`, which finishes its own
job and resumes the others if one holds it up. If files remain, the response says that
the session is deleted, that cleanup is retried, and which worktree was kept. See the
[completion evidence](../validation/session-store-adapter.md#captured-sql-delete-completion) and the
[admission validation](../validation/session-store-adapter.md#captured-sql-delete-admission).


## Captured SQL replay cleanup

The source-only `CapturedDeletion` owner captures and rechecks the original
workspace/lease/reader, action organization owner and optional closed runtime.
Exact selected tombstone reads additionally require canonical finalization.
Replay removal holds the existing session lane and organization reservation,
admitting one retained blocking file job under original memory fences. Before
admission, cancellation/expiry prevents effects; after admission the job retains
its lease/resources and definitive partial result through caller loss or switch.

The metadata owner exposes a memory-only replay intent sharing its checkpoint
cache. Capture binds its no-follow root/events directory handles on a blocking
job outside application guards before returning the view. A relative no-follow
lock-file identity check ties the root to the captured workspace lease; missing,
copied or symlinked replacement lock entries cannot authorize cleanup. Bound
removal never reopens either directory path, so later ordinary directory
replacement cannot redirect deletion.

Capture retains one slot in the shared 32-job/32-MiB intent budget through view
drop or definitive stage completion; execution transfers that slot rather than
reserving twice. The two-second capture wait may expire or be cancelled while
its read-only native job drains with the original lease/capacity. Memory is
rechecked after binding. Binding errors remain explicit file outcomes; workflow
cleanup can still use its independently captured owner.

Relative unlinks target only exact event/replay/size basenames. Events and
workspace syncs precede progress bit `0x01`, including retries with already
absent files. Absence at capture is explicit: a later events entry is rejected
without adoption or unlink, leaving the job for fresh capture/retry. Other
platforms fail before effects. Legacy JSON deletion remains unchanged.

Receipts separate file results from SQL progress results and detachment. A file
failure never records progress; a progress failure retains the completed file
effects and retryable tombstone. This stage always preserves the SQL row/job and
other evidence/image/settings/recommendation owners. No production selection or
background recovery scheduler is enabled. See the
[stage evidence](../validation/session-store-adapter.md#captured-sql-replay-cleanup).

## Captured SQL workflow evidence cleanup

The private `CapturedDeletion::remove_workflow_evidence` stage now has its own
checked runner. It retains the complete `SqlDeletionIdentity` captured before
waits, and validates the retained worker opening plus the exact current
header/session/job snapshot under its original session lane. Changed scope,
creation, a disappeared job or a missing matching tombstoned/finalized row
refuses before file effects. Same-job progress changes remain eligible, including
all stage bits being set while the job still exists.

Original workspace/reader/runtime/physical-close, workflow instance, root and
lease checks precede a memory-only application callback and claim admission.
Application guards use nonblocking checks under the original two-second pending
deadline; expiry releases the candidate and lane even while a guard stays held.
The app path remains the exact lexical path bound to the original worker;
physical identity uses its separately retained canonical root. No SQL or file
I/O runs under these guards.

The resulting `SqlCleanup` grants one removal through the canonical observation
owner. Read admission cannot upgrade to it, and the retained grant cannot remove
a replacement on a second call. It keeps SQL mode and excludes other file
operations through progress recording and result delivery/detached logging.
The original lane, organization reservation, lease, worker and existing captured
file-budget slot span that same settlement. Pending cancellation prevents
admission; admitted work finishes on its original scope after caller loss or
expiry. An admitted observation batch holds the same lane until it settles,
so close-first deletion follows it; deletion first prevents a delayed old batch
from recreating evidence.

The shared physical deletion core revokes captured writers for that session
before attempting the exact unlink, then synchronizes both original directories
before forgetting cached observations, duplicate keys and diagnostics. Failed
unlink/sync leaves progress unset and preserves retryable state; absent-file
retries still synchronize. Other segments and the sequence remain unchanged.
The ordinary legacy entry still requires legacy admission and refuses on an
admitted SQL owner. The private SQL composition uses the qualified macOS/Linux
descriptor backend; legacy platform behavior is unchanged.

Only file success requests the Workflow-specific progress mutation. Its write
transaction checks the original epoch/workspace and exact tombstoned, finalized
job again, then ORs `0x02` into current progress without removing the row/job.
Thus scope changes after physical removal return a partial result rather than
acknowledging a replacement job, and concurrent same-job bits are preserved.
File and SQL failures remain distinct. Recommendation cleanup, other recovery
owners and finalization progress are unchanged. Production routing, migration
and complete activation remain gated. See the
[stage validation](../validation/session-store-adapter.md#captured-sql-workflow-evidence-cleanup).

## Captured SQL session-image cleanup

The private `CapturedDeletion::remove_images` stage uses the same original-owner,
physical-close, exact tombstone, lane/reservation, cancellation/admission and
bounded-capacity runner as replay cleanup. Workflow's distinct canonical grant
does not change this image owner. The existing read-only
blocking capture also binds image-parent and target handles outside application
guards. Image binding failure remains its own file outcome and does not prevent
other cleanup stages. Only generated UUIDs can own image bundles; other ordinary
IDs resolve no image paths.

The image store's private SQL facade reuses its directory privacy checks and
nonblocking global publication/recovery lock. It validates the captured workspace
lease and bundle marker, bounds enumeration to 64 images plus the marker,
and never follows leaf links or recurses. A replaced target or late-created
captured-absent path fails closed. Parent handles remain pinned across path
replacement. Ambiguous markers preserve payloads; an empty markerless directory
can finish a prior interrupted removal under the exact SQL job and exclusive lock.

Payload unlinks are synchronized before removing the marker; child synchronization
and image/workspace parent synchronization precede progress bit `0x04`. Retries
repeat parent sync even after absence. The publication lock is retained through
the definitive SQL progress outcome, including partial failure. If the image root
was absent at capture, admitted removal creates that private namespace exclusively
and takes its existing lock before checking target absence. A root created since
capture causes retry; a publisher winning lock admission is busy or detected
before success. This leaves an empty private image root/lock rather than reporting
unfenced absence. macOS/Linux
fixtures exercise this file facade; other platforms explicitly return Unsupported.
Legacy image publication/recovery/deletion and native image-delivery eligibility
keep their existing behavior. No production SQL routing or final row/job deletion
is enabled. See the [stage validation](../validation/session-store-adapter.md#captured-sql-session-image-cleanup).


## Workspace memory edit ownership

`MetadataStore` retains `workspace.json` authority. Its workspace-memory module
issues an owned, nonblocking edit permit for a complete read/modify/write.
Selection and active-harness updates acquire it before reading memory or
revoking prompt authority; contention returns a conflict rather than waiting
while holding application guards. Retention's conditional last-active clear and
legacy replacement writes share the same per-store permit. Startup normalization
also reserves before reading and propagates persistence failure before adoption.
A same-workspace reopen shares the adopted memory owner only when canonical path,
metadata root and retained lease match; rebuilding other metadata owners cannot
bypass an already-admitted memory edit.

Mutation reads distinguish absent memory (initialization) from malformed or
unreadable data (failure). Selection APIs return persistence errors rather than
acknowledging a write that failed. Existing read-only best-effort reads remain
unchanged. Harness prompt revocation remains effective if a later settings write
fails, and existing pending tuple-clear retries are still scheduled before the
failure is returned; settings failure does not roll back that security action.

An edit owns only its original metadata-store instance. It neither anchors a
filesystem path nor grants SQL deletion/progress authority. Current legacy JSON
I/O still runs in its existing application paths. A subsequent captured SQL
settings-cleanup facade must retain the same permit outside application guards,
bind original directory/lease ownership and synchronize file changes before
recording SQL progress. Production remains JSON; no settings cleanup stage,
format activation or performance qualification is enabled here.


## Captured SQL workspace settings cleanup

`CapturedDeletion::clear_settings` reuses the bounded retained deletion runner
and records bit `0x08` only after durable file success, with complete=false.
Original workspace/lease/reader, exact SQL creation/tombstone, physical close,
reservation, cancellation/admission and lane checks remain shared with the other
cleanup stages. Every partial outcome leaves the SQL row/job pending.

Metadata captures its workspace-memory owner without I/O, then binds the original
no-follow workspace directory to the retained lease on the existing blocking
capture. Admitted settings work takes the existing nonblocking edit permit
outside application guards and retains it through SQL progress and detached
checks. Legacy writers and same-workspace reopen share that fence. Failed
settings binding remains an independent file outcome; other stages retain their
own captured owners.

The private file facade reads latest `workspace.json` through that directory FD,
rejects nonregular/multiply-linked/symlinked files, bounds input to one MiB and
strictly validates duplicate keys, trailing input and known fields. Invalid or
oversized files remain untouched for explicit repair. Only a matching selection
loses lastActiveSessionId/lastActiveAt; every other top-level value uses raw JSON
preservation, including unknown large integers and escaped values. A nonmatching
file is byte-for-byte unchanged; absence creates no settings file.

A matching edit writes an exclusive private random temporary file, synchronizes
it, verifies both target and staged-entry identities, renames relative to the
same original directory and synchronizes that directory before progress. Failures
clean only the attempt's verified temporary entry. Original-parent replacement
cannot redirect work. Retries synchronize an already-cleared file and parent;
absence synchronizes the parent under the same edit permit. File failures skip
SQL progress; later SQL failure reports the file effect separately and cannot
roll it back. The tombstone and other cleanup bits remain authoritative.

Unix fixtures exercise this narrow facade; other platforms return Unsupported.
This is source-only settings cleanup, not production SQL selection, final Delete
completion, recommendation cleanup or recovery scheduling. The complete
producer/migration gates still apply before activation; legacy JSON selection
routes do not become SQL-qualified merely because this stage exists. See the
[stage validation](../validation/session-store-adapter.md#captured-sql-workspace-settings-cleanup).


## Shared recommendation operation ownership

`RecommendationStore` remains the recommendation/rollup graph authority. Its
clones and independent opens share a process-local operation owner keyed by
canonical workspace root. A weak-reference registry retains no records or
history cache and prunes expired owners at open. Root initialization/resolution
precedes registry lookup; the registry mutex protects memory only. Recommendation
directory creation, filename migration, recovery and validation follow the same
nonblocking permit used by reads and mutations.

All public record operations take one permit. Composite execution/completion,
dismissal, packet replacement and graph deletion retain it through their nested
get/put/recovery work. Contention returns Busy without waiting behind
store I/O. Readers participate because existing get/list operations can replay
pending graph transactions. The existing transaction, validation, publication and
recovery algorithms/formats stay unchanged; permit release is automatic on
success, error and unwind.

Acknowledged recommendation delivery retains its existing in-flight guard while
settlement returns typed `Busy`. Release notifications wake the retained task
without polling, resending input or holding application guards across await;
each retry checks the original workspace instance. Successful acceptance precedes
its single best-effort delivery event. Failed delivery similarly retries
cancellation. Actual filesystem errors remain errors for existing recovery.

The canonical-root owner also covers workspace reopen and assessment-access
redaction's independent store open. It does not replace the cross-process
workspace lease, anchor paths to physical directory identities or turn arbitrary
opens into deletion authority. Existing synchronous recommendation I/O stays in
its current application paths. Captured SQL recommendation cleanup must still
respect original directory/lease ownership, bounded graph I/O, durable retry and
recommendation/evidence protections. The captured stage below retains this owner
through progress; identity-bound recovery and producer qualification still gate
activation and final Delete completion.

An operation permit does not validate an application snapshot held between store
calls. Before captured deletion is enabled, old evaluator/publication snapshots
must be revalidated or revoked against exact authoritative session/deletion
state; serialization alone cannot prevent a later producer recreating a deleted
recommendation. The existing optimistic graph/hash and packet checks are not
expanded or replaced by this prerequisite.

The accepted [producer revocation contract](../superpowers/specs/2026-11-08-sql-recommendation-producer-revocation.md)
adds a private owner-lifetime-only barrier. Busy and the monotonic SQL-cleanup
mode share one atomic owner state. A live operation still returns Busy; after
release every legacy I/O claim returns typed `SqlAuthorityRequired`, including
reads/recovery, constructor initialization, graph changes and delivery state
mutations. Root resolution performs no mkdir before that claim. Memory-only
captures, same-owner checks and release notifications keep their existing roles.
There is no reset, per-session blacklist, persistent marker or strong registry.

Captured recommendation admission checks the entire original workspace delivery
registry under the same workspace exclusion used to register delivery. In-flight
success/failure settlement blocks transition before any revocation; it can finish
through its existing Busy notification retry without sending input again. With
no delivery pending, the checked original admission claims once, performs its
cancellation/deadline CAS, revokes Legacy and hands the same typed SQL grant into
blocking recovery, fresh graph work, receipt and progress. Dropped/failed
pre-admission claims leave mode unchanged; admitted file/progress errors and
caller loss retain revocation. SQL retry rechecks original authority and uses
its distinct private admission path. Legacy clones and independent canonical-root
opens cannot bypass the retained owner's mode.

The weak registry remains process-local: without durable format evidence, a new
owner can be Legacy after every reference drops. The accepted
[reopen prerequisite](../superpowers/specs/2026-11-08-sql-recommendation-reopen.md)
adds a constructor refusal floor: any non-followed `format.json` or `session-store`
entry denies legacy opening before effects, and inspection errors never count as
absence. The same constructor covers independent assessment access. This is not
the complete staging/cutover evidence resolver required by #1244.

Workspace open makes one `SessionStorage` choice under the lease and gives it to
the metadata and organization stores for their lifetime. Production currently
chooses legacy JSON or refuses. When the choice is SQL, JSON session-record and
organization methods return a typed refusal without file effects, while events,
replay, settings and other external files keep working. A refused read never
means that a session is absent.

The private `sql_writes::opening` candidate opens only an existing SQL store,
checks its typed epoch/workspace header and original root/lease binding, then
claims and revokes the recommendation owner before returning it. It rejects
changed application context and in-flight delivery; SQL/file waits occur outside
application guards. The candidate retains its native root identity and lease;
the worker also retains the lease until its connection closes, including caller
loss. Opening grants no cleanup authority, sets no progress and changes no active
workspace. A future startup router must provide qualified format selection and
adoption. Exact pending-job retry still uses its separately captured admission.

The recommendation handle that this opening returns may use the files, and only
while the workspace holds its lease and the directories are the ones opened. Every
operation checks both. The handle does not keep the lease alive, so a run that
outlives its workspace is refused. All other handles stay refused. An unfinished
SQL deletion journal is an error for ordinary use until recovery finishes it.
Workflow evaluation, Brain analysis, acceptance and completion read evidence and
sessions from the store before taking the workspace lock.

The copied-fixture owner-loss case now closes the original SQL worker, releases
and reacquires the lease, refuses legacy opening, adopts the canonical returned
candidate in the fixture and retries the pending recommendation stage. Complete
SQL-aware producers/provenance, pre-legacy workspace routing, other external
recovery owners, finalization and backup/migration remain activation gates.
Production remains JSON; no physical power-loss or live startup claim follows.

The accepted [assessment source format](../superpowers/specs/2026-11-08-sql-assessment-source-provenance.md)
now has private format4 data and typed worker validation. Immutable provenance
binds canonical original-input dependencies, original database/workspace scope,
assessment identity and exact source creation pairs. Parsed provenance is data;
there is no production constructor for original-input claims. Capture compares
that original scope with the current header in a bounded read transaction, then
checks live exact creations. It does not refresh identity from current IDs.

Format4 records retain the same provenance in pending recommendation metadata.
Legacy assessment loading/publication/recovery refuses format4, and formats1–3
refuse reserved SQL source fields even when null or hidden by duplicate parents.
The SQL data reader preserves bytes and rejects redacted context. Source and
record limits remain independently bounded. Copied-fixture close/reopen coverage
establishes only data preservation and point-in-time validation; source-origin
producers, publication/deletion ordering, provenance-aware cleanup, action and
startup routing remain unqualified. Production remains JSON.

The accepted [observation origin contract](../superpowers/specs/2026-11-08-sql-observation-origin-capture.md)
now has a private data codec and strict descriptor-relative reader under
`workflow_observations/sql_origin`. New tags retain original scope/creation and
an exact observation-value digest; legacy records stay unqualified. The reader
never calls the tolerant legacy opener, repairs tails, creates directories or
writes counters. On macOS/Linux it rejects nonregular/linked entries and pins
reads to the supplied directory descriptor; other platforms return Unsupported.
Expected scope is supplied data, not SQL currentness or publication authority.

A captured read request keeps its original deadline and reserves a full existing
file-job slot. Returned data retains that reservation until dropped. Inventory,
line, segment, aggregate byte and compact result caps are independent; refusals
return no partial snapshot. Parsed records still cannot mint original claims or
qualify an assessment input.

A private `CapturedEnding` constructor now captures a sealed original final-scan
source before inference. The worker retains its checked startup epoch and native
root identity; bounded source reads compare that original scope and exact live
creation in one transaction and reject live-row/deletion-job inconsistency.
Original runtime, application, workflow instance, root and lease checks surround
waits. The final source transaction and physical rechecks follow admission waits
under the original session lane, outside application guards.

Canonical-root weak observation owners count active legacy operations without
changing their existing serialization. Checked SQL opening returns Busy while
legacy work is active, and admission monotonically revokes legacy operations
across clones and independent opens. Failed pre-admission checks leave legacy
available; failure after admission retains revocation. Legacy constructors refuse
SQL artifacts and bounded non-following SQL-tag evidence before mkdir/repair/trim.
The refusal floor does not implement complete startup format resolution.
On Linux/macOS the shared registry also matches the retained physical metadata
root and observation-child descriptors independently of the canonical path
key. Conflicting live owner claims refuse; no registry entry owns a descriptor
or lease after its last registration/permit drops. Legacy open enrolls before
preflight and refreshes its claim before repair; checked SQL retains the
original claims through candidate and settled owner lifetime. Incomplete
legacy lookup (permission failure, missing final pin or failed anchor
recheck) remains compatible without claiming physical proof; checked
authority and a live unresolved registration exclude one another. The [ADR 0130](../adr/0130-ordinary-observation-continuity.md) bound
generation reservation is source-only; normal legacy caches are not yet
exclusive generation-owned caches, and no feedback or SQL activation follows
from these safeguards. Other platforms retain the existing path-owner behavior.

The distinct private SQL workspace opener reads only an existing worker/store,
validates original opening/root/lease and unchanged application context, and
strictly reads data without legacy recovery or AppState adoption. Owner-loss
reopening uses that checked path. File operation exclusivity and the session
lane end at definitive read settlement; immutable data retains its full file-job
reservation and original owner. Cancellation, original deadline expiry and late
polling never deliver a replacement or partial snapshot. Workflow deletion composition, assessment input construction and production
routing remain pending. Packaged builds stay JSON.

Private pure retry/eviction rules now operate on complete session records,
including tombstones. A qualified retry requires the same original scope and
payload; legacy or foreign-scope collisions refuse. A valid duplicate returns
its original receipt as data. Eviction copies the exact qualified origin into
its own tombstone and leaves legacy records unqualified. These functions grant
no file authority, allocate no sequence and perform no rewrite. The eventual
writer must supply complete bounded inventory and retained admission; a selected
read snapshot omits retry tombstones and cannot substitute for that inventory.

A private `SqlWriter` now owns a purpose-specific admitted candidate, original
source and claim deadline through descriptor-based file effects. Admission is a
memory-only operation intended for the short checked application callback;
subsequent persistence runs outside application guards. Read admission cannot
be upgraded into this grant. Its sealed write token is minted only by the
private captured producer after original-source/currentness checks; the file layer does not independently
establish source currentness. Packaged builds have no SQL selection path.

Writer inventory retains compact UUID/sequence and target-offset indices,
including tombstones, rather than selected observation payloads. Existing strict
inventory limits and the full 1 MiB reservation remain; the reader's separate
768 KiB snapshot cap is unchanged. Writer intent, including escaped source/key
bytes, is capped at 64 KiB across the batch, target indices at 128 KiB
(including parsed acceptance times), and later rewrite reads
are preflighted against the same 64 MiB aggregate read allowance. These are
encoded accounting bounds, not measured heap or native-resource qualification.

The file layer validates complete inventory and retry/rate/bound conditions
before counter effects. Projected workspace line/byte totals account for the
replaced segment and counter; the counter-only intermediate state must also stay
within the aggregate read allowance if a later append fails. A durable counter
replacement precedes append or a
streamed atomic segment rewrite. Surviving records retain their origins;
evictions copy exact origins into their own retry tombstones. Failed appends
may leave counter gaps or preserved partial tails; strict reads never repair
those tails. Preflight checks refuse observed link/identity changes, and effects
stay relative to the retained directory descriptor. The canonical owner
serializes cooperating file operations; arbitrary concurrent namespace writers
that ignore the owner/workspace lease are not qualified by these checks.
Admitted file effects return a definitive receipt to the original outer job even
when settlement crosses its deadline. Caller/detached publication remains with
that owner, rather than concealing a completed write as Expired.

The private `CapturedSqlObservation` producer now retains its pre-inference
source, root, runtime, lease and memory-only revocation permit. The final SQL
read transaction checks exact original scope/creation, live-row/deletion-job
consistency, ending phase and the captured optional harness. Its memory-only
application callback admits one write grant after physical root/lease checks.

At most five grounded candidates share one complete inventory, one actual-read
budget and one full existing file-job slot. Each candidate retains its original
index and independent receipt/error. Successful writes update only their own
pinned descriptors and compact offsets; no rescan or refreshed source is used.
After effects begin, the admitted finite batch settles under the original grant,
even after cancellation/deadline; an ambiguous mutation stops remaining I/O.
The original lane, lease, worker, file grant and capacity span result delivery or
detached logging. No evaluator is scheduled from this private SQL path while
assessment/recommendation inputs remain unqualified. The existing production
JSON runner keeps its recording and evaluation behavior.

Exact-job Workflow deletion is composed through the separate captured owner
[described above](#captured-sql-workflow-evidence-cleanup). Copied-fixture tests
now compose actual captured producer output, a closed database/evidence copy,
the checked strict reopen path and the existing assessment source codec. The
exact original pair and complete observation value survive; changed SQL sources
refuse without evidence writes. A mixed legacy observation remains in the strict
inventory with no origin; it is not silently filtered. The source-codec fixture
uses only the existing test-only trusted claim constructor. That constructor
validates envelope shape, not whether an input owner knew its
closure. Semantic refusal of unknown observation/recommendation/readiness inputs
remains unqualified until an original-input owner exists. Parsed data still
grants no original-input authority; complete production input construction,
selection and measured performance remain separate gates.

The private assessment-source classifier now distinguishes typed Unknown from
opaque value/scope/closure-bound Qualified inputs. Any Unknown member refuses
the complete owned set; qualified zero-pair values retain original scope. A
borrowed accepted-envelope view enforces the independent 1 MiB encoded cap before
full value conversion/encoding, then reuses existing source union/digest rules.
Its result is immutable source data, not OriginalInputs or operation authority.
Qualified claims/scopes have only trusted test construction in this first slice;
no production capture, SQL/file effects, scheduler or selector calls this policy.

## Recommendation cleanup preflight

The source-only `RecommendationStore::capture_cleanup` copies memory only.
Binding runs outside application guards, opens original workspace/recommendation
directory descriptors, validates the exact workspace lease and retains it.
Inspection takes the shared nonblocking operation permit; its returned validated
inventory retains the binding, lease and permit until dropped and exposes records
only by borrowed slice. Explicit copies remain stale snapshots without authority. Descriptor-relative
reads on macOS/Linux reject recommendation-directory replacement/appearance,
symlinks, hardlinks, nonregular entries, mismatched filenames, ambiguous JSON and
invalid graphs. An absent directory is an empty inventory only while still absent.
An original workspace path move does not redirect reads to the replacement root.

Conservative preflight caps are 1,024 total directory entries, one MiB per record
and 32 MiB aggregate encoded record bytes. Overflow fails explicitly without a
partial inventory. These are internal qualification limits, not new production
record/retention limits. Unknown entries and transaction directories are refused;
qualified recovery must finish before retry. Preflight never recovers,
rewrites, removes, creates or synchronizes files. Other platforms fail Unsupported.

This unwired read-only API grants no deletion, SQL progress, source freshness or
evidence-protection authority. Application admission, integration of bounded durable
transaction recovery, original leaf ownership and stale producer revalidation/revocation
against exact SQL tombstones remain required before production selection of
captured recommendation cleanup. A filesystem stall has no claimed hard deadline; integration must keep
this blocking work outside input-critical application guards. Production uses JSON.

## Owned recommendation removal batches

The source-only cleanup inventory retains exact bounded leaf bytes and observed
(device, inode) pairs alongside typed records. Consuming it with
`prepare_session_removal` computes the existing complete deletion closure from
exact source/evidence/affected/watermark references. Legacy deletion and this
preparation share one pure closure helper, including forward member/parent and
reverse/superseded-parent edges. No eligibility or protection policy changes.

An immutable batch retains the inventory's original binding, lease and shared
operation permit. Borrowed target views expose canonical encoded target/backup
names, original bytes and captured identities. Both false/true committed payloads
use the existing version-2 rollup manifest format, deletion-only entries, hashes
of exact original bytes and deterministic ID ordering. Each encoded manifest is
capped at one MiB; the tested 1,024-entry graph with 250-byte IDs
fits that cap. Empty/unreferenced inventories produce no-op batches. Existing
preflight entry/record/aggregate limits remain unchanged. Retained raw bytes add
bounded transient memory; no persistent history cache or measured RSS claim.

Preparation performs no I/O and creates no journal, backup or file effect.
Captured identities and manifest bytes are observations, not current authority;
copying a view does not copy the operation permit. Publication separately validates current lease/leaf checks and bounded durable
journal behavior. Existing recommendation/evidence protections and exact SQL
job/source freshness remain application integration responsibilities.
No SQL progress, final deletion or production activation is introduced. Production
continues to use JSON and its existing graph transaction owner.


## Recommendation deletion journal

The source-only `PreparedRemoval::publish` revalidates the complete captured
inventory, lease, original leaf bytes/inodes and canonical metadata-root identity.
It writes private exclusive backups and existing v2 deletion manifests through
pinned directory descriptors, synchronizes files/ancestors before target removal,
validates the resulting graph, then removes only known leaves and empty directories.
A validated draft temporary manifest is removed and its directory synced before
discarding backups needed to validate it on restart. The manifest is removed last.
The result receipt retains the operation permit and
workspace lease through success or failure; callers must retain it through any
SQL progress decision. A receipt alone grants no SQL/session admission.

`RecommendationStore::bind_cleanup_recovery` binds an existing root without
running normal legacy migration/recovery or exposing a partially opened store.
`BoundCleanup::recover_removals` accepts at most one canonical v2 deletion journal,
validates all entries before effects, reconstructs the old graph for partial
publication, and finishes committed removal or discards verified uncommitted
staging. Partial draft backups must match prefixes of unchanged original files.
Missing committed backups are accepted only once all selected targets are absent.
Aliases, unexpected entries, changed targets, unsupported manifests and bounds
failures remain visible and preserve recovery evidence. Repeated recovery syncs
the records/root directories even when previous cleanup already removed the journal.

Bounds remain 1,024 logical records, one MiB per record/manifest and 32 MiB per
encoded graph or backup phase, with one extra physical journal-directory entry.
Backup observations retain bytes and inode identities with constant open-descriptor
use; each later sync/removal reopens and revalidates one leaf. Transient validation
copies add bounded memory; no I/O deadline, measured RSS or
hardware power-loss claim is made. macOS/Linux fixtures qualify source behavior;
other platforms return Unsupported. The v2 layout remains readable by legacy
recovery, but activation must route this qualified recovery before ordinary store
opening; normal legacy recovery remains path based and unbounded.

The operation registry is path keyed: destructive work refuses a renamed or
replaced canonical metadata root (including a renamed ancestor hidden behind a
symlink) even though read-only preflight can retain its
original descriptors. Restart v2 manifests preserve hashes/IDs, not inode history;
SQL epoch/job/creation identity, protection admission and stale-producer revocation
remain required integration gates. Descriptor checks do not provide atomic
compare-and-unlink against arbitrary same-user external filesystem mutation.
No application selection, cleanup progress, retention or activation changes are
introduced here. Production remains on JSON.


## Captured SQL recommendation cleanup

The source-only `CapturedDeletion::remove_recommendations` adds cleanup progress
bit `0x10` without selecting SQL in production. Capture clones the recommendation
shared owner under application guards and binds original directories/lease in the
existing off-guard file-binding phase. Binding errors stay stage-specific. Before
effects the existing session lane rechecks the exact tombstoned ID/creation job,
workspace/lease/reader/runtime memory, original recommendation shared owner and
close-first state, reserves the session operation, then atomically admits the
retained worker. Same-owner comparison is memory only; the anchored file layer
performs physical identity checks outside application guards.

Capture retains the selected immutable SQL identity. Before recommendation
admission the under-lane exact tombstone/header reread must match that capture;
a changed database epoch cannot authorize a fresh pass even without a journal.
The file stage calls the SQL-bound composite below, recovering only the expected
v3 journal and then performing a fresh bounded removal pass under one permit.
Legacy v1/v2, foreign, mixed or invalid pending journals remain visible errors
with no progress advance. Verified empty legacy scaffolding remains compatible.
Interrupted publication or recovery leaves bounded evidence for the same exact
job's next admitted attempt.

The graph uses the existing exact-reference predicate and complete forward/reverse
rollup closure. Explicit Delete's existing graph semantics remain authoritative;
background anti-spam citation protection is unchanged. A journal receipt retains
its recommendation operation and original lease through SQL progress persistence
and detached-view checks, including file error, SQL failure and admitted caller
loss. Busy remains a visible file-stage WouldBlock error with no progress. Success
ORs `0x10` into existing progress; the tombstone/job remains and legacy session
JSON is untouched. Graph work and SQL I/O never run under input-critical guards.

A progress flag records one completed pass. It does not qualify later legacy
publishers or prevent recreation after the permit is released. Producer
revalidation/revocation against SQL tombstones, qualified startup recovery, other
required external stages and final deletion remain activation gates. Existing
retained intent/job and graph bounds remain; no measured RSS, end-to-end latency,
hardware power-loss or production activation claim is introduced.

## SQL deletion identity and recommendation codec

The accepted [recommendation recovery protocol](../superpowers/specs/2026-11-07-sql-recommendation-journal-recovery.md)
has a private identity/codec foundation. Selected `deletion_record` reads return
an immutable `SqlDeletionIdentity` from the exact tombstone/job and header in one
short SQL transaction. The worker retains the originally opened workspace for
comparison; noncanonical UUID epoch spelling is rejected without header rewrite.
The existing selected response bound is unchanged. Identity objects serialize
for comparison but cannot be deserialized into SQL-minted authority.

The pure v3 codec computes the reserved basename from domain-separated,
length-prefixed UTF-8 epoch/workspace-digest/session/creation fields. It compares
all stored identity fields and the expected basename, rejects duplicate/unknown/
missing fields, replacement entries, unsafe paths and invalid lowercase SHA-256
values, and retains the 1,024-entry/1 MiB manifest caps. Legacy v1/v2 structs and
codecs are unchanged. The pure foundation grants no journal or cleanup authority.
The bounded store layer described below consumes it through captured cleanup.
Original lease/runtime/reservation/operation ownership remains required; an
identity or decoded manifest grants none.

Producer fencing, safe final job completion, startup routing, migration and
activation remain gated. Production remains JSON, with no measured latency gain.

## SQL-bound recommendation publication and recovery

The private blocking `BoundCleanup::remove_for_sql` composes expected-identity
recovery, a fresh bounded graph inspection/removal pass and strict v3 publication
under one recommendation operation permit. The same permit and original anchored
binding/lease survive success and all admitted error receipts, including failures
before preparation finishes. A private shared guard extends that original permit;
no release/reacquire or recursive claim occurs between phases.

The anchored engine has explicit legacy-v2 and SQL-v3 routing. A reserved digest-
bound directory is created exclusively and synced through its parents before
backup writes; full identity/name/shape checks precede canonical unlinks.
Recovered targets must belong to the selected session's complete graph closure
whenever complete original evidence is available, even with all targets absent.
Additional independent committed references are left for the fresh pass; partial
backup cleanup after all targets are gone remains resumable. Empty complete
journals must prove there is no selected work. First-manifest temporary prefixes
require complete expected backup evidence. Recovery retains the existing strict
leaf/root/ancestor checks, sync ordering, byte/entry limits and constant descriptor
use; it neither restores deleted files nor adopts another job or a legacy journal.

Legacy startup preflights all bounded journal names before filename migration,
and every ordinary recovery call preflights them before its first effect. Reserved
SQL entries block both startup and existing instances, including absent manifests
and mixed parents. Memory-only captures/operation claims remain memory-only.

This source-only store-layer primitive is called by captured recommendation
cleanup, with no production or HTTP caller. An identity is identification, not
admission: captured cleanup rereads the exact pending job and retains the
runtime/lane/reservation/lease through file work and SQL progress.
Producer fencing, safe finalization, qualified startup, backup/migration and SQL
activation remain separate gates; no installed behavior or latency gain is claimed.

## Brain-guided manual improvement investigation design

[ADR 0114](../adr/0114-brain-guided-improvement-investigation.md) and
[#1686's accepted design](../superpowers/specs/2026-11-12-brain-guided-improvement-design.md)
replace the primary combined manual action with progressive sidecar-brokered
repository/knowledge reads and one final assessment/recommendation result after
implementation and qualification. The owner approved the concrete contract on
2026-11-12; #1694 tracks implementation. Existing manual actions and runtime limits
remain until the replacement is qualified. Inference and handoff authority do not
expand.


The source implementation lives in `taskmaster/improvement/`. Its data-only
engine shares the canonical safe repository collector, selects the signed entry
point and mandatory rubric pages before dispatch, and brokers later permitted
ranges and guidance pages under the finite budget. One validated final result
owns the readiness rows and preferred opportunity; a low score does not generate
advice by itself. Observations are optional and no Peon run is required.

The runtime captures input authority, retains the existing analysis lease through
actual provider cleanup, and uses controlled native/custom transports with the
whole-run deadline. Authority checks precede dispatch and publication; saved
range/catalog/guidance/settings/provider/recommendation identities also fence
report reads and recommendation actions. Cancellation before the durable pending
marker prevents publication. After that marker, recovery owns publication of the
exact saved result and never repeats inference. Provider cleanup precedes that
cutoff; an unsettled invocation does not release the run's ownership.

Authenticated `GET/POST /taskmaster/improvement` and
`POST /taskmaster/improvement/cancel` have narrow Electron preload methods.
Renderer state is synchronously bound to the selected workspace and status reads
do not start inference. The separate bounded improvement record retains cited
snapshots and input identities rather than prompts or transcripts. Optional
linked readiness history uses a versioned improvement collector; legacy history
freshness remains unknown for that purpose while the improvement report has its
own currentness validation. A history write failure is separate from the report.

Production qualification is a code-owned disabled gate, with no environment or
HTTP override. The packaged `brain-4` starter includes the signed
`taskmaster-improvement-v1` capability and entry point; [#1703](https://github.com/Rambolarsen/orkworks/issues/1703)
tracks publication and consumer integration. Six five-pair usefulness attempts
remain unqualified. The latest used 32/60 authorized comparison calls with all
ten arms structurally accepted. Independent review found all three positive app
suggestions useful and no preferred positive baseline lost. The satisfied control
still recommended a README link despite accurate root instructions and cited
guidance excluding already-covered entry points. That usefulness/applicability
failure blocks qualification; the conditional workspace allowance was unused.
Earlier rejected output remains uncredited, and unused allowance does not
authorize another attempt. The
immutable evidence and independent-review limitations are recorded in the
[implementation history](../superpowers/plans/2026-11-12-brain-guided-improvement.md).

[ADR 0116](../adr/0116-unverified-improvement-advice.md) and the
[approved unverified-advice design](../superpowers/specs/2026-11-17-unverified-improvement-advice-design.md)
define text policy 3 for the new producer. Bounded single-line prose is unverified
data, with control/bidi exclusions and structural/citation checks. Code derives
`verificationStatus: unverified` only after producer identity validation. Legacy
policy 1/2 readers and stored bytes retain their original validation.
History retains `improvementVersion: 3` even after privacy redaction clears data.
Protocol-3 consumers receive fixed warnings before generated prose; absent
`X-OrkWorks-Advice-Protocol: 3` omits new records from lists/history and refuses
their detail/actions. The header declares presentation support, never policy.
`electron/taskmasterIpc.ts` owns this header and all Taskmaster IPC channels,
retaining workspace/generation fences; new clients fail closed against old main/server versions. Legacy enrichment,
rollup and audit cannot forward new prose, while active/dedupe accounting retains
the records. Mutation replies contain only lifecycle receipts for producer 3.

Version-2/3 handoffs for both intents contain code-owned instructions and a
validated recommendation ID, with no generated descriptions or excerpts.
Desktop previews are read-only; confirmation submits only the selected session.
The server rejects supplied prompt overrides and packet paths before execution
reservation. Version 3 adds the fixed unverified warning and requires the
protocol header on every recommendation request, including completion. Lifecycle
completion never establishes that proposed checks passed. This is not native
coding-tool confinement: the receiving agent
must inspect untrusted reference data under repository and owner controls.
Prompt revision 3 clarifies the existing evidence contract for the app and
controlled baseline using shared rules and numeric `stepLimits` derived from the
decoder constants. Repository reads and Brain page IDs share a combined ceiling
of eight per response: four plus four fits; four plus five is rejected. Excess
requests are neither clipped nor retried. The baseline's final advice prompt
omits the evidence contract, including these limits, after collection closes.
The prompt identity changes so earlier inputs cannot be reused as current.
Deterministic checks cover all eight-item splits and one-call rejection of the
retained nine-item response pattern. They do not establish that a live model
will comply or qualify usefulness. The existing primary action remains active
until the separate gates pass; no published-installer behavior is claimed.

Prompt revision 5 adds shared selection guidance before and after evidence
collection in both arms. It explicitly checks current coverage and the supplied
practice's applicability/non-applicability, status and limits before preferring
a change. Cheap reversible edits, sparse documentation, low ratings or imagined
audiences alone do not establish worthwhile benefit. Grounded hypotheses remain
valid without observed failure; investigations need a concrete permitted decision.
No proposal is a successful result that retains the assessment and uncertainty.
The capture identity advances to `prompt-5`, so older results remain persisted
but cannot appear current; no read dispatches replacement inference. Wire/storage
versions, evidence limits, validators and handoff authority are unchanged. Offline
tests cover shared prompt dataflow and freshness, not future model compliance.

The seventh controlled comparison at merged #1842 used 30/60 calls with all ten
arms structurally accepted. Independent review credited two useful positives and
justified no-proposal app results in both controls, but the app missed a valid
verification-entry alignment baseline without an equally useful alternative.
The paired-comparison gate therefore remains unsatisfied; conditional workspace
verification used zero calls and production admission remains false. Assessment
calibration/citation caveats and exact retained evidence are recorded in the
[implementation record](../superpowers/plans/2026-11-12-brain-guided-improvement.md#seventh-owner-authorized-comparison-2026-11-17).

Prompt revision 6 clarifies that inspected inconsistencies can support a grounded
hypothesis after checking scope, intent, counterevidence and meaningful benefit.
Unknown execution outcomes or a missing incident history alone do not disqualify
such a candidate; alternative explanations stay explicit and may motivate bounded
permitted confirmation. The shared policy still allows no proposal and does not
infer missing capabilities from unknown areas. Identity `prompt-6` prevents older
results from appearing current while preserving stored bytes and read-only status.
No schema, text policy, evidence/dispatch authority, call limit or production gate
changes. Offline checks establish delivery/currentness, not model compliance; the
seventh comparison remains failed and its original artifacts remain uncredited.

The eighth paired recommendation comparison at merged #1865 used 30/60 calls:
three useful positives, justified no-proposal app controls and no valid preferred
baseline lost without an equally useful alternative. The scoped recommendation
comparison passes; it does not establish full assessment fidelity. Independent
review still found unsupported rubric ratings and fact-index miscitation, retained
in the [eighth report](../superpowers/plans/2026-11-12-brain-guided-improvement.md#eighth-comparison-result-2026-11-17).
Production activation was explicitly excluded; the gate remains false and the
conditional workspace phase used zero calls. No installed behavior, model-wide
compliance, historical recredit or resolved assessment-grounding claim follows.

Prompt revision 7 makes the existing assessment procedure explicit in shared
`assessmentRules` for both phases and comparison arms. Rows use their exact rubric
requirements and actual supporting fact IDs; unknown requirements remain limits
or unassessed, and level zero also requires evidence. Configured automation alone
does not establish execution history or reliability. Confidence cannot replace a
missing requirement, and uncertain rows do not suppress a separately supported
opportunity. Identity `prompt-7` retains older records without current projection
or replacement inference. The full rubric was already delivered; incorrect ratings
and IDs were present in raw model output, rather than introduced by decoding or
publication. Validators still enforce structure and citation membership, not
semantic support. Offline delivery/currentness checks cannot establish factual
model compliance. No response/storage format, authority, budget or production gate
changes; the eighth comparison remains historical at its original source.
