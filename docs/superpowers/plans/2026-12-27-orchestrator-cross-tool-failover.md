---
type: "Implementation Plan"
title: "Gate orchestrator cross-tool failover on verified handover and explicit grants"
description: "Gated three-slice delivery plan for #3881 separating ADR/authority review, offline state machine and fault-injection oracles, and gated live runtime wiring."
tags: ["orkworks", "taskmaster", "orchestration", "failover", "planning"]
status: stable
workflow_status: accepted
---

# Gate orchestrator cross-tool failover on verified handover and explicit grants

**Outcome:** An orchestrated child task that hits a direct usage cap pauses
dispatch safely and can transfer to another qualified coding tool only under a
digest-bound explicit grant, verified destination receipt, preserved logical
identity/budgets, and loop-free recovery.

**Pass condition:** Owner approves [ADR 0160](../../adr/0160-gated-orchestrator-cross-tool-failover.md),
all 12 offline fault-injection oracles pass across restarts, and automatic live
dispatch stays disabled until the prerequisite manual takeover, worktree,
`#3533` native receipt, and `#610` runtime gates are satisfied.

- Tracking: [#3881](https://github.com/Rambolarsen/orkworks/issues/3881), parent [#3876](https://github.com/Rambolarsen/orkworks/issues/3876)
- Design & ADR: [ADR 0160](../../adr/0160-gated-orchestrator-cross-tool-failover.md), [orchestrator cross-tool failover design](../specs/2026-12-27-orchestrator-cross-tool-failover-design.md)
- Existing foundations reused: `crates/orkworksd/src/taskmaster/continuation/` (`#3531`), `crates/orkworksd/src/taskmaster/continuation_provenance/` (`#3532`), `crates/orkworksd/src/capacity_state.rs`, `crates/orkworksd/src/providers.rs`, `crates/orkworksd/src/session_application/worktree_transfer.rs` (`#3879`), `crates/orkworksd/src/http/capped_handover_tests.rs` (`#3878`), and [continuation handover qualification](../../validation/continuation-handover-qualification.md) (`#3533`).

## High-risk assessment

| Dimension | Rating | Evidence / rationale |
| --- | --- | --- |
| Dependencies | 3 (Moderate) | Known internal owners (`taskmaster::continuation`, `taskmaster::continuation_provenance`, `capacity_state`, `providers`, `worktree_transfer`, Electron main `ORKWORKS_OPEN_PLAN_TOKEN`); live dispatch additionally depends on `#610` runtime activation, `#3533` native receipt qualification, and `#3878` live CLI witness. |
| Blast radius | 4 (Moderate-High) | Extends orchestration authority (amends ADR 0146 immutable-configuration rule and touches `#742`/`#744`/`#745` provenance attribution); isolated to offline/private modules until Slice 3 activation gate. |
| State changes | 3 (Moderate) | Additive durable failover journal, per-slot `configurationDigest`/`ConfigurationTransition`, `FailoverGrantV1`, and `mixedToolFailover` flag; legacy single-tool continuations (`continuationIndex = 0`, no failover) remain byte-compatible. |
| Reversibility | 2 (Low-Moderate) | Slice 1 (docs) and Slice 2 (private offline Rust modules + tests) revert cleanly with zero production data migration; Slice 3 remains gated behind explicit activation approval. |
| Uncertainty | 3 (Moderate) | Manual takeover (`#3878` PRs `#3888`/`#3894`/`#3896`/`#3972`) and worktree transfer (`#3879` PRs `#3915`/`#3927`) pass in deterministic CI, but all five coding-tool adapters currently remain `unqualified_blocked` under `#3533` (no native delivery receipt yet), and `#3878` live multi-tool CLI receipt timing is not yet witnessed. |
| **Total** | **15 / 25** | All 5 dimensions known; mitigated by strict 3-slice gating, mandatory ADR 0160 approval before code, and `#3533` native receipt qualification before Slice 3 live dispatch. |

## Delivery slices

### Slice 1: Authority review, ADR 0160, and design specification *(completed in PR #3981)*

- **Scope:** Docs-only. Publish proposed [ADR 0160](../../adr/0160-gated-orchestrator-cross-tool-failover.md), [design specification](../specs/2026-12-27-orchestrator-cross-tool-failover-design.md), and this gated plan; update directory indexes and ADR 0077 / ADR 0146 cross-references.
- **Boundary:** Zero Rust or desktop runtime edits; automatic live dispatch remains disabled.
- **Checks:**
  - `pnpm --dir docs docs:check` and `node --test docs/.vitepress/okf.test.mjs` pass (OKF 0.3 frontmatter + index coverage).
  - `pnpm --dir docs docs:build` passes (zero broken links).
  - `bash scripts/doc-check.sh` and `git diff --check` pass.
- **Exit gate:** Owner reviews and accepts ADR 0160 before Slice 2 starts.

### Slice 2: Offline failover state machine, provenance extension, durable journal, and 12-case fault oracle suite *(this PR; ADR 0160 accepted)*

- **Owners:** `crates/orkworksd/src/taskmaster/continuation/` (new `failover.rs`, `failover_journal.rs`, `failover_oracles_tests.rs`; additive updates to `mod.rs` and `state_machine.rs`) and `crates/orkworksd/src/taskmaster/continuation_provenance/` (additive `producerConfigurationDigest`/`failoverGrantId` on `ContinuationProducerProvenance`, `ReportEvidenceSourceV2` transition acceptance, and `mixedToolFailover` exclusion in `#745` `project_learning_observation`).
- **Deliverables:**
  1. Direct-vs-inherited/stale/pending/session-only cap classifier consuming `CapacityState` (`at_usage_limit_latched`, `!capacity_check_pending`, `resume_scan_origin.is_none()`, `session_only_latch`) and eager own-session provenance, plus `ProviderEffectiveState::Healthy`-only destination recheck.
  2. `FailoverGrantV1` canonicalizer (`orkworks.failover-grant.v1\n` + sorted-key JSON excluding `grantDigest`, `deny_unknown_fields`, ≤ 4 KiB), full identity/generation/worktree-digest/TTL/revocation checks, `maxContinuations = 0` budget compatibility, acyclic `visitedHarnesses` guard, and permission-subset / zero-credential-transfer validator.
  3. Extended failover state machine (`PausedOnCap` -> `HandoverCommitted` -> `Quiescing` -> `FailoverReserved` -> `AwaitingDestinationReceipt` -> `SuccessorActive` / `Blocked(...)`, including direct `PausedOnCap -> Quiescing` for already-exited capped children, pre-reservation cancel/exact-resume, zero producer capabilities before `SuccessorActive`, and strict late-receipt `409` rejection) with per-slot `configurationDigest`/`harnessId` and `ConfigurationTransition`.
  4. Additive `#742`/`#744`/`#745` provenance compatibility (`initialConfigurationDigest` stream/assignment anchor, per-slot `producerConfigurationDigest` with same-tool post-failover inheritance of effective configuration and authorizing `failoverGrantId`, path-backed-only candidate superseding, and `mixedToolFailover` exclusion from `#745` single-config learning).
  5. Atomic workspace-scoped durable failover journal and `(reservationId, continuationIndex, FailoverOperation)` idempotency store supporting stricter no-auto-attach crash/restart recovery, atomic clearing of unconsumed pre-reservation entries on cancel/exact-resume, and exact-replay deduplication of committed reservations.
  6. Deterministic offline test suite exercising all 12 model-free verification oracles from the design spec.
- **Boundary:** Strictly offline/private Rust modules (`#![allow(dead_code)]` until Slice 3); zero live HTTP route activation or automatic dispatch.
- **Checks:**
  - `cargo fmt --manifest-path crates/orkworksd/Cargo.toml --check`
  - `cargo build --locked --manifest-path crates/orkworksd/Cargo.toml`
  - `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd taskmaster::continuation` (all existing 11 ADR 0146 oracles, existing `#3532` provenance tests, and all 12 new failover oracles pass).

### Slice 3: Gated runtime wiring and Electron grant UI *(gated on Slice 2 + `#3533` native receipt qualification + `#3878` live CLI witness + `#610` runtime approval)*

- **Owners:** `crates/orkworksd/src/http/`, `crates/orkworksd/src/session_application/`, `crates/orkworksd/src/runtime/`, `apps/desktop/electron/`, `apps/desktop/src/`.
- **Deliverables:**
  1. Eager runtime cap-provenance capture on PTY output/exit and authenticated Electron-main (`ORKWORKS_OPEN_PLAN_TOKEN`) failover grant issuance/revocation UI + protected sidecar endpoint.
  2. Generalize `crates/orkworksd/src/session_application/worktree_transfer.rs` (currently restricted to `SessionStorage::LegacyJson` and `codex -> claude-code`) to support SQLite workspaces and qualified multi-tool failover admission/fencing.
  3. Runtime `DestinationReceiptV1` bridge over `#3533`-qualified adapter channels and bounded timeout/PTY termination enforcement wired to the durable failover journal.
  4. End-to-end deterministic process-double integration tests covering both ordinary and managed-worktree orchestrated failover, plus `#3878` live real-CLI simulated-cap witness evidence.
- **Boundary:** Never enabled in production without separate owner activation approval under `#610` and `#3876`.

## Plan review disposition

- **Initial review (commit `7579e1fc`, fresh-context `reviewing-plans` pass):** `Revise` — surfaced 5 blocking contract gaps (`#742`/`#744`/`#745` `configurationDigest` & `ContinuationMachine` compatibility; missing `FailoverGrantV1` security bindings, `grantDigest` canonicalization, and `maxContinuations = 0` budget semantics; direct `CapacityState` + `session_only_latch` + `ProviderEffectiveState::Healthy`-only recheck + eager provenance capture; `paused_on_cap` already-exited deadlock, pre-reservation cancel/resume, zero pre-receipt capabilities, late-receipt `409`, and removal of `pty_paste_unverified` settle loophole; idempotency key lookup bug and Oracle #5 state alignment) plus 4 non-blocking improvements (ADR 0077 amendment note, parent-failover non-goal, `Uncertainty: 3` + `worktree_transfer.rs` SQLite/multi-tool note, and explicit stricter no-auto-attach crash recovery).
- **Post-revision verification (commit `0ef3638d90f66ace44964b8005ae835b03140f32`):** `Ready` — all 5 blocking findings and 4 non-blocking improvements verified resolved by fresh-context delta review; ready for owner ADR 0160 acceptance gate (Slice 2 implementation remains gated on ADR 0160 acceptance, and automatic live dispatch remains disabled).
