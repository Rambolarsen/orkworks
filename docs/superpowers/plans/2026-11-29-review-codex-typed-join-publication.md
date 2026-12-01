---
type: Qualification Plan
title: Qualify dormant Codex typed join and capture publication
description: Bounded Stage 3 plan for the dormant Codex capture producer joining canonical leaves, five-resource custody, strict workspace/readiness reads, prequalified evidence, and race-fenced publication.
tags: [orkworks, review, codex, capture, publication, qualification]
status: stable
workflow_status: completed
---

# Qualify dormant Codex typed join and capture publication

Outcome: complete **Stage 3** of
[the capture qualification roadmap](2026-11-22-review-codex-capture-qualification.md)
by implementing and qualifying a **dormant** producer joining exact stock
catalog resolution, Stage 1's fixed five-resource physical observer, `#1959`
strict fragment projection, strict active-selection and hook-observation
readiness reads, home/packaged-root custody, prequalified isolation/native/context
evidence witnesses, and Stage 2's checked `ConfigurationCaptureOwner` publication
fence—without activating Stage 4 production routes, custody bootstrap, or
prepared `Start`. Track
[#2327](https://github.com/Rambolarsen/orkworks/issues/2327) under
[#1899](https://github.com/Rambolarsen/orkworks/issues/1899),
[#1966](https://github.com/Rambolarsen/orkworks/issues/1966),
[#1972](https://github.com/Rambolarsen/orkworks/issues/1972), closed Stage 1
gates [#1981](https://github.com/Rambolarsen/orkworks/issues/1981) and
[#2304](https://github.com/Rambolarsen/orkworks/issues/2304), and closed Stage 2
enrollment [#2317](https://github.com/Rambolarsen/orkworks/issues/2317).

Authoritative contracts:
- [Complete Codex capture inventory and custody](../specs/2026-11-22-review-codex-capture-design.md) (`Capture, status and future admission`)
- [Ordinary-review catalog and integration leaves](../specs/2026-11-20-review-configuration-leaves-design.md) (`Catalog leaf v1`, `Integration leaf v1`, `Exact commitments and retention bounds`)
- [Freeze ordinary-review Codex isolation before capture](../specs/2026-11-20-review-codex-isolation-design.md) (`Future source-owned evidence before pure capture`)
- [Project the exact owned Codex hook fragment](../specs/2026-11-22-review-codex-fragment-design.md)
- [Qualify the fixed five-resource Codex physical observer](2026-11-28-review-codex-five-resource-observer.md) (Stage 1 complete)
- [Qualify controlled mutation coverage and shared capture-epoch enrollment](2026-11-28-review-codex-mutation-enrollment.md) (Stage 2 complete)

Pass condition: a dormant producer in `crates/orkworksd/` reproduces the
canonical `CatalogLeaf` v1 and `IntegrationLeaf` v1 encode/decode/digest
contract byte-for-byte against `docs/validation/ordinary-review-configuration-leaf-vectors.json`,
executes all slow observation/hashing outside `ConfigurationCaptureOwner::fence`
and application locks, drops all raw leaf/carrier/observation bytes before
publication, fails closed with one typed `Changed`/`Unavailable` result on any
injected race during slow reads or before final publication (releasing any
still-bound `LeaseHandle`), repeats fresh bounded validation on status with
single-flight `Busy` protection and without probing or extending the original
30-second expiry, preserves unchanged manual behavior (including workspace
switches without pinning `.sidecar.lock`), and passes native macOS arm64
end-to-end qualification against Stage 1's live five-resource `LeasePool`.

## Non-goals and preserved Stage 4 gates

- No Stage 4 activation decision, HTTP routes, desktop UI wiring, or production
  `CustodyPool` bootstrap activation in `main.rs`.
- No prepared `Start`, physical admission registry, durable attempt reservation,
  or session-creator modifications.
- No production native executable/model qualification runner or `SessionStart`
  helper-policy activation; Stage 3 enforces typed prequalified evidence witness
  contracts and denies whenever evidence is absent, unverified, or mismatched
  (never substituting booleans or synthetic fallbacks).
- No preview-time probes or mutating helpers: capture and status **never** call
  `resolve_tool_gate`, `probe_installed_tool`, `probe_isolation_advertisement`,
  `HarnessStore::with_locked_snapshot`, `HarnessIntegrationApplication::inspect`,
  `list_workspace`, `reconcile`, or `edit_workspace_memory`.
- No edits to frozen `crates/orkworksd/build.rs` and no changes to manual/ordinary
  launch, install, repair, uninstall, or inspection flows.
- Stage 4 concurrency note: dormant Stage 3 may wrap `LeasePool` (`&mut self`)
  behind a single `Mutex` (never held while acquiring `AppState` locks or
  `ConfigurationCaptureOwner::fence`); Stage 4 production concurrency across the
  four worker slots may later decouple slot dispatch so one 3-second RPC does
  not block the other three idle slots.

## Source seams inspected (`origin/main` `8af4ff60`)

| Seam | Merged Source Location | Stage 3 Consumption / Narrow Helper Needed |
| --- | --- | --- |
| Embedded stock catalog & resolver | `crates/orkworksd/src/harness/definition.rs` (`EMBEDDED_BUILTINS`, `BuiltinDocument::parse`, `parse_strict_json`), `harness/registry.rs` (`resolve_document`, `ResolvedHarness::build_launch`), `harness/store.rs` (`HarnessStore`) | Parse `EMBEDDED_BUILTINS` (<= 64 KiB) with `HarnessUserDocument::default()` only; add `ResolvedHarnessRegistry::matches_exact_stock(&self, stock: &ResolvedHarnessRegistry) -> bool` checking all definitions/origins/capabilities/compatibility and empty diagnostics (so overrides on non-Codex harnesses also deny stock capture) and `HarnessStore::path(&self) -> &Path`. Validate `build_launch(canonical_root, Some(model_id))` yields template `{ program: "codex", args: ["--model", model_id], cwd: canonical_root }`, then substitute `PrequalifiedNativeIsolationEvidence.canonical_executable` as the canonical absolute `program` for both `CatalogLeafV1.resolvedCommand` and `IntegrationLeafV1.finalCommand`. |
| Isolation rendering | `crates/orkworksd/src/runtime/codex_launch.rs` (`IsolationAdvertisement`, `render_isolated_arguments`) | Purely derive `finalCommand.argv` via `render_isolated_arguments(&base_args, IsolationAdvertisement::Advertised)` and verify exact equality with prequalified evidence plus argv count (<= 64) and per-arg byte (<= 1 KiB) bounds. Never call `probe_isolation_advertisement`. |
| Pure `#1959` fragment projector & expected fingerprint | `crates/orkworksd/src/harness/integrations/codex_fragment.rs` (`project_standard_posix_codex_fragment`) | Already injected into Stage 1's worker. Expose one pure helper `expected_standard_posix_codex_fingerprint() -> String` reusing the exact `portable_reporter_invocation_from_path` + `codex::command_bundle(..., ReporterPlatform::Posix)` calculation (zero ambient `HOME` or filesystem access). |
| Stage 1 five-resource physical observer | `crates/orkworksd/src/taskmaster/codex_capture_owner/{lease,observer}.rs` (`LeasePool::bind_and_observe_five_resources`, `revalidate`, `release(handle: LeaseHandle, ...)`, `FiveResourceObservation`, `LeaseHandle`, `ResourceTag`) | Run `bind_and_observe_five_resources` outside all application locks on macOS (`ttl = 30s`, `op_deadline = 3s`). Consume ephemeral `FiveResourceObservation` to build/hash leaves, then drop raw bytes immediately before publication. Handle `release` by value and `revalidate`'s auto-drain vs still-`Bound` return split explicitly. |
| Stage 2 shared checked owner | `crates/orkworksd/src/taskmaster/configuration_capture_owner.rs` (`ConfigurationCaptureOwner`, `CaptureFenceSnapshot`, `StartupEnvironmentIdentity`, `snapshot_if_available_matching_env`, `verify_publication`) | Snapshot `(owner_id, epoch, workspace_generation, startup_env)` before slow reads; require `1 <= snapshot.epoch < u64::MAX` and `snapshot.workspace_generation >= 1`. Add atomic leaf-lock publication methods `publish_if_current(&self, snap, live_env, preview_id)` (pure in-memory bounded table insertion under `fence` — zero closures, zero I/O, zero nested locks, out-degree remains `0` — so no controlled writer can enter between final check and publication), `verify_published(&self, preview_id, snap, live_env)`, and `unpublish(&self, preview_id)`. Never acquire `fence` while holding `projection_lock`, `workspace`, or store locks. |
| Strict workspace active selection & lease custody | `crates/orkworksd/src/metadata.rs`, `metadata/workspace_memory.rs` (`WorkspaceMemory`, `Owner`), `workspace_runtime.rs` (`WorkspaceLease::validate_directory`) | Add nonblocking `workspace_memory::Owner::is_editing(&self) -> bool` and a Unix-hardened read-only `try_read_workspace_memory_strict(&self, lease: &WorkspaceLease)`: open metadata dir (`O_RDONLY \| O_DIRECTORY \| O_CLOEXEC`) -> `lease.validate_directory(&dir)` -> `openat(dir_fd, "workspace.json", O_RDONLY \| O_NOFOLLOW \| O_NONBLOCK \| O_CLOEXEC)` -> `fstat` (`S_IFREG`) -> bounded read (`<= 64 KiB + 1`) -> `parse_strict_json`. Reject `NotFound`, parse/I/O/symlink/FIFO/non-regular errors, and in-progress edits (`is_editing()`). Hold `Arc<WorkspaceLease>` transiently during reads and downgrade to `Weak<WorkspaceLease>` in `PublishedCodexCapture` so workspace switches never pin `.sidecar.lock`. |
| Strict hook-observation readiness | `crates/orkworksd/src/metadata/hook_observation.rs` (`Store`, `Stamp`) | Add nonmutating `Store::read_strict(&self, lease: &WorkspaceLease)` using the same directory-pinned `O_NOFOLLOW \| O_NONBLOCK \| O_CLOEXEC` + `S_IFREG` + bounded read (`<= 64 KiB + 1`) + `parse_strict_json` helper, validating exact lowercase 64-hex `fingerprint` and valid RFC 3339 `observed_at`, plus `Stamp::matches_current()` (`Arc::ptr_eq` on `epoch`, `!busy`, `!integration_busy`). |
| Base64 & SHA-256 dependencies | `crates/orkworksd/Cargo.toml` (`base64 = "0.22"`, `sha2`, `serde_json`, `uuid`) | Already present; zero new dependencies required. |

## Dormant Stage 3 architecture and module layout

Add two focused dormant modules under `crates/orkworksd/src/taskmaster/` (exported
`pub(crate)` in `taskmaster/mod.rs`, zero production callers or HTTP routes):

### 1. Cross-platform canonical leaf codec (`codex_capture_leaves.rs`)

Implements the **complete** canonical `CatalogLeaf` v1 and `IntegrationLeaf` v1
schema from `docs/validation/ordinary-review-configuration-leaf-components.mjs`
(supporting all 3 platforms, all 7 adapter bindings, `0..=64` sorted inventory/resource
items, `required|observed`, and `regular|absent` with `Option<String>` base64 so
it directly encodes, decodes, and verifies `docs/validation/ordinary-review-configuration-leaf-vectors.json`
byte-for-byte, while the producer below narrows to the first Codex profile):

- **`CatalogLeafV1`:** closed field order `schemaVersion` (`1`), `kind` (`"ordinary_review_catalog"`), `ownerInstanceId` (UUIDv4 lowercase), `ownerRevision` (positive decimal string, `1 <= ownerRevision < u64::MAX`), `sidecarBuildId` (64 lowercase hex), `platform` (`macos_arm64` | `linux_x64` | `windows_x64`), `requestedToolId` (canonical stock ID), `modelId` (1..=256 UTF-8 bytes, rejects ALL C0 controls including `\t`/`\n`/`\r` and DEL), `builtinDocumentBase64` (canonical RFC 4648 padded base64, `<= 64 KiB` decoded), `userDocumentState` (`"absent"`), `resolverPolicy` (`"stock-registry-v2-default-user-v3-v1"`), `resolvedCommand` (`{program, argv, cwd}`). Cap: `128 KiB` encoded.
- **`IntegrationLeafV1`:** closed field order `schemaVersion` (`1`), `kind` (`"ordinary_review_integration"`), `ownerInstanceId`, `ownerRevision` (`1 <= ownerRevision < u64::MAX`), `workspaceId` (64 lowercase hex), `workspaceGeneration` (positive decimal string, `1 <= workspaceGeneration <= u64::MAX`), `catalogDigest` (64 lowercase hex), `selectedToolId`, `adapter` (`{binding, representativeToolId, policyVersion: "owned-integration-inputs-v1"}`; `representativeToolId` is `null` iff `binding == "none"`), `activeSelection` (`{revision, toolIds}` with `revision >= 0` and `0..=64` sorted unique stock IDs containing `selectedToolId`), `inventory` (`0..=64` sorted unique `{id, role, presence}`), `resources` (matching `0..=64` sorted `{id, role, path, state, bytesBase64}` with `<= 256 KiB` decoded regular bytes or `null` when `absent`; `required` forbids `absent`), `runtimePolicy` (`{terminalEnvironment: "terminal-v1", sessionReporting: "fresh-session-report-v1", promptHook: "disabled", worktreeInstructions: "none", initialInstruction: "exact-one-turn-v1"}`), `finalCommand`. Cap: `512 KiB` encoded; combined `CatalogLeafV1 + IntegrationLeafV1 <= 640 KiB`.
- **String, command, and base64 rules (exact parity with `mjs`):**
  - Identifiers: `^[A-Za-z0-9_-]{1,128}$`; stock IDs exclude `generic-shell`, `gh-copilot`, `gemini`.
  - Paths (`program`, `cwd`, resource `path`): scalar UTF-8 `1..=4096` bytes, rejects ALL C0 controls (`\t`/`\n`/`\r` included) and DEL, lexical absolute path (`posix.isAbsolute` on macOS/Linux; drive-letter or UNC on Windows).
  - `argv`: `0..=64` strings, each `0..=1024` UTF-8 bytes (preserving `""`), allowing `\t`/`\n`/`\r` and rejecting all other C0 controls (`0x00..=0x08`, `0x0B`, `0x0C`, `0x0E..=0x1F`) and DEL (`0x7F`).
  - Canonical decode (`decode_catalog_leaf`, `decode_integration_leaf`): rejects BOM, non-UTF-8, duplicate/reordered keys, trailing bytes, or non-canonical escaping by checking `encode(decoded) == raw_bytes`.
- **Domain-separated commitments:**
  - `catalogDigest = lowercase_hex(SHA256("orkworks.ordinary-review.catalog-input.v1\n" || C(catalogLeaf)))`
  - `integrationDigest = lowercase_hex(SHA256("orkworks.ordinary-review.integration-input.v1\n" || C(integrationLeaf)))`
  - `compute_leaf_commitments(...)` encodes both leaves transiently, enforces the 128/512/640 KiB caps, computes both digests, and drops both serialized buffers immediately before returning only `{ catalog_digest, integration_digest, catalog_bytes_len, integration_bytes_len }`.

### 2. Dormant typed-join producer & status revalidator (`codex_capture_producer.rs`)

- **Compiled first-profile constants:**
  - Platform: `macos_arm64` only (other platforms deny immediately as `CaptureError::UnsupportedProfile`).
  - Tool: canonical stock `"codex"` only; explicit caller-selected `model_id` (no default substitution).
  - Deterministic owner-derived `workspaceId`: `lowercase_hex(SHA256(canonical_workspace_root_utf8_bytes))` (rejects non-UTF-8 paths without `to_string_lossy()`).
  - Fixed five-resource inventory (lexicographically sorted; caller cannot supply, omit, duplicate, or weaken any item; all `presence = Required`, `state = Regular`):
    1. `codex-hook-fragment` (`native_owned_fragment`, `workspace/.codex/hooks.json`, projected `#1959` bytes `<= 16 KiB`)
    2. `installed-metadata-helper` (`installed_asset`, `home/.orkworks/hook-scripts/session-metadata.py`)
    3. `installed-reporter` (`installed_asset`, `home/.orkworks/hook-scripts/report-harness-event.sh`)
    4. `source-metadata-helper` (`source_asset`, `packaged-scripts/session-metadata.py`)
    5. `source-reporter` (`source_asset`, `packaged-scripts/report-harness-event.sh`)
- **Explicit typed evidence witnesses & environment snapshot (no booleans, no ambient probes):**
  - `EvidenceOwnerToken(Arc<()>)`: opaque live-owner identity checked by `Arc::ptr_eq` at capture start, final publication, and status revalidation.
  - `LiveCaptureEnvironment`: explicit struct `{ startup_env: StartupEnvironmentIdentity, env_home: Option<PathBuf>, codex_home_override: Option<OsString> }` with a `current()` production constructor (and direct struct injection in tests so `HOME`/`CODEX_HOME` drift tests stay parallel-safe without mutating process env). Capture verifies `live_env.startup_env == owner.startup_env`, `codex_home_override.is_none()`, `env_home` (when present) matches canonical `home_root`, and `state.harness_store.path() == home_root.join(".orkworks").join("harnesses.json")`.
  - `PackagedAssetRoot`: owner-retained canonical scalar UTF-8 path (`<= 4 KiB`) explicitly rejecting canonical `Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts")` (never falls back to developer checkout `scripts_source_dir()`).
  - `PrequalifiedNativeIsolationEvidence` (aligned with `#1946`): binds `evidence_owner: EvidenceOwnerToken`, `executable_custody: EvidenceOwnerToken`, `capture_owner_id`, `capture_epoch`, `workspace_generation`, `build_identity`, `platform`, `tool_id`, `model_id`, `verified_tool_version` (satisfying stock Codex `min_version` `[0, 114, 0]`), `capability_evidence_id` (opaque ASCII `1..=128`), `capability_evidence_revision` (`>= 1`), `canonical_executable` (`<= 4 KiB` scalar UTF-8 absolute path), `canonical_workspace_root`, `isolation_advertisement: IsolationAdvertisement`, `verified_base_command` (`{ program: canonical_executable, argv: base_args, cwd: canonical_workspace_root }`), and `verified_final_command` (`{ program: canonical_executable, argv: rendered_args, cwd: canonical_workspace_root }`). Capture denies if missing, `NotAdvertised`, or if any field disagrees with live stock resolution + `render_isolated_arguments`.
  - `PrequalifiedSessionStartContextEvidence`: binds `evidence_owner: EvidenceOwnerToken`, `capture_owner_id`, `capture_epoch`, `workspace_generation`, `build_identity`, and explicit `SessionStartContextPolicy` (never allows empty/suppressed/fallback policy; Stage 4 remains responsible for qualifying the real production helper policy).
- **Observer seam (macOS live `LeasePool` + test race-injection seam):**
  - Production macOS adapter wraps `codex_capture_owner::LeasePool` directly (`bind_and_observe_five_resources` with `ttl = 30s`, `op_deadline = 3s`, `revalidate(&handle, 3s)`, and `release(handle, 3s)` by value).
  - A private crate-internal `CaptureObserver` trait (implemented by the real macOS `LeasePool` adapter in production, and wrappable in `#[cfg(test)]` to inject mutations during slow observation/revalidation and right before final publication) enables deterministic race testing without altering production custody semantics or adding synthetic production bypasses.
- **Two-phase nonblocking capture & publication sequence (strict Level-0 lock discipline):**
  1. **Pre-I/O fence snapshot (outside legacy locks):**
     - Record `capture_started_at = Instant::now()`.
     - Call `capture_owner.snapshot_if_available_matching_env(&live_env.startup_env)` (denies `WriterInFlight`, `Uncertain`, `EpochExhausted`, `EnvironmentReplaced`). Require `1 <= snapshot.epoch < u64::MAX` and `snapshot.workspace_generation >= 1`.
     - Validate platform (`macos_arm64`), `model_id`, `PackagedAssetRoot`, `home_root` / `HarnessStore::path()` alignment, `codex_home_override.is_none()`, and exact `(owner_id, epoch, workspace_generation, build_identity)` bindings on both prequalified evidence witnesses.
     - Acquire and drop `AppState::workspace` and `AppState::harness_catalog` **sequentially** (never simultaneously, never acquiring `fence` under either):
       - From `AppState::workspace`: require `Some(ws)` with `ws.lease = Some(lease)` (deny if `lease` is `None`); clone transient `Arc<WorkspaceLease>`, `Arc<hook_observation::Store>`, `Stamp`, `canonical_workspace_root` (validating scalar UTF-8 `<= 4 KiB` and matching `PrequalifiedNativeIsolationEvidence`), and `metadata_root`, then drop `workspace` lock.
       - From `AppState::harness_catalog`: clone `Arc<ResolvedHarnessRegistry>`, then drop `harness_catalog` lock.
  2. **Slow bounded observation & hashing (outside ALL locks):**
     - Parse `EMBEDDED_BUILTINS` (<= 64 KiB) with `HarnessUserDocument::default()`, verify `live_registry.matches_exact_stock(&stock_registry)`, verify `codex.build_launch(canonical_workspace_root, Some(model_id))` yields template `{ program: "codex", args: base_args, cwd: canonical_workspace_root }`, derive `final_args = render_isolated_arguments(&base_args, IsolationAdvertisement::Advertised)`, and verify exact equality of `{ program: canonical_executable, argv: base_args/final_args, cwd: canonical_workspace_root }` against `PrequalifiedNativeIsolationEvidence` (including `<= 64` argv and `<= 1 KiB` arg bounds).
     - Strictly read `workspace.json` via `try_read_workspace_memory_strict(&transient_lease)` (also checking `!owner.is_editing()`). Validate `active_harness_ids`: `<= 64` unique canonical non-retired non-generic stock IDs containing `"codex"`, then sort by unsigned UTF-8 byte order for `IntegrationLeafV1.activeSelection.toolIds` (handling caller-ordered on-disk lists like `["codex", "claude-code"]` without rewriting `workspace.json`).
     - Strictly read `codex-hook-observation.json` via `hook_store.read_strict(&transient_lease)`, verify `stamp.matches_current()`, verify lowercase 64-hex `fingerprint == expected_standard_posix_codex_fingerprint()` and valid RFC 3339 `observed_at`, and drop the observation immediately.
     - Execute `observer.bind_and_observe_five_resources(workspace_root, home_root, packaged_root, 30s, 3s)` to obtain `(lease_handle, observation)`. Compute `expires_at = (capture_started_at + Duration::from_secs(30)).min(lease_handle.expires_at())`. Build and hash `CatalogLeafV1` + `IntegrationLeafV1` via `compute_leaf_commitments`, immediately dropping `observation` and all raw leaf bytes.
  3. **Atomic final verification & publication (fail-closed, zero disk recheck inside `fence`):**
     - Re-verify `Instant::now() < expires_at`.
     - Acquire and drop `AppState::workspace` and `AppState::harness_catalog` **sequentially**: verify `ws.lease` is `Some(cur)` with `Arc::ptr_eq(&transient_lease, cur)`, `Arc::ptr_eq(&hook_store, &ws.metadata.hook_observation_owner())`, `stamp.matches_current()`, and `Arc::ptr_eq(&live_registry, &current_registry)`.
     - Verify prequalified evidence `EvidenceOwnerToken` identity and allocate `preview_id = Uuid::new_v4()`.
     - Execute **one atomic owner-fenced publication step** `capture_owner.publish_if_current(&snapshot, &live_env.startup_env, preview_id)` under `ConfigurationCaptureOwner::fence` (still strict out-degree `0`: only checks `owner_id`, `live_env`, `check_available()`, `epoch == snapshot.epoch`, `workspace_generation == snapshot.workspace_generation`, and inserts `(preview_id, snapshot)` into a bounded in-memory publication map capped at the 4-slot custody bound—zero I/O, zero closures, zero nested locks). No controlled writer can enter between final epoch/owner verification and publication.
     - On ANY mismatch, race, capacity denial, or expiry: immediately call `observer.release(lease_handle, 3s)` (by value) and return one closed `CaptureError::Changed` / `CaptureError::Unavailable` (zero hidden repair, zero retry, zero partial publish).
     - On success: downgrade `transient_lease` to `Weak<WorkspaceLease>` (dropping the strong `Arc` immediately!) and return `PublishedCodexCapture` retaining **only** bounded metadata (`preview_id`, `snapshot`, `workspace_id`, `canonical_workspace_root`, `metadata_root`, `tool_id`, `model_id`, `active_selection_revision`, `sorted_active_tool_ids`, `catalog_digest`, `integration_digest`, `final_command`, fixed `expires_at`, `Weak<WorkspaceLease>`, `Arc<hook_observation::Store>`, `Stamp`, `Arc<ResolvedHarnessRegistry>`, `EvidenceOwnerToken`s, and `lease_state: Mutex<CaptureLeaseState>` initialized to `Bound(lease_handle)`). Zero raw leaf bytes, carrier JSON, observation JSON, credentials, or secrets exist in `PublishedCodexCapture` or its `Debug` output.
- **Status revalidation (`status_revalidate`) & explicit cleanup (`invalidate_and_release`):**
  - `CaptureLeaseState` is `Bound(LeaseHandle) | Validating { invalidated: bool } | Invalidated`. Under `lease_state.lock()`, `status_revalidate`:
    - Returns `CaptureStatus::Invalidated(StatusReason::PreviouslyInvalidated)` if `Invalidated`.
    - Returns `CaptureStatus::Busy` (nonblocking, single-flight per entry) if `Validating { .. }`.
    - Moves `Bound(handle)` -> `Validating { invalidated: false }`, arms a small RAII drop guard (so an unexpected panic during I/O transitions `lease_state` to `Invalidated` rather than stranding it in `Validating`), and drops `lease_state` lock before any I/O.
  - Pre-IPC checks: verify `Instant::now() < expires_at`, `weak_lease.upgrade()` matches live `AppState::workspace.lease` (`Arc::ptr_eq`), live `hook_observation_owner` + `Stamp::matches_current()`, live `harness_catalog` `Arc::ptr_eq`, `capture_owner.verify_published(preview_id, &snapshot, &live_env.startup_env)`, and evidence `EvidenceOwnerToken`s. On any failure: call `observer.release(handle, 3s)`, call `capture_owner.unpublish(preview_id)`, set `Invalidated`, return `CaptureStatus::Invalidated(...)`.
  - Fresh bounded metadata re-read (outside all locks, using upgraded transient `lease`): re-read `workspace.json` via `try_read_workspace_memory_strict(&lease)` (must match captured `active_selection_revision` and `sorted_active_tool_ids`) and `codex-hook-observation.json` via `hook_store.read_strict(&lease)` (must still match `expected_standard_posix_codex_fingerprint()`; drop immediately). On any failure: `observer.release(handle, 3s)`, `capture_owner.unpublish(preview_id)`, set `Invalidated`, return `CaptureStatus::Invalidated(...)`.
  - Five-resource worker revalidation: call `observer.revalidate(&handle, 3s)` and handle `LeasePool::revalidate`'s exact slot-state semantics:
    - `Ok(RevalidateOutcome::Changed)` or `Err(LeaseError::Expired | SequenceExhausted | OperationTimedOut | WorkerExited | ProtocolViolation | InvalidHandle)`: slot is already drained or quarantined -> drop `handle` without double-releasing, `capture_owner.unpublish(preview_id)`, set `Invalidated`, return `CaptureStatus::Invalidated(...)`.
    - `Err(LeaseError::GlobalDescriptorCapExceeded | SlotDescriptorQuotaExceeded | Unavailable | ObservationDenied(_) | ObservationRejected | RootOpenFailed)`: slot may still be `Bound` -> call `observer.release(handle, 3s)`, `capture_owner.unpublish(preview_id)`, set `Invalidated`, return `CaptureStatus::Invalidated(...)`.
    - `Ok(RevalidateOutcome::Fresh)`: **post-IPC re-verification** (catching controlled mutations or expiry that occurred during the up-to-3s IPC!): re-check `Instant::now() < expires_at`, live `AppState::workspace` / `harness_catalog` `Arc::ptr_eq`, `Stamp::matches_current()`, and `capture_owner.verify_published(preview_id, &snapshot, &live_env.startup_env)`. Then re-acquire `lease_state.lock()` and check whether `invalidate_and_release` latched `Validating { invalidated: true }` (or `Invalidated`) while I/O was in flight:
      - If ANY post-IPC check failed OR `invalidated == true`: set `Invalidated`, drop `lease_state` lock, call `observer.release(handle, 3s)` + `capture_owner.unpublish(preview_id)`, and return `CaptureStatus::Invalidated(...)` (never restoring `Bound(handle)` after concurrent explicit invalidation).
      - Otherwise restore `Bound(handle)` and return `CaptureStatus::Valid { expires_at }` with the **original unchanged `expires_at`**.
  - `invalidate_and_release(&self, capture_owner, observer)`: under `lease_state.lock()`, if `Bound(handle)` -> set `Invalidated`, drop lock, call `observer.release(handle, 3s)` and `capture_owner.unpublish(preview_id)`; if `Validating { invalidated }` -> permanently latch `invalidated = true` and call `capture_owner.unpublish(preview_id)` (so the in-flight validator releases `handle` upon return and never restores `Bound`); if `Invalidated` -> no-op.

## Delivery steps and verification matrix

1. **Canonical leaf codec & golden-vector parity (`codex_capture_leaves.rs`, TDD):**
   - Test byte-for-byte canonical `encode`, strict `decode` (rejecting BOM, trailing bytes, duplicate/reordered keys, non-canonical escaping), and exact SHA-256 `catalogDigest` / `integrationDigest` parity against `canonicalCatalog` and `canonicalIntegration` in `docs/validation/ordinary-review-configuration-leaf-vectors.json`.
   - Test every negative bound and character class: `> 128 KiB` catalog, `> 512 KiB` integration, `> 640 KiB` combined, `> 64 KiB` builtins, `> 256 KiB` resource, `> 4 KiB` path, `> 64` argv or `> 1 KiB` argv entry, `> 256` byte `modelId`, empty `""` arg preserved and `\t`/`\n`/`\r` allowed in `argv` while ALL C0/DEL rejected in `modelId`/paths, non-canonical base64, unsorted/duplicate IDs, retired/generic tool IDs, missing `"codex"` in `activeSelection`, `ownerRevision == 0` and `ownerRevision == u64::MAX`, and `workspaceGeneration == 0`.
2. **Typed join, race-injection, and status revalidation tests (`codex_capture_producer_tests.rs`, TDD):**
   - **Pre-capture denials (zero repair, zero probe):**
     - Zero preview probes oracle: point `canonical_executable` at an executable sentinel script that writes a failure marker if spawned, proving neither capture nor `status_revalidate` invokes it.
     - Missing/absent `workspace.json`, parse error, symlink, FIFO (nonblocking `O_NONBLOCK` refusal without hang), in-progress `edit_workspace_memory()`, unknown/retired active ID, `"codex"` inactive, and unsorted on-disk `["codex", "claude-code"]` sorting cleanly into `["claude-code", "codex"]`.
     - Missing/invalid/uppercase-hex/bad-`observed_at`/mismatched/symlink/FIFO/busy `codex-hook-observation.json`.
     - `CODEX_HOME` or `HOME` drift, `HarnessStore::path()` mismatch, non-packaged developer-checkout root (`CARGO_MANIFEST_DIR/scripts`), non-stock override on an unrelated harness (`matches_exact_stock == false`), `ws.lease == None`, `workspace_generation == 0`, `epoch == u64::MAX`, and non-`macos_arm64` platform.
     - `NotAdvertised` or missing/mismatched `PrequalifiedNativeIsolationEvidence` (wrong model, version `< 0.114.0`, wrong executable/base/final command, foreign `EvidenceOwnerToken`, `--no-daemon` argv overflow `64 -> 65`), missing/mismatched `PrequalifiedSessionStartContextEvidence`, `ConfigurationCaptureOwner::new_replacement`, and `WriterInFlight`/`Uncertain`/`EpochExhausted`/`EnvironmentReplaced`.
   - **Injected races during slow reads and at the atomic publication fence:**
     - Controlled mutation (`HarnessStore`, `set_active_harnesses_at`, `open_workspace` same-path reopen, `record_codex_hook_observation`, `bump_harness_probe_generation`) during slow five-resource observation AND right at the boundary before `publish_if_current` (paused after owner `Arc::ptr_eq` re-checks, while an enrolled writer acquires `begin_mutation`) -> `publish_if_current` denies atomically under `fence` with `CaptureError::Changed`/`Unavailable`, releases `LeaseHandle` (slot returns to `Idle` with zero leaked FDs), and leaves nothing published in `capture_owner`.
     - Observed `A -> B -> A` during slow read -> still permanently denies publication.
   - **Status revalidation, flock hygiene, & non-retention invariants:**
     - `status_revalidate` on unchanged files returns `Valid` with exact original `expires_at` (never extended); concurrent `status_revalidate` returns `CaptureStatus::Busy`.
     - Concurrent explicit `invalidate_and_release` while `status_revalidate` is paused in `Validating` -> permanently latches `invalidated = true`, so when `observer.revalidate` returns `Ok(Fresh)`, `status_revalidate` releases `LeaseHandle`, never restores `Bound`, and returns `Invalidated`.
     - External modification to `.codex/hooks.json`, installed/source scripts, appearing `home/.orkworks/harnesses.json`, or external delete/corrupt/symlink/FIFO of `workspace.json` or `codex-hook-observation.json` -> `status_revalidate` returns `Invalidated`, releases/drains `LeaseHandle` cleanly, and stays permanently invalidated even after restoring original bytes (`A -> B -> A`).
     - Controlled mutation *during* slow `observer.revalidate` IPC -> post-IPC `verify_publication` catches it, releases the still-`Bound` `LeaseHandle`, and returns `Invalidated`.
     - `GlobalDescriptorCapExceeded` during `revalidate` -> releases the still-`Bound` `LeaseHandle` and latches `Invalidated` (zero leaked 12-FD slot).
     - Workspace switch `A -> B -> A` while `PublishedCodexCapture` for `A` is still live succeeds (proving `Weak<WorkspaceLease>` does not pin `.sidecar.lock`) and invalidates the capture.
     - Expiry past `expires_at` -> permanently invalidates and releases `LeaseHandle`.
     - Assert `Debug` output and retained fields of `PublishedCodexCapture` contain zero raw leaf JSON, zero carrier JSON, zero observation JSON, and zero env/credential values.
3. **Native macOS arm64 end-to-end qualification (`--bin orkworksd` macOS test):**
   - Exercise the complete dormant producer end-to-end against a real spawned Stage 1 five-resource `LeasePool` (with real `#1959` projector callback, real `AppState`, real `ConfigurationCaptureOwner`, real temp workspace/home/packaged roots, and real `open_workspace` + `set_active_harnesses_at` + `record_codex_hook_observation`), running `5/5` consecutive stability passes with zero leaked FDs and zero unconfirmed slots.
4. **Full verification & review gates:**
   - Independent current-code review (`/code-review medium`), `cargo fmt --check`, full `cargo build --locked` & `cargo test --locked`, `bash scripts/verify-repo.sh` (or scoped checks noting any unrelated host-date desktop failure), `pnpm --dir docs docs:check`, `pnpm --dir docs docs:build`, `bash scripts/doc-check.sh`, and `bash .claude/hooks/worktree-check.sh`.

## Risk assessment and review

| Dimension | Rating | Evidence and mitigation |
| --- | ---: | --- |
| Dependencies | 3 | Joins Stage 1 `codex_capture_owner::LeasePool`, Stage 2 `ConfigurationCaptureOwner`, `#1959` `codex_fragment`, `codex_launch`, `harness/registry`, and strict read-only `metadata` helpers inside `orkworksd`. |
| Blast radius | 2 | Strictly dormant (`pub(crate)` modules only; zero HTTP routes, zero production bootstrap activation, zero changes to manual launch/install/inspect paths; `Weak<WorkspaceLease>` never pins `.sidecar.lock`). |
| State changes | 1 | In-memory ephemeral capture and bounded `PublishedCodexCapture` records only; zero persisted schema, metadata, or user-file changes. |
| Reversibility | 1 | Revert dormant Stage 3 modules and small read-only helpers (`try_read_workspace_memory_strict`, `Store::read_strict`/`Stamp::matches_current`, `expected_standard_posix_codex_fingerprint`, `matches_exact_stock`); zero migration or rollback steps. |
| Uncertainty | 2 | Golden JSON vectors pin exact canonical serialization and digests; Stage 1 live custody leases and Stage 2 Level-0 enrollment are already merged and qualified on macOS 26.6.2 arm64. |

Total: 9/25 (all five dimensions known). Disposition: **Ready** (independent
plan review completed on 2026-11-29; all 5 P1 findings — separating
`build_launch` template validation from `canonical_executable`, downgrading
`PublishedCodexCapture` to `Weak<WorkspaceLease>`, by-value `LeasePool::release`
and `CaptureLeaseState` single-flight/`revalidate` auto-drain/post-IPC checks,
Unix-hardened `O_NOFOLLOW | O_NONBLOCK` strict metadata reads, and 64-hex
`workspaceId` + complete `codex_capture_leaves.rs` golden-vector schema — plus
all 5 P2 findings and 4 nits are incorporated).

## Verification evidence (`2026-11-29`, macOS 26.6.2 arm64, Rust 1.96.0)

- **Dormant Stage 3 implementation:**
  - Added cross-platform canonical leaf codec
    `crates/orkworksd/src/taskmaster/codex_capture_leaves.rs` implementing
    `CatalogLeafV1`, `IntegrationLeafV1`, strict RFC 4648 padded base64,
    closed-key canonical JSON encode/decode, 128/512/640 KiB caps, and
    domain-separated SHA-256 commitments (`compute_leaf_commitments` drops
    transient serialized bytes immediately) with byte-for-byte parity against
    `docs/validation/ordinary-review-configuration-leaf-vectors.json` and
    `docs/validation/ordinary-review-configuration-leaf-components.mjs`.
  - Added dormant typed-join producer and status revalidator
    `crates/orkworksd/src/taskmaster/codex_capture_producer.rs` (plus targeted
    read-only helpers in `harness/store.rs`, `harness/registry.rs`,
    `harness/integrations/codex_fragment.rs`, `metadata.rs`,
    `metadata/workspace_memory.rs`, `metadata/hook_observation.rs`, and atomic
    leaf-lock publication fence `publish_if_current`/`verify_published`/`unpublish`
    with `MAX_PUBLISHED_CAPTURES = 4` in `configuration_capture_owner.rs`).
    Strictly dormant (`pub(crate)` only): zero HTTP routes, zero desktop UI
    changes, zero `main.rs`/`build.rs` edits, zero preview-time probes or
    file repairs, and zero Stage 4 activation.
- **Stage 3 & Stage 2 qualification suite (`5/5` consecutive passes, `0` failures):**
  - `cargo build --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd`:
    clean (zero warnings in Stage 3 files).
  - `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd codex_capture_` (`5/5` consecutive passes, `24/24` passed each run):
    - `codex_capture_leaves`: golden-vector byte-for-byte encode/decode/SHA-256
      parity + negative bounds (`CatalogSizeExceeded`, `IntegrationSizeExceeded`,
      character classes, non-canonical JSON escapes, duplicate keys, Windows
      path rules).
    - `codex_capture_producer`: non-`macos_arm64` / non-`codex` pre-I/O
      denials, unsorted `["codex", "claude-code"]` UTF-8 sorting, zero-probe
      sentinel executable never spawned, non-retention/non-leakage `Debug`,
      complete pre-capture denial matrix (missing/corrupt/symlink/FIFO/`Busy`
      `workspace.json` & `codex-hook-observation.json`, unknown/duplicate/inactive
      active IDs, `CODEX_HOME`/`HOME`/packaged-root/symlink/trailing-slash/developer-checkout
      denials, non-stock unrelated-harness override, missing/mismatched
      prequalified evidence, `MAX_PUBLISHED_CAPTURES = 4`, replacement/uncertain
      owners), injected slow-read and pre-`publish_if_current` races (including
      observed `A -> B -> A`), `status_revalidate` `Busy` single-flight +
      concurrent `Validating { invalidated: true }` latch + post-IPC controlled
      mutation + `StillBoundFailure` release + `DrainedOrQuarantined`
      no-double-release + expiry, workspace `A -> B -> A` flock non-pinning
      both while published and during in-flight `status_revalidate` IPC, panic
      unwind `BindHandleGuard`/`ValidatingPanicGuard` lease release + unpublish,
      and native macOS arm64 end-to-end test against the real Stage 1
      five-resource `LeasePool` (`LeasePoolObserver`) verifying external
      `.codex/hooks.json` and `home/.orkworks/harnesses.json` invalidation with
      `0` leaked FDs/slots (`pool.accounting().bound == 0`,
      `cleanup_unconfirmed == 0`, `resource_fds == 0`, `idle == 4`). Note:
      running `--bin orkworksd` alone requires `cargo build --locked --bin orkworksd`
      first (full `cargo test --locked` builds the binary automatically).
  - `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd configuration_capture_owner` (`5/5` consecutive passes, `16/16` passed each run, including `publish_if_current_enforces_fence_capacity_and_epoch_clearing`).
  - `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --test codex_custody_five_resource`: `23/23` passed.
  - `cargo fmt --manifest-path crates/orkworksd/Cargo.toml --check`: clean.
- **Independent current-code review (`/code-review medium`):** Completed with
  disposition **Approve** after resolving 2 P1s (unwind-safe `BindHandleGuard`
  and `ValidatingPanicGuard` releasing handles + unpublishing on panic, and
  dropping strong `Arc<WorkspaceLease>` before slow worker IPC with ABA-free
  `Weak::as_ptr` re-verification), 5 P2s (Windows `#[cfg(unix)]` test import
  gating, `PackagedAssetRoot` canonical/symlink/trailing-slash rejection,
  `LeasePoolObserver` `MacosArm64` arch guard + exact stock template args +
  `MAX_ARG_BYTES`, `invalidate_and_release` latch-before-unpublish ordering,
  and `O_NONBLOCK` root dir open + post-read `is_editing()` recheck), and 4
  nits.
- **Docs & repository checks:** `pnpm --dir docs docs:check`,
  `pnpm --dir docs docs:build`, `git diff --check`, `bash scripts/doc-check.sh`,
  and `bash .claude/hooks/worktree-check.sh --local-only` all passed.
