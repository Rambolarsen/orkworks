---
type: Design Specification
title: Simplified Brain analysis, Recommendations, and Settings
description: Owner-approved staged clean-slate design replacing four legacy Brain analysis flows with one read-only CLI repo scoring and improvement engine, minimal Settings, relocated privacy controls, and an expanded Brain knowledge bundle.
tags: [orkworks, taskmaster, brain, recommendations, settings, design]
status: stable
workflow_status: accepted
---

# Simplified Brain Analysis, Recommendations & Settings Design

Date: 2026-12-06
Status: Accepted (owner approved 2026-12-06)
Issue: [#3045](https://github.com/Rambolarsen/orkworks/issues/3045)
ADR: [ADR 0133](../../adr/0133-simplified-read-only-brain-analysis.md)

---

## 1. Intent and Why

Today, the Recommendations experience and its Settings panel are weighed down by premature engineering and four overlapping Brain analysis pipelines:

1. **Settings overload:** Below the Taskmaster model picker in `TaskmasterSettings.tsx`, users face Analysis context levels (`Session observations`, `Workflow context`, `Relevant source code`), Excluded paths, per-workspace interval, daily app-wide cap, automatic knowledge toggle, four status rows, an Analysis run dump, Custom inference executables (`InferenceTrustSettings.tsx`), and Stored provider authorizations (`PrivacyAuthoritySettings.tsx`).
2. **UI fragmentation:** `RecommendationsPanel.tsx` and `ReadinessPanel.tsx` stack four separate Brain analysis actions (*Find next improvement*, *Assess workflow*, *Check agent readiness*, *Analyze now*), each with its own status panel, failure banner, cache, and admission gates, plus an artificial rule blocking re-analysis whenever one active Brain card exists.
3. **Broken repo scoring (`Partial`):** Taskmaster invokes Codex/Claude with all tools disabled in an empty temp directory, feeding only a tiny static excerpt slice (default `Workflow context` excludes source code; capped at 8 preferred files, 8 KiB/file, 64 KiB total). The prompt instructs the model to mark concepts `Unassessed` whenever evidence is missing, and `readiness_model.rs` blanks `overallScore` to `null` (`Partial`) if even 1 of the 14 Brain concepts is unassessed. Mid-run file edits, Git changes, or new Peon observations also abort the entire run (`*_inputs_changed`).
4. **Thin Brain knowledge bundle:** The packaged `starter.json` (`brain-4`) only exports 11 pages (~41 KB) — including only 3 of the 14 concept pages — leaving most of the Brain's distilled guidance unused.

**Owner goal:** Make Recommendations do one clear job well on the Brain side — **score the repository using a much richer Brain knowledge bundle and give concrete ways to improve that score** — while keeping **Peon's session Observations** cleanly separated from **Brain Analysis**, unifying `Fix with AI` across both, preserving the **#2174 privacy authority work** (moved out of Recommendations settings), and keeping **Settings → Recommendations** minimal.

---

## 2. Goals, Non-Goals, and Anti-Goals

### Goals
- **One Brain analysis flow:** Score the workspace against the signed 14-concept Brain rubric and generate concrete, actionable ways to improve that score in a single run.
- **Reliable scoring on real repos:** Run Codex or Claude Code in read-only mode inside the workspace so the model can actually inspect the files it needs instead of guessing from truncated static excerpts.
- **No `Partial` wipeout:** Compute an honest `0–100` score across all rated concepts (`coverage` out of 14 shown alongside the score) even if 1–2 concepts genuinely cannot be assessed.
- **Multiple improvement suggestions:** Return 1–5 concrete improvement recommendations per run, linked to the Brain concept(s) they improve, with no "1 active Brain card blocks re-running" gate.
- **Unified `Fix with AI` experience:** Treat Brain Analysis recommendations (`brain:v2:`) identically to Peon Observation recommendations (`improve_workflow:v1:`) for `Fix with AI` — same editable prompt dialog, same acceptance/completion lifecycle.
- **Clean Observations vs. Analysis split:** Keep Peon's deterministic session-observation recommendations intact and cleanly separated from Brain Analysis in the UI.
- **Minimal Settings (while preserving privacy work):** Reduce Settings → Recommendations to an automatic background runs toggle plus provider, model, and reasoning effort. Relocate `PrivacyAuthoritySettings` (for #2174) to **Settings → Model providers** rather than deleting it.
- **Richer Brain knowledge:** Expand the `Rambolarsen/brain` export allowlist to include as much general Brain knowledge as possible (all 14 concept pages + general practices, principles, and playbooks, while still excluding private project/assessment/experiment pages) and refresh OrkWorks' packaged starter bundle.
- **Staged legacy removal:** Ship the clean new engine, minimal UI, and expanded Brain bundle first (Phase 1) so the owner can validate real Codex scoring immediately, then delete the ~400 KB of dead legacy Brain pipelines in Phase 2.

### Non-Goals
- **Ollama repo scoring:** Pure HTTP providers lack read-only file-inspection tools; Brain repo analysis supports coding CLIs (Codex and Claude Code). Ollama stays available for Peon, not Brain repo analysis.
- **Automatic code edits or session creation:** Analysis remains strictly read-only and advisory. Applying any improvement still goes through the explicit **Fix with AI** confirmation and handoff into a live session.
- **Migrating legacy readiness/assessment/improvement history:** Old `readiness.json`, `assessment.json`, and `improvement.json` files do not need migration. Existing active Peon observation recommendations remain intact.
- **Removing `#2174` privacy authority work:** `PrivacyAuthoritySettings.tsx` and the Rust/Electron `privacy_authority` modules are kept intact and relocated to Settings → Model providers.
- **Changing Peon observation capture or deterministic evaluation:** Peon continues recording `WorkflowObservation` entries and generating deterministic `Observations` recommendations.

### Anti-Goals
- Do **not** expose multiple Brain analysis actions, menus, or separate status strips on the Recommendations page.
- Do **not** abort an in-flight analysis because a file was edited, Git status changed, or a Peon recorded a new observation mid-run.
- Do **not** reject valid model output with brittle English-prose keyword bans (`InertAdvice` / banned-word filters). Treat all generated text as advisory prose with structural/length/control-character validation only.
- Do **not** keep a separate read-only `fixed_improvement_handoff` / Advice Protocol v3 / `unverifiedAdviceWarning` flow for `brain:v2:` cards.
- Do **not** re-introduce context-level selectors, excluded-path editors, cooldown/daily-cap inputs, knowledge-update toggles, or custom inference trust UI into Settings → Recommendations.

---

## 3. Constraints & Security / Authority Boundaries

1. **Read-only CLI inspection boundary (explicit trade-off):**
   - **Codex CLI:** Invoke `codex exec` in `--sandbox read-only` with `-C <workspace_path>`, `--ephemeral`, `--json`, `--output-schema <schema_file>`, `--model <model>`, and optional `-c model_reasoning_effort=<effort>`. Because Codex inspects files via its OS-sandboxed read-only shell (unlike Claude's non-shell `Read`/`Glob`/`Grep` tools), read-only shell execution inside Codex's OS sandbox is explicitly accepted; write/web/MCP/app features remain disabled where supported.
   - **Claude Code CLI:** Invoke `claude -p` with process `current_dir` set to `<workspace_path>`, `--tools Read,Glob,Grep`, `--permission-mode dontAsk`, `--output-format json`, `--json-schema <schema>`, `--no-session-persistence`, `--model <model>`, and optional `--effort <effort>`. Write/execution/network tools (`Bash`, `Edit`, `Write`, `NotebookEdit`, `WebFetch`, `WebSearch`) remain disabled.
   - **File-read privacy model:** Both CLIs run directly against `<workspace_path>` using the same trust model as an interactive coding session (relying on CLI defaults + explicit prompt instructions to skip `.env`, private keys, and credential files, rather than OrkWorks copying/filtering the repo into a staging directory). Settings includes a one-line disclosure explaining that Brain analysis lets the chosen CLI inspect workspace files read-only.
   - **Upgrade safety:** Automatic background Brain analysis uses a **fresh setting (`backgroundBrainAnalysis`, default `false`)** so existing installations do not silently begin background read-only CLI scans on upgrade until the user explicitly enables the toggle.
   - **Executable custody & login reuse:** Reuse existing native CLI executable resolution (`providers/native_inference.rs`, preserving PATH lookup, Windows Store Codex discovery, and existing CLI logins without copying credentials). Administrator-managed CLI policies remain authoritative (ADR 0054, amended by ADR 0133 to permit read-only workspace inspection for Brain analysis).
2. **Advisory-only authority:** Brain analysis never edits files, runs git mutations, or sends terminal input. Users explicitly click **Fix with AI** (unified editable confirmation dialog) or **Dismiss**.
3. **Signed Brain knowledge:** Analysis loads the verified active Brain bundle (`knowledge.rs` + `readiness_rubric.rs`), still signed and verified with the pinned public key. Missing or invalid bundles fail closed with a plain status message.
4. **Electron / Renderer boundary:** Renderer communicates with the sidecar via narrow typed `window.orkworks` preload methods; no direct renderer filesystem/process access.

---

## 4. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
| --- | --- | --- | --- |
| **1. Staged clean-slate replacement** | Phase 1: build one clean read-only Brain analysis engine + minimal Settings & Recommendations UI + expand Brain knowledge bundle + move `PrivacyAuthoritySettings` to Model providers. Phase 2: delete legacy `assessment*`, `readiness*`, `improvement/*`, proactive `evaluator`, `audit`, `inference_trust`, and unused routes/UI after real-repo validation. | Fastest path to a working, testable Codex score with clean architecture; leaves unused legacy backend modules temporarily until Phase 2 deletes them. | **Chosen by owner** |
| **2. Clean-slate + full deletion up front** | Build new engine + UI and delete all legacy pipelines and ~200+ legacy tests in the same pass. | Zero temporary dead code, but high blast radius and long delay before testing real Codex scoring. | Rejected |
| **3. Patch `readiness.rs` in place** | Swap static collector inside `readiness.rs` to read-only CLI inspection and hide extra UI controls. | Preserves old readiness JSON snapshots, but retains ~400 KB of tangled legacy modules (`readiness.rs`, `assessment.rs`, `improvement/`). | Rejected |

---

## 5. Detailed Design

### 5.1 Settings → Recommendations & Model Providers (Phase 1)

Replace the current `recommendations` section in `SettingsModal.tsx` with a single compact `TaskmasterSettings.tsx` form:

```text
Recommendations
  [ ] Run Brain analysis automatically in the background
      Uses the selected coding CLI to inspect the workspace read-only.

  Provider          [ Codex                  ▾ ]
  Model             [ gpt-5.4                ▾ ]
  Reasoning effort  [ Medium                 ▾ ]

  [ Save ]
```

- **Relocate `PrivacyAuthoritySettings`:** Mount `<PrivacyAuthoritySettings />` inside `providers` ("Model providers") in `SettingsModal.tsx` instead of `recommendations`, keeping all `#2174` privacy UI, Electron IPC, and Rust handlers intact.
- **Global settings only:** Remove the "All workspaces / This workspace" scope switcher from `TaskmasterSettings.tsx`.
- **Fresh opt-in toggle:** Add `backgroundBrainAnalysis: bool` (default `false`) to `TaskmasterSettings`; disable the legacy background discovery loop in Phase 1.
- **Providers list:** Show `Not configured` plus **Codex** and **Claude Code** (exclude Ollama and custom JSON inference adapters).
- **Storage compatibility:** Preserve existing JSON fields on disk with `serde` defaults in Phase 1; prune unused fields in Phase 2 while tolerating unknown legacy keys on load.

### 5.2 Recommendations Page (Phase 1)

```text
Recommendations                         [ Analyze repo ]  [ ⚙ ]
┌─────────────────────────────────────────────────────────────┐
│ 74 / 100   Agent readiness · 14/14 areas · Updated 2m ago   │
│            +6 since last run       [ Breakdown ] [ History ]│
└─────────────────────────────────────────────────────────────┘
[ Analysis (3) ]  [ Observations (2) ]            [ History ▾ ]

Card: Add deterministic verification script              High
Improves: Verification (1 → 3)
Short summary...
[ Show details ]                      [ Fix with AI ] [ Dismiss ]
```

- **Header:** Single primary button **`Analyze repo`** (switches to **`Analyzing…`** + **`Cancel`** while running) + Settings gear icon (`onOpenSettings("recommendations")`).
- **Score Card:** Latest `overallScore` (`0–100`), `coverage/14 areas` (never blanking a rated result to `Partial`), relative timestamp, delta vs. previous saved score, **`Breakdown`** (all 14 concepts in rubric order), **`History`** (compare past snapshots), inline progress/error preserving last saved score.
- **Tabs:** `Analysis (N)` (`brain:v2:` + legacy analysis cards), `Observations (N)` (Peon `improve_workflow:v1:`), and `History` (completed/dismissed).
- **Unified Cards & `Fix with AI`:** Both `Analysis` and `Observations` use the same compact card and editable `FixWithAiDialog` / `build_fix_prompt` handoff.

### 5.3 Expanding Brain Knowledge ("More of the Brain")

- Expand `Rambolarsen/brain` export allowlist to include all general agent-readiness content (all 14 concepts, general practices, principles, playbooks, references — excluding `projects/*`, `assessments/*`, `experiments/*`, and private provenance), publish the signed bundle, and refresh `apps/desktop/resources/knowledge/starter.json`.
- Always embed the 14-concept rubric + Brain index in the prompt; embed full pages directly up to `150 KiB`, or materialize verified Brain pages read-only in a run-owned temp directory when larger.

### 5.4 Brain Analysis Engine (Phase 1)

- Modules: `crates/orkworksd/src/taskmaster/brain_analysis.rs` + `brain_analysis_store.rs`.
- Persistence: `~/.orkworks/workspaces/<hash>/brain-analysis.json` (retains newest 50 snapshots atomically).
- Timeout: 180 seconds; prompt cancellation kills child process cleanly.
- No mid-run input-drift abort; no `InertAdvice` keyword bans.
- Score: `coverage > 0` → `Some(round(100.0 * sum(maturity) / (coverage * 4.0)))`; `coverage == 0` → `None`.
- Recommendation publication: `brain:v2:<primary-concept-id>:<slug>`, supersedes stale proposed `brain:v2:` cards, preserves `accepted`/`executing`/`completed`, suppresses `dismissed` on background runs (and on manual runs when `gitHead` is unchanged).
- Background guardrails (hardcoded): active only when `backgroundBrainAnalysis == true`, 60-minute workspace cooldown, 4 background runs/day app-wide, skip if `gitHead` + bundle version unchanged.

### 5.5 HTTP & Electron IPC Contract (Phase 1)

- Sidecar routes: `GET /taskmaster/brain-analysis`, `POST /taskmaster/brain-analysis`, `POST /taskmaster/brain-analysis/cancel`.
- Electron preload methods: `getBrainAnalysis`, `runBrainAnalysis`, `cancelBrainAnalysis`.
- Existing `/taskmaster/recommendations*` routes unchanged; `recommendationOrigin` classifies `brain:v2:` as `"analysis"`.

### 5.6 Phase 2 — Legacy Pipeline Deletion

After owner real-repo Codex validation, delete legacy `assessment*`, `readiness*` (except `readiness_rubric.rs`), `improvement/*`, `advice_text.rs`, `audit.rs`, `rollup.rs`, `inference_trust*`, `inference_approval.rs`, proactive LLM paths in `evaluator.rs` + `context.rs`, legacy HTTP routes, legacy Electron IPC, and legacy UI (`ReadinessPanel*`, `TaskmasterAnalysisStatus`, `TaskmasterAssessmentSummary`, `CleanupAuditBlock`, `InferenceTrustSettings`, `readiness.ts`, `improvement.ts`), while keeping `PrivacyAuthoritySettings`, `privacy_authority.rs`, `knowledge.rs`, `readiness_rubric.rs`, `providers/native_inference.rs`, and deterministic Peon observation evaluation.
