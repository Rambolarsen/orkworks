---
type: "Reference"
title: "Architecture Decision Records"
description: "Index and authoring guidance for architecture decision records."
tags: ["orkworks", "architecture"]
---

# Architecture Decision Records

This directory contains Architecture Decision Records (ADRs) for OrkWorks.

See [ADR 0001](./0001-record-architecture-decisions.md) for the rationale.

## Index

- [0102: Shared branch design and implementation documents](0102-branch-document-association.md) — Accepted on 2026-11-01; shared selections, Git discovery and two ordered steps. The 2026-11-10 amendment keeps projection inspection outside terminal input fencing; the 2026-11-17 amendment adds confirmed, preservation-first recovery of invalid branch records.

| ADR | Title | Status |
|-----|-------|--------|
| [0114](./0114-brain-guided-improvement-investigation.md) | Brain-guided manual improvement investigation | accepted; active Brain analysis UX superseded by [0133](./0133-simplified-read-only-brain-analysis.md) |
| [0001](./0001-record-architecture-decisions.md) | Record architecture decisions | accepted |
| [0002](./0002-electron-react-typescript-desktop.md) | Electron + React + TypeScript desktop shell | superseded by [0078](./0078-fixed-desktop-shell-and-central-navigation.md) |
| [0003](./0003-rust-backend-axum-localhost.md) | Rust backend sidecar with Axum over localhost HTTP/WS |accepted; access posture superseded by [0117](./0117-authenticated-sidecar-listener.md) |
| [0004](./0004-orkworks-metadata-protocol.md) | `.orkworks/` metadata protocol directory structure | superseded by [0018](./0018-global-metadata-store.md) |
| [0018](./0018-global-metadata-store.md) | Move metadata store from workspace directory to global config directory | accepted; ordinary session authority superseded in part by [0103](0103-sqlite-session-storage.md) |
| [0005](./0005-metadata-source-priority.md) | Metadata source priority | accepted |
| [0006](./0006-peon-observer-only-mvp.md) | Peon: observer-only inference in MVP | accepted |
| [0007](./0007-product-boundary-observe-recommend.md) | Product boundary: observe and recommend before controlling | accepted |
| [0008](./0008-git-context-detection-not-control.md) | Git context detection first, not workflow control | accepted; opt-in launch-time worktree convenience amended by [0125](./0125-opt-in-worktree-launch-for-new-sessions.md) |
| [0009](./0009-electron-security-posture.md) | Electron security posture | accepted |
| [0010](./0010-pty-portable-pty-xtermjs.md) | PTY management via `portable-pty`, terminal via `xterm.js` | accepted |
| [0011](./0011-dockview-panel-layout.md) | Replace `react-resizable-panels` with `dockview` for draggable panel layout | superseded by [0078](./0078-fixed-desktop-shell-and-central-navigation.md) |
| [0012](./0012-peon-repo-scope.md) | Peon scope expands to per-repo | accepted |
| [0013](./0013-single-active-context-primitive.md) | Single-active-context primitive: session = context, switching = context-switch | superseded by [0078](./0078-fixed-desktop-shell-and-central-navigation.md) |
| [0014](./0014-main-process-owned-app-settings.md) | Main-process-owned app settings and menu accelerators | accepted |
| [0015](./0015-provider-ops-peon-fallback.md) | Provider ops panel and app-wide Peon fallback | superseded by 0016 |
| [0016](./0016-session-details-provider-context.md) | Session details provider context | superseded by 0017 (Settings surface) |
| [0017](./0017-provider-context-session-scoped.md) | Provider context is session-scoped, not app-wide | superseded (peon model picker restores per-provider model selection in Settings; fallback execution superseded for Peon by [0044](./0044-peon-provider-first-selection.md)) |
| [0019](./0019-attention-signal-endpoint-opt-in-hook-install.md) | Attention signal via unauthenticated localhost endpoint, opt-in hook install only | superseded by [0026](./0026-resolved-harness-capability-registry.md) |
| [0020](./0020-phosphor-visual-refresh-token-layer.md) | Phosphor visual refresh: cool-graphite + lime token layer | accepted |
| [0021](./0021-session-lifecycle-phases.md) | Explicit session lifecycle phases with frozen final observed state | superseded by [0023](./0023-simplified-session-lifecycle.md) |
| [0022](./0022-session-runtime-owned-pty-lifetime.md) | Session-runtime-owned PTY lifetime | accepted |
| [0023](./0023-simplified-session-lifecycle.md) | Simplified session lifecycle and alive-only attention | accepted |
| [0024](./0024-bounded-terminal-replay-durable-summary-checkpoints.md) | Bounded terminal replay with durable summary checkpoints | superseded by [0042](./0042-workflow-observations-replace-summary-checkpoints.md) |
| [0025](./0025-authenticated-session-plan-handoff.md) | Authenticated session plan handoff | accepted |
| [0026](./0026-resolved-harness-capability-registry.md) | Resolved harness capability registry | accepted |
| [0027](./0027-observed-status-attention-owning-module.md) | Observed-status/attention writes owned by one runtime module | accepted |
| [0028](./0028-generation-aware-harness-version-probe-cache.md) | Generation-aware harness version probe cache | accepted |
| [0029](./0029-session-label-topic-vs-activity-summary.md) | Session label is a one-shot Peon-authored topic, decoupled from the turn-by-turn summary | superseded by [0042](./0042-workflow-observations-replace-summary-checkpoints.md) |
| [0030](./0030-integration-lock-check-await-helper.md) | Integration lock-check-drop-await-relock helper | accepted |
| [0031](./0031-live-session-cwd-via-sysinfo-probe.md) | Live session cwd via cross-platform sysinfo probe | accepted |
| [0032](./0032-harness-reported-cwd-via-hook-payload.md) | Harness-reported cwd via existing hook payload | accepted |
| [0033](./0033-recorded-terminal-replay-size-sidecar.md) | Recorded terminal-replay grid via per-session `.terminal-size` sidecar | superseded by [0046](./0046-live-resize-persistence-for-terminal-size-sidecar.md) |
| [0034](./0034-user-approved-session-review-prompt.md) | User-approved session review prompt | accepted |
| [0035](./0035-codex-session-start-hook-not-attention-signal.md) | Codex `SessionStart` hook captures session ID, not attention | superseded by [0051](./0051-codex-deterministic-attention-hooks.md) |
| [0036](./0036-codex-hooks-portable-reporter-path.md) | Codex hook installation uses a portable, home-relative reporter path | superseded by [0043](./0043-local-harness-hook-configuration.md) |
| [0037](./0037-hook-reported-plan-paths.md) | Hook-reported plan paths | accepted transport/validation; association superseded by [0102](0102-branch-document-association.md) |
| [0038](./0038-claude-plan-path-post-tool-use-hook.md) | Claude `PostToolUse` plan-path transport | accepted |
| [0039](./0039-terminal-plan-link-selection.md) | Terminal plan link selection | accepted |
| [0040](./0040-harness-declared-session-label-resets.md) | Harness-declared session-label reset commands | accepted |
| [0041](./0041-session-runtime-generation-ownership.md) | Session runtime generation ownership | accepted |
| [0042](./0042-workflow-observations-replace-summary-checkpoints.md) | Workflow observations replace summary checkpoints | accepted, history removal clauses superseded by [0126](./0126-preserve-activity-history.md) |
| [0043](./0043-local-harness-hook-configuration.md) | Harness hook configuration is local; doc checks use a committed shared source | accepted |
| [0044](./0044-peon-provider-first-selection.md) | Peon provider-first selection | proposed |
| [0045](./0045-improve-workflow-lifecycle-statuses.md) | improve_workflow reaches only proposed/dismissed; superseded is deserialization-only | superseded by [0048](./0048-improve-workflow-accept-sends-fix-prompt-to-active-session.md) |
| [0046](./0046-live-resize-persistence-for-terminal-size-sidecar.md) | Live-resize persistence for the per-session `.terminal-size` sidecar | accepted |
| [0047](./0047-initial-prompt-label-fallback.md) | Initial-prompt labels are replaceable bootstrap fallbacks | accepted; superseded in part by [0098](./0098-contextual-session-titles.md) |
| [0048](./0048-improve-workflow-accept-sends-fix-prompt-to-active-session.md) | improve_workflow gains an explicit accept action that sends a fix prompt to the active session | accepted |
| [0049](./0049-codex-app-server-peon-model-discovery.md) | Codex app-server is the live Peon model catalog | accepted |
| [0050](./0050-taskmaster-recommendation-aware-agent-handoff.md) | Taskmaster recommendation-aware agent handoff | accepted |
| [0051](./0051-codex-deterministic-attention-hooks.md) | Codex deterministic attention hooks | superseded for OSC 7501 runtimes by ADR 0093; retained for legacy runtimes |
| [0052](./0052-single-writer-workspace-lease.md) | Single-writer workspace lease for the sidecar | accepted |
| [0053](./0053-taskmaster-knowledge-and-analysis.md) | Taskmaster knowledge distribution and independent analysis | superseded by 0054 |
| [0054](./0054-taskmaster-honors-managed-cli-policy.md) | Taskmaster reuses CLI logins and honors managed policy | accepted; read-only Brain workspace inspection amended by [0133](./0133-simplified-read-only-brain-analysis.md) |
| [0055](./0055-json-taskmaster-inference-adapters.md) | JSON-defined Taskmaster inference adapters | accepted |
| [0056](./0056-one-sidecar-per-open-workspace.md) | One sidecar per open workspace | superseded by [0060](./0060-independent-workspace-instances.md) |
| [0057](./0057-taskmaster-recommendation-rollups.md) | Taskmaster recommendation rollups | proposed |
| [0058](./0058-signed-release-artifacts-and-native-verification.md) | Signed release artifacts and native verification | accepted |
| [0059](./0059-immutable-daily-prereleases.md) | Immutable daily prereleases | accepted |
| [0060](./0060-independent-workspace-instances.md) | Independent workspace instances | accepted |
| [0061](./0061-pinned-workspace-history.md) | Pinned and enumerable installation-scoped workspace history | accepted |
| [0062](./0062-guided-completion-packets.md) | Guided completion packets stay recommendation projections | accepted |
| [0063](./0063-codex-native-session-labels.md) | Codex native session names enrich automatic session labels | accepted; superseded in part by [0098](./0098-contextual-session-titles.md) |
| [0064](./0064-bounded-taskmaster-coordinator.md) | Bounded Taskmaster coordinator uses approved root plans | superseded by [0077](./0077-taskmaster-orchestrated-child-sessions.md) |
| [0065](./0065-ingestion-time-hard-wrap-reassembly.md) | Hard-wrap reassembly moves to PTY ingestion, before the shared output buffer | accepted |
| [0066](./0066-hook-owned-prompt-attention.md) | Hook-owned prompt attention for Codex and OpenCode | accepted |
| [0067](./0067-codex-exact-session-identity-and-resume.md) | Codex exact session identity and resume | superseded by [0068](./0068-codex-subagents-share-owning-session-identity.md) |
| [0068](./0068-codex-subagents-share-owning-session-identity.md) | Codex subagents share the owning OrkWorks session identity | accepted |
| [0069](./0069-codex-session-id-hook-report-mailbox.md) | Codex native session IDs use a temporary hook report mailbox when sandboxed networking blocks loopback | accepted |
| [0070](./0070-alt-buffer-wheel-input-survives-xterm-dampening.md) | Alternate-buffer wheel input survives xterm dampening | superseded by [0074](./0074-accumulate-alternate-buffer-trackpad-input.md) |
| [0071](./0071-taskmaster-model-refresh-and-run-status.md) | Taskmaster owns model refresh and workspace-scoped analysis status | accepted |
| [0072](./0072-codex-session-process-isolation.md) | Codex sessions use independent processes | accepted |
| [0073](./0073-other-harness-prompt-attention-authority.md) | Prompt-attention authority is event-validated for Claude and Copilot; Aider stays on Peon fallback | accepted |
| [0074](./0074-accumulate-alternate-buffer-trackpad-input.md) | Accumulate alternate-buffer trackpad input | accepted |
| [0075](./0075-responsive-pty-input-delivery.md) | PTY writes keep the session driver responsive | accepted |
| [0076](./0076-codex-owned-native-approval-observer.md) | Codex approval status from a runtime-owned native server | accepted |
| [0077](./0077-taskmaster-orchestrated-child-sessions.md) | Orchestrated children use the ordinary session runtime | accepted scope; runtime gated |
| [0078](./0078-fixed-desktop-shell-and-central-navigation.md) | Fixed desktop shell with central navigation | accepted; library choice superseded by [0082](./0082-react-grid-desktop-shell.md); inspector presentation by [0083](./0083-inspector-overlay-and-pin.md) |
| [0079](./0079-local-sonarqube-analysis.md) | Local SonarQube analysis uses isolated checkout snapshots | accepted |
| [0080](./0080-repository-identity-across-worktrees.md) | Repository identity across Git worktrees | accepted |
| [0081](./0081-signed-taskmaster-knowledge-activation-proof.md) | Signed Taskmaster knowledge activation proof | accepted |
| [0082](./0082-react-grid-desktop-shell.md) | React and CSS Grid desktop shell | accepted; inspector presentation superseded by [0083](./0083-inspector-overlay-and-pin.md) |
| [0083](./0083-inspector-overlay-and-pin.md) | Fixed inspector overlay and pin | accepted |

| [0084](./0084-recommendations-main-view.md) | Recommendations in the main view | accepted |

| [0085](./0085-taskmaster-assessment-and-analysis-outcomes.md) | Taskmaster assessment reports and explicit analysis outcomes | accepted; active Brain analysis UX superseded by [0133](./0133-simplified-read-only-brain-analysis.md) |

| [0086](./0086-repository-led-taskmaster-assessment.md) | Repository-led Taskmaster assessment with bounded evidence selection | accepted; active Brain analysis UX superseded by [0133](./0133-simplified-read-only-brain-analysis.md) |

| [0087](./0087-native-codex-assessment-response-constraints.md) | Native Codex assessment uses code-owned response constraints | accepted; compatibility and runtime evidence pending |

| [0088](./0088-session-archive-state.md) | Durable session archive state | accepted; retention policy superseded in part by [0124](./0124-staged-session-retention-and-favorites.md); format-2 persistence superseded in part by [0103](0103-sqlite-session-storage.md) |

| [0089](./0089-new-session-image-context.md) | New sessions own bounded local image context | accepted; implementation in progress |

| [0090](./0090-workspace-hierarchy-sqlite-transactions.md) | Workspace hierarchy transactions use one SQLite store | architecture direction accepted; linked-profile worker separation superseded in part by [0106](0106-joint-child-preparation.md); qualification/runtime gates remain |
| [0136](0136-windows-brain-lifecycle-qualification.md) | Qualify Windows Brain adoption and shutdown before activation | accepted for qualification |

- [Read-only selected-session Git changes](0091-read-only-session-git-changes.md) — Bounded authenticated inspection with distinct worktree and branch comparisons (read-only retrieval accepted; superseded in part by [ADR 0101](0101-main-window-git-changes.md)).

- [Workspace update stream](0092-workspace-update-stream.md) — Changed rows, shared recommendation invalidation and authoritative recovery.

- [Codex terminal program status](0093-codex-terminal-program-status.md) — Best-effort UI attention; supersedes ADR 0051 for emitting runtimes.

- [Explicit session task-worktree binding](0094-explicit-session-worktree-binding.md) — Authenticated durable worktree reports supersede launch-directory fallback.

- [Repository agent-readiness scores and local history](0095-repository-agent-readiness-history.md) — Superseded in part by [ADR 0096](0096-readiness-workflow-suggestions.md) and as active Brain analysis UX by [ADR 0133](0133-simplified-read-only-brain-analysis.md); standalone score/history boundaries remain accepted.

- [Readiness workflow suggestions](0096-readiness-workflow-suggestions.md) — Accepted (#1091); active Brain analysis UX superseded by [ADR 0133](0133-simplified-read-only-brain-analysis.md).

- [0097: Desktop-owned skill management](0097-desktop-skill-management.md) — Accepted Electron-main inventory and qualified APM install boundary.

- [Contextual session titles](0098-contextual-session-titles.md) — Native updates, bounded fallback refinement and user naming.

- [0100: Score-directed readiness improvements](0100-score-directed-readiness-improvements.md) — Accepted on 2026-10-30; implementation in progress.

- [0101: Main-window Git changes](0101-main-window-git-changes.md) — Supersedes the inspector-only presentation of ADR 0091; retrieval remains accepted.

- [Readiness evidence before candidates](0099-readiness-evidence-before-candidates.md) — Approved #1175 evidence-first investigation after two independently failed fixed sets; live qualification remains separate.

- [ADR 0102 — Slow terminal projections compute outside the input fence](0102-terminal-projection-input-fence.md) — Accepted; scoped implementation approved. Published 0102 URL intentionally preserved alongside `0102-branch-document-association.md` per [#3769](https://github.com/Rambolarsen/orkworks/issues/3769) (cite both by full link).

- [ADR 0103: Ordinary sessions use SQLite with bounded history reads](0103-sqlite-session-storage.md) — Accepted session storage/migration; linked-profile worker separation superseded in part by [0106](0106-joint-child-preparation.md); implementation/qualification pending. The dated 2026-11-07 amendment accepts additive retained-source recovery for qualification only.

- [Peon admission shares the session deletion fence](0104-peon-scheduling-deletion-fence.md) — Accepted synchronous admission/timer fence; provider execution remains independent.

- [APM capability compatibility](0105-apm-capability-compatibility.md) — Accepted capability admission and automated behavioral evidence.

- [Joint child preparation transaction broker](0106-joint-child-preparation.md) — Accepted linked-profile architecture; partially supersedes ADRs 0090/0103. The later one-action source cutoff is recorded by [0107](0107-original-child-preparation-permit.md).

- [Original child preparation permit](0107-original-child-preparation-permit.md) — Accepted exact late-saving/no-spawn policy for further design; representation and implementation gated.

- [Paired membership indexes](0108-paired-membership-indexes.md) — Accepted source-derived physical membership, artifact metadata and sparse recovery direction for further qualification.

- [Retained source registry ordering](0109-retained-source-registry-ordering.md) — Accepted immutable RegistryRoot compare-and-close ordering for further qualification; actual publishers/native evidence remain gated.

- [Fresh pair preparation contract](0110-fresh-pair-preparation.md) — Accepted complete fresh resource seed and original preparation path for further qualification; actual producer/native evidence remains gated.

- [Original pair native owner](0111-original-pair-native-owner.md) — Accepted retained slot/core lifetime; stock/no-custom-VFS candidate selection partially superseded by ADR 0112; execution remains gated.

- [Pair native enforcement](0112-pair-native-enforcement.md) — VFS/router ownership remains accepted; resource meanings superseded by ADR 0118 and candidate build/startup refined by ADR 0119; execution remains gated.

- [Isolated headless replay fixture](0113-headless-replay-fixture-isolation.md) — Accepted test-only offline container boundary for #95.

- [Inert improvement text and fixed handoffs](0115-inert-improvement-text-and-fixed-handoffs.md) — Superseded for the new producer by ADR 0116 and for `brain:v2:` cards by [ADR 0133](0133-simplified-read-only-brain-analysis.md); policy-2 records retain their original contract.

- [Code-owned unverified improvement advice](0116-unverified-improvement-advice.md) — Accepted producer-3 status, negotiated presentation and fixed warned handoffs; superseded for `brain:v2:` cards by [ADR 0133](0133-simplified-read-only-brain-analysis.md).
- [Authenticated sidecar listener with a renderer credential](0117-authenticated-sidecar-listener.md) — Accepted listener-wide credential and origin requirement; supersedes the loopback-only access posture.

- [Pair resource assurance](0118-pair-resource-assurance.md) — Accepted owned file-length/fixed-arena capacities with uncapped native host costs; qualification and execution remain gated.

- [Pair build and startup custody](0119-pair-build-startup-custody.md) — Accepted shared candidate flag and early bootstrap/failure recipe; actual build/startup and execution remain gated.

- [Antigravity native terminal attention](0120-antigravity-native-terminal-attention.md) — Native-only attention with owner-accepted limited macOS arm64 `>= 1.5.16` stable release activation.

- [Recover gaps in live terminal output](0121-live-terminal-output-recovery.md) — Bounded catch-up and visible gaps for live PTY attachments.

- [Keep Codex capture custody in startup-sealed workers](0122-startup-sealed-codex-custody.md) — Retired (2026-12-06) macOS qualification scope for dormant persistent capture workers removed in PR #3090.

- [Synthetic reader diagnostics](0123-synthetic-reader-diagnostics.md) — Accepted on 2026-11-27; no live qualification authority.

- [Staged session retention, favorites, and OrganizationStore v2](0124-staged-session-retention-and-favorites.md) — Accepted on 2026-11-28 (#2279); replaces legacy max-sessions/max-age retention with fail-closed staged auto-archive/delete, explicit favorites, sleep-safe idle-active warnings, and OrganizationStore v2.

- [Opt-in managed worktree launch for new agent sessions](0125-opt-in-worktree-launch-for-new-sessions.md) — Accepted on 2026-11-28 (#2306); amends ADR 0008 with opt-in launch-time worktree provisioning under `~/.orkworks/worktrees/`, Git-safe hook reconciliation, `ORKWORKS_MANAGED_WORKTREE=1` handoff, and fail-closed clean-only cleanup on Archive/Delete.

- [Preserve Activity history during current-summary consolidation](0126-preserve-activity-history.md) — Accepted on 2026-11-30 for #313. Supersedes only ADR 0042's history removal clauses.

- [Bind terminal launch color to the live runtime](0127-runtime-terminal-launch-color.md) — Accepted launch and attachment protocol for #2348, with production qualification pending.

- [Give the live PTY sole ownership of managed color replies](0128-live-pty-color-reply-ownership.md) — Accepted fixed OSC 10/11 reply exception for #2348, with implementation and production qualification pending.

- [Version inert readiness assessment prose](0129-inert-readiness-prose.md) - Accepted bounded readiness text-policy change for #2905; source delivery and usefulness verification pending.

- [One physically anchored ordinary observation continuity domain](0130-ordinary-observation-continuity.md) — Accepted restricted Linux/macOS prerequisite for #2763; implementation and activation gated.

- [Keep Peon evaluation capture ephemeral and attempt-bound](0131-ephemeral-peon-evaluation-capture.md) — Original one-shot capture decision, superseded by ADR 0135.

- [Protect Codex review probes with an administrator provisioned executable](0132-protected-codex-review-executable.md) — Accepted administrator provisioned boot-volume custody for dormant qualification under #2353.

- [Simplify Brain analysis to read-only CLI inspection](0133-simplified-read-only-brain-analysis.md) — Accepted on 2026-12-06 (#3045); amends [ADR 0054](0054-taskmaster-honors-managed-cli-policy.md) for read-only Brain workspace inspection, supersedes ADRs 0085, 0086, 0095, 0096, and 0114 as active Brain analysis UX, and supersedes ADRs 0115 and 0116 for `brain:v2:` cards.

- [Keep Agent Host observation synthetic until native qualification](0134-dormant-agent-host-observation.md) — Accepted test-only pinned protocol observer for #2495; no product or native activation.
- [Keep Peon capture bytes off disk until Save commit](0135-defer-peon-capture-writes-until-commit.md) — Accepted commit-time export custody for #1077.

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
