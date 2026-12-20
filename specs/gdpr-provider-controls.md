# GDPR provider dispatch controls

Status: technical design accepted by the owner on 2026-12-03. Dependent
implementation may proceed within the reviewed scope and verification gates. Issue [#2174](https://github.com/Rambolarsen/orkworks/issues/2174);
parent [#2171](https://github.com/Rambolarsen/orkworks/issues/2171);
accepted [readiness scope §2](gdpr-readiness.md#2-specify-what-content-can-leave-the-device).
This is a local product authorization control, not a declaration of legal basis
or a release compliance certification.

The [verified Codex update proposal](#verified-codex-updates-on-macos)
has its own approval and qualification gates. The 2026-12-03 decision does
not activate it.

## Evidence and boundaries

The [development evidence](https://github.com/Rambolarsen/orkworks/issues/2172#issuecomment-7353647758)
shows Peon sends terminal context after explicit configuration; its setup
smoke-test did not include the synthetic workspace markers. Taskmaster
[manual](https://github.com/Rambolarsen/orkworks/issues/2172#issuecomment-7354609764)
and [background](https://github.com/Rambolarsen/orkworks/issues/2172#issuecomment-7357537019)
analysis use permitted repository facts; background off alone does not block
manual analysis. A [simulated stale settings backup](https://github.com/Rambolarsen/orkworks/issues/2172#issuecomment-7373453679)
restored a previous cleared selection after a corrupt live settings file; no
dispatch occurred in that test. [Scope narrowing](https://github.com/Rambolarsen/orkworks/issues/2172#issuecomment-7388613143)
redacted independently owned assessment data. These traces cover an exact
development source, not every provider, packaged candidate or OS account.

Do not change native tool/provider credentials, network routes, customer data,
retention defaults, ordinary user-started coding-tool authority, the Taskmaster
signed-knowledge trust model, or custom adapter approval. Route approval and
native capability gates remain necessary, but neither is the privacy grant.
The selected-session [review handoff](session-plan-review.md) sends a fixed
prompt into a user-selected existing native session; it is an intentional
user-directed native handoff, not a new OrkWorks inference call. Preserve its
existing approval and disclose that the native tool decides its own destination.

## User-facing contract

On a fresh install or an upgrade with no valid recorded grant, users may inspect
sessions, configure providers, and use deterministic local observations; no
OrkWorks model request containing workspace content can start. Existing enabled
settings, model choices and per-workspace overrides are preserved as
preferences. Do not transform preferences into grants. On upgrade, show the
existing route and disclosure before its first affected dispatch; do not
automatically test actual workspace content.

Use existing Peon/Taskmaster settings surfaces, not a new permission dashboard.
For the selected workspace show three independently controlled purposes:

| Purpose | Trigger and permitted input |
| --- | --- |
| Peon automatic observation | Bounded recent terminal output for status/summary/observation and final scan; bounded user input and terminal context for title inference. Terminal text can contain private content, including material typed/pasted by a user. |
| Taskmaster explicit analysis | User-triggered model analysis, workflow assessment, readiness and improvement investigation, with existing context-level/exclusion/budget rules; permitted repository facts, observations/recommendations and signed reference pages. Each workflow retains its existing explicit action/approval gates. |
| Taskmaster automatic analysis | Background evaluation only, using its existing bounded context and budgets. Does not inherit explicit-analysis authorization. |

A valid manual grant does not schedule automatic work. Background off does not
revoke an independently granted manual purpose. A disable-all action revokes all
three purposes in the selected workspace; a global disable-all revokes grants
across workspaces. Clear a provider or disable its feature without having to
acknowledge a dialog. No blanket authority from a user-started tool or provider
setup. Configuration, model discovery and Verify/Test and Apply remain
available separately when needed: only connection/model identifiers and the
fixed synthetic smoke-test prompt may be sent. Clearly label that operation as
a request to the chosen destination, even when no workspace data is included.

Disclosure shows effective workspace, purpose and background trigger, selected
provider/tool, endpoint where meaningful, selected model, where model execution
is known, what content is sent, and the disable control. Loopback is the
immediate hop, not proof of on-device inference. Default execution classification
to external/unknown unless the route's evidence establishes otherwise; never
claim local-only on the basis of a loopback URL or tool name. Unknown/custom
destinations may be acknowledged as unknown, not represented as private/local.
Never include credential values or raw prompt excerpts in disclosure or
diagnostics. User-started native prompts/images and explicit plan-review
handoffs have their own concise destination/custody disclosure; they do not
grant Peon/Taskmaster authority.

## Authority and persistence

The Rust sidecar owns a separate versioned authorization store under the
OrkWorks-owned user data root, apart from Electron settings and Taskmaster
preferences. Start with one small bounded document and the repository's
cross-process owned file/atomic publication primitives; no schema change to
session metadata and no SQLite activation. Design a stable per-workspace key
using the existing canonical workspace identity plus an origin check. Do not
use a display name, arbitrary request path or stale renderer workspace. A
different/replaced workspace must not inherit a grant without verified identity.
If stable identity across restart cannot be established on a supported platform,
require acknowledgement instead of silently guessing. The live dispatch claim
also binds the current workspace instance/generation and route revision.

Each grant binds exactly one purpose, canonical workspace scope, effective
provider/transport identity, effective model, canonical endpoint when applicable,
execution classification, data categories/context level and exclusions,
disclosure version and an opaque grant identity/revision. The sidecar derives
this tuple from current effective settings and approved/qualified adapter
capabilities, rather than trusting a renderer-supplied destination or prompt.
For native and custom paths use their existing verified transport identity and
approval/fingerprint contract; an unresolved changed transport is blocked.
Treat a changed provider, model, endpoint, transport, routing classification,
disclosure semantics or broadened content scope as a new acknowledgement.
Narrowing takes effect immediately and may retain authority only within the
previous grant if the allowed subset is provably unchanged or narrower. Unknown
comparison blocks. Keep exclusions and existing context redaction independent
of the grant. A user can inspect/revoke grants without enabling a provider.

The initial store format is version 1: one document revision and a bounded
list of current grants (maximum 256, maximum 1 MiB serialized), keyed by
workspace identity and purpose. Each record carries the tuple above and
its own opaque random revision; no historical grant log, no implicit wildcard,
and no grant on parse/version/duplicate-key/overflow error. An empty valid
document represents no grants, not a legacy migration. Revocation removes
the record and publishes a fresh document revision; global revoke removes
all records. Preserve unrelated records on scoped edits under the exclusive
owner. The UI can display and remove stale entries if the bound is reached;
never evict another workspace's current grant automatically. Use the existing
native directory identity from `WorkspaceIdentity` (canonical path and
platform directory identity), together with the workspace metadata origin.
Revalidate the live retained directory at admission; the platform tests must
establish that a replaced directory cannot reuse the prior grant, including
the same canonical path. Unsupported identity fails closed.

The Electron main process performs authenticated reads/mutations with its
existing sidecar-private desktop authority, tied to the current workspace
generation. Renderer requests only purpose, reviewed disclosure identity and
user action; the sidecar revalidates exact effective route/scope on commit.
Never expose mutation authority to renderer-access tokens or session report
tokens. Approval is a human UI action; no recommendation, agent hook, model
response or startup repair can create it. Use the existing fixed local API
origin/credential contract; no new remote listener or external service.

### Revocation, concurrency and recovery

The authority document is default-deny when missing, malformed, unreadable,
unsupported, conflicting or incomplete. Use bounded parsing, owned paths,
restrictive native access, exclusive cross-process serialization and atomic,
durable replacement; test both platforms. Do not recover grants from
preferences, a backup copy or a fallback to an older authorization document.
Do not persist raw inferred content, credentials, or terminal input in it.
Use opaque revisions that cannot be reused on replacement, including an
empty/revoked store. Reject stale mutation requests instead of overwriting
newer user decisions.

A disable/clear/revoke operation must make the new denial durable before
reporting success, and before a preference mutation that could be recovered
from a stale settings backup. A route or broadened scope change removes the
old grant before committing the preference change; selecting the old route
again must not resurrect it. A failed preference write after successful
revocation leaves the old preference blocked, not automatically reauthorized. Gate reads and writes share the authority owner;
instances must not rely on an indefinitely cached grant. Invalidate or fence
queued attempts immediately, and commit revoke under the same serialization
used for request-start admission. Failure must fail closed in the running
instance, show that durable revocation did not complete, and offer explicit
retry; never claim an unsaved denial survived restart. The next owner must
resolve incomplete/corrupt state before dispatch. A valid committed grant may
be restored during ordinary restart only from the current authority record
and only when all effective settings/current route match. The settings
fallback may restore a preference, but cannot manufacture a grant; recovered
or ambiguous preference state is not a renewed acknowledgement. Recovery of
the authorization store itself never retries from an earlier copy.

External OS/customer backup restores are a different custody boundary: a
complete out-of-band filesystem rollback cannot be reliably detected using
only data that rolls back with it. For supported import/restore/reset flows,
strip or invalidate grants, require fresh acknowledgement, and document that
a whole-profile restore performed externally must be reauthorized before
running the app. Verify the supported recovery path using synthetic data.
Do not promise that a deliberately replaced entire local profile or another
OS user's independently held copies can be erased or detected. The retention
and external restore procedure remains scoped to #2173.

The first source-only store slice uses a private bounded authority document and
an independent, content-free publication marker under the same exclusive owner.
Missing both is unconfigured; a pending or inconsistent pair denies admission.
The marker is durably replaced with a clear state only after the next document
has been published; recovery may explicitly publish an empty document bound to
the observed interrupted or bounded corrupt state, never replay an older grant.
Unreadable/oversized state requires explicit repair before dispatch can be
qualified. A failed local revoke fences that instance until the matching retry
or explicit deny-all recovery; unrelated mutations cannot clear that fence.
Desktop-only management can inspect stored grants and revoke an exact grant
revision or all grants under the observed document revision; explicit empty
recovery uses the observed pending or corruption token. This global management
of stored entries does not derive a new workspace binding and does not approve
a grant. The management view explicitly reports that dispatch is not integrated.
A purpose-wide revoke uses the same observed revision and publication
owner to remove all grants for a globally configured purpose across workspaces
while preserving unrelated purpose records. Its failure retains the existing
local denial fence until matching retry or explicit global denial.
The Peon-only ordering slice invokes it before changing an established
sidecar saved selection/selected-provider availability or established applied
route, under the corresponding existing mutation owner. Desktop main
serializes the changed selection Save with its settings-write owner, obtains
the observed current authority revision, and requests fixed Peon-only
revocation with that revision before writing the preference. That internal
operation is desktop-private and unavailable to the renderer mutation IPC.
Failed revocation or a stale workspace generation prevents the preference
publication; unchanged selections do not discard grants. The first ordinary
sidecar restoration has no established selection to replace.
Electron settings load distinguishes current normalized primary data from
pending backup/default/migration recovery. Reads never copy or publish a
candidate. Missing files are ambiguous, including a fresh profile; the
existing source remains the durable evidence across failure/restart.
The main-process settings owner pauses writes and Peon mutation/review/
approval while pending, allows stored-authority inspection and denial, and
uses the existing ready-generation/settings-write queue to revoke Peon at
the observed authority revision before atomically publishing recovered
preferences. Recheck generation and candidate before publication; failed
revocation or write leaves recovery pending and the original source intact.
Provider settings push and applied selection restoration wait for recovery
and successful synchronization. Catalog normalization that changes the
selected Peon route or availability likewise revokes before writing. The
transient Settings status offers explicit retry. If denial and publication
succeed but provider synchronization fails, writes to other desktop
preferences are released while Peon mutation/consent remain blocked until
the separately reported synchronization succeeds. Other purpose grants are
preserved; a supported backup/default/migration restore cannot renew Peon
authority. External profile rollback and other preference writers and
live admission remain separate gates; this is not dispatch qualification.
The native source-level recovery witness runs the real Node 22 desktop
settings owner and private authority transport against the authenticated
Rust router on disposable native filesystems. It creates synthetic stored
grants, demonstrates an observed-revision conflict, then a fresh-process
retry that commits the Peon-only denial before an injected settings
publication error. A further process publishes a recovered primary via
the real atomic writer (both replace-invalid and create-missing), and a
subsequent ordinary restore does not advance the authority revision.
Before releasing each successful revoke response, test-only router
middleware independently opens the native store and checks both the
absence of Peon grants/exact unrelated grant revision and the still
unpublished settings file. An independent owner also checks the
committed state after each desktop process; ordinary restore preserves
a current synthetic Peon grant without another revocation. Linux Rust, Windows custom inference
and macOS native proof jobs require this test; no real model send,
installed app, real crash or packaged recovery qualification is claimed.
The dependent admission and packaged native tests remain gates.

The owner-approved Ollama qualification policy permits only a fixed canonical
origin and direct application-level POST `/api/generate` transport. Every
nonempty conventional proxy candidate is rejected; `NO_PROXY` never exempts
one, and by itself names no proxy. The original reqwest/hyper-util request
future could enqueue work for an independently scheduled connection driver.
The owner approved a stricter transport-write boundary on December 6, 2026.
The source-only v2 route creates a single direct TCP connection (pre-content
address selection may try resolved addresses before one successful connection),
with hostname- and chain-verified rustls HTTPS using fixed WebPKI roots if
selected. No TLS early data/resumption, redirect, request retry, pooled
connection, alternate provider or proxy fallback is available. Existing
locked Hyper HTTP/1, Tokio adapter, body and TLS dependencies are direct
edges without upgraded packages; local and hosted preflight require the
reviewed transport and TLS version/feature graph and no OS proxy discovery.

The sole Hyper HTTP/1 connection driver is polled in the same task, never
spawned. Each synchronous poll that can write, flush or read executes under
outer workspace/provider/input admission, current route policy and the
innermost exact Store grant revision. No locks span `.await`; on denial,
cancellation, timeout or terminal result, the entire connection is dropped
without a drain. Recheck before connecting and before exposing bounded response
bytes. The application-level write is the admission boundary; bytes already
accepted by the OS cannot be recalled. DNS/TCP/TLS setup carries no prompt
and remains within the total timeout; this does not claim packet-delivery
control. The versioned fingerprint changes, so v1 grants cannot authorize
v2 transport; explicit review is required. Execution remains unknown even
on loopback. This is source-only qualification; existing live calls and setup
probes remain unchanged, and future callers must compose all current owners,
revalidate result publication, and qualify remaining preference writers before
activation. More nuanced proxy support requires explicit qualification and
disclosure, not a silent direct fallback.

The source-only Peon route candidate retains the actual adopted workspace's
native directory identity and live instance. It derives an exact explicit
Ollama model/origin only when the current applied and saved normalized
selections agree and the supported provider is enabled; it captures the
connection/settings revisions and qualified route. Reopen, replacement,
missing origin or changed route invalidates the candidate on revalidation.
This candidate is not a complete disclosure, grant, or atomic admission lease:
context bounds, preference-revoke ordering, explicit approval and all existing
live fences remain required before activation.

The source-only Taskmaster Ollama candidate retains the adopted workspace and
captures the runtime-effective selection, native route revision, context level
and path exclusions, including workspace overrides. Manual and background
purposes use their respective runtime snapshots; disabling background evaluation
does not by itself disable manual evaluation. Missing explicit origin, unsupported
provider, changed runtime settings or replaced workspace invalidate qualification.
The candidate does not issue grants, disclose prompt content or authorize any
live request; payload bounds and atomic admission remain separate gates.

The read-only desktop-main Taskmaster disclosure preview (`GET /settings/privacy/taskmaster-disclosure`)
derives independent manual and background disclosures for the current adopted
workspace from `PreparedTaskmasterRoute` and the code-owned Taskmaster prompt
bounds: non-repository workspace observations (up to 16 recent for
`session_observations` and background, or up to 128 for manual `workflow` /
`source_code`), up to 16 proposed recommendations, rollup snapshots up to
131,072 bytes (`privacy_authority/taskmaster_route.rs`), signed reference knowledge, and bounded repository
context (zero repository files for `session_observations`; for `workflow` and
`source_code`, up to 32 files, 65,536 total bytes, depth 5, 2,000 traversed
paths, and effective exclusions, with background capped at 8,192 bytes per file
and no path catalog while manual allows progressive 8,192-byte ranges up to
32 ranges / 65,536 bytes from a single file plus a bounded path catalog of up
to 512 paths / 16,384 bytes). Both manual and background retain existing
downstream recommendation/workflow approval gates; disabling background
evaluation (globally or per workspace) omits `background` while retaining
`manual`. The preview exposes no raw prompts/files, fingerprints, approval
tokens or grants (originally reporting `dispatchIntegration: "not-integrated"`,
now `"active"`).

Taskmaster preference-revocation ordering runs inside `POST /settings/taskmaster`
(`replace_settings_with_durable_reconcile`), under the Taskmaster settings
persistence owner (`PERSISTENCE_LOCK`, `.evaluation.lock`, and runtime data
lock, with the authority store innermost), before assessment-access redaction
or durable publication of `evaluations.json` and `settings.json`. Unchanged
effective settings (including toggling only `automaticKnowledgeUpdates`) do not
discard grants. Changing only background triggers or cadence (`enabled` globally
or per workspace, `backgroundBrainAnalysis`, `dailyEvaluationLimit`, or `minIntervalMinutes`) revokes only
`TaskmasterBackground`, preserving `TaskmasterManual` and `Peon` grants.
Changing effective `selection`, `contextLevel`, or `excludedPaths` (globally or
for any workspace override), or replacing missing/unreadable `settings.json`,
atomically revokes both `TaskmasterManual` and `TaskmasterBackground` in one
authority revision (`Store::revoke_taskmaster`) while preserving `Peon` grants.
Input validation failures (`422`) occur before the revocation boundary and do
not revoke grants. Failed durable revocation returns `503 Service Unavailable`,
retains the local denial fence until matching retry or recovery, and leaves
`settings.json`, `evaluations.json`, and assessment access unchanged. Any
post-revocation reconciliation or settings-write failure returns `503 Service
Unavailable` and leaves the old preference revoked rather than automatically
reauthorized.

Desktop-main-only Taskmaster reviewed-disclosure consent approval uses
`POST /settings/privacy/taskmaster-disclosure/review` (strict JSON body
selecting exactly one purpose, `taskmaster_manual` or `taskmaster_background`,
with no caller-supplied workspace, route, model, context level, exclusions, or
limits) to return a single-use, TTL-bounded, memory-only review token and
observed authority revision (`Cache-Control: no-store`, `state: "review-ready"`,
now `dispatchIntegration: "active"`). `POST /settings/privacy/authority`
accepts fixed-purpose `approveTaskmasterManual` and `approveTaskmasterBackground`
actions carrying only `expectedRevision` and `reviewToken`: each consumes its
token once, enforces purpose and revision equality, and atomically writes the
single-purpose grant under `projection_lock` -> `HarnessStore` ->
`PersistenceGuard` -> `TaskmasterRuntime.data` -> innermost `Store` after
revalidating the adopted workspace, harness catalog revision, Taskmaster
settings/generation, and ambient proxy policy. Any authority mutation or
recovery clears pending challenges. The desktop-main bridge (`electron/privacyAuthority.ts`),
narrow preload methods (`getTaskmasterDisclosure`, `prepareTaskmasterDisclosureReview`,
and `mutatePrivacyAuthority` with `approveTaskmasterManual` / `approveTaskmasterBackground`),
and `PrivacyAuthoritySettings` UI expose the read-only Taskmaster preview and
independent two-step explicit/automatic review and confirmation flow while
validating exact sidecar bounds, queuing reviews behind desktop settings writes,
keeping Peon desktop settings recovery scoped strictly to Peon (now reporting
`dispatchIntegration: "active"`).

Catalog and inference-trust preference-revocation ordering runs before durable
publication under the existing catalog/trust mutation owners with
`privacy_authority::Store` innermost:
- Harness catalog writes (`POST /harnesses`, `PUT /harnesses/:id`,
  `DELETE /harnesses/:id`, and `POST /harnesses/:id/remove-profile`)
  run `HarnessStore::mutate_at_with_before_publish` under
  `projection_lock -> HarnessStore::write_lock -> harnesses.json.lock`.
  Validation, revision-conflict, and mutation errors occur before revocation.
  Non-Peon, non-inference edits (such as display renames or session-only
  harnesses) preserve existing grants. Changes to effective Peon provider
  definitions revoke `Peon` (`Store::revoke_purpose`); changes to native
  Taskmaster profiles (`NativeProfile::resolve_from`) or custom `inference`
  capabilities revoke both `TaskmasterManual` and `TaskmasterBackground`
  (`Store::revoke_taskmaster`); changes affecting both (including shadowing or
  unshadowing `"ollama"`, dual-capability harnesses, or built-in overrides that
  alter both Peon and native Taskmaster profiles) atomically revoke all
  purposes in one revision (`Store::revoke_all`). Failed durable revocation
  returns `503 Service Unavailable` (`privacy_revocation_required`), retains
  the local denial fence, and leaves `harnesses.json` and `harness_catalog`
  unchanged; post-revocation write failures leave authority revoked rather than
  reauthorized.
- Custom inference adapter trust changes (`POST /settings/taskmaster/inference`)
  run under `HarnessStore -> PersistenceGuard -> innermost Store`, validating
  input (`422`) and document/trust revision (`409`) first and atomically
  revoking both Taskmaster purposes (`Store::revoke_taskmaster`, preserving
  `Peon`) before publishing `inference-trust.json`; failed revocation returns
  `503 Service Unavailable`, retains the local denial fence, and leaves
  `inference-trust.json` unchanged.
- `ProviderManager::reconcile_harness_provider_settings` revokes `Peon` before
  mutating an already-established saved `peon_selection` or its selected
  provider availability, leaving established settings unchanged and retaining
  the local denial fence if revocation fails.

Packaged native recovery qualification and live caller dispatch
admission/result publication wiring remain separate gates.

Source-level live Peon dispatch admission and result-publication
revalidation are wired across all three Peon callers — title inference and
output/status inference (`runtime/peon_runtime.rs`) and final ending scan
(`runtime/terminal_runtime.rs` + `final_scan.rs`) — for both direct Ollama
HTTP and CLI Peon providers. In production builds (and in tests with an
attached authority `Store`), every Peon attempt runs exclusively through
`privacy_authority::peon_dispatch` (`run_peon_title_for_caller` /
`run_peon_output_for_caller`), while `ProviderManager::run_prompt_with_applied_timeout`
fails closed with `AttemptOutcome::BlockedPrivacy` in production so no
unguarded Peon bypass remains: it checks enabled/capped state first, captures
`PreparedPeonRoute` and an exact stored Peon `Grant` revision, and never
silently falls back to another provider. Ollama routes drive
`QualifiedRoute::execute_guarded` on a dedicated blocking-thread Tokio runtime
with an outer gate composing caller liveness, adopted workspace ownership, and
`ProviderManager::with_peon_privacy_selection_locked` outside innermost
`Store::with_admission`. CLI Peon routes resolve and canonicalize the
configured executable target (`peon-cli-v1` fingerprint binding provider,
command, canonical executable path, args, model template/selection, reasoning
effort, and prompt transport, with `endpoint: null` and `Execution::Unknown`),
spawn that exact resolved executable through `ProviderManager::run_peon_cli_guarded`
with `Store::with_admission` innermost around `command.spawn()`, and invalidate
the route if the executable path or definition changes. Before persisting any
title, Peon observation, workflow observation, or final-scan snapshot (JSON or
SQL), the caller revalidates `PeonAdmissionReceipt::revalidate_for_publication`
and discards stale results if authority, route, or workspace changed after
send. Privacy blocks and post-send discards report
`PeonSchedulerState::Blocked` (`"blocked"`), `AttemptOutcome::BlockedPrivacy`,
`error_summary: None`, and typed reason codes
(`privacy_awaiting_acknowledgement`, `privacy_changed_route_or_scope`,
`privacy_revoked`, `privacy_recovery_unavailable`, `privacy_proxy_unqualified`,
`privacy_authority_unavailable`, `privacy_discarded_after_send`) without
labeling blocked work as a failed external request, while deterministic
session reads and ending finalization continue. The Desktop session inspector
surfaces `PeonSchedulerState::Blocked` (`privacy_*` reasons) outside debug
metadata via a non-error `role="status"` notice (`peonPrivacyBlockedNotice`)
that opens Settings -> Model providers directly for review/approval or recovery.
Live Peon enforcement is now active (`dispatchIntegration: "active"`).

As specified in [ADR 0139](../docs/adr/0139-provider-authorization-status.md),
the read-only previews include informational status for each available purpose
(`authorization` for Peon, `manualAuthorization` and `backgroundAuthorization`
for Taskmaster). An exact binding is `authorized`, a different binding for
the same workspace identity and purpose is `changed`, and absence is
`missing`. A failed authority check is `unavailable`. Older responses without
status cannot establish permission. The desktop groups changed or missing
permissions in a workspace notice. Preview status never authorizes dispatch.

The read-only desktop-main Peon disclosure preview derives the current
retained workspace and exact applied/saved qualified Peon route (direct Ollama
HTTP with canonical origin endpoint, or resolved CLI provider with
`endpoint: null` and `Execution::Unknown`). Version 1
reflects the actual prompt builders: output/status/final scan includes a
prefix of at most 4,096 Unicode scalar values; title inference includes an
instruction prefix and recent terminal suffix of at most 4,096 scalars each,
plus the contextual-refinement presence flag. Both include at most 32 distinct
positive `u64` PR numbers, each at most 20 source digits, derived from the full
available terminal output (output/final scan) or user instruction (title) even
beyond the excerpt.
These are content limits, not encoded HTTP byte counts; terminal data may
contain private material. The preview does not expose prompt excerpts,
fingerprints, a reusable approval token or grant issuance.

The desktop-main Peon reviewed-disclosure approval slice keeps the read-only
preview endpoint unchanged and adds a two-step desktop-private approval flow:
`POST /settings/privacy/peon-disclosure/review` captures the live adopted
workspace, qualified Peon route (Ollama or CLI), and observed authority revision, then
returns the exact disclosure payload with a single-use, TTL-bounded,
memory-only review token (never persisted or reused, never containing raw
prompts or fingerprints). `POST /settings/privacy/authority` with
`action: "approvePeon"` accepts only the observed `expectedRevision` and
`reviewToken`, consumes the token immediately, acquires the workspace-adoption
fence (`projection_lock`) across live workspace/route revalidation, selection
and route policy rechecks under the provider mutation owners (`operation_state`
then `settings`), and the innermost authority store commit, and durably writes
the Peon grant while preserving unrelated purpose and workspace grants. Store
revocations/recoveries and local denial fences invalidate pending reviews. The
desktop-main bridge and Settings UI expose this two-step review and explicit
confirmation flow while preserving the separate read-only preview (now with
`dispatchIntegration: "active"`).

Source-level live Taskmaster Brain analysis CLI disclosure, reviewed-disclosure
approval, process-start admission, and post-send result-publication
revalidation are wired in `privacy_authority/taskmaster_route.rs`,
`privacy_authority/taskmaster_dispatch.rs`, and `taskmaster/brain_analysis.rs`
for read-only Codex (`codex`) and Claude Code (`claude-code`) routes across
manual (`Purpose::TaskmasterManual`) and automatic background
(`Purpose::TaskmasterBackground`, gated by `backgroundBrainAnalysis`) runs:
- `PreparedTaskmasterRoute` qualifies both direct Ollama HTTP routes
  (disclosure version 1, canonical origin endpoint) and Brain analysis CLI
  routes (disclosure version 2, `endpoint: null`, `Execution::Unknown`,
  `Context::SourceCode`, empty `exclusions`, and `"taskmaster-brain-cli-v1"`
  SHA-256 fingerprint over provider, command, `invocation_path`,
  `canonical_path`, model, optional reasoning effort, and Windows registered
  Codex identity when present). Symlinked dispatchers (e.g. `mise`) and shebang
  shims launch `invocation_path` (normalized for Windows) to preserve
  `argv[0]`/`$0`, while re-verifying both paths on revalidation so symlink
  retargeting or `PATH` shadowing invalidates stale grants.
- CLI disclosures truthfully report direct read-only CLI workspace inspection
  (`mode: "cli_read_only"`, `cliDirectReadOnlyRepositoryInspection: true`,
  `sidecarFileCapsEnforced: false`), reasoning effort, up to 10 recent workflow
  observations (240 chars description / 300 chars evidence each), verified
  signed Brain reference pages (up to 153,600 bytes embedded, remainder
  read-only), and background guardrails (4 runs/day, 60-minute workspace
  cooldown when automatic).
- In production builds (and tests with an attached authority `Store`), every
  manual and background Brain analysis trigger checks
  `prepare_brain_admission` before reserving background usage budget or
  persisting a `Running` run, returning non-failure `outcome: "blocked"` with
  typed `privacy_*` codes and zero spawns on denial. At spawn time,
  `TaskmasterAdmissionReceipt::admit_process_spawn` re-verifies workspace and
  CLI executable outside locks, then acquires `projection_lock -> HarnessStore
  -> PersistenceGuard -> TaskmasterRuntime.data -> innermost
  Store::with_admission` around `command.spawn()`. Before publishing
  recommendations or saving a snapshot, `admit_publication` executes publication
  under `projection_lock -> HarnessStore -> PersistenceGuard ->
  TaskmasterRuntime.data -> innermost Store::with_admission` (via
  `tokio::task::spawn_blocking`); any mid-flight revocation or drift discards
  output and records `BrainAnalysisRunState::Blocked` (`blockedReason:
  "privacy_discarded_after_send"`, `error: None`, excluded from background
  cooldown).
- The Desktop bridge (`electron/privacyAuthority.ts`, `src/privacyAuthority.ts`,
  `src/brainAnalysisApi.ts`), `PrivacyAuthoritySettings.tsx`, and
  `RecommendationsPanel.tsx` (`labels.ts::brainPrivacyBlockedNotice`) validate
  and render CLI Taskmaster disclosures and non-error `role="status"` blocked
  notices with direct navigation to Settings -> Model providers, refreshing
  availability on `orkworks:privacy-authority-changed`.

Packaged macOS and Windows native recovery qualification and active dispatch
integration (`dispatchIntegration: "active"`) are now implemented:
- `privacy_authority/storage.rs` safely creates a missing immediate
  `~/.orkworks` directory under an existing canonical/anchored grandparent on
  fresh macOS/Linux (`0700`) and Windows NTFS (`child_inherited` without
  following reparse points) installs while still failing closed on missing
  grandparents or symlinked/non-directory parents.
- `apps/desktop/scripts/qualifyPackagedPrivacyRecovery.mjs` (`pnpm
  qualify:packaged-privacy`) qualifies the real packaged Electron binary
  (`OrkWorks.app/Contents/MacOS/OrkWorks` / `win-unpacked/OrkWorks.exe`,
  loading compiled `dist-electron/settingsMemory.js` and
  `dist-electron/privacyAuthority.js` from `resources/app.asar` and probing
  native `fs-ext`) against the real packaged `--release` Rust sidecar
  (`orkworksd` / `orkworksd.exe`) across fresh install, upgrade stale-backup
  recovery (`invalid` and `missing` primary with injected publication failure
  and retry), ordinary-startup grant preservation, global revocation, and
  native local custody verification (`0700`/`0600` owner-only on macOS;
  protected single-user-SID NTFS DACL on Windows).
- PR CI (`.github/workflows/pr-ci.yml` `packaged-privacy-qualification` matrix
  on `macos-15` arm64 and `windows-latest` x64) qualifies unsigned packaged
  app bundles on privacy/settings/packaging changes, and `.github/workflows/release.yml`
  runs `pnpm qualify:packaged-privacy` against the signed/notarized macOS and
  Authenticode-signed Windows packaged artifacts prior to release upload.
- Sidecar authority/disclosure endpoints and Desktop bridge parsers now emit
  and require `dispatchIntegration: "active"`, and `PrivacyAuthoritySettings.tsx`
  reflects live enforcement across Peon and Taskmaster while truthfully stating
  that revocation stops future sends and discards in-flight results without
  recalling already-sent data. Independent provider terms and operator/legal
  release gates remain tracked under #2171, and out-of-band profile rollback
  remains a documented custody limitation.


## Dispatch admission

Reuse the existing sidecar provider and context boundaries; a UI toggle
alone is not sufficient. In the original baseline at commit
[c99cfda7](https://github.com/Rambolarsen/orkworks/commit/c99cfda7dc942cfa60a78fd7a3a05cc5d857f960),
Peon used `runtime/peon_runtime.rs` (title/output) and
`runtime/terminal_runtime.rs` (ending scan), entering `providers.rs`, while
Taskmaster evaluation used `taskmaster/evaluator.rs` and
`taskmaster/runtime/inference.rs`. Following
[ADR 0133](../docs/adr/0133-simplified-read-only-brain-analysis.md) (PR #3105),
legacy Taskmaster model evaluation (`invoke_authorized_inference`, `rollup.rs`,
and `assessment_context.rs`) was removed: `taskmaster/evaluator.rs` now runs
only deterministic Peon observation refreshes and triggers optional background
Brain analysis on git `HEAD` advance, making `taskmaster/brain_analysis.rs`
(read-only Codex/Claude CLI; Ollama excluded) the sole live Taskmaster LLM
engine. As defense in depth, legacy unreferenced Taskmaster invocation helpers
in `providers.rs` (`invoke_taskmaster_definition`,
`invoke_native_taskmaster_prompt_with_response_shape`, and
`invoke_registered_codex_taskmaster_prompt`) are restricted to `#[cfg(test)]`
(and dead `invoke_native_taskmaster_prompt_controlled` is removed) so no
unguarded production Taskmaster inference path remains in `ProviderManager`.
Live CLI privacy admission for `taskmaster/brain_analysis.rs` is wired through
`privacy_authority::taskmaster_dispatch`, and packaged macOS/Windows native
recovery qualification (`apps/desktop/scripts/qualifyPackagedPrivacyRecovery.mjs`)
is wired in PR CI and `release.yml` with `dispatchIntegration: "active"`. Native/custom process
and Ollama HTTP paths have existing dispatch-gate callbacks. Compose the privacy
claim into those existing gates instead of replacing knowledge, adapter,
cancellation, workspace, provider or input-revision checks; avoid an alternate
unchecked production entry point. Keep setup-only probes separate with a
code-owned synthetic payload type, not a caller-supplied permission flag.

At preparation capture purpose, workspace/instance, effective route identity,
grant identity and content scope. Revalidate at first external effect (HTTP
send or process start) and all later retry/dispatch boundaries. Compose locks
using the existing provider/workspace/input/transport admission checks first,
then the privacy document owner as the innermost lock covering start; never
acquire an existing provider/workspace/input lock while holding the privacy
owner. Mutations capture/revalidate the current workspace and route using the
same existing owners before acquiring the privacy owner; publish preferences
after release, with existing settings revision checks. Global revoke needs
only the privacy owner and must never call back into existing owners. Verify
this order against every current transport variant during the first slice. Hold only a
short admission/revoke serialization across the start/poll decision, never
across model execution, external I/O completion or process drain. For a pending
HTTP send, recheck before each poll of the actual connection driver, not an
independently queued application request; process launch admission
must cover the actual start. A stale/cancelled/revoked attempt cannot dispatch
again or publish output after its authority is invalidated. Once data has
already crossed the boundary it cannot be recalled: stop later sends, discard
stale results and report the limitation. Do not silently fallback on denial.
Return typed blocked reason and feature in local status; distinguish
unconfigured, awaiting acknowledgement, changed route/scope, revoked,
recovery unavailable, and existing provider/proof failures. Do not label
blocked or pending work as a failed external request. Deterministic local
observations, existing session reads and retention continue.

## Verified Codex updates on macOS

[Issue #3467](https://github.com/Rambolarsen/orkworks/issues/3467) is in
native qualification. See [ADR 0141](../docs/adr/0141-verified-codex-qualification.md)
for the isolated test procedure.
The existing exact-path contracts above remain in effect until qualification.
The goal is to keep a reviewed permission across a routine Codex upgrade
without letting a different tool inherit access to workspace content.

### User choice and scope

- Offer **Trust verified Codex updates** unchecked during a fresh review for
  each of Peon automatic observation, Taskmaster on request and automatic
  Taskmaster. Explain which tool, publisher, version, workspace and data are
  covered. Show the choice and newest accepted release in grant management.
  Users can revoke or replace one permission with an exact review.
- Keep all existing approvals exact. Bind the choice and observed executable
  to a single-use review token and the current document revision. A switch
  of policy requires a fresh disclosure. Confirmation cannot supply paths,
  publisher, version or measured evidence. An upgrade during review requires
  a new review. A preview never advances trust or starts a model request.
- Only the built-in Codex CLI invoked through the fixed Homebrew launcher
  under `/opt/homebrew` or `/usr/local` can qualify. Pin that prefix, command
  and invocation path. Require the direct link to the matching
  `Caskroom/codex/<release>/bin/codex` regular native executable. Reject
  nested redirects, overrides, wrappers, scripts, aliases and other installs.
  Other providers and platforms keep their existing behavior.
- Preserve every other binding input, including directory identity, purpose,
  model, effort, argument templates, prompt transport, execution, exclusions,
  context and disclosure version. Compute the stable transport digest from
  the same typed inputs as each exact route, substituting a versioned verified
  product identity only for the changing executable target. Separate the
  digest domain from legacy grants. A mismatch requires review.

### Evidence and launch

1. The sidecar validates the actual executable against a fixed Apple Developer
   ID Application requirement for OpenAI team `2DC432GLL2` and product
   identifier `codex`, including the Apple chain and Developer ID certificate
   constraints. Verify the signature strictly across slices. A team label,
   file name or ad hoc signature is insufficient. A publisher change requires
   a new product decision.
2. Measure the executable bytes and obtain a bounded, exact stable
   `codex-cli MAJOR.MINOR.PATCH` version from the same verified image.
   Use a private, empty working directory, closed stdin, minimal environment,
   no workspace, user configuration or credentials and a short timeout.
   Reject extra output, prereleases, overflow, ambiguous components, failed
   probes and disagreement with the install directory. A signing timestamp
   cannot establish release ordering. Never execute an unverified candidate
   to establish eligibility. Keep probes off the renderer and outside locks.
3. Bind both the probe and the actual launch to the verified bytes. Qualify
   an owner-private native executable snapshot under sidecar custody, created
   from an opened source with replacement checks. Pin it through launch,
   verify its signature and digest, and preserve Codex invocation semantics.
   Do not launch through the mutable Homebrew link after checking it.
   Clean temporary copies on every exit and recover orphaned copies safely.
   If signing, executable custody, sandbox behavior or resource discovery
   cannot be established, leave the option unavailable. Never substitute
   an unchecked launch. An exact review remains available separately.
4. Revalidate current source and launcher identity, workspace generation,
   settings, scope, revocation and observed grant revision at admission.
   Pin the exact image for each attempt. A changed target during preparation
   cancels that attempt. A change during execution invalidates publication,
   even if the next attempt could accept the new target. Cover Peon title,
   output, ending scan and capture paths plus manual and background Brain
   analysis. No fallback, budget consumption on denial or stale result reuse.
5. Keep document and grant revision checks through launch. For a result
   from an admitted launch, recheck the exact binding, post-upgrade grant
   revision and exact verified release under the authority lock. A completed
   edit to another grant alone cannot invalidate that result. Revocation,
   replacement (including reapproval), pending recovery or denial still
   blocks publication. Keep all route and executable checks above.

### Persistence, compatibility and recovery

Use the existing authority owner, bounds, denial fence and atomic publication
protocol. Version 1 continues to represent exact grants only. Read both
versions. Write version 2 only while an opted-in grant is present. Each
opted-in grant retains the stable binding, the highest admitted numeric
release tuple and its exact image digest. Reject malformed or misplaced
update evidence and unknown policies. Keep measurements private.

An equal version requires the same digest. A lower version or a rebuilt
same-version binary needs fresh review. For a higher verified version, compare
the observed grant and document revisions and durably advance that grant's
version and digest **before** any workspace-bearing launch. Rotate both
revisions, preserve unrelated grants, then revalidate under the existing
admission order. A conflict restarts preparation. A failed write blocks
dispatch. An unsuccessful launch never lowers the recorded version.
Read-only checks may report eligibility but cannot advance the stored floor.

Older strict readers reject version 2. Explain this before opting in.
Before downgrading OrkWorks, revoke or replace all update grants in a
supporting build to publish version 1. Verify that rollback preserves
unrelated exact grants. Never advise resetting all permissions to downgrade.
Interrupted publication and unreadable state retain existing recovery rules.
The floor protects against a tool downgrade with intact authority storage.
It cannot detect restoration of the entire machine to an older snapshot.

### Implementation and acceptance

1. Qualify the isolated macOS verifier and launch mechanism first. Exercise
   genuine signed stable releases A and B, a moved link, wrong signer or
   product, modified bytes, malformed versions, same-version replacement,
   rollback, missing tool and a swap between measurement and launch. Prove
   no candidate receives workspace data before admission. Use synthetic
   inputs and no model account. Gate availability on native evidence.
2. Add dual-version storage tests for mixed grants, interrupted writes,
   concurrent upgrade and revoke, restart after B, B to A rollback and
   downgrade to an exact-only document. Test that unused previews and
   cancelled reviews never mutate state.
3. Wire the private review contract and both dispatch implementations.
   Verify exact scope isolation, disabled background mode, unchanged legacy
   behavior, failure notices, reapproval, revocation and discarded in-flight
   results. Check that neither tokens nor image digests appear in logs.
4. Verify source and packaged macOS behavior independently before advertising
   support. Test unaffected platforms and current exact authorization routes.
   Record the implementation decision in an ADR before dependent code.

**Plan review — Investigate.** Dependencies 4/5 (macOS signing, Homebrew,
sidecar and desktop). Blast radius 5/5 (three outbound uses). State changes
4/5 (mixed grants and strict old readers). Reversibility 3/5 (explicit
conversion before app downgrade). Uncertainty 5/5 (native launch custody
and two-release evidence still required). Total 21/25. Gate runtime work on
owner approval and native evidence.

**Development evidence, macOS arm64.** The Homebrew 0.177.4 executable
passed strict all-architecture validation against the product requirement.
The same-team `codex-exec-server` failed that requirement. An unbound
Info.plist and zero source version ruled out metadata-only comparison.
A byte-identical, privately copied and reverified executable reported
`codex-cli 0.177.4` with empty stderr and closed stdin in an isolated home.
The generic version parser accepts loose text, so it cannot establish the
floor. This check proves neither a second release nor workspace launch
equivalence. The package also ships `codex-code-mode-host` and
`codex-exec-server`. Qualify any required helper under its own product
requirement and the same release custody, or keep the option unavailable.
Never search the ambient path to recover a missing helper.

**Release provenance boundary.** In the official Apple silicon packages
0.177.3 and 0.177.4, the main tool and execution server report their
respective versions. The code-mode host rejects `--version`. Its signature
identifies the product but does not independently establish membership in
the selected release. The native fixture pins the combined contents against
the two reviewed archives. Those test pins confer no runtime authority.
Future packages require authenticated release evidence covering the complete
set of required helpers. A local package manifest or an incidental version
string in an executable cannot establish that evidence. Qualification must
also establish resource lookup and actual sandbox behavior before activation.

### Authenticated release list

The owner approved an automatically refreshed OrkWorks-signed list for
[#3467](https://github.com/Rambolarsen/orkworks/issues/3467). See
[ADR 0142](../docs/adr/0142-signed-codex-catalog.md). Cover the main tool,
execution server, code-mode host, packaged search tool and package manifest
together. The signed list supplies the expected digest for an exact stable
version. It cannot replace the opt-in, on-device product checks, image
custody or per-grant rollback floor. Never query a remote service with the
installed version, package digest, session, grant or workspace identity.
No automatic app or coding-tool installation is authorized.

## Implementation sequence and review gates

1. Implement the versioned authority format and innermost lock/admission order
   against current source; implement bounded fail-closed store and desktop authority
   API with cross-instance tests, without enabling any new dispatch route.
   Include crash-boundary, stale write, corruption and missing-store checks.
2. Join preference recovery and disclosure flow to the authority: preserve
   upgrades, clear/revoke-before-preference ordering, explicit grant,
   background/manual distinction, current scope/destination display and
   durable failure status. Test setup-only probes and absence of content
   in diagnostics. Review effective route and capability identity mapping.
3. Integrate all Peon modes, then all Taskmaster actual dispatch paths through
   the shared existing transport gates; ensure direct and retry paths cannot
   bypass the purpose claim. Validate against the current source call graph
   (including plan review as native handoff, not inference).
4. Qualify controlled development receivers: no sends unconfigured or denied,
   selected context allowed, exclusions omitted, no fallback on blocked
   transport, stale/cancelled preparation and clear/recovery/reconfigure
   cases; HTTP pending polls and actual child start; workspace A/B isolation
   and native/custom adapter identity; no real model accounts. Test upgrade
   with saved selections and deliberately stale settings backup.
5. Verify packaged fresh/upgrade on macOS and Windows with exact build IDs,
   native launch and local custody evidence; independent provider terms and
   operator/legal decisions remain release gates under #2171.

The owner approved this concrete design on 2026-12-03. Dependent
implementation must preserve the design and verification gates. Each delivery PR records the reviewed code diff, smallest
targeted reliable pass/fail check and applicable repository review gates.
No change to existing retention/destructive policy is authorized here.

## Planning review disposition

Ready for scoped implementation; owner approved this design on 2026-12-03. The existing
`WorkspaceIdentity` retains a native directory handle and compares native
identity on revalidation; `workspace_dispatch_gate` fences path/instance and
the start callback; `taskmaster/runtime/inference.rs` joins native, registered
and custom provider gates. These are the existing mechanisms to reuse, not
authority to trust new data. Peon's ending scan has a separate entry and
must not be overlooked. The desktop settings backup test and actual manual/
background traces establish the need for independent durable authorization.
Dependencies 4/5 (desktop, sidecar, shared settings/transport and native
platform verification); blast radius 5/5 (all workspace-content inference);
state change 3/5 (additive default-deny grant data, no history deletion);
reversibility 3/5 (source changes can revert, but never reactivate old grants
during a rollback; unsupported older binaries must be disclosed as lacking
this control); uncertainty 4/5 (Windows atomic/durable replacement and
identity qualification, every live transport and actual provider destination).
The first slice must qualify storage, recovery and lock order on both native
platforms before enabling dependent routes. A full out-of-band profile
rollback remains a documented custody limitation, not a solved guarantee.

## Verified Claude Code updates on macOS

Owner-approved design for [#3717](https://github.com/Rambolarsen/orkworks/issues/3717).
[ADR 0150](../docs/adr/0150-verified-claude-code.md) covers native qualification.
Current Apple silicon source builds implement this opt-in. Existing permissions stay exact unless
the owner explicitly opts in during a new review.

- Restrict eligibility to the built-in Apple silicon Homebrew launcher
  `/opt/homebrew/bin/claude` directly linked to
  `/opt/homebrew/Caskroom/claude-code/MAJOR.MINOR.PATCH/claude`.
  Exclude overrides, wrappers, alternate channels and indirect paths.
- Require the pinned Apple product and team, signed Anthropic manifest,
  matching release, platform, name, size and digest. Reject ambiguous
  evidence. Verify the private image before use. Never execute a candidate
  to discover whether it is trustworthy.
- Apply the Codex admission, publication and recovery invariants above with
  a distinct Claude identity. Preserve all other route and scope inputs.
  Record the highest admitted numeric release and digest per grant. Reject
  rollbacks and same-version replacements. Never silently change policies.
- Offer **Trust verified Claude Code updates** unchecked separately for Peon,
  on-request Taskmaster and automatic Taskmaster. Show the matched policy
  independently of the draft choice. Explain failed verification and direct
  the user to review the affected purpose. Preserve denial, revocation and
  exact review even if verified updates are unavailable.

[ADR 0151](../docs/adr/0151-claude-catalog.md) defines the independent
Claude catalog. A read-only publisher verifies original Anthropic manifests
every six hours. The dedicated signer retains the latest 128 measurements.
Clients must verify the separate pin, scope, freshness and release floor
before using evidence. No per-installation version queries are permitted.
