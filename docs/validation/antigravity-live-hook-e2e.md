---
type: Validation Record
title: Antigravity live installed-hook and transport-receipt E2E evidence
description: Bounded macOS arm64 live sidecar E2E trial of installed Antigravity hooks, authenticated transport receipts, and exact-resume identity retention for #1996.
tags: [orkworks, antigravity, hooks, receipts, validation]
status: draft
---

# Antigravity live installed-hook and transport-receipt E2E evidence

Supports [#1996](https://github.com/Rambolarsen/orkworks/issues/1996) and the
[Antigravity integration contract](../agents/harness-integration-contracts.md#opt-in-posix-antigravity-transport-receipts).
This record captures an owner-authorized, agent-operated live E2E trial on
macOS arm64 Antigravity CLI **1.5.25** against source commit `2cba113c`
(2026-12-06). It records installed-hook execution, authenticated live-sidecar
HTTP delivery, and persisted `antigravity_hook` identity retention across a
fresh launch and exact resume; Antigravity integration coverage remains
**Limited** for the explicit reasons below.

## Scope, fingerprints, and isolation

The owner explicitly authorized an agent-operated exception with a bounded
budget of two native starts (fresh built-in launch plus exact resume of that
session), at most one no-tool prompt per start, and a 180-second cap per start.
No existing user desktop session, global hook, saved permission rule, or
repository workspace was modified.

- **Sidecar build:** isolated debug `orkworksd` built from commit
  `2cba113ce1ee35c669e74b2009a91c3e113550d8` (includes PR `#3055`), bound to an
  ephemeral localhost port with a per-trial `ORKWORKS_RENDERER_TOKEN`,
  `PEON_ENABLED=false`, process-only `AGY_CLI_DISABLE_AUTO_UPDATE=true`, and no
  inherited `ORKWORKS_*` or model/proxy credentials.
- **Native CLI binary:** installed macOS arm64 `agy` reporting `1.5.25`,
  SHA-256 `da2e790b0ee453a3ad5f2325afacc88d9fc1ff3136e377113ab2edaf15c3edb5`
  before and after the trial (unchanged).
- **Reconciled reporter and hooks:** normal Settings HTTP reconciliation
  (`POST /workspace` → `PUT /workspace/active-harnesses` →
  `POST /workspace/integrations/antigravity/install`) installed `.agents/hooks.json`
  (events `PreInvocation`, `SessionStart`, `Stop`; SHA-256
  `38cff8053093168edc43fa22d3ca387f6e87eb3399d70b1643e254e5e50041d9`) in a
  brand-new empty disposable Git workspace with `.agents/` gitignored. Installed
  `~/.orkworks/hook-scripts/report-harness-event.sh` matched the repository
  source bytes (SHA-256
  `70cd91ecfbb32d9bb9c2818f433776f93d9c92a8ccb78bffe0dcea8c0f544133`).
- **Transport receipts:** private `0700` disposable directory passed via
  `ORKWORKS_ANTIGRAVITY_RECEIPT_DIR`.

## Observed live sequence

Retained [derived JSON record](antigravity-live-hook-e2e-1525-2026-12-06.json)
omits raw native UUIDs, OrkWorks session IDs, filesystem paths, bearer tokens,
prompts, replies, and raw PTY bytes.

| Start | Mode and duration | Live state transitions (Peon disabled) | Redacted receipts (`curlExit` / `httpStatus`) | Identity metadata |
| --- | --- | --- | --- | --- |
| Start 1 | Fresh stock built-in launch (`--prompt-interactive`, 1 no-tool prompt, 7.684s) | `creating` → `running` → `needs_you` (startup auth, 1.579s) → `needs_you` / `approval` (disposable workspace trust, 2.592s; accepted once via Enter) → `working` (3.101s) → `idle` (6.678s); reply marker observed | `receipt-00.json` `SessionStart`: identity `0`/`200`, attention `not_applicable`; `receipt-01.json` `PreInvocation`: identity `0`/`200`, attention `0`/`200`; `receipt-02.json` `Stop`: identity `not_applicable`, attention `0`/`200` | `nativeIdPresent: true`, persisted `harnessSessionIdSource: "antigravity_hook"`, confidence `0.98` |
| Start 2 | Exact resume (`POST /sessions/:id/resume`, `strategy: "exact"`, 1 no-tool prompt, 7.429s) | `running` → `needs_you` (startup auth, 1.818s) → `idle` (2.328s) → prompt sent (3.08s) → `working` (3.841s) → `idle` (6.384s); reply marker observed | `receipt-03.json` `PreInvocation`: identity `0`/`200`, attention `0`/`200`; `receipt-04.json` `Stop`: identity `not_applicable`, attention `0`/`200` (no `SessionStart` emitted on resume) | `nativeIdPresent: true`, `nativeIdMatchesStart1: true`, persisted `harnessSessionIdSource: "antigravity_hook"`, confidence `0.98` |

Both starts exited cleanly after `DELETE /sessions/:id`, the isolated sidecar
exited with code `0`, no process remained using the unique trial sidecar binary
path, and the disposable workspace, receipt directory, and disposable workspace
metadata directory were removed.

## Coverage review and explicit limits

This trial resolves the macOS arm64 live installed-hook and authenticated
sidecar-delivery gap in `#1996` (fresh launch plus exact resume on CLI `1.5.25`),
and also confirms live native OSC 7501 startup auth/approval/working/idle
attention on `1.5.25` after PR `#3055`.

Antigravity integration coverage stays **Limited** against the
[harness integration contract](../agents/harness-integration-contracts.md):

1. **Native terminal attention precedence vs hook-owned attention:** Because
   stock macOS arm64 `1.5.25` launches activate native OSC 7501 attention, late
   `PreInvocation`/`Stop` hook attention POSTs return HTTP `200` while native
   terminal status owns live attention. Furthermore, the trial collector queried
   persisted JSON using camelCase keys and did not retain snake_case
   `provenance.attention_origin` or persisted `events` from disk; disk-level
   attention provenance is therefore uncaptured in this run.
2. **Disposable workspace trust:** Start 1 accepted Antigravity's workspace
   trust prompt once for the empty disposable folder so the initial prompt
   could run; this trial does not claim native trust state was untouched.
3. **Root vs child/peer/reset attribution:** This single-session no-subagent
   trial does not establish root-vs-child/peer/reset conversation-ID
   attribution (tracked separately in `#3043` / draft PR `#3060`).
4. **Remaining platform and release gates:** Native Windows Antigravity client
   execution, Windows desktop attention, published installers, human-operated
   confirmation, and complete descendant-process cleanup remain unqualified.
