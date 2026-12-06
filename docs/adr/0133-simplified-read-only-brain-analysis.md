---
type: Architecture Decision
title: Simplify Brain analysis to read-only CLI inspection
description: Replace the four overlapping Brain analysis pipelines with one read-only CLI workspace inspection flow, minimal Settings, unified editable Fix with AI, and relocated privacy controls.
tags: [orkworks, architecture, taskmaster, brain, recommendations, settings]
status: stable
---

# Simplify Brain analysis to read-only CLI inspection

- Status: accepted (owner approved design on 2026-12-06)
- Deciders: repository owner
- Date: 2026-12-06

## Context

The Recommendations experience accumulated four overlapping Brain analysis pipelines (background/manual discovery, repository-led workflow assessment, 14-concept static readiness scoring, and dormant improvement investigation), each with separate UI actions, status strips, and admission gates. Because readiness scoring locked Codex/Claude out of the repository, supplied only small static excerpts (default `Workflow context` excluding source code), and blanked the overall score to `Partial` whenever even one of 14 concepts was unassessed, real-repo scoring with Codex routinely returned `Partial` instead of a usable score. Meanwhile, Settings → Recommendations accumulated context-level selectors, path exclusions, interval/cap inputs, custom inference trust UI, and status dumps unrelated to the owner's actual goal: scoring the repository against the Brain rubric and surfacing concrete ways to improve that score.

## Decision

Accept the [simplified Brain analysis design](../superpowers/specs/2026-12-06-simplified-brain-analysis-design.md) for [#3045](https://github.com/Rambolarsen/orkworks/issues/3045) in a staged clean-slate replacement:

1. **Single read-only CLI Brain analysis engine (`brain_analysis.rs` + `brain_analysis_store.rs`):** Invoke Codex (`codex exec --sandbox read-only -C <workspace> --ephemeral --json --output-schema`) or Claude Code (`claude -p --tools Read,Glob,Grep --permission-mode dontAsk --output-format json --json-schema --no-session-persistence` with workspace `cwd`) to inspect the repository read-only against the signed 14-concept Brain rubric and expanded Brain bundle, returning a score and 1–5 concrete improvement recommendations in one run. Reuse `providers/native_inference.rs` executable resolution (preserving Windows Store Codex support and existing CLI logins). This amends [ADR 0054](0054-taskmaster-honors-managed-cli-policy.md) to permit read-only workspace inspection for Brain analysis (including Codex's OS-sandboxed read-only shell) while keeping managed CLI policies authoritative and prohibiting writes or coding actions.
2. **Honest assessed-concept scoring & resilience:** Compute `overallScore = round(100 * sum(maturity) / (coverage * 4))` whenever `coverage > 0` (displaying `coverage/14 areas` instead of blanking to `Partial`), drop mid-run input-drift aborts, support prompt cancellation, and validate output structurally (bounds, schema, safe repo-relative `evidencePaths`) without `InertAdvice` English keyword bans.
3. **Unified `Fix with AI` and Observations split:** Publish Brain recommendations under `brain:v2:<concept>:<slug>` as ordinary `improve_workflow` cards using the same editable `FixWithAiDialog` / `build_fix_prompt` handoff as Peon Observations (`improve_workflow:v1:`), superseding [ADR 0115](0115-inert-improvement-text-and-fixed-handoffs.md) and [ADR 0116](0116-unverified-improvement-advice.md) for `brain:v2:` cards and superseding [ADR 0085](0085-taskmaster-assessment-and-analysis-outcomes.md), [ADR 0086](0086-repository-led-taskmaster-assessment.md), [ADR 0095](0095-repository-agent-readiness-history.md), [ADR 0096](0096-readiness-workflow-suggestions.md), and [ADR 0114](0114-brain-guided-improvement-investigation.md) as the active Brain analysis UX.
4. **Minimal Settings & preserved privacy work:** Reduce Settings → Recommendations to a fresh opt-in `backgroundBrainAnalysis` toggle (default `false` so existing installs never silently start background CLI scans on upgrade) plus global Codex/Claude provider, model, and reasoning effort. Relocate `PrivacyAuthoritySettings` (`#2174`) to Settings → Model providers intact.
5. **Staged Phase 2 deletion:** Ship Phase 1 first for real-repo Codex validation, then delete the unused legacy Brain pipelines, routes, and UI in a follow-up Phase 2 PR.

## Consequences

- Users get one clear Brain analysis flow (`Analyze repo` → score + breakdown + history + concrete improvement cards) alongside Peon's `Observations` tab.
- Direct read-only CLI inspection relies on CLI read-only sandboxes and prompt instructions to skip `.env`/credentials rather than OrkWorks copying/filtering files; the default-off `backgroundBrainAnalysis` opt-in toggle and Settings disclosure make that boundary explicit.
- Ollama is excluded from Brain repo analysis (remaining available for Peon).
- Legacy backend modules stay temporarily in Phase 1 (with legacy background proactive discovery disabled) until Phase 2 removes them cleanly after live verification.
