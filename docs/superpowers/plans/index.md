# Implementation plans

Dated implementation plans; consult authoritative specs and issues for current scope.

## Documents

- [Qualify macOS storage ownership for one research child](2027-01-02-macos-pair.md) — Source findings and proposed checks for #610. Native work and live orchestration remain gated.

- [Verify a one-file preparation commit offline](2027-01-02-one-file-storage.md) — Approved private proof checks for #4410 using supplied records. Physical storage and launch stay disabled.

- [Check the original one-file preparation before spawn](2027-01-02-one-file-preparation.md) — Approved private Rust checks for #610. A lost save reply cannot lead to another start.

- [Commit and recover one research report](2026-12-30-first-report-transaction.md) — Check the original outcome offline, then qualify the runtime and storage owners together under #610.

- [SQLite schema v4 worktree transfer parity](2026-12-28-sqlite-worktree-transfer-v4.md) — Accepted four-slice schema v4 (`transfer_fences`), dual-version backup/import/GC/upgrade parity, read-only sibling SQLite inspection, and ActivatedSql manual worktree transfer plan for #3879.

- [Check one research read in the Rust sidecar](2026-12-27-research-challenge.md) — Approved private check of the assigned worktree file against the running child and first report for #610.

- [Decide the next step for one research child](2026-12-27-research-orchestrator.md) — Approved private sidecar decisions for #610, with live operation still gated.

- [Gate orchestrator cross-tool failover on verified handover and explicit grants](2026-12-27-orchestrator-cross-tool-failover.md) — Proposed three-slice gated delivery plan for #3881 separating ADR 0160 authority review, offline fault-oracle implementation, and gated live runtime wiring.

- [Switch ordinary sessions to SQLite](2026-12-22-sqlite-activation.md) — Accepted activation order and owner decisions for #1244.

- [Drive the isolated Codex research qualification](2026-12-21-codex-research-runner.md) — Approved test driver for #610 with native execution gated.

- [Qualify one Codex research round trip](2026-12-21-codex-research-round-trip.md) — Verified offline file-read controls and remaining trial gates for #610.

- [Migrate live attention one harness at a time](2026-12-20-harness-attention.md) — Approved rollout and recovery for #3749.

- [Check local restores before opening session data](2026-12-19-default-restore-admission.md) — Proposed admission checks for Forget and default archived expiry under #2173.

- [Qualify persistent session erasure evidence](2026-12-15-session-erasure-custody.md) — Proposed fault tests and platform gates for #2173.

- [Brain report run-admission coordination prerequisite](2026-12-11-brain-run-admission.md) — #2173 dormant run-side reservation witness and later logical writer/cleanup/privacy boundaries; no expiry activation.

- [Brain expiry custody prerequisites](2026-12-11-brain-expiry-custody.md) — Owner-authorized non-destructive admission map and first reserved-reader witness for #2173; no expiry activation.

- [Live terminal image attachments and file drop implementation](2026-12-06-live-terminal-image-attachments.md) — Owner-approved #3098 terminal file drop, private clipboard image append, and expanded cleanup delivery plan.

- [Qualify actual Ollama transport-write admission](2026-12-06-ollama-write-admission.md) — Owner-approved source-only #2174 strict direct transport prerequisite.

- [Windows image attachment upgrade compatibility](2026-12-05-windows-image-compatibility.md) - Approved policy and native qualification for #2375 and #2990.

- [Offline installer derivative and provisioning controller](2026-12-05-claude-offline-provisioning-controller.md) — Approved offline-substitute implementation and proposed live Setup/custody gates for #2570.

- [Qualify a longer Windows uncommitted Changes capture budget](2026-12-05-windows-uncommitted-capture-budget.md) — Proposed #2989 Windows-only shared deadline, read authority and native qualification gate.

- [Capture the exact adopted Peon Ollama route identity](2026-12-05-peon-route-binding.md) — Source-only #2174 workspace/model/route binding prerequisite.

- [Bound and preview Peon consent disclosure](2026-12-05-peon-disclosure-preview.md) — Bounded context and read-only #2174 disclosure prerequisite.

- [Revoke Peon authority before changed preferences](2026-12-05-peon-preference-revocation.md) — #2174 purpose revocation ordering for established Peon preferences.

- [Defer recovered desktop settings until Peon revocation](2026-12-05-peon-settings-recovery.md) — #2174 deferred recovery publication and first-restore provenance.

- [Refreshed three-profile paused inventory](2026-12-04-claude-three-profile-paused-inventory.md) — Exact renewed diagnostic and verified three-profile receipt, adopted for offline preparation for #2570.

- [Qualify the fixed direct Ollama authorization route](2026-12-04-privacy-ollama-route-qualification.md) — Bounded non-activating route-policy prerequisite for #2174.

- [Paused disk-first provisioning restart inventory](2026-12-04-claude-disk-first-paused-inventory.md) — Exact one-shot diagnostic delta and host-pin refusal evidence for #2570.

- [Desktop-only provider authority management](2026-12-04-privacy-authority-management.md) — Bounded #2174 inspection, revocation and recovery; no dispatch activation.

- [One-shot Peon evaluation capture](2026-12-04-peon-one-shot-evaluation-capture.md) — Accepted gated implementation plan; source-only prerequisite before live integration.

- [Qualify and deliver verified installed Codex reuse](2026-12-02-taskmaster-installed-codex.md) — Proposed phase gates for #2769; no production admission before qualification.

- [Windows loopback trial for structured Claude review](2026-12-01-claude-structured-review-windows-trial.md) — Proposed artifact pins, isolation controls and six-case trial budget for #2570.

- [Claude review trial preflight](2026-12-01-claude-review-trial-preflight.md) — Source-only disposition and entry checks for #2550.

- [Managed terminal color replies for a Shell fixture](2026-11-30-managed-terminal-color-replies.md) — Scoped OSC 10/11 implementation handoff with renderer and PTY investigation gates.

- [Prepare cold session record decoding outside the input fence](2026-11-30-cold-session-decode-input-fence.md) — Proposed #1222 cold history preparation with authoritative byte comparison and input timing checks.

- [Prepare the Windows Copilot plan-review trial](2026-11-30-copilot-native-trial-preflight.md) — Proposed #2443 launch packet, harmless-substitute checks, and approval boundary.

- [Consolidate current session summaries while preserving Activity](2026-11-30-current-summary-activity-implementation.md) — Proposed #313 runtime delivery and compatibility checks under ADR 0126.

- [Qualify dormant Codex executable custody and isolation evidence](2026-11-29-review-codex-native-isolation-custody.md) — Stage 4A executable identity, bounded probes, and live evidence qualification under #2353.

- [Qualify dormant Codex typed join and capture publication](2026-11-29-review-codex-typed-join-publication.md) — Stage 3 bounded dormant producer plan joining canonical leaves, five-resource custody, strict workspace/readiness reads, prequalified evidence, and race-fenced publication under #2327.

- [Qualify controlled mutation coverage and shared capture-epoch enrollment](2026-11-28-review-codex-mutation-enrollment.md) — Stage 2 six-surface caller audit, zero-inversion lock-order proof, and bounded dormant enrollment plan under #2317.

- [Qualify the fixed five-resource Codex physical observer](2026-11-28-review-codex-five-resource-observer.md) — Bounded dormant macOS qualification plan for the fixed five-resource Codex observer, absence witness, and 18-FD/slot ADR 0122 restoration under #2304.

- [Auto-archive, favorites, and staged session retention implementation](2026-11-28-auto-archive-favorites-retention.md) — Proposed OrganizationStore v2, Favorites, fail-closed staged retention settings, idle-active warnings, and workspace GC plan.

- [Opt-in worktree launch for new agent sessions implementation](2026-11-28-new-session-worktree.md) — Proposed opt-in New Agent Session worktree provisioning, Git-safe hook reconciliation, agent handoff, and safe archive/delete cleanup plan.

- [Deliver explicit task actions for existing sessions](2026-11-27-session-task-actions.md) — Proposed qualification, sidecar delivery, title ownership, and desktop checks for #2140.

- [Windows Codex image storage and delivery](2026-11-26-windows-codex-image-storage.md) — Proposed private NTFS storage and native qualification before Windows activation.

- [One read-only Windows component inventory](2026-11-26-pair-toolchain-inventory.md) — Proposed bounded file/version/SDK inventory; no compiler, Cargo or target execution.
- [One fixed Windows sidecar candidate build](2026-11-26-pair-fixed-windows-build.md) — Proposed named-toolchain Cargo build/macro/linkage allowance; no execution granted.

- [One Windows pair dependency metadata attempt](2026-11-25-pair-windows-metadata-evidence.md) — Proposed one-job locked acquisition/offline graph allowance; no compiler build or execution granted.

- [Antigravity native terminal attention](2026-11-24-antigravity-native-attention.md) — Approved design delivery with retained native qualification before activation.

- [Private pair bootstrap state tests](2026-11-24-pair-bootstrap-state-tests.md) — Bounded fake-API state-owner plan; source closure and execution remain gated.

- [Pair file-length and fixed-arena qualification](2026-11-24-pair-resource-assurance-qualification.md) — Ready for source-only controlled-route closure; offline/native execution and production admission remain gated.

- [Workflow evidence policy implementation](2026-11-23-workflow-evidence-policy.md) — Gated deterministic implementation and verification handoff for #1077.

- [Session status and enrichment delivery](2026-11-19-session-status-enrichment.md) — Approved #1895 implementation, compatibility and performance checks.

- [Keep terminal input responsive during output timestamp writes](2026-11-19-terminal-output-recency-contention.md) — Approved lock-scope repair and regression for #1222.

- [Owned packet process cleanup](2026-11-17-packet-owned-cleanup.md) — Approved original-child cleanup and safe failure receipts for #1741; offline implementation and verification underway.

- [Confirm a settling probe leader after Darwin EPERM](2026-11-10-probe-exit-confirmation.md) — Approved bounded #957 cleanup confirmation with original-child proof and one shared deadline.
- [Responsive session refresh inspection](2026-11-10-session-refresh-lag.md) — Focused lock-scope repair and deterministic stale-result/input regressions for #1222.

- [Private SQL assessment input classification](2026-11-09-sql-assessment-input-classification.md) — Approved bounded pure policy/test slice; production claim minting and routing stay gated.

- [Private finite input coordinator](2026-11-09-private-input-coordinator.md) — Approved fixed recipe/route/resource enforcement and actual offline scope/writer retention implementation.

- [Original input scope retention](2026-11-09-input-scope-retention.md) — Approved bounded capture/attachment and actual offline lease/worker retention implementation.

- [Role retirement artifact validation](2026-11-08-role-retirement-artifacts.md) — Proposed dormant snapshot codec and typed key/digest checks for #1548.

- [SQL assessment source provenance](2026-11-08-sql-assessment-source-provenance.md) — Proposed durable source-creation data and bounded SQL qualification; origin/publication routes stay gated.

- [SQL recommendation ownership on reopen](2026-11-08-sql-recommendation-reopen.md) — Accepted two-name evidence refusal and private SQL owner opening; implementation qualification underway.

- [SQL recommendation producer revocation](2026-11-08-sql-recommendation-producer-revocation.md) — Accepted owner-lifetime revocation and retained SQL grant; source implementation underway, startup/reopen qualification remains gated.
- [Claude prompt and turn mapping](2026-11-08-claude-attention-mapping.md) — Accepted #682 event mapping and conservative elicitation clears.

- [Owned short probe implementation](2026-11-07-probe-process-ownership.md) — Approved #694 shared runner, caller migration and fixture delivery.

- [SQL-bound recommendation journal recovery](2026-11-07-sql-recommendation-journal-recovery.md) — Approved bounded delivery and fault qualification for SQL-bound recommendation recovery; identity/codec slice underway.
- [Session startup diagnostics implementation](2026-11-07-startup-diagnostics.md) — Approved-contract delivery for #689.

- [Captured SQL recommendation cleanup](2026-11-07-sql-recommendation-cleanup.md) — Exact-job admission, original graph ownership and retained SQL cleanup progress.

- [Anchored recommendation deletion journal](2026-11-07-recommendation-journal.md) — Bounded durable deletion publication and restart recovery.

- [One Windows SQLite compile-only evidence attempt](2026-11-06-pair-sqlite-compile-evidence.md) — Completed one compile-only attempt and helper-frame evidence; full envelope remains unavailable (#1485).

- [Bounded recommendation cleanup preflight](2026-11-06-recommendation-cleanup-preflight.md) — Original-directory read-only inventory and finite cleanup qualification.

- [Captured SQL replay cleanup stage](2026-11-05-sql-replay-cleanup.md) — Original-owner durable replay removal and pending-job progress.

- [Captured SQL close-first Delete admission](2026-11-05-sql-delete-admission.md) — Original-owner close, bounded tombstone admission and recoverable pending-cleanup receipts.

- [Qualify shared harness workspace signals](2026-11-03-harness-workspace-signals.md) — Bounded diagnostic probe, per-harness evidence and native activation gates for #1347.

- [Shared branch design and implementation documents](2026-11-01-branch-plan-documents.md) — Approved delivery and checks for shared two-step document discovery.

- [M4: Session Metadata Protocol — Implementation Plan](2026-06-16-m4-session-metadata-protocol.md) — Implementation plan: M4: Session Metadata Protocol — Implementation Plan.
- [M5: Git Context Detection — Implementation Plan](2026-06-16-m5-git-context-detection.md) — Implementation plan: M5: Git Context Detection — Implementation Plan.
- [M6: Peon — Observer Inference Implementation Plan](2026-06-16-m6-peon.md) — Implementation plan: M6: Peon — Observer Inference Implementation Plan.
- [Peon Review Fixes Implementation Plan](2026-06-16-peon-review-fixes.md) — Implementation plan: Peon Review Fixes Implementation Plan.
- [Dockview Session Detail — Implementation Plan](2026-06-17-dockview-session-detail.md) — Implementation plan: Dockview Session Detail — Implementation Plan.
- [Harness Adapters and Resumable Sessions Implementation Plan](2026-06-17-harness-adapters-resumable-sessions.md) — Implementation plan: Harness Adapters and Resumable Sessions Implementation Plan.
- [Panel Persist & Restore — Implementation Plan](2026-06-17-panel-persist-restore.md) — Implementation plan: Panel Persist & Restore — Implementation Plan.
- [Dockview Header Unification Implementation Plan](2026-06-18-dockview-header-unification.md) — Implementation plan: Dockview Header Unification Implementation Plan.
- [App Settings Hotkeys Implementation Plan](2026-06-19-app-settings-hotkeys.md) — Implementation plan: App Settings Hotkeys Implementation Plan.
- [UI Substrate Redesign — Implementation Plan](2026-06-19-ui-substrate-redesign.md) — Implementation plan: UI Substrate Redesign — Implementation Plan.
- [Release Pipeline — Implementation Plan](2026-06-20-release-pipeline.md) — Implementation plan: Release Pipeline — Implementation Plan.
- [Session Deletion & Retention Policy — Implementation Plan](2026-06-20-session-deletion.md) — Implementation plan: Session Deletion & Retention Policy — Implementation Plan.
- [Provider Ops and Peon Fallback Implementation Plan](2026-06-21-provider-ops-peon-fallback.md) — Implementation plan: Provider Ops and Peon Fallback Implementation Plan.
- [Peon Model Picker Implementation Plan](2026-06-22-peon-model-picker.md) — Implementation plan: Peon Model Picker Implementation Plan.
- [Session Aggregate DDD Extraction Implementation Plan](2026-06-22-session-aggregate-ddd-extraction.md) — Implementation plan: Session Aggregate DDD Extraction Implementation Plan.
- [Session Details Provider Context Implementation Plan](2026-06-22-session-details-provider-context.md) — Implementation plan: Session Details Provider Context Implementation Plan.
- [Hermes Harness Adapter Implementation Plan](2026-06-23-hermes-harness-adapter.md) — Implementation plan: Hermes Harness Adapter Implementation Plan.
- [Ollama Provider Wiring Implementation Plan](2026-06-23-ollama-provider-wiring.md) — Implementation plan: Ollama Provider Wiring Implementation Plan.
- [OpenCode OpenRouter Pass-Through Implementation Plan](2026-06-23-opencode-openrouter-pass-through.md) — Implementation plan: OpenCode OpenRouter Pass-Through Implementation Plan.
- [Terminology Domain Migration Implementation Plan](2026-06-25-terminology-domain-migration.md) — Implementation plan: Terminology Domain Migration Implementation Plan.
- [Harness Session ID Capture Implementation Plan](2026-06-26-harness-session-id-capture.md) — Implementation plan: Harness Session ID Capture Implementation Plan.
- [Harness Usage Limit Detection Implementation Plan](2026-06-28-harness-usage-limit-detection.md) — Implementation plan: Harness Usage Limit Detection Implementation Plan.
- [Session Online/Offline Resume Implementation Plan](2026-06-28-session-online-offline-resume.md) — Implementation plan: Session Online/Offline Resume Implementation Plan.
- [APM-Managed MCP Configuration Implementation Plan](2026-06-30-apm-managed-mcp.md) — Implementation plan: APM-Managed MCP Configuration Implementation Plan.
- [orkworksd main.rs Structural Refactor Implementation Plan](2026-06-30-orkworksd-main-rs-structural-refactor.md) — Implementation plan: orkworksd main.rs Structural Refactor Implementation Plan.
- [Session Details Debug IDs Implementation Plan](2026-06-30-session-details-debug-ids.md) — Implementation plan: Session Details Debug IDs Implementation Plan.
- [PR CI Implementation Plan](2026-07-02-pr-ci-implementation.md) — Implementation plan: PR CI Implementation Plan.
- [APM And Superpowers Hook Fix Implementation Plan](2026-07-03-apm-superpowers-hook-fix.md) — Implementation plan: APM And Superpowers Hook Fix Implementation Plan.
- [Harness Integration Install State Implementation Plan](2026-07-03-harness-integration-install-state.md) — Implementation plan: Harness Integration Install State Implementation Plan.
- [Harness Registry Unification Implementation Plan](2026-07-03-harness-registry-unification.md) — Implementation plan: Harness Registry Unification Implementation Plan.
- [Resume Capacity Checking Implementation Plan](2026-07-03-resume-capacity-checking.md) — Implementation plan: Resume Capacity Checking Implementation Plan.
- [Session Lifecycle Phase Implementation Plan](2026-07-03-session-lifecycle-phase-implementation-plan.md) — Implementation plan: Session Lifecycle Phase Implementation Plan.
- [Docs Site (VitePress on GitHub Pages) Implementation Plan](2026-07-04-docs-site-implementation-plan.md) — Implementation plan: Docs Site (VitePress on GitHub Pages) Implementation Plan.
- [PR112 Provider Registry Fix Implementation Plan](2026-07-04-pr112-provider-registry-fix.md) — Implementation plan: PR112 Provider Registry Fix Implementation Plan.
- [Codex Capped Clear Implementation Plan](2026-07-05-codex-capped-clear.md) — Implementation plan: Codex Capped Clear Implementation Plan.
- [Peon Ollama Settings Verification Implementation Plan](2026-07-05-peon-ollama-settings-verification-implementation-plan.md) — Implementation plan: Peon Ollama Settings Verification Implementation Plan.
- [Terminal Single-Attach Implementation Plan](2026-07-05-terminal-single-attach.md) — Implementation plan: Terminal Single-Attach Implementation Plan.
- [Session State Injection Implementation Plan](2026-07-06-session-state-injection-implementation-plan.md) — Implementation plan: Session State Injection Implementation Plan.
- [PTY Output Backpressure Implementation Plan](2026-07-07-pty-output-backpressure.md) — Implementation plan: PTY Output Backpressure Implementation Plan.
- [Terminal Detach Runtime Implementation Plan](2026-07-07-terminal-detach-runtime-implementation-plan.md) — Implementation plan: Terminal Detach Runtime Implementation Plan.
- [Codex Stop Hook JSON Implementation Plan](2026-07-09-codex-stop-hook-json.md) — Implementation plan: Codex Stop Hook JSON Implementation Plan.
- [Session Row Meta Compaction Implementation Plan](2026-07-09-session-row-meta-compaction.md) — Implementation plan: Session Row Meta Compaction Implementation Plan.
- [Cap PTY Partial-Line Persistence Buffer Implementation Plan](2026-07-10-cap-persist-buffer.md) — Implementation plan: Cap PTY Partial-Line Persistence Buffer Implementation Plan.
- [PR 153 Review Fixes Implementation Plan](2026-07-10-pr-153-review-fixes.md) — Implementation plan: PR 153 Review Fixes Implementation Plan.
- [Terminal Handle Pruning Implementation Plan](2026-07-10-terminal-handle-pruning.md) — Implementation plan: Terminal Handle Pruning Implementation Plan.
- [Peon Idle Scheduling Implementation Plan](2026-07-11-peon-idle-scheduling.md) — Implementation plan: Peon Idle Scheduling Implementation Plan.
- [Session Launch Workspace Context Implementation Plan](2026-07-11-session-launch-workspace-context.md) — Implementation plan: Session Launch Workspace Context Implementation Plan.
- [Simplified Session Lifecycle Implementation Plan](2026-07-12-simplified-session-lifecycle-implementation-plan.md) — Implementation plan: Simplified Session Lifecycle Implementation Plan.
- [Primary main Ownership Implementation Plan](2026-07-13-primary-main-ownership.md) — Implementation plan: Primary main Ownership Implementation Plan.
- [Session List Duplicate Prevention Implementation Plan](2026-07-13-session-list-duplicate-prevention.md) — Implementation plan: Session List Duplicate Prevention Implementation Plan.
- [Session Startup Attention Grace Implementation Plan](2026-07-13-session-startup-attention-grace-plan.md) — Implementation plan: Session Startup Attention Grace Implementation Plan.
- [Harness-Verified Working State Implementation Plan](2026-07-14-harness-work-state.md) — Implementation plan: Harness-Verified Working State Implementation Plan.
- [Session Activity and Unread Result Redesign Implementation Plan](2026-07-14-session-activity-unread-redesign.md) — Implementation plan: Session Activity and Unread Result Redesign Implementation Plan.
- [Session Grouping by Recent Activity Implementation Plan](2026-07-14-session-group-by-activity.md) — Implementation plan: Session Grouping by Recent Activity Implementation Plan.
- [Terminal Input Backpressure Implementation Plan](2026-07-14-terminal-input-backpressure.md) — Implementation plan: Terminal Input Backpressure Implementation Plan.
- [Single-Key Work Signal Implementation Plan](2026-07-17-single-key-work-signal.md) — Implementation plan: Single-Key Work Signal Implementation Plan.
- [Terminal Input Clears Attention Implementation Plan](2026-07-19-terminal-input-clears-attention.md) — Implementation plan: Terminal Input Clears Attention Implementation Plan.
- [Committed Terminal Input Implies Working Implementation Plan](2026-07-21-committed-input-working.md) — Implementation plan: Committed Terminal Input Implies Working Implementation Plan.
- [Input-generation staleness guard Implementation Plan](2026-07-21-input-generation-staleness-guard.md) — Implementation plan: Input-generation staleness guard Implementation Plan.
- [Session List Git Scan Performance Implementation Plan](2026-07-21-session-list-git-scan.md) — Implementation plan: Session List Git Scan Performance Implementation Plan.
- [Session Plan Handoff Implementation Plan](2026-07-21-session-plan-handoff.md) — Implementation plan: Session Plan Handoff Implementation Plan.
- [Harness Capability System Implementation Plan](2026-07-22-harness-capability-system.md) — Implementation plan: Harness Capability System Implementation Plan.
- [Read-only Terminal Replay Implementation Plan](2026-07-22-read-only-terminal-replay.md) — Implementation plan: Read-only Terminal Replay Implementation Plan.
- [Retire the Shadow Hook Installer Implementation Plan](2026-07-24-retire-shadow-hook-installer.md) — Implementation plan: Retire the Shadow Hook Installer Implementation Plan.
- [Generic Harness Integration UI Implementation Plan](2026-07-25-generic-harness-integration-ui.md) — Implementation plan: Generic Harness Integration UI Implementation Plan.
- [Harness Tool Detection Implementation Plan](2026-07-25-harness-tool-detection.md) — Implementation plan: Harness Tool Detection Implementation Plan.
- [Harness Tool Version Detection Implementation Plan](2026-07-26-harness-tool-version-detection.md) — Implementation plan: Harness Tool Version Detection Implementation Plan.
- [Harness Version Probe Cache Implementation Plan](2026-07-27-harness-version-probe-cache.md) — Implementation plan: Harness Version Probe Cache Implementation Plan.
- [Lock-check await helper Implementation Plan](2026-07-27-lock-check-await-helper.md) — Implementation plan: Lock-check await helper Implementation Plan.
- [Unread Notification Dot Implementation Plan](2026-07-27-unread-notification-dot.md) — Implementation plan: Unread Notification Dot Implementation Plan.
- [Bounded Terminal Output Memory Implementation Plan](2026-07-28-bounded-terminal-output-memory.md) — Implementation plan: Bounded Terminal Output Memory Implementation Plan.
- [Enter Submission Working Status Implementation Plan](2026-07-28-enter-submission-working-status.md) — Implementation plan: Enter Submission Working Status Implementation Plan.
- [PR-aware session labels Implementation Plan](2026-07-28-pr-aware-session-labels.md) — Implementation plan: PR-aware session labels Implementation Plan.
- [Session Output Recency Implementation Plan](2026-07-29-session-output-recency.md) — Implementation plan: Session Output Recency Implementation Plan.
- [Cross-Harness Scoped Instructions Implementation Plan](2026-07-31-cross-harness-scoped-instructions.md) — Implementation plan: Cross-Harness Scoped Instructions Implementation Plan.
- [Dead-session replay Implementation Plan](2026-07-31-dead-session-replay.md) — Implementation plan: Dead-session replay Implementation Plan.
- [External Links in Default Browser Implementation Plan](2026-07-31-external-links-default-browser.md) — Implementation plan: External Links in Default Browser Implementation Plan.
- [Harness Instruction Coverage Implementation Plan](2026-07-31-harness-instruction-coverage.md) — Implementation plan: Harness Instruction Coverage Implementation Plan.
- [Session List Stability Implementation Plan](2026-07-31-session-list-stability.md) — Implementation plan: Session List Stability Implementation Plan.
- [Terminal Replay Size Implementation Plan](2026-07-31-terminal-replay-size.md) — Implementation plan: Terminal Replay Size Implementation Plan.
- [Claude Code working hook](2026-08-01-claude-working-hook.md) — Implementation plan: Claude Code working hook.
- [Peon work-history implementation plan](2026-08-01-peon-work-history.md) — Implementation plan: Peon work-history implementation plan.
- [Session Plan Review Implementation Plan](2026-08-01-session-plan-review.md) — Implementation plan: Session Plan Review Implementation Plan.
- [Terminal External Links Implementation Plan](2026-08-01-terminal-external-links.md) — Implementation plan: Terminal External Links Implementation Plan.
- [Recorded Terminal-Size Cue Implementation Plan](2026-08-03-recorded-terminal-size-cue.md) — Implementation plan: Recorded Terminal-Size Cue Implementation Plan.
- [Codex Hooks Shared-File Ownership Implementation Plan](2026-08-04-codex-hooks-shared-file.md) — Implementation plan: Codex Hooks Shared-File Ownership Implementation Plan.
- [Codex needs-you clear Implementation Plan](2026-08-04-codex-needs-you-clear.md) — Implementation plan: Codex needs-you clear Implementation Plan.
- [Hook-reported plan paths Implementation Plan](2026-08-04-hook-reported-plan-paths.md) — Implementation plan: Hook-reported plan paths Implementation Plan.
- [Renderer Memory Instrumentation & Lifecycle Invariants Implementation Plan](2026-08-05-renderer-memory-instrumentation.md) — Implementation plan: Renderer Memory Instrumentation & Lifecycle Invariants Implementation Plan.
- [Terminal Plan Links Implementation Plan](2026-08-09-terminal-plan-links.md) — Implementation plan: Terminal Plan Links Implementation Plan.
- [Remove Stale Codex Ponytail Hooks Implementation Plan](2026-08-11-remove-stale-codex-ponytail-hooks.md) — Implementation plan: Remove Stale Codex Ponytail Hooks Implementation Plan.
- [Antigravity CLI Harness Migration Implementation Plan](2026-08-12-antigravity-cli-harness-migration.md) — Implementation plan: Antigravity CLI Harness Migration Implementation Plan.
- [Session Label Reset Commands Implementation Plan](2026-08-13-session-label-reset-commands.md) — Implementation plan: Session Label Reset Commands Implementation Plan.
- [Provider Settings Migration Implementation Plan](2026-08-14-provider-settings-migration.md) — Implementation plan: Provider Settings Migration Implementation Plan.
- [Resume Stale-Handle Conflict Implementation Plan](2026-08-14-resume-stale-handle-conflict.md) — Implementation plan: Resume Stale-Handle Conflict Implementation Plan.
- [Workflow Observation Feedback Loop Implementation Plan](2026-08-14-workflow-observation-feedback-loop.md) — Implementation plan: Workflow Observation Feedback Loop Implementation Plan.
- [Release Artifact Verification Implementation Plan](2026-08-15-release-artifact-verification.md) — Implementation plan: Release Artifact Verification Implementation Plan.
- [Session Startup Finalization Implementation Plan](2026-08-15-session-startup-finalization.md) — Implementation plan: Session Startup Finalization Implementation Plan.
- [Session list sort by recency, throttled — Implementation Plan](2026-08-16-session-sort-recency.md) — Implementation plan: Session list sort by recency, throttled — Implementation Plan.
- [Copilot Label Reset Commands Implementation Plan](2026-08-20-copilot-label-reset-commands.md) — Implementation plan: Copilot Label Reset Commands Implementation Plan.
- [Taskmaster Review Fixes Implementation Plan](2026-08-21-taskmaster-review-fixes.md) — Implementation plan: Taskmaster Review Fixes Implementation Plan.
- [Application Module Deepening Implementation Plan](2026-08-22-application-module-deepening-plan.md) — Implementation plan: Application Module Deepening Implementation Plan.
- [Session Context Follow-up Plan](2026-08-22-session-context-follow-up-plan.md) — Implementation plan: Session Context Follow-up Plan.
- [Claude Windows Hooks Implementation Plan](2026-08-24-claude-windows-hooks.md) — Implementation plan: Claude Windows Hooks Implementation Plan.
- [Global Scrollbar Styling Implementation Plan](2026-08-24-global-scrollbar-styling.md) — Implementation plan: Global Scrollbar Styling Implementation Plan.
- [Harness Version Status Implementation Plan](2026-08-25-harness-version-status.md) — Implementation plan: Harness Version Status Implementation Plan.
- [Provider Model Selection Implementation Plan](2026-08-25-provider-model-selection.md) — Implementation plan: Provider Model Selection Implementation Plan.
- [Session Projection Implementation Plan](2026-08-25-session-projection.md) — Implementation plan: Session Projection Implementation Plan.
- [Runtime Recovery Fix-Wave Implementation Plan](2026-08-26-runtime-recovery-fix-wave.md) — Implementation plan: Runtime Recovery Fix-Wave Implementation Plan.
- [Runtime Recovery Latest-Fix Implementation Plan](2026-08-26-runtime-recovery-latest-fix.md) — Implementation plan: Runtime Recovery Latest-Fix Implementation Plan.
- [Runtime Recovery Implementation Plan](2026-08-26-runtime-recovery.md) — Implementation plan: Runtime Recovery Implementation Plan.
- [Codex Hook Trust Status Implementation Plan](2026-08-27-codex-hook-trust-status.md) — Implementation plan: Codex Hook Trust Status Implementation Plan.
- [Debug-Only Peon Diagnostics Implementation Plan](2026-08-27-peon-diagnostics.md) — Implementation plan: Debug-Only Peon Diagnostics Implementation Plan.
- [Settings Coding-Tool Detection Status Implementation Plan](2026-08-27-settings-coding-tool-detection-plan.md) — Implementation plan: Settings Coding-Tool Detection Status Implementation Plan.
- [Copilot Native Voice Capability Implementation Plan](2026-08-28-copilot-native-voice.md) — Implementation plan: Copilot Native Voice Capability Implementation Plan.
- [Dim Dead Sessions Implementation Plan](2026-08-28-dim-dead-sessions.md) — Implementation plan: Dim Dead Sessions Implementation Plan.
- [Active Coding Tool Hook Toggle Implementation Plan](2026-08-29-active-coding-tool-hook-toggle.md) — Implementation plan: Active Coding Tool Hook Toggle Implementation Plan.
- [Review Tab Plan File Refresh Implementation Plan](2026-08-30-review-tab-plan-refresh.md) — Implementation plan: Review Tab Plan File Refresh Implementation Plan.
- [Custom Harness Configuration Implementation Plan](2026-08-31-custom-harness-config.md) — Implementation plan: Custom Harness Configuration Implementation Plan.
- [Substantial PR Review Reruns Implementation Plan](2026-09-02-substantial-pr-review-reruns.md) — Implementation plan: Substantial PR Review Reruns Implementation Plan.
- [Codex Deterministic Attention Signals Implementation Plan](2026-09-07-codex-attention-signals.md) — Implementation plan: Codex Deterministic Attention Signals Implementation Plan.
- [Peon Codex Model and Effort Discovery Implementation Plan](2026-09-07-peon-codex-model-effort.md) — Implementation plan: Peon Codex Model and Effort Discovery Implementation Plan.
- [Single-writer workspace lease](2026-09-07-single-writer-workspace-lease.md) — Implementation plan: Single-writer workspace lease.
- [Taskmaster Recommendation Handoff Implementation Plan](2026-09-07-taskmaster-recommendation-handoff.md) — Implementation plan: Taskmaster Recommendation Handoff Implementation Plan.
- [Agent Knowledge Bundle Implementation Plan](2026-09-08-agent-knowledge-bundle.md) — Implementation plan: Agent Knowledge Bundle Implementation Plan.
- [Windows Installer Smoke Test Implementation Plan](2026-09-08-windows-installer-smoke.md) — Implementation plan: Windows Installer Smoke Test Implementation Plan.
- [Brain-informed Taskmaster implementation](2026-09-09-taskmaster-knowledge.md) — Implementation plan: Brain-informed Taskmaster implementation.
- [Custom Inference Transport Implementation Plan](2026-09-10-custom-inference-transport.md) — Implementation plan: Custom Inference Transport Implementation Plan.
- [Custom Inference Approval Flow Implementation Plan](2026-09-10-inference-approval-ui.md) — Implementation plan: Custom Inference Approval Flow Implementation Plan.
- [Taskmaster Inference Definitions Implementation Plan](2026-09-10-inference-definition-slice.md) — Implementation plan: Taskmaster Inference Definitions Implementation Plan.
- [Inference Trust Foundation Implementation Plan](2026-09-10-inference-trust-slice.md) — Implementation plan: Inference Trust Foundation Implementation Plan.
- [Taskmaster provider selection foundation](2026-09-10-taskmaster-provider-selection.md) — Implementation plan: Taskmaster provider selection foundation.
- [Taskmaster custom activation implementation plan](2026-09-11-taskmaster-custom-activation.md) — Implementation plan: Taskmaster custom activation implementation plan.
- [Taskmaster evaluation identity implementation plan](2026-09-11-taskmaster-evaluation-identity.md) — Implementation plan: Taskmaster evaluation identity implementation plan.
- [Taskmaster guarded spawn implementation plan](2026-09-11-taskmaster-guarded-spawn.md) — Implementation plan: Taskmaster guarded spawn implementation plan.
- [Taskmaster inference guard implementation plan](2026-09-11-taskmaster-inference-guard.md) — Implementation plan: Taskmaster inference guard implementation plan.
- [Taskmaster native bindings implementation plan](2026-09-11-taskmaster-native-bindings.md) — Implementation plan: Taskmaster native bindings implementation plan.
- [Taskmaster Windows fixture preparation](2026-09-11-taskmaster-windows-fixtures.md) — Implementation plan: Taskmaster Windows fixture preparation.
- [Coding Tool Settings Implementation Plan](2026-09-11-windows-tool-settings.md) — Implementation plan: Coding Tool Settings Implementation Plan.
- [PR 526 review corrections](2026-09-12-pr-526-review-fixes.md) — Implementation plan: PR 526 review corrections.
- [Windows dialog drag review fix](2026-09-12-windows-dialog-drag.md) — Implementation plan: Windows dialog drag review fix.
- [Windows Integrated Header Implementation Plan](2026-09-12-windows-header.md) — Implementation plan: Windows Integrated Header Implementation Plan.
- [Multi-workspace validation plan](2026-09-13-multi-workspace-validation.md) — Implementation plan: Multi-workspace validation plan.
- [Pull Request Babysitting Skill Implementation Plan](2026-09-13-pr-babysitting-skill.md) — Implementation plan: Pull Request Babysitting Skill Implementation Plan.
- [Taskmaster Recommendation Rollups Implementation Plan](2026-09-13-taskmaster-recommendation-rollups.md) — Implementation plan: Taskmaster Recommendation Rollups Implementation Plan.
- [Windows Analysis Lease Contention Implementation Plan](2026-09-13-windows-analysis-lease-contention.md) — Implementation plan: Windows Analysis Lease Contention Implementation Plan.
- [Windows Terminal Plan-Path Links Implementation Plan (historical)](2026-09-13-windows-terminal-plan-links.md) — Implementation plan: Windows Terminal Plan-Path Links Implementation Plan (historical).
- [Release Signing and Notarization Implementation Plan](2026-09-14-release-signing.md) — Implementation plan: Release Signing and Notarization Implementation Plan.
- [Taskmaster rollup review fixes implementation plan](2026-09-14-rollup-review-fixes.md) — Implementation plan: Taskmaster rollup review fixes implementation plan.
- [Daily Release Implementation Plan](2026-09-15-daily-release.md) — Implementation plan: Daily Release Implementation Plan.
- [Process Ownership Proof Implementation Plan](2026-09-15-process-ownership-proof.md) — Implementation plan: Process Ownership Proof Implementation Plan.
- [Process Ownership Review Remediation Implementation Plan](2026-09-16-process-ownership-review-remediation.md) — Implementation plan: Process Ownership Review Remediation Implementation Plan.
- [Desktop Updater Implementation Plan](2026-09-17-desktop-updater.md) — Implementation plan: Desktop Updater Implementation Plan.
- [Independent Workspace Instances Implementation Plan](2026-09-17-independent-workspace-instances.md) — Implementation plan: Independent Workspace Instances Implementation Plan.
- [Recent Workspace Switcher (Pin/Remove) Implementation Plan](2026-09-19-recent-workspace-switcher.md) — Implementation plan: Recent Workspace Switcher (Pin/Remove) Implementation Plan.
- [Windows Recommendation Handoff Fix Implementation Plan](2026-09-19-windows-recommendation-directory-sync-fix.md) — Implementation plan: Windows Recommendation Handoff Fix Implementation Plan.
- [Codex Native Session Labels Implementation Plan](2026-09-24-codex-native-session-labels.md) — Implementation plan: Codex Native Session Labels Implementation Plan.
- [Taskmaster Coordinator Design Review Fixes Implementation Plan](2026-09-24-taskmaster-coordinator-design-review-fixes.md) — Implementation plan: Taskmaster Coordinator Design Review Fixes Implementation Plan.
- [Taskmaster Coordinator Foundation Implementation Plan](2026-09-24-taskmaster-coordinator-foundation.md) — Implementation plan: Taskmaster Coordinator Foundation Implementation Plan.
- [Master-Session Parallel Runner Implementation Plan](2026-09-25-master-session-parallel-runner.md) — Implementation plan: Master-Session Parallel Runner Implementation Plan.
- [Codex Session ID Integrity Implementation Plan](2026-09-26-codex-session-id-integrity.md) — Implementation plan: Codex Session ID Integrity Implementation Plan.
- [OpenCode Prompt Attention Implementation Plan](2026-09-26-opencode-prompt-attention.md) — Implementation plan: OpenCode Prompt Attention Implementation Plan.
- [Taskmaster Manual Brain Analysis Implementation Plan](2026-09-26-taskmaster-manual-brain-analysis.md) — Implementation plan: Taskmaster Manual Brain Analysis Implementation Plan.
- [Taskmaster macOS Child-Launch Boundary Feasibility Plan](2026-09-26-taskmaster-native-child-launch.md) — Implementation plan: Taskmaster macOS Child-Launch Boundary Feasibility Plan.
- [Taskmaster Orchestrated Child Sessions Implementation Plan](2026-09-26-taskmaster-orchestrated-child-sessions.md) — Implementation plan: Taskmaster Orchestrated Child Sessions Implementation Plan.
- [Taskmaster Recovery Review Fixes](2026-09-26-taskmaster-recovery-review-cycle4.md) — Implementation plan: Taskmaster Recovery Review Fixes.
- [Codex Session ID Fallback Implementation Plan](2026-09-27-codex-session-id-fallback.md) — Implementation plan: Codex Session ID Fallback Implementation Plan.
- [Codex Session ID Relay Implementation Plan](2026-09-28-codex-session-id-relay.md) — Implementation plan: Codex Session ID Relay Implementation Plan.
- [Taskmaster Model Refresh Implementation Plan](2026-09-30-taskmaster-model-refresh.md) — Implementation plan: Taskmaster Model Refresh Implementation Plan.
- [Taskmaster Analysis Run Status Implementation Plan](2026-09-30-taskmaster-run-status.md) — Implementation plan: Taskmaster Analysis Run Status Implementation Plan.
- [Codex Permission Diagnostic Implementation Plan](2026-10-01-codex-permission-diagnostic.md) — Implementation plan: Codex Permission Diagnostic Implementation Plan.
- [Rollup proposedChange Implementation Plan](2026-10-01-rollup-proposed-change.md) — Implementation plan: Rollup proposedChange Implementation Plan.
- [Claude and Copilot Prompt Authority Implementation Plan](2026-10-02-claude-copilot-prompt-authority.md) — Implementation plan: Claude and Copilot Prompt Authority Implementation Plan.
- [Claude and Copilot Prompt Authority Review Fixes Implementation Plan](2026-10-03-claude-copilot-prompt-authority-review-fixes.md) — Implementation plan: Claude and Copilot Prompt Authority Review Fixes Implementation Plan.
- [Live Uncommitted Change Counts Implementation Plan](2026-10-03-live-change-counts.md) — Implementation plan: Live Uncommitted Change Counts Implementation Plan.
- [Session-creation Git scan implementation plan](2026-10-03-session-create-git-worker.md) — Implementation plan: Session-creation Git scan implementation plan.
- [Taskmaster PTY delivery implementation plan](2026-10-03-taskmaster-pty-delivery.md) — Implementation plan: Taskmaster PTY delivery implementation plan.
- [Terminal Trackpad Bursts Implementation Plan](2026-10-03-terminal-trackpad-bursts.md) — Implementation plan: Terminal Trackpad Bursts Implementation Plan.
- [Agent Hierarchy Specification Implementation Plan](2026-10-04-agent-hierarchy-work-specification.md) — Implementation plan: Agent Hierarchy Specification Implementation Plan.
- [Copilot role capability probe plan](2026-10-04-copilot-role-capability-probes.md) — Implementation plan: Copilot role capability probe plan.
- [Repository identity specification task](2026-10-04-repository-identity-specification.md) — Implementation plan: Repository identity specification task.
- [Codex native approval status Implementation Plan](2026-10-05-codex-native-approval-status.md) — Implementation plan: Codex native approval status Implementation Plan.
- [PR 764 Review Cycle 6 Implementation Plan](2026-10-07-pr764-review-cycle-six.md) — Implementation plan: PR 764 Review Cycle 6 Implementation Plan.
- [PR 764 Review Fixes Implementation Plan](2026-10-07-pr764-review-fixes.md) — Implementation plan: PR 764 Review Fixes Implementation Plan.
- [Taskmaster Brain-guided Assessment Implementation Plan](2026-10-07-taskmaster-brain-guided-assessment.md) — Implementation plan: Taskmaster Brain-guided Assessment Implementation Plan.
- [Application shell: delivery map](2026-10-08-application-shell-redesign.md) — Implementation plan: Application shell: delivery map.
- [Local SonarQube Implementation Plan](2026-10-08-local-sonarqube.md) — Implementation plan: Local SonarQube Implementation Plan.
- [Peon AttemptContext Implementation Plan](2026-10-08-peon-attempt-context.md) — Implementation plan: Peon AttemptContext Implementation Plan.
- [Taskmaster privacy prerequisite implementation plan](2026-10-08-taskmaster-privacy-gate.md) — Implementation plan: Taskmaster privacy prerequisite implementation plan.
- [Taskmaster Recommendation Audit Implementation Plan](2026-10-08-taskmaster-recommendation-audit.md) — Implementation plan: Taskmaster Recommendation Audit Implementation Plan.
- [Proposals Require Recurrence: Taskmaster Qualification Threshold Implementation Plan](2026-10-08-taskmaster-recurrence-floor.md) — Implementation plan: Proposals Require Recurrence: Taskmaster Qualification Threshold Implementation Plan.
- [Delivery plan: ordinary Actions overview](2026-10-10-application-shell-actions.md) — Implementation plan: Delivery plan: ordinary Actions overview.
- [Delivery plan: fixed shell and shared navigation](2026-10-10-application-shell-fixed-shell.md) — Implementation plan: Delivery plan: fixed shell and shared navigation.
- [Delivery plan: Review and return to the same terminal](2026-10-10-application-shell-review.md) — Implementation plan: Delivery plan: Review and return to the same terminal.
- [Harness integration application extraction](2026-10-10-harness-integration-application.md) — Extract existing Rust integration orchestration behind a typed application interface and preserve every existing transport and runtime behavior.
- [Repository Identity Runtime Implementation Plan](2026-10-10-repository-identity-runtime.md) — Implementation plan: Repository Identity Runtime Implementation Plan.
- [Privacy-qualified Taskmaster knowledge implementation](2026-10-10-taskmaster-knowledge-distribution.md) — Deliver issue 529 through a reviewed Brain publisher, independently verified activation, and packaged offline/live evidence.
- [Taskmaster runtime implementation contract](taskmaster-runtime-contract.md) — Implementation plan: Taskmaster runtime implementation contract.
- [Taskmaster runtime implementation report](taskmaster-runtime-report.md) — Implementation plan: Taskmaster runtime implementation report.
- [Codex connected-listener ownership implementation](2026-10-15-codex-listener-ownership.md) — Separate dormant macOS proof from blocked native-client identity integration.

- [Revisioned session metadata transactions](2026-10-15-session-metadata-transactions.md) — Storage prerequisite for coordinated Codex attention writes.

- [Coordinated session metadata API and provenance](2026-10-15-session-metadata-api.md) — Remaining #788 sidecar contract.

- [Codex API-only metadata producer](./2026-10-16-codex-metadata-producer.md) — Prepare the authenticated agent helper without enabling migration or clearing.
- [Session archive and context-menu implementation](2026-10-18-session-archive.md) — Implementation plan awaiting archive design approval.

- [New-session image context implementation](2026-10-23-session-image-context.md) — Approved attachment delivery implementation and qualification.

- [Codex completion mitigation implementation](2026-10-23-codex-hook-completion.md) — Implement the approved local core while preserving rollout qualification gates.

- [Explicit metadata HTTP proxy implementation](2026-10-24-sandbox-metadata-proxy.md) — Implement and verify the approved opt-in sandbox proxy transport for the metadata helper.

- [Ordered completion relay implementation](2026-10-24-ordered-completion-relay.md) — Build and verify the approved bounded completion queue and source publisher while preserving rollout gates.
- [Selected-session Git changes](2026-10-24-session-git-changes.md) — Proposed distinct uncommitted and committed-branch inspection for issue 96.

- [Push refresh](2026-10-24-push-refresh.md) — Changed-row synchronization, producer coverage and recovery verification.
- [Session task-worktree location](2026-10-25-session-worktree-location.md) — Pending-approval delivery and verification for explicit worktree reporting.


- [Repository agent-readiness scoring and history](2026-10-25-repository-agent-readiness.md) — Approved rubric, scoring, history and verification delivery for #1063.

- [Hierarchy UI preview](2026-10-26-hierarchy-ui-preview.md) — Fixture-backed interaction preview and bounded implementation handoff.

- [Readiness assessment and grounded suggestions](2026-10-26-readiness-suggestions.md) — Approved combined action, evidence, qualification and recovery for #1091.

- [Workspace and personal skills](2026-10-28-workspace-personal-skills.md) — Approved two-scope inventory and qualified APM add implementation.

- [Terminal input metadata I/O](2026-10-29-terminal-input-io.md) — Approved command owner and verified metadata-blocking regressions.
- [Terminal report producer and authority qualification](2026-10-29-terminal-report-publication-qualification.md) — Gated source/ordering investigation and acceptance matrix before executable terminal correction qualification.

- [Score-directed readiness suggestions](2026-10-30-score-directed-readiness.md) — Approved #1175 implementation and bounded qualification; in progress.
- [Evaluation-artifact qualification handoff](2026-10-30-evaluation-artifact-qualification.md) — Gated owner, source/authority, conditional-state and native qualification handoff for the proposed evaluation-artifact producer.

- [Retained child review source qualification handoff](2026-10-31-child-review-source-qualification.md) — Proposed one-task child source records, exact preparation/consumer joins and gated qualification; new choices require owner review.

- [Contextual session titles](2026-10-31-session-titles.md) — Native refresh, contextual fallback and manual rename implementation.

- [Artifact debit qualification handoff](2026-10-31-artifact-read-debit-qualification.md) — Accepted codec decision followed by gated source/consumer closure, conditional recovery packet and separately approved native work.

- [Restore terminal responsiveness during session projection](2026-10-31-terminal-input-lag.md) — Approved inline implementation and concurrency/security checks.

- [SQLite session storage and history delivery](2026-11-01-sqlite-session-storage.md) — Reviewed task sequence for the approved ordinary-session storage contract, with compatibility/recovery and rollout gates.
- [Fence Peon scheduling against forgetting](2026-11-01-peon-scheduling-forget.md) — Proposed concurrency fix and deterministic deletion-boundary checks for #403.

- [Copilot disposable synthetic-history boundary](2026-11-01-copilot-synthetic-capture-boundary.md) — Approved one-batch exception and exhausted settings-only comparison.

- [Copilot selected skill startup delivery](2026-11-01-copilot-startup-skill-delivery.md) — Approved, exhausted one-call selected-source delivery through startup context.

- [Copilot view read-scope control](2026-11-01-copilot-view-read-scope.md) — Proposed owned-file/symlink primitive test with a fresh three-call maximum.

- [Copilot exporter attribute-name diagnostic](2026-11-01-copilot-exporter-diagnostic.md) — One positive-view interaction with fixed-name-only exporter stop evidence.

- [Align role research with native guardrails](2026-11-02-role-guardrails-alignment.md) — Apply the accepted boundary without more hosted probes or runtime changes.

- [Final Copilot practical check and handoff](2026-11-02-copilot-practical-closeout.md) — One bounded native-history batch followed by final #740 classification.

- [Role configuration core review and handoff](2026-11-02-role-configuration-core-handoff.md) — Review existing component choices without new probes or runtime work.

- [APM capability compatibility](2026-11-02-apm-capabilities.md) — Approved compatibility probe and automated behavior checks.

- [Supplied role instruction validation and rendering](2026-11-02-role-instruction-bundles.md) — Proposed bounded pure module and golden-byte checks for #1303.

- [Retained root-bootstrap v2 source validation](2026-11-02-root-bootstrap-v2-validation.md) — Proposed dormant Rust codec with preserved canonical bytes and strict version/source limits for #1307.

- [Qualify selective Rust CodeQL scanning](2026-11-02-codeql-scan-routing.md) — Proposed staged comparison, activation and rollback checks for #1312.

- [Hierarchy storage readiness and first source-codec unit](2026-11-02-hierarchy-storage-kernel.md) — Reconciled SQL prerequisites and proposed dormant Rust child-source byte validator; first-unit owner review required, SQL kernel remains Investigate.

- [SQL lifecycle write reservations](2026-11-03-sql-lifecycle-reservations.md) — Dormant lifecycle metadata joins the shared application lane; production lifecycle and external effects remain gated.

- [Lifecycle replay and event ordering](2026-11-03-lifecycle-history-ordering.md) — Confirm final replay grids and expose actual partial finalization results while preserving existing storage owners.

- [SQL finalization history ordering](2026-11-04-sql-finalization-history.md) — Dormant SQL finalization replay/event stages.

- [Runtime ending persistence boundary](2026-11-04-runtime-ending-persistence.md) — Captured SQL ownership at runtime history completion.

- [Captured ending provider context](2026-11-04-ending-provider-writes.md) — Scoped SQL provider writes from the original final-scan owner.
- [Captured workflow evidence ownership](2026-11-04-ending-workflow-evidence.md) — Approved retained file owner, deletion fence and qualification checks.
- [SQL final-scan runtime composition](2026-11-05-sql-final-scan.md) — Original captured SQL provider, evidence and history runtime integration.
- [Captured SQL organization actions](2026-11-05-sql-organization-actions.md) — Source-only close-first Archive/Restore admission and retained completion.

- [Non-I/O evaluation authority core](2026-11-04-evaluation-authority-core.md) — Approved bounded first-unit plan for private in-memory claim/close/response ordering and deterministic tests.

- [Dormant evaluation lifecycle close plumbing](2026-11-04-evaluation-lifecycle-close-plumbing.md) — Conditional next-unit plan for exact optional revocation carriers and ordinary lifecycle close routing; owner acceptance pending.

- [Launch-scoped worktree instruction delivery](2026-11-04-launch-scoped-worktree-instructions.md) — Approved scope preparation and bounded reporter delivery; actual-source native qualification passed and the qualified source profile is enabled.

- [Captured SQL workflow evidence cleanup](2026-11-05-sql-evidence-cleanup.md) — Original-owner revocation, durable segment removal and pending-job progress.

- [Retained replay cleanup directory ownership](2026-11-06-replay-directory-owner.md) — Original directory handles and bounded cleanup capture for #1442.

- [Captured SQL session-image cleanup](2026-11-06-sql-image-cleanup.md) — Original image-owner removal, publication fencing and durable deletion progress.

- [Windows pair-handle component qualification](2026-11-06-windows-pair-handle-qualification.md) — Separately gated ignored harness and one manual Windows synthetic native attempt, with explicit evidence and cleanup limits.

- [Workspace memory edit ownership](2026-11-06-workspace-memory-edit-owner.md) — Nonblocking shared mutation permits before captured SQL settings cleanup.

- [Captured SQL workspace settings cleanup](2026-11-06-sql-settings-cleanup.md) — Original memory-owner selection cleanup and durable pending-job progress.

- [Shared recommendation operation ownership](2026-11-06-recommendation-owner-fence.md) — Nonblocking complete-store operation fencing before captured SQL cleanup.

- [Owned recommendation removal batches](2026-11-07-recommendation-removal-batches.md) — Lossless original leaf proofs and complete graph deletion manifests.

- [Retained legacy source-adoption qualification](2026-11-07-legacy-source-adoption-qualification.md) — Contract, authority, publication and restart gates before implementing accepted additive recovery.

- [Backup maintenance owner qualification](2026-11-08-backup-maintenance-qualification.md) — Actual per-writer contracts, physical/readiness evidence and bounded implementation gates for accepted maintenance admission.

- [SQL observation origin qualification plan](2026-11-08-sql-observation-origin-capture.md) — Approved sequential strict codec and private owner/producer qualification with legacy refusal and deletion-ordering checks.

- [Continuous-parent capability handoff](2026-11-08-parent-continuation-capability-handoff.md) — Three event/gap/resume oracles, model-free preparation and explicit zero-call live gate.

- [Native continuation packet preparation](2026-11-08-parent-native-packet.md) — One stdio route, model-free setup and a proposed two-phase budget requiring exact-packet owner approval.

- [Source-only input submission owner candidate](2026-11-09-input-submission-owner-candidate.md) — Bounded implementation of one unwired private ownership/accounting module with offline behavioral verification.

- [Direct terminal writer outcomes implementation](2026-11-09-terminal-write-outcomes.md) — Accepted bounded actual writer/driver refactor and offline tests; application owner activation remains gated.

- [Retained writer reporting bridge implementation](2026-11-09-writer-reporting-bridge.md) — Accepted checkpoint and optional reporter transfer task with production reporting absent and physical qualification gated.

- [Brain-guided manual improvement investigation](2026-11-12-brain-guided-improvement.md) — Active implementation scope for approved progressive investigation, shared result and gated usefulness qualification.

- [Inert improvement text implementation](2026-11-13-improvement-text-contract.md) — Approved contract implementation and coordinated validation evidence for #1694.

- [Offline research authorization components](2026-11-15-research-authorization-components.md) — scoped intent, digest and ordinary-lineage component checks.

- [Offline research continuation components](2026-11-15-research-continuation-components.md) — scoped turn/result/recovery source examples and denial checks.

- [Unverified improvement advice implementation](2026-11-17-unverified-improvement-advice.md) — Approved producer-3 identity, compatible views and fixed warned handoffs; qualification remains gated.

- [Explicit branch document recovery](2026-11-17-branch-document-recovery.md) — Preserve invalid branch records before a confirmed, snapshot-bound reset.
- [Session projection CPU](2026-11-18-session-projection-cpu.md) — Evidence and delivery boundaries for reducing refresh cost.

- [Review handoff preview implementation](2026-11-18-review-handoff-preview.md) — Proposed isolated interactive preview slice and explicit production read/approval prerequisites.

- [Offline review source qualification components](2026-11-19-review-source-components.md) — Accepted finite artifact/registry/admission oracles; no application storage or process effects.

- [Offline ordinary-review launch-input components](2026-11-19-review-launch-input-components.md) — Accepted finite proposal/prepared byte, digest and source/draft join oracles without runtime effects.

- [Offline ordinary-review configuration leaves](2026-11-20-review-configuration-leaf-components.md) — Accepted finite leaf bytes, expected resource-set coverage and prepared-input joins without actual capture or launch.

- [Codex isolation probe and render components](2026-11-20-review-codex-isolation-components.md) — Approved bounded Rust extraction preserving actual manual isolation and capability filtering.

- [Codex owned-fragment source components](2026-11-22-review-codex-fragment-components.md) — Accepted bounded renderer/projector work with independent bytes, ambiguity rejection and manual compatibility evidence.

- [Qualify the first Codex capture inventory and custody](2026-11-22-review-codex-capture-qualification.md) — Proposed staged physical observation and shared-owner evidence roadmap.

- [Qualify a startup-sealed Codex custody owner](2026-11-22-review-codex-custody-owner-qualification.md) — Active bootstrap, worker lease, and actual-boundary non-inheritance qualification plan.

- [Registry-only SDK servicing inventory](2026-11-26-pair-sdk-servicing-inventory.md) — Proposed one-job bounded registry observation after the consumed component inventory hit its entry cap.

- [Positive SDK product observation](2026-11-27-pair-sdk-positive-record-observation.md) — Proposed unclassified-name handling and one finite positive-record observation; owner approval pending.

- [Replacement Windows candidate build](2026-11-27-pair-replacement-windows-build.md) — Proposed observed compiler input, same-job named SDK bracket and one finite build/oracle allowance; owner approval pending.

- [Synthetic reader diagnostic implementation](2026-11-27-reader-diagnostic-implementation.md) — Accepted bounded fixture tooling implementation.

- [Live reader progress](2026-11-28-live-reader-progress.md) — Completed isolated tooling, frozen attempt and terminal readback; allowance spent.

- [Root reader diagnostics implementation](2026-11-28-root-reader-diagnostics.md) — Accepted isolated v3 tooling and bounded owned fixtures; live entry disabled.

- [Windows NTFS repository identity qualification](2026-11-30-windows-repository-identity-qualification.md) — Accepted evidence-first plan for the dormant Windows adapter; power-loss durability gates implementation.

- [Recover interrupted ordinary text session drafts](2026-12-02-session-creation-draft-recovery.md) — Accepted bounded renderer recovery plan for #1009.

- [Lifecycle-aware Recommendations inbox](2026-12-02-recommendation-lifecycle-inbox.md) - Accepted scoped recommendation lifecycle read, bounded history and renderer delivery plan for #2760.

- [Bridge stored provider authority through desktop main](2026-12-04-desktop-privacy-authority-bridge.md) — Narrow authenticated stored-grant IPC prerequisite.

- [Deliver inert readiness prose](2026-12-04-inert-readiness-prose.md) - Accepted bounded text-policy and focus isolation plan for #2905.

- [Qualify ordinary JSON observation continuity](2026-12-04-ordinary-observation-continuity.md) — Accepted reviewed prerequisite plan for #2763; receipts and activation remain gated.

- [Simplified Brain analysis, Recommendations, and Settings](2026-12-06-simplified-brain-analysis.md) — Accepted staged clean-slate implementation plan for #3045 (ADR 0133).

- [Complete verified indirect workflow improvements without PTY delivery](2026-12-10-indirect-recommendation-tie-off.md) — Completed #3167 implementation plan (landed in PR #3170).

- [Brain report retention preview implementation](2026-12-10-brain-retention-preview.md) — Approved preview-only sidecar and Settings implementation for #2173; expiry and deletion remain gated.

- [Brain Windows launch isolation qualification](2026-12-13-brain-windows-launch-isolation.md) — Approved test-only Windows x64 qualification for #2173.

- [Qualify packaged Windows Brain adoption and shutdown](2026-12-13-windows-brain-packaged-lifecycle.md) — Approved release-excluded qualification for #2173.
- [Coordinate Windows sidecar shutdown and qualify forced recovery](2026-12-13-windows-sidecar-shutdown-recovery.md) — Electron lifecycle integration and disposable recovery witness for #2173.
- [Qualify the registered Windows Brain launcher](2026-12-13-windows-registered-brain-launch.md) — Real admission with a harmless registered executable for #2173.
- [Qualify inherited Codex and Claude Code direct launches on Windows](2026-12-13-windows-direct-path-brain.md) — Packaged direct executable qualification for #2173.

- [Qualify fixed Windows Brain batch wrappers](2026-12-14-windows-batch-brain.md) — Windows x64 package verification for #2173.

- [Connect the default-off registered Codex Brain owner](2026-12-14-registered-codex-brain-owner.md) — Windows x64 launch proof for #2173.
