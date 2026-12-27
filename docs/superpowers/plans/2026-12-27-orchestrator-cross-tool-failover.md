---
type: "Implementation Plan"
title: "Gate orchestrator cross-tool failover on verified handover and explicit grants"
description: "Gated three-slice delivery plan for #3881 separating ADR/authority review, offline state machine and fault-injection oracles, and gated live runtime wiring."
tags: ["orkworks", "taskmaster", "orchestration", "failover", "planning"]
status: draft
workflow_status: proposed
---

# Gate orchestrator cross-tool failover on verified handover and explicit grants

**Outcome:** An orchestrated child task that hits a direct usage cap pauses
dispatch safely and can transfer to another qualified coding tool only under a
digest-bound explicit grant, verified destination receipt, preserved logical
identity/budgets, and loop-free recovery.

**Pass condition:** Owner approves [ADR 0160](../../adr/0160-gated-orchestrator-cross-tool-failover.md),
all 12 offline fault-injection oracles pass across restarts, and automatic live
dispatch stays disabled until the prerequisite manual takeover, worktree, and
`#610` runtime gates are satisfied.

- Tracking: [#3881](https://github.com/Rambolarsen/orkworks/issues/3881), parent [#3876](https://github.com/Rambolarsen/orkworks/issues/3876)
- Design & ADR: [ADR 0160](../../adr/0160-gated-orchestrator-cross-tool-failover.md), [orchestrator cross-tool failover design](../specs/2026-12-27-orchestrator-cross-tool-failover-design.md)
- Existing foundations reused: `crates/orkworksd/src/taskmaster/continuation/` (`#3531`), `crates/orkworksd/src/capacity_state.rs`, `crates/orkworksd/src/session_application/worktree_transfer.rs` (`#3879`), `crates/orkworksd/src/http/capped_handover_tests.rs` (`#3878`), and [continuation handover qualification](../../validation/continuation-handover-qualification.md) (`#3533`).

## High-risk assessment

| Dimension | Rating | Evidence / rationale |
| --- | --- | --- |
| Dependencies | 3 (Moderate) | Known internal owners (`taskmaster::continuation`, `capacity_state`, `worktree_transfer`, Electron main `ORKWORKS_OPEN_PLAN_TOKEN`); live dispatch additionally depends on `#610` runtime activation and `#3878` live CLI witness. |
| Blast radius | 4 (Moderate-High) | Extends orchestration authority (amends ADR 0146 immutable-configuration rule); isolated to offline/private modules until Slice 3 activation gate. |
| State changes | 3 (Moderate) | Additive durable failover journal, `ConfigurationTransition`, and `FailoverGrantV1` records; legacy single-tool continuations (`continuationIndex = 0`, no failover) remain compatible. |
| Reversibility | 2 (Low-Moderate) | Slice 1 (docs) and Slice 2 (private offline Rust module + tests) revert cleanly with zero production data migration; Slice 3 remains gated behind explicit activation approval. |
| Uncertainty | 2 (Low-Moderate) | Manual takeover (`#3878` PRs `#3888`/`#3894`/`#3896`/`#3972`) and worktree transfer (`#3879` PRs `#3915`/`#3927`) already run in deterministic CI; live multi-tool CLI receipt timing remains to be witnessed in `#3878`. |
| **Total** | **14 / 25** | All 5 dimensions known; mitigated by strict 3-slice gating and mandatory ADR 0160 approval before code. |

## Delivery slices

### Slice 1: Authority review, ADR 0160, and design specification *(this PR)*

- **Scope:** Docs-only. Publish proposed [ADR 0160](../../adr/0160-gated-orchestrator-cross-tool-failover.md), [design specification](../specs/2026-12-27-orchestrator-cross-tool-failover-design.md), and this gated plan; update directory indexes and ADR 0146 cross-reference.
- **Boundary:** Zero Rust or desktop runtime edits; automatic live dispatch remains disabled.
- **Checks:**
  - `pnpm --dir docs docs:check` and `node --test docs/.vitepress/okf.test.mjs` pass (OKF 0.3 frontmatter + index coverage).
  - `pnpm --dir docs docs:build` passes (zero broken links).
  - `bash scripts/doc-check.sh` and `git diff --check` pass.
- **Exit gate:** Owner reviews and accepts ADR 0160 before Slice 2 starts.

### Slice 2: Offline failover state machine, durable journal, and 12-case fault oracle suite *(gated on ADR 0160 acceptance)*

- **Owners:** `crates/orkworksd/src/taskmaster/continuation/` (new `failover.rs`, `failover_journal.rs`, `failover_oracles_tests.rs`; additive updates to `mod.rs` and `state_machine.rs`).
- **Deliverables:**
  1. Direct-vs-inherited/stale cap classifier consuming `CapacityState` / `UsageLimitEvidenceSource` provenance and transitioning live slots to `PausedOnCap`.
  2. `FailoverGrantV1` canonicalizer, SHA-256 `orkworks.failover-grant.v1\n` digest verifier, TTL/revocation checks, acyclic `visitedHarnesses` guard, and permission-subset / zero-credential-transfer validator.
  3. Extended failover state machine (`PausedOnCap` -> `HandoverCommitted` -> `Quiescing` -> `FailoverReserved` -> `AwaitingDestinationReceipt` -> `SuccessorActive` / `Blocked(...)`) with `DestinationReceiptV1` verification, `ConfigurationTransition` provenance, and preserved logical identity/budgets/retry limits.
  4. Atomic workspace-scoped durable failover journal and idempotency store supporting crash/restart recovery and exact-replay deduplication.
  5. Deterministic offline test suite exercising all 12 model-free verification oracles from the design spec (revoked grants, changed digest, both tools capped, anti-loop, receipt timeout, mid-paste failure, crash/restart, duplicate events, and credential/permission/ownership violations).
- **Boundary:** Strictly offline/private Rust module (`#![allow(dead_code)]` until Slice 3); zero live HTTP route activation or automatic dispatch.
- **Checks:**
  - `cargo fmt --manifest-path crates/orkworksd/Cargo.toml --check`
  - `cargo build --locked --manifest-path crates/orkworksd/Cargo.toml`
  - `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd taskmaster::continuation::` (all existing 11 ADR 0146 oracles + all 12 new failover oracles pass).

### Slice 3: Gated runtime wiring and Electron grant UI *(gated on Slice 2 + `#3878` live CLI witness + `#610` runtime approval)*

- **Owners:** `crates/orkworksd/src/http/`, `crates/orkworksd/src/session_application/`, `apps/desktop/electron/`, `apps/desktop/src/`.
- **Deliverables:**
  1. Authenticated Electron-main (`ORKWORKS_OPEN_PLAN_TOKEN`) failover grant issuance and revocation UI + protected sidecar endpoint, reusing the `#3879` worktree transfer admission and fencing path.
  2. Runtime destination-receipt bridge and bounded timeout enforcement wired to the durable failover journal.
  3. End-to-end deterministic process-double integration tests covering both ordinary and managed-worktree orchestrated failover, plus `#3878` live real-CLI simulated-cap witness evidence.
- **Boundary:** Never enabled in production without separate owner activation approval under `#610` and `#3876`.

## Plan review disposition

- **Status:** *Pending fresh-context review before PR handoff (updated below once reviewed).*
