---
type: Implementation Plan
title: Simplified Brain analysis, Recommendations, and Settings
description: Staged clean-slate replacement of Taskmaster Brain analysis, Recommendations UI, minimal Settings, relocated privacy controls, and expanded Brain knowledge export.
tags: [orkworks, taskmaster, brain, recommendations, settings, plan]
status: draft
workflow_status: accepted
---

# Simplified Brain Analysis, Recommendations & Settings Implementation Plan

> **For agentic workers:** Use `superpowers:subagent-driven-development` (recommended) or `superpowers:executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the four overlapping Brain analysis pipelines and cluttered Settings/Recommendations UI with one reliable read-only CLI Brain analysis engine (scoring the repo + generating concrete score-improving recommendations from an expanded Brain knowledge bundle) while preserving Peon Observations, unified editable `Fix with AI`, and `#2174` privacy controls.

**Architecture:** Staged clean-slate replacement in three tracks: (A) expand the `Rambolarsen/brain` signed export allowlist and refresh OrkWorks' `starter.json`; (B) Phase 1 — add ADR 0133 + spec updates, a small self-contained read-only CLI runner (`brain_analysis.rs` + `brain_analysis_store.rs`) reusing `providers/native_inference.rs` binary resolution, three narrow HTTP/IPC endpoints, minimal Settings (relocating `PrivacyAuthoritySettings` to Model providers), and a single-flow Recommendations panel; (C) Phase 2 — once real-repo Codex scoring is verified by the owner, delete all dead legacy Brain pipelines, routes, and UI in a dedicated cleanup PR.

**Tech Stack:** Rust (`orkworksd`, Axum, Tokio, Serde), TypeScript/Electron (`preload.ts`, `main.ts`), React (`apps/desktop/src/`), Vitest, Cargo tests, `Rambolarsen/brain` exporter scripts.

**Spec:** [2026-12-06-simplified-brain-analysis-design.md](../specs/2026-12-06-simplified-brain-analysis-design.md)
**Issue:** [#3045](https://github.com/Rambolarsen/orkworks/issues/3045)
**ADR:** [ADR 0133](../../adr/0133-simplified-read-only-brain-analysis.md)

---

## Global Constraints

- **Read-only CLI inspection only:** Codex runs `codex exec --sandbox read-only -C <workspace> --ephemeral --json --output-schema <schema> --model <model> [-c model_reasoning_effort=<effort>]`; Claude Code runs `claude -p --tools Read,Glob,Grep --permission-mode dontAsk --output-format json --json-schema <schema> --no-session-persistence --model <model> [--effort <effort>]` with `current_dir(<workspace>)`. No write/edit/network tools; existing CLI login reused; ADR 0054 managed policies respected (amended by ADR 0133).
- **Upgrade safety:** Automatic background Brain analysis uses a fresh boolean `backgroundBrainAnalysis` (default `false`); legacy background discovery loop is disabled in Phase 1 so upgrading never silently starts background CLI repo reads.
- **Providers & scope:** Only `codex` and `claude-code` appear in Recommendations settings (global settings only; Ollama excluded from Brain repo analysis).
- **Preserve `#2174` privacy work:** Relocate `PrivacyAuthoritySettings` to Settings → Model providers; do NOT delete `privacy_authority.rs`, its HTTP handlers, Electron IPC, or UI in Phase 1 or Phase 2.
- **Unified `Fix with AI`:** `brain:v2:` cards use `RecommendationType::ImproveWorkflow` without `improvementReference` / Advice Protocol v3 gating, routing through the same editable `FixWithAiDialog` / `build_fix_prompt` flow as Peon Observations (`improve_workflow:v1:`).
- **No `Partial` wipeout / no brittle rejections:** Score = `round(100 * sum(maturity) / (coverage * 4))` whenever `coverage > 0` (`null` only if `coverage == 0`); no mid-run input-drift abort; no `InertAdvice` English keyword bans.
- **Repo workflow & docs gates:** Work in an owned sibling worktree via `starting-work`, track via `#3045`, follow OKF 0.2 metadata + directory index updates for all `docs/` files, run `bash scripts/verify-repo.sh` and `/code-review` before merge.

---

## Review Focus (Edge Cases Pinned by Tests)

1. **Upgrade with legacy `enabled: true` + `contextLevel: "session_observations"`** — background Brain analysis must NOT fire until `backgroundBrainAnalysis` is explicitly enabled (Tasks 2 & 4).
2. **Repo where 1–2 concepts are `null` (`Unassessed`)** — `overallScore` computes honestly from the assessed concepts (`coverage/14`), never blanking to `Partial`; only `coverage == 0` yields `overallScore: null` (Tasks 3 & 7).
3. **Mid-run file edit, Git `HEAD` move, or new Peon observation** — completed Brain analysis still persists its score and recommendations without aborting (Task 4).
4. **User cancels an in-flight analysis** — child CLI process is terminated promptly, run settles to `cancelled`, and previous saved score + recommendations stay intact (Tasks 4 & 5).
5. **Malformed or unsafe model output (`../secrets` or `/etc/passwd` in `evidencePaths`, duplicate/missing concept IDs, control characters)** — rejected cleanly with a user-visible failure reason while preserving the last saved score (Task 3).

---

## High-Risk Plan Review (per `reviewing-plans`)

| Dimension | Rating | Evidence / Reasoning |
| --- | --- | --- |
| **Dependencies** | 3 (Moderate) | Two repos (`Rambolarsen/brain` export + `orkworks` sidecar/desktop), decoupled by the signed bundle format — Phase 1 works with both `brain-4` and expanded `brain-5`. |
| **Blast radius** | 3 (Moderate) | Replaces Recommendations panel, Settings → Recommendations, and adds new sidecar routes; Peon observation capture/evaluation, `Fix with AI` delivery, and `#2174` privacy backend remain intact. |
| **State changes** | 2 (Low–Moderate) | Phase 1 is additive (`brain-analysis.json` + additive `backgroundBrainAnalysis` setting with `serde(default)`). Old readiness/assessment files are left untouched until Phase 2. |
| **Reversibility** | 2 (Low–Moderate) | Phase 1 keeps legacy backend modules intact, so reverting Phase 1 UI/routes restores prior behavior with zero data loss. Phase 2 deletion is a separate post-validation PR. |
| **Uncertainty** | 3 (Moderate) | Read-only Codex/Claude CLI flag behavior across versions and prompt-vs-materialized large Brain bundle handling need verification against fixture tests in Task 4. |
| **Total** | **13 / 25** | All five dimensions known. Mitigated via staged Phase 1 → owner real-repo validation → Phase 2 deletion, fresh opt-in default, and CLI fixture tests. |

**Disposition:** **Ready** (owner approved plan execution on 2026-12-06).

---

## Tasks

### Task 1: Workspace Setup, GitHub Issue, ADR 0133 & Spec Alignment

**Files:**
- Create: `docs/adr/0133-simplified-read-only-brain-analysis.md`
- Modify: `docs/adr/index.md`
- Create: `docs/superpowers/specs/2026-12-06-simplified-brain-analysis-design.md`
- Modify: `docs/superpowers/specs/index.md`
- Create: `docs/superpowers/plans/2026-12-06-simplified-brain-analysis.md`
- Modify: `docs/superpowers/plans/index.md`
- Modify: `specs/taskmaster-knowledge.md`

- [ ] **Step 1:** Create tracking issue `#3045`, claim task, create sibling worktree `../orkworks-simplified-brain-analysis`, sync skills, report task worktree.
- [ ] **Step 2:** Write ADR 0133, design spec, implementation plan, index updates, and `specs/taskmaster-knowledge.md` supersession note.
- [ ] **Step 3:** Run `pnpm --dir docs docs:check` and `pnpm --dir docs docs:build`.
- [ ] **Step 4:** Commit docs, ADR, and spec update.

---

### Task 2: Settings Contract (`backgroundBrainAnalysis`) & Disable Legacy Background Loop

**Files:**
- Modify: `crates/orkworksd/src/taskmaster/runtime.rs`
- Modify: `crates/orkworksd/src/http/taskmaster_settings_handlers.rs` (if projection/validation requires)
- Modify: `apps/desktop/src/taskmasterSettings.ts`
- Test: `crates/orkworksd/src/taskmaster/runtime.rs` tests + `apps/desktop/src/taskmasterSettings.test.ts` (or existing settings test file)

**Interfaces:**
- Produces:
  - `TaskmasterSettings.background_brain_analysis: bool` (`#[serde(default)]`, JSON `backgroundBrainAnalysis`, default `false`).
  - `TaskmasterRuntime::is_background_brain_analysis_enabled(&self) -> bool` returning global `settings.background_brain_analysis`.
  - Legacy background proactive discovery dispatch disabled in Phase 1 (manual legacy routes unaffected until Phase 2).

- [ ] **Step 1 (TDD):** Write failing Rust tests verifying: (a) legacy `settings.json` with `enabled: true` and no `backgroundBrainAnalysis` deserializes `background_brain_analysis == false`; (b) saving `backgroundBrainAnalysis: true` round-trips cleanly while preserving existing fields; (c) legacy background proactive evaluator does not schedule automatic runs in Phase 1.
- [ ] **Step 2:** Run `cargo test -p orkworksd taskmaster::runtime` and confirm failures.
- [ ] **Step 3:** Implement `background_brain_analysis` on `TaskmasterSettings` (Rust + TypeScript `TaskmasterSettings`) and short-circuit legacy background proactive dispatch in `runtime.rs`.
- [ ] **Step 4:** Run `cargo test -p orkworksd taskmaster::runtime` and desktop settings tests; confirm PASS.
- [ ] **Step 5:** Commit.

---

### Task 3: Brain Analysis Store, Scoring Math, Validation & Recommendation Publication

**Files:**
- Create: `crates/orkworksd/src/taskmaster/brain_analysis_store.rs`
- Modify: `crates/orkworksd/src/taskmaster/mod.rs`
- Test: unit tests in `brain_analysis_store.rs` and `taskmaster/mod.rs`

**Interfaces:**
- Produces in `brain_analysis_store.rs`:
  - `BrainAnalysisOutput`, `ConceptRating`, `ProposedBrainRecommendation`
  - `BrainAnalysisSnapshot { id, started_at, completed_at, provider, model, reasoning_effort, git_head, bundle_version, summary, concepts: Vec<ConceptRating>, coverage: u8, overall_score: Option<u8>, recommendation_ids: Vec<String> }`
  - `BrainAnalysisRunState` (`Idle`, `Running`, `Succeeded`, `Failed`, `Cancelled`) & `BrainAnalysisRunRecord`
  - `validate_and_score(raw_json: &str, rubric: &ReadinessRubric) -> Result<(BrainAnalysisOutput, u8, Option<u8>), String>`
  - `BrainAnalysisStore::open(workspace_metadata_root: &Path)` (`load`, `save_run`, `append_snapshot` retaining newest 50 atomically via temp file + rename)
  - `BackgroundUsageStore` (daily counter under runtime root: `can_run_background(today_utc, max_per_day: 4)` and `record_background_run(today_utc)`)
- Produces in `taskmaster/mod.rs`:
  - `is_brain_workflow_recommendation(dedupe_key)` recognizes `brain:v2:` alongside `proactive:v1:` / `rollup:v1:`.
  - `publish_brain_analysis_recommendations(store, workspace_id, snapshot_id, git_head, is_manual, recommendations) -> Result<Vec<String>, String>`:
    - Dedupe key `brain:v2:<primary-concept-id>:<slug>`, `RecommendationType::ImproveWorkflow`, `assessment: None` (no `improvementReference` / Advice Protocol v3 flags, so unified editable `build_fix_prompt` applies).
    - Supersedes earlier `proposed` `brain:v2:` cards absent from the new run without touching Peon `improve_workflow:v1:` cards.
    - Leaves `accepted`, `executing`, `completed` records untouched.
    - Suppresses `dismissed` dedupe keys on background runs; on manual runs, resurfaces only if `git_head` changed since dismissal.

- [ ] **Step 1 (TDD):** Write failing unit tests covering exact score math (14/14, 12/14 non-null, 0/14 null), structural/path-traversal validation (rejecting `../secrets`, `/etc/passwd`, duplicate/missing concepts, control chars; allowing ordinary English prose), 50-snapshot atomic retention, and `brain:v2:` publication + unified `build_fix_prompt` + dismissal/supersession rules.
- [ ] **Step 2:** Run `cargo test -p orkworksd brain_analysis_store` and confirm failures.
- [ ] **Step 3:** Implement `brain_analysis_store.rs` and `taskmaster/mod.rs` publication helpers.
- [ ] **Step 4:** Run `cargo test -p orkworksd brain_analysis` and `cargo test -p orkworksd build_fix_prompt`; confirm PASS.
- [ ] **Step 5:** Commit.

---

### Task 4: Read-Only CLI Brain Analysis Runner & Background Trigger

**Files:**
- Create: `crates/orkworksd/src/taskmaster/brain_analysis.rs`
- Modify: `crates/orkworksd/src/taskmaster/mod.rs`
- Modify: `crates/orkworksd/src/main.rs` (`AppState` field for `BrainAnalysisManager`)
- Test: unit + stub-CLI integration tests in `brain_analysis.rs`

**Interfaces:**
- Consumes: Task 2 (`background_brain_analysis`), Task 3 (`BrainAnalysisStore`, `BackgroundUsageStore`, `validate_and_score`, `publish_brain_analysis_recommendations`), `providers::native_inference::NativeProfile` executable resolution, `knowledge::VerifiedKnowledge` & `ReadinessRubric`.
- Produces in `brain_analysis.rs`:
  - `BrainAnalysisManager` (held on `AppState`, per-workspace active run lock + child process kill handle)
  - `status(&self, state: &AppState, runtime_root: &Path) -> BrainAnalysisStatusResponse`
  - `trigger_manual(&self, state: Arc<AppState>, runtime_root: PathBuf) -> BrainAnalysisAdmission`
  - `maybe_trigger_background(&self, state: Arc<AppState>, runtime_root: PathBuf)` (checks `background_brain_analysis == true`, Codex/Claude configured, verified bundle ready, no active run, 60-min workspace cooldown, <= 4 background runs/day, and `gitHead` or `bundleVersion` changed since last succeeded snapshot)
  - `cancel(&self, workspace_path: &Path) -> BrainAnalysisCancelResponse` (kills child process, marks run `cancelled`, preserves saved snapshots)

- [ ] **Step 1 (TDD):** Write failing tests using stub CLI scripts covering Codex & Claude read-only argv/cwd/schema construction, end-to-end fake-CLI scoring & `brain:v2:` publication, mid-run file/observation change NOT aborting completion, prompt cancellation killing child process and preserving saved snapshot, and background guardrails (default-off, 60m cooldown, 4/day cap, unchanged `gitHead` + `bundleVersion` skip vs manual bypass).
- [ ] **Step 2:** Run `cargo test -p orkworksd brain_analysis::tests` and confirm failures.
- [ ] **Step 3:** Implement `brain_analysis.rs` (including 180s timeout and <=150 KiB embedded vs read-only temp dir Brain bundle handling) and attach `BrainAnalysisManager` to `AppState`.
- [ ] **Step 4:** Run `cargo test -p orkworksd brain_analysis`; confirm PASS.
- [ ] **Step 5:** Commit.

---

### Task 5: HTTP Routes, Background Hook & Electron IPC Bridge

**Files:**
- Create: `crates/orkworksd/src/http/brain_analysis_handlers.rs`
- Modify: `crates/orkworksd/src/http/mod.rs`, `crates/orkworksd/src/main.rs`
- Modify: `apps/desktop/electron/main.ts`, `apps/desktop/electron/preload.ts`, `apps/desktop/src/orkworksWindow.d.ts`
- Create: `apps/desktop/src/brainAnalysisApi.ts`
- Modify: `apps/desktop/src/taskmaster.ts` (`recommendationOrigin` maps `brain:v2:` → `"analysis"`)
- Test: Rust HTTP route tests + `apps/desktop/src/taskmaster.test.ts` + `apps/desktop/src/brainAnalysisApi.test.ts`

**Interfaces:**
- Produces HTTP routes: `GET /taskmaster/brain-analysis`, `POST /taskmaster/brain-analysis`, `POST /taskmaster/brain-analysis/cancel`.
- Produces Electron preload methods: `getBrainAnalysis(workspacePath)`, `runBrainAnalysis(workspacePath)`, `cancelBrainAnalysis(workspacePath)`.
- Wires non-blocking `maybe_trigger_background` on workspace selection and observed Git `HEAD` change.

- [ ] **Step 1 (TDD):** Write failing Rust HTTP route tests (auth, status, trigger, cancel) and Vitest tests for `recommendationOrigin("brain:v2:...")` and `brainAnalysisApi.ts` response parsing.
- [ ] **Step 2:** Run targeted Rust & Vitest tests to confirm failures.
- [ ] **Step 3:** Implement `brain_analysis_handlers.rs`, register routes and background hook in `main.rs`, add Electron IPC + preload wrappers, add `brainAnalysisApi.ts`, and update `taskmaster.ts`.
- [ ] **Step 4:** Run targeted Rust & Vitest tests; confirm PASS.
- [ ] **Step 5:** Commit.

---

### Task 6: Minimal Settings → Recommendations & Relocated Privacy Controls

**Files:**
- Modify: `apps/desktop/src/components/TaskmasterSettings.tsx`
- Modify: `apps/desktop/src/components/SettingsModal.tsx`
- Test: `apps/desktop/src/components/TaskmasterSettings.test.tsx` and `SettingsModal` tests

**Interfaces:**
- Consumes: `getTaskmasterSettings`, `saveTaskmasterSettings`, `refreshTaskmasterModels` with `backgroundBrainAnalysis`.
- Produces: Minimal Settings → Recommendations form (toggle + disclosure, Codex/Claude provider picker excluding Ollama, model picker + live refresh, reasoning effort, Save) and `<PrivacyAuthoritySettings />` relocated inside Settings → Model providers.

- [ ] **Step 1 (TDD):** Update/write Vitest tests verifying minimal Settings → Recommendations controls, Ollama excluded, global `backgroundBrainAnalysis` save, and `PrivacyAuthoritySettings` mounted under Model providers.
- [ ] **Step 2:** Run targeted desktop Vitest tests to confirm failures.
- [ ] **Step 3:** Rewrite `TaskmasterSettings.tsx` and relocate `<PrivacyAuthoritySettings />` in `SettingsModal.tsx`.
- [ ] **Step 4:** Run targeted desktop Vitest tests; confirm PASS.
- [ ] **Step 5:** Commit.

---

### Task 7: Simplified Recommendations Panel UI & End-to-End Verification

**Files:**
- Modify: `apps/desktop/src/components/RecommendationsPanel.tsx`
- Modify: `apps/desktop/src/App.css`
- Modify: `apps/desktop/src/components/ApplicationShell.tsx` / `apps/desktop/src/App.tsx` (if prop cleanup needed)
- Test: `apps/desktop/src/components/RecommendationsPanel.test.tsx` (and related desktop tests)

**Interfaces:**
- Consumes: `brainAnalysisApi.ts`, existing `getAdviceRecommendationInbox`, `dismissTaskmasterRecommendation`, unified editable `onFixWithAi`.
- Produces: Single `Analyze repo` / `Cancel` header + Settings gear, Agent readiness score card (`0–100` + `coverage/14 areas`, delta, Breakdown, History), `Analysis` / `Observations` / `History` tabs, unified cards + unified editable `Fix with AI`.

- [ ] **Step 1 (TDD):** Write/update Vitest component tests covering single `Analyze repo` + `Cancel`, partial-coverage numeric score (never `Partial`), `Analysis` vs `Observations` vs `History` separation, unified editable `Fix with AI` (no `unverifiedAdviceWarning` for `brain:v2:`), and unconfigured provider link to Settings.
- [ ] **Step 2:** Run targeted desktop Vitest tests to confirm failures.
- [ ] **Step 3:** Implement simplified `RecommendationsPanel.tsx` and CSS updates; reconcile any obsolete component tests.
- [ ] **Step 4:** Run `bash scripts/verify-repo.sh`, `bash scripts/doc-check.sh`, `bash .claude/hooks/worktree-check.sh`, and `/code-review`.
- [ ] **Step 5:** Commit and prepare Phase 1 PR.

---

### Track A — Brain Export Expansion (Companion `Rambolarsen/brain` Publication)

- Clean private `assessments/` / `projects/` / `system/` body links on the remaining 11 concept pages + general practices/principles in `Rambolarsen/brain`, expand `support/taskmaster/allowlist.json`, validate locally, get owner confirmation before pushing to `Rambolarsen/brain` `main` (public Pages publish), and refresh `apps/desktop/resources/knowledge/starter.json`.

### Track C (Phase 2 — Follow-Up PR After Real-Repo Codex Validation)

- Delete legacy Brain pipelines, routes, IPC, and desktop components while keeping `PrivacyAuthoritySettings`, `privacy_authority.rs`, `knowledge.rs`, `readiness_rubric.rs`, `providers/native_inference.rs`, and deterministic Peon observation evaluation.
