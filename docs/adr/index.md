# Architecture decisions

Decision records and their original rationale and consequences.

## Documents

- [Shared branch design and implementation documents](0102-branch-document-association.md) — Accepted durable branch selections and Git-assisted two-step discovery.

- [Durable session archive state](0088-session-archive-state.md) — Identity-bound organization and close-first actions.

- [Record architecture decisions](0001-record-architecture-decisions.md) — Architecture decision record: Record architecture decisions.
- [Electron + React + TypeScript desktop shell](0002-electron-react-typescript-desktop.md) — Architecture decision record: Electron + React + TypeScript desktop shell.
- [Rust backend sidecar with Axum over localhost HTTP/WebSocket](0003-rust-backend-axum-localhost.md) — Architecture decision record: Rust backend sidecar with Axum over localhost HTTP/WebSocket.
- [.orkworks/ metadata protocol directory structure](0004-orkworks-metadata-protocol.md) — Architecture decision record: .orkworks/ metadata protocol directory structure.
- [Metadata source priority](0005-metadata-source-priority.md) — Architecture decision record: Metadata source priority.
- [Peon: observer-only inference in MVP](0006-peon-observer-only-mvp.md) — Architecture decision record: Peon: observer-only inference in MVP.
- [Product boundary: observe and recommend before controlling](0007-product-boundary-observe-recommend.md) — Architecture decision record: Product boundary: observe and recommend before controlling.
- [Git context detection first, not workflow control](0008-git-context-detection-not-control.md) — Architecture decision record: Git context detection first, not workflow control.
- [Electron security posture](0009-electron-security-posture.md) — Architecture decision record: Electron security posture.
- [PTY management via portable-pty, terminal rendering via xterm.js](0010-pty-portable-pty-xtermjs.md) — Architecture decision record: PTY management via portable-pty, terminal rendering via xterm.js.
- [Replace react-resizable-panels with dockview for draggable panel layout](0011-dockview-panel-layout.md) — Architecture decision record: Replace react-resizable-panels with dockview for draggable panel layout.
- [Peon scope expands to per-repo](0012-peon-repo-scope.md) — Architecture decision record: Peon scope expands to per-repo.
- [Single-active-context primitive: session = context, switching = context-switch](0013-single-active-context-primitive.md) — Architecture decision record: Single-active-context primitive: session = context, switching = context-switch.
- [Main-process-owned app settings and menu accelerators](0014-main-process-owned-app-settings.md) — Architecture decision record: Main-process-owned app settings and menu accelerators.
- [Provider ops panel and app-wide Peon fallback](0015-provider-ops-peon-fallback.md) — Architecture decision record: Provider ops panel and app-wide Peon fallback.
- [Session details provider context](0016-session-details-provider-context.md) — Architecture decision record: Session details provider context.
- [Provider context is session-scoped, not app-wide](0017-provider-context-session-scoped.md) — Architecture decision record: Provider context is session-scoped, not app-wide.
- [Move metadata store from workspace directory to global config directory](0018-global-metadata-store.md) — Architecture decision record: Move metadata store from workspace directory to global config directory.
- [Attention signal via unauthenticated localhost endpoint, opt-in hook install only](0019-attention-signal-endpoint-opt-in-hook-install.md) — Architecture decision record: Attention signal via unauthenticated localhost endpoint, opt-in hook install only.
- [Phosphor visual refresh: cool-graphite + lime token layer](0020-phosphor-visual-refresh-token-layer.md) — Architecture decision record: Phosphor visual refresh: cool-graphite + lime token layer.
- [Explicit session lifecycle phases with frozen final observed state](0021-session-lifecycle-phases.md) — Architecture decision record: Explicit session lifecycle phases with frozen final observed state.
- [Session-runtime-owned PTY lifetime](0022-session-runtime-owned-pty-lifetime.md) — Architecture decision record: Session-runtime-owned PTY lifetime.
- [Simplified session lifecycle and alive-only attention](0023-simplified-session-lifecycle.md) — Architecture decision record: Simplified session lifecycle and alive-only attention.
- [Bounded terminal replay with durable summary checkpoints](0024-bounded-terminal-replay-durable-summary-checkpoints.md) — Architecture decision record: Bounded terminal replay with durable summary checkpoints.
- [Authenticated session plan handoff](0025-authenticated-session-plan-handoff.md) — Architecture decision record: Authenticated session plan handoff.
- [Resolved harness capability registry](0026-resolved-harness-capability-registry.md) — Architecture decision record: Resolved harness capability registry.
- [Observed-status/attention writes owned by one runtime module](0027-observed-status-attention-owning-module.md) — Architecture decision record: Observed-status/attention writes owned by one runtime module.
- [Generation-aware harness version probe cache](0028-generation-aware-harness-version-probe-cache.md) — Architecture decision record: Generation-aware harness version probe cache.
- [Session label is a one-shot Peon-authored topic, decoupled from the turn-by-turn summary](0029-session-label-topic-vs-activity-summary.md) — Architecture decision record: Session label is a one-shot Peon-authored topic, decoupled from the turn-by-turn summary.
- [Integration lock-check-drop-await-relock helper](0030-integration-lock-check-await-helper.md) — Architecture decision record: Integration lock-check-drop-await-relock helper.
- [Live session cwd via cross-platform sysinfo probe](0031-live-session-cwd-via-sysinfo-probe.md) — Architecture decision record: Live session cwd via cross-platform sysinfo probe.
- [Harness-reported cwd via existing hook payload](0032-harness-reported-cwd-via-hook-payload.md) — Architecture decision record: Harness-reported cwd via existing hook payload.
- [Recorded terminal-replay grid via per-session .terminal-size sidecar](0033-recorded-terminal-replay-size-sidecar.md) — Architecture decision record: Recorded terminal-replay grid via per-session .terminal-size sidecar.
- [User-approved session review prompt](0034-user-approved-session-review-prompt.md) — Architecture decision record: User-approved session review prompt.
- [Codex SessionStart hook captures session ID, not attention](0035-codex-session-start-hook-not-attention-signal.md) — Architecture decision record: Codex SessionStart hook captures session ID, not attention.
- [Codex hook installation uses a portable, home-relative reporter path](0036-codex-hooks-portable-reporter-path.md) — Architecture decision record: Codex hook installation uses a portable, home-relative reporter path.
- [Hook-reported plan paths](0037-hook-reported-plan-paths.md) — Architecture decision record: Hook-reported plan paths.
- [Claude PostToolUse plan-path transport](0038-claude-plan-path-post-tool-use-hook.md) — Architecture decision record: Claude PostToolUse plan-path transport.
- [Terminal plan link selection](0039-terminal-plan-link-selection.md) — Architecture decision record: Terminal plan link selection.
- [Harness-declared session-label reset commands](0040-harness-declared-session-label-resets.md) — Architecture decision record: Harness-declared session-label reset commands.
- [Session runtime generation ownership](0041-session-runtime-generation-ownership.md) — Architecture decision record: Session runtime generation ownership.
- [Workflow observations replace summary checkpoints](0042-workflow-observations-replace-summary-checkpoints.md) — Architecture decision record: Workflow observations replace summary checkpoints.
- [Harness hook configuration is local; doc checks use a committed shared source](0043-local-harness-hook-configuration.md) — Architecture decision record: Harness hook configuration is local; doc checks use a committed shared source.
- [Peon provider-first selection](0044-peon-provider-first-selection.md) — Architecture decision record: Peon provider-first selection.
- [improve_workflow recommendation lifecycle statuses](0045-improve-workflow-lifecycle-statuses.md) — Architecture decision record: improve_workflow recommendation lifecycle statuses.
- [Live-resize persistence for the per-session .terminal-size sidecar](0046-live-resize-persistence-for-terminal-size-sidecar.md) — Architecture decision record: Live-resize persistence for the per-session .terminal-size sidecar.
- [Initial-prompt labels are replaceable bootstrap fallbacks](0047-initial-prompt-label-fallback.md) — Architecture decision record: Initial-prompt labels are replaceable bootstrap fallbacks.
- [improve_workflow gains an explicit accept action that sends a fix prompt to the active session](0048-improve-workflow-accept-sends-fix-prompt-to-active-session.md) — Architecture decision record: improve_workflow gains an explicit accept action that sends a fix prompt to the active session.
- [Codex app-server is the live Peon model catalog](0049-codex-app-server-peon-model-discovery.md) — Architecture decision record: Codex app-server is the live Peon model catalog.
- [Taskmaster recommendation-aware agent handoff](0050-taskmaster-recommendation-aware-agent-handoff.md) — Architecture decision record: Taskmaster recommendation-aware agent handoff.
- [Codex deterministic attention hooks](0051-codex-deterministic-attention-hooks.md) — Architecture decision record: Codex deterministic attention hooks.
- [Single-writer workspace lease for the sidecar](0052-single-writer-workspace-lease.md) — Architecture decision record: Single-writer workspace lease for the sidecar.
- [Taskmaster knowledge distribution and independent analysis](0053-taskmaster-knowledge-and-analysis.md) — Architecture decision record: Taskmaster knowledge distribution and independent analysis.
- [Taskmaster reuses CLI logins and honors managed policy](0054-taskmaster-honors-managed-cli-policy.md) — Architecture decision record: Taskmaster reuses CLI logins and honors managed policy.
- [JSON-defined Taskmaster inference adapters](0055-json-taskmaster-inference-adapters.md) — Architecture decision record: JSON-defined Taskmaster inference adapters.
- [One sidecar per open workspace](0056-one-sidecar-per-open-workspace.md) — Architecture decision record: One sidecar per open workspace.
- [Taskmaster recommendation rollups](0057-taskmaster-recommendation-rollups.md) — Architecture decision record: Taskmaster recommendation rollups.
- [Signed release artifacts and native verification](0058-signed-release-artifacts-and-native-verification.md) — Architecture decision record: Signed release artifacts and native verification.
- [Immutable daily prereleases](0059-immutable-daily-prereleases.md) — Architecture decision record: Immutable daily prereleases.
- [Independent workspace instances](0060-independent-workspace-instances.md) — Architecture decision record: Independent workspace instances.
- [Pinned and enumerable installation-scoped workspace history](0061-pinned-workspace-history.md) — Architecture decision record: Pinned and enumerable installation-scoped workspace history.
- [ADR 0062: Guided completion packets stay recommendation projections](0062-guided-completion-packets.md) — Architecture decision record: ADR 0062: Guided completion packets stay recommendation projections.
- [Codex native session names enrich automatic session labels](0063-codex-native-session-labels.md) — Architecture decision record: Codex native session names enrich automatic session labels.
- [ADR 0064: Bounded Taskmaster coordinator uses approved root plans](0064-bounded-taskmaster-coordinator.md) — Architecture decision record: ADR 0064: Bounded Taskmaster coordinator uses approved root plans.
- [Hard-wrap reassembly moves to PTY ingestion, before the shared output buffer](0065-ingestion-time-hard-wrap-reassembly.md) — Architecture decision record: Hard-wrap reassembly moves to PTY ingestion, before the shared output buffer.
- [Hook-owned prompt attention for Codex and OpenCode](0066-hook-owned-prompt-attention.md) — Architecture decision record: Hook-owned prompt attention for Codex and OpenCode.
- [Codex exact session identity and resume](0067-codex-exact-session-identity-and-resume.md) — Architecture decision record: Codex exact session identity and resume.
- [Codex subagents share the owning OrkWorks session identity](0068-codex-subagents-share-owning-session-identity.md) — Architecture decision record: Codex subagents share the owning OrkWorks session identity.
- [Codex native session IDs use a temporary hook report mailbox when sandboxed networking blocks loopback](0069-codex-session-id-hook-report-mailbox.md) — Architecture decision record: Codex native session IDs use a temporary hook report mailbox when sandboxed networking blocks loopback.
- [Alternate-buffer wheel input survives xterm dampening](0070-alt-buffer-wheel-input-survives-xterm-dampening.md) — Architecture decision record: Alternate-buffer wheel input survives xterm dampening.
- [Taskmaster owns model refresh and workspace-scoped analysis status](0071-taskmaster-model-refresh-and-run-status.md) — Architecture decision record: Taskmaster owns model refresh and workspace-scoped analysis status.
- [Codex sessions use independent processes](0072-codex-session-process-isolation.md) — Architecture decision record: Codex sessions use independent processes.
- [Prompt-attention authority is event-validated for Claude and Copilot; Aider stays on Peon fallback](0073-other-harness-prompt-attention-authority.md) — Architecture decision record: Prompt-attention authority is event-validated for Claude and Copilot; Aider stays on Peon fallback.
- [Accumulate alternate-buffer trackpad input](0074-accumulate-alternate-buffer-trackpad-input.md) — Architecture decision record: Accumulate alternate-buffer trackpad input.
- [PTY writes keep the session driver responsive](0075-responsive-pty-input-delivery.md) — Architecture decision record: PTY writes keep the session driver responsive.
- [Codex approval status from a runtime-owned native server](0076-codex-owned-native-approval-observer.md) — Architecture decision record: Codex approval status from a runtime-owned native server.
- [ADR 0077: Orchestrated children use the ordinary session runtime](0077-taskmaster-orchestrated-child-sessions.md) — Architecture decision record: ADR 0077: Orchestrated children use the ordinary session runtime.
- [Fixed desktop shell with central navigation](0078-fixed-desktop-shell-and-central-navigation.md) — Architecture decision record: Fixed desktop shell with central navigation.
- [Local SonarQube analysis uses isolated checkout snapshots](0079-local-sonarqube-analysis.md) — Architecture decision record: Local SonarQube analysis uses isolated checkout snapshots.
- [ADR 0080: Repository identity across Git worktrees](0080-repository-identity-across-worktrees.md) — Architecture decision record: ADR 0080: Repository identity across Git worktrees.
- [Signed Taskmaster knowledge activation proof](0081-signed-taskmaster-knowledge-activation-proof.md) — Architecture decision record: Signed Taskmaster knowledge activation proof.
- [Architecture Decision Records](README.md) — Index and authoring guidance for architecture decision records.
- [\[short title of solved problem and solution\]](template.md) — Template for recording architecture decisions and their consequences.

- [React and CSS Grid desktop shell](0082-react-grid-desktop-shell.md) — Replacement of Dockview with explicit React regions and accessible resizing.

- [Fixed inspector overlay and pin](0083-inspector-overlay-and-pin.md) — Overlay, pin, persistence, and focus-scoped dismissal.

- [Recommendations in the main view](0084-recommendations-main-view.md) — Central Recommendations placement and return behavior.

- [Taskmaster assessment reports and explicit analysis outcomes](0085-taskmaster-assessment-and-analysis-outcomes.md) — Accepted report protocol, recovery and explicit empty/cache outcomes (active Brain analysis UX superseded by [ADR 0133](0133-simplified-read-only-brain-analysis.md)).

- [0086: Repository-led Taskmaster assessment](0086-repository-led-taskmaster-assessment.md) — Accepted two-stage assessment and persisted evidence identity (active Brain analysis UX superseded by [ADR 0133](0133-simplified-read-only-brain-analysis.md)).

- [Native Codex assessment uses code-owned response constraints](0087-native-codex-assessment-response-constraints.md) — Accepted static response shapes with unchanged inference authority and strict application decoding.

- [New sessions own bounded local image context](0089-new-session-image-context.md) — Accepted ingestion, storage, and evidence-gated delivery.

- [Workspace hierarchy SQLite transactions](0090-workspace-hierarchy-sqlite-transactions.md) — Accepted direction and qualification gates; linked-profile worker separation superseded in part by [0106](0106-joint-child-preparation.md).

- [Read-only selected-session Git changes](0091-read-only-session-git-changes.md) — Bounded authenticated inspection with distinct worktree and branch comparisons (read-only retrieval accepted; superseded in part by [ADR 0101](0101-main-window-git-changes.md)).

- [Workspace update stream](0092-workspace-update-stream.md) — Changed rows, shared recommendation invalidation and authoritative recovery.

- [Codex terminal program status](0093-codex-terminal-program-status.md) — Best-effort UI attention after a runtime emits OSC 7501.

- [Explicit session task-worktree binding](0094-explicit-session-worktree-binding.md) — Authenticated durable worktree reports supersede launch-directory fallback.

- [Repository agent-readiness scores and local history](0095-repository-agent-readiness-history.md) — Manual scoring and historical access boundaries retained; combined action supersedes their separation under ADR 0096.

- [Readiness workflow suggestions](0096-readiness-workflow-suggestions.md) — Accepted combined action retaining independent score and recommendation owners.

- [0097: Desktop-owned skill management](0097-desktop-skill-management.md) — Accepted Electron-main inventory and qualified APM install boundary.

- [Contextual session titles](0098-contextual-session-titles.md) — Stable topics with native updates and user ownership.

- [0100: Score-directed readiness improvements](0100-score-directed-readiness-improvements.md) — Approved feasible evidence admission and grounded capability-improvement suggestions; implementation in progress.

- [0101: Main-window Git changes](0101-main-window-git-changes.md) — Central file browser and diff; preserves bounded read-only access.

- [Readiness evidence before candidates](0099-readiness-evidence-before-candidates.md) — Approved #1175 evidence-first investigation after two independently failed fixed sets; live qualification remains separate.

- [Slow terminal projections compute outside the input fence](0102-terminal-projection-input-fence.md) — Accepted capacity/input fence separation with stale-result rejection.

- [Ordinary sessions use SQLite with bounded history reads](0103-sqlite-session-storage.md) — Accepted ordinary-session database/history/migration; linked-profile worker separation superseded in part by [0106](0106-joint-child-preparation.md). The dated 2026-11-07 amendment accepts additive retained-source recovery for qualification only.

- [Peon admission shares the session deletion fence](0104-peon-scheduling-deletion-fence.md) — Accepted synchronous admission/timer fence; provider execution remains independent.

- [APM capability compatibility](0105-apm-capability-compatibility.md) — Accepted capability admission and automated behavioral evidence.

- [Joint child preparation transaction broker](0106-joint-child-preparation.md) — Accepted linked-profile architecture; partially supersedes ADRs 0090/0103. The later one-action source cutoff is recorded by [0107](0107-original-child-preparation-permit.md).

- [Original child preparation permit](0107-original-child-preparation-permit.md) — Accepted exact late-saving/no-spawn policy for further design; representation and implementation gated.

- [Paired membership indexes](0108-paired-membership-indexes.md) — Accepted source-derived physical membership, artifact metadata and sparse recovery direction for further qualification.

- [Retained source registry ordering](0109-retained-source-registry-ordering.md) — Accepted immutable RegistryRoot compare-and-close ordering for further qualification; actual publishers/native evidence remain gated.

- [Fresh pair preparation contract](0110-fresh-pair-preparation.md) — Accepted thirteen-resource workspace seed, root/run preparation and first-parent command direction for further qualification.

- [Original pair native owner](0111-original-pair-native-owner.md) — Accepted retained slot/core lifetime; stock/no-custom-VFS candidate selection partially superseded by ADR 0112; execution remains gated.

- [Pair native enforcement](0112-pair-native-enforcement.md) — Accepted Windows VFS/router direction for further envelope qualification; implementation and execution remain gated.

- [Isolated headless replay fixture](0113-headless-replay-fixture-isolation.md) — Accepted test-only offline container boundary for #95.

- [Brain-guided manual improvement investigation](0114-brain-guided-improvement-investigation.md) — Accepted bounded iterative repository/knowledge reads and shared assessment/result for the primary manual action (active Brain analysis UX superseded by [ADR 0133](0133-simplified-read-only-brain-analysis.md)).

- [Inert improvement text and fixed handoffs](0115-inert-improvement-text-and-fixed-handoffs.md) — Superseded for the new producer by ADR 0116; policy-2 records retain their original contract.

- [Code-owned unverified improvement advice](0116-unverified-improvement-advice.md) — Accepted producer-3 status, negotiated presentation and fixed warned handoffs; activation remains gated.
- [Authenticated sidecar listener with a renderer credential](0117-authenticated-sidecar-listener.md) — Accepted listener-wide credential and origin requirement; supersedes the loopback-only access posture.

- [Pair resource assurance](0118-pair-resource-assurance.md) — Accepted scoped replacement of total native resource guarantees; implementation and qualification pending.

- [Pair build and startup custody](0119-pair-build-startup-custody.md) — Accepted shared candidate macro undefinition and process bootstrap custody for further qualification.

- [Antigravity native terminal attention](0120-antigravity-native-terminal-attention.md) — Native attention architecture with limited macOS arm64 `>= 1.5.16` stable release admission.

- [Recover gaps in live terminal output](0121-live-terminal-output-recovery.md) — Bounded catch-up and visible gaps for live PTY attachments.

- [Keep Codex capture custody in startup-sealed workers](0122-startup-sealed-codex-custody.md) — Retired (2026-12-06) macOS qualification scope for dormant persistent capture workers removed in PR #3090.

- [Synthetic reader diagnostics](0123-synthetic-reader-diagnostics.md) — Accepted synthetic-only protocol and buffer comparison.

- [Staged session retention, favorites, and OrganizationStore v2](0124-staged-session-retention-and-favorites.md) — Accepted fail-closed staged retention lifecycle, explicit favorites, sleep-safe idle-active warnings, and OrganizationStore v2.

- [Opt-in managed worktree launch for new agent sessions](0125-opt-in-worktree-launch-for-new-sessions.md) — Accepted scoped amendment to ADR 0008 for opt-in launch-time managed worktrees, Git-safe hook reconciliation, and clean-only archive/delete cleanup.

- [Preserve Activity history during current-summary consolidation](0126-preserve-activity-history.md) — Accepted compatibility slice keeping the event log, route, and recommendation links for #313.

- [Bind terminal launch color to the live runtime](0127-runtime-terminal-launch-color.md) — Accepted launch and attachment protocol for #2348, with production qualification pending.

- [Give the live PTY sole ownership of managed color replies](0128-live-pty-color-reply-ownership.md) — Accepted fixed OSC 10/11 reply exception for #2348, with implementation and production qualification pending.

- [Version inert readiness assessment prose](0129-inert-readiness-prose.md) - Accepted bounded readiness text-policy change for #2905; source delivery and usefulness verification pending.

- [One physically anchored ordinary observation continuity domain](0130-ordinary-observation-continuity.md) — Accepted restricted Linux/macOS prerequisite for #2763; implementation and activation gated.

- [Keep Peon evaluation capture ephemeral and attempt-bound](0131-ephemeral-peon-evaluation-capture.md) — Original one-shot capture decision, superseded by ADR 0135.

- [Protect Codex review probes with an administrator provisioned executable](0132-protected-codex-review-executable.md) — Accepted administrator provisioned boot-volume custody for dormant qualification under #2353.

- [Simplify Brain analysis to read-only CLI inspection](0133-simplified-read-only-brain-analysis.md) — Accepted staged clean-slate replacement unifying Brain repo scoring and improvements into one read-only CLI flow with minimal Settings and relocated privacy controls (#3045).

- [Keep Agent Host observation synthetic until native qualification](0134-dormant-agent-host-observation.md) — Accepted test-only pinned protocol observer for #2495; no product or native activation.

- [Keep Peon capture bytes off disk until Save commit](0135-defer-peon-capture-writes-until-commit.md) — Accepted commit-time export custody for #1077.

- [Qualify Windows Brain adoption and shutdown before activation](0136-windows-brain-lifecycle-qualification.md) — Release-excluded Windows package qualification for #2173.

- [Coordinate Windows sidecar shutdown with Electron main](0137-windows-sidecar-coordinated-shutdown.md) — Generation-bound shutdown and a disposable forced-recovery witness for #2173.

- [Qualify registered Windows Brain through normal admission](0138-windows-registered-brain-qualification.md) — Release-excluded Windows x64 launch and settlement qualification for #2173.

- [Check current provider permissions in disclosure previews](0139-provider-authorization-status.md) — Exact per-purpose checks for #3454.

- [Qualify direct Windows Brain executables on PATH](0140-windows-direct-path-brain-qualification.md) — Release-excluded inherited Codex and Claude Code evidence for #2173.

- [Qualify signed Codex upgrades before changing grants](0141-verified-codex-qualification.md) — Isolated macOS executable checks for #3467.

- [Authenticate the complete Codex package with an independent signed list](0142-signed-codex-catalog.md) — Release evidence for #3467.

- [Qualify fixed Windows Brain batch wrappers](0143-windows-batch-brain-qualification.md) — Release-excluded interpreter, script and descendant custody evidence for #2173.

- [Wire the default-off registered Codex Brain owner](0144-default-off-registered-codex-brain-owner.md) — Windows x64 native dispatch groundwork for #2173.

- [Keep session erasure evidence outside recoverable workspaces](0145-session-erasure-custody.md) — Proposed local key custody, migration and record retirement for #2173.

- [Bounded fresh-session continuation for orchestrated tasks](0146-bounded-fresh-session-continuation.md) — Proposed opt-in fresh-conversation rotation, bounded handover contract, and predecessor fencing for #3509.

- [Bounded fresh-session rotation for orchestrator parents](0147-bounded-orchestrator-parent-rotation.md) — Proposed explicit UI-only orchestrator parent replacement, durable run-state handoff, cursor continuity, and permanent parent fencing for #3534.

- [Retain a release floor per verified Codex permission](0148-verified-codex-grants.md) — Mixed authority documents and rollback protection for #3467.
- [Show the matched Codex permission in Settings](0149-codex-permission-display.md) — Purpose-specific update coverage for #3467.
- [Qualify Claude Code releases independently of Codex](0150-verified-claude-code.md) — Apple silicon Homebrew release checks for #3717.
- [Publish an independent Claude Code release catalog](0151-claude-catalog.md) — Signed release evidence and recovery for #3717.
- [Dismiss only the displayed Peon alert](0152-dismiss-peon-alert.md) — Guarded one-click recovery for #3733.
- [Derive session attention from harness events](0153-harness-attention.md) — Accepted native events and deterministic fallback for #3749.
- [Verify Claude conversation changes after clear](0154-claude-clear.md) — Accepted native clear evidence for #3766, pending qualification.
- [Separate packaged Git inspection from the sidecar](0155-git-scanner.md) — Accepted macOS helper qualification boundary for #2173.
- [Validate the suspended Git scanner before resuming it](0156-scanner-identity.md) — Accepted qualification-only process identity check for #2173.
- [Compare Claude delegated work through authenticated hooks](0157-claude-job-comparison.md) — Superseded by [ADR 0164](0164-claude-foreground-readiness.md).
- [Upgrade the bundled SQLite before storage qualification](0158-bundled-sqlite-upgrade.md) — Accepted move to 3.54.0 or later, replacing the 3.46.0 pin in ADR 0119; implemented with SQLite 3.54.1.
- [Allow one unsigned alpha outside the signed channels](0159-unsigned-alpha.md) — Accepted one-off exception to ADR 0058 for v0.3.0-alpha.1.
- [Gate orchestrator cross-tool failover on verified handover and explicit grants](0160-gated-orchestrator-cross-tool-failover.md) — Accepted on 2026-12-27 for #3881; offline implementation underway, live dispatch remains gated.
- [Bound overlapping background work](0161-bound-background-work.md) — Limit observation, package preparation, document discovery and local verification.
- [Bind the research fixture to one ordinary child](0162-one-file-research-qualification.md) — Accepted one-file qualification for #610. No live read or launch authority.
- [Choose how to delegate research before plan approval](0163-native-delegation.md) — Accepted offline selection rules for research. No launch authority.
- [Check Claude foreground readiness after completion](0164-claude-foreground-readiness.md) — Accepted asynchronous comparison and qualification for #4058.
- [Bind temporary Codex diagnostics to a live session](0165-codex-diagnostics.md) — Accepted memory-only controls for #2173.
- [Expose only fixed Claude comparisons in development](0166-development-claude-diagnostics.md) — Accepted local diagnostics for #4091.
- [Keep OrkLore study permission separate from verification](0167-orklore-local-authority.md) — Historical runner decision superseded by [ADR 0171](0171-orklore-reported-outcomes.md).
- [Keep native research execution in the harness](0168-native-research-adapter.md) — Accepted for offline qualification under #610. No launch authority.
- [Remember OrkLore consent per workspace across ordinary restarts](0169-orklore-workspace-consent.md) — Earlier proposal replaced by [ADR 0170](0170-orklore-local-preference.md).
- [Remember the OrkLore choice locally for each workspace](0170-orklore-local-preference.md) — Proposed for #4274. Interest alone cannot authorize research.
- [Compare reported workflow outcomes in OrkLore](0171-orklore-reported-outcomes.md) — Accepted for offline synthetic development in #4303.
- [Exercise a workspace trial in development Privacy settings](0172-orklore-local-trial.md) — Accepted for synthetic testing in #4313. Live capture stays disabled.
- [Bind a local workflow trial to one desktop session](0173-orklore-session-trial.md) — Disabled development integration for #4325. No live activation.
- [Prove one-file preparation without restoring launch authority](0174-one-file-preparation.md) — Accepted for private Rust checks in #4398. A recovered assignment cannot authorize a start.
- [Scoped CLI access to the owning session](0175-scoped-agent-access.md) — Accepted for phase 1. Workspace access and MCP remain deferred.
- [Save one-file preparation in a fresh linked pair](0176-one-file-storage.md) — Accepted for offline checks in #4410. Require the original commit and evidence that both stores remain current.
- [Qualify one-file research on macOS with a single storage owner](0177-macos-pair.md) — Accepted for qualification planning only under #610. Preserve one worker and keep restart evidence separate from launch authority.
