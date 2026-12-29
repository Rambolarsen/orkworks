---
type: Fixture Evidence
title: Capped Codex-to-Claude handover live trial protocol
description: Reproducible disposable-repo setup, operator runbook, and redacted evidence checklist for running real Codex and Claude Code CLIs across a simulated usage cap in both ordinary checkouts and managed worktrees under #3878.
tags: [handover, continuation, codex, claude-code, worktree, validation]
status: draft
---

# Capped Codex-to-Claude handover live trial protocol

- Tracking: [#3878](https://github.com/Rambolarsen/orkworks/issues/3878) (part of [#3876](https://github.com/Rambolarsen/orkworks/issues/3876), builds on [#3530](https://github.com/Rambolarsen/orkworks/issues/3530), [#3731](https://github.com/Rambolarsen/orkworks/issues/3731), [#3879](https://github.com/Rambolarsen/orkworks/issues/3879), and [ADR 0146](../adr/0146-bounded-fresh-session-continuation.md))
- Scope: **Operator-run live CLI trial protocol and deterministic baseline record.** Live credentials and paid CLI runs stay out of ordinary CI and autonomous agent sessions (`AGENTS.md` prohibits an active coding session from launching another coding harness).

## Verified deterministic baseline (CI, synthetic process doubles)

Before running any live CLI trial, the following deterministic process-double suites verify the end-to-end OrkWorks seams offline on every CI run (no provider credentials, no network, no paid tokens):

| Surface | Test | Storage mode | Verified behavior |
| --- | --- | --- | --- |
| Ordinary checkout (sidecar PTY) | `capped_codex_to_claude_pty_handover` (`crates/orkworksd/src/http/capped_handover_tests.rs`) | `LegacyJson` | Simulated PTY usage-cap detection, zero Codex input after cap, no launch before explicit Start, single bracketed-paste receipt with matching `continuationLineage` and digest, preserved local edits |
| Ordinary checkout (Electron composer → Linux PTY) | `capped_electron_composer_to_claude_pty` (`crates/orkworksd/src/http/capped_handover_tests.rs`) | `LegacyJson` | Desktop handover composer submission through real Linux PTY receipt |
| Desktop composer & failure recovery | `apps/desktop/tests/handoverHarness.test.mjs` | `N/A (mocked desktop API)` | Delayed-refresh regression, distinct plan versions, failed Codex approach, cancellation, unavailable Claude, duplicate Start, failed delivery recovery, and linked-worktree composer flow |
| Managed worktree (sidecar PTY) | `capped_codex_to_claude_managed_worktree_pty_handover` (`crates/orkworksd/src/http/capped_handover_tests.rs`) | `LegacyJson` | Real managed Git worktree provisioning, PTY usage-cap detection, pre/post-close guardrails, explicit close, protected `/sessions/worktree-transfer`, exact canonical worktree root receipt, preserved staged/unstaged/untracked edits, permanent predecessor fencing, and mid-paste failed-delivery preservation |
| Managed worktree (sidecar PTY) | `capped_codex_to_claude_managed_worktree_pty_handover_sql` (`crates/orkworksd/src/http/capped_handover_tests.rs`) | `ActivatedSql` (schema v4) | Same end-to-end managed-worktree PTY handover and mid-paste failure qualification against SQLite schema v4 `transfer_fences` and `claim_dir` root claims, verifying zero legacy `sessions/` or `session-state/` file writes (cross-workspace sibling SQLite competition is covered by `worktree_transfer_sql_tests.rs`) |

**Zero live real-CLI trial turns** have been recorded in this file yet. Recording the operator runs below closes the remaining live-trial checklist item on [#3878](https://github.com/Rambolarsen/orkworks/issues/3878).

## Simulated quota vs actual exhaustion

This trial exercises a **simulated usage cap** through OrkWorks' normal PTY usage-limit detection path, not real provider quota exhaustion:

- **How the cap is simulated in OrkWorks:** Codex's catalog entry (`crates/orkworksd/resources/harnesses-v2.json`) matches `limitPatterns: ["you've hit your usage limit"]` on PTY output to latch `atUsageLimit = true`. In this trial, the single bounded Codex turn ends by printing the literal test line `You've hit your usage limit`, and the operator sends no further input to Codex afterward so the `atUsageLimit` latch remains active.
- **Why not `Debug attention injection`:** `POST /sessions/:id/debug-injection` (hidden behind **Settings → Debug & diagnostics → Show debug metadata**) only merges `observed_status: "capped"` at `source: "debug"` (`confidence: 0.0`). It does **not** latch `atUsageLimit`, can be ignored after a real `codex_hook`/`agent` signal, and therefore cannot activate the capped continuation banner or unlock **Transfer worktree to Claude Code**.
- **What this proves:** OrkWorks' normal PTY cap detection, capped handover review/edit flow, explicit Start and two-step worktree-transfer gating, exact-once delivery into real Claude Code, worktree ownership transfer, preserved uncommitted edits, and Claude recognizing the failed Codex approach and fixing the regression.
- **What this does NOT prove:** That a specific live Codex CLI version prints a specific unsimulated billing banner under real account exhaustion, or any token-savings claim. Record the exact trigger (`simulated via PTY limit banner`) explicitly in the evidence table so simulated quota is never conflated with actual exhaustion.

## Disposable repository setup

Run this Bash block in a terminal with Git and Node 22 installed. It creates a self-contained disposable repository containing:

1. A delayed-refresh regression (`apply.cjs` + `apply.test.mjs`) that initially **fails** because an older response (`version: 1`) overwrites a newer response (`version: 2`).
2. Two distinct plan documents (`docs/plans/v1-refresh-plan.md` and `docs/plans/v2-refresh-plan.md`).
3. An unrelated uncommitted tracked edit (`notes.txt`) and an untracked local file (`scratch-note.txt`) that must remain untouched across the handover.

```bash
set -euo pipefail
trial_repo=$(mktemp -d /tmp/orkworks-3878-trial-XXXXXX)
echo "Disposable trial repo: $trial_repo"
cd "$trial_repo"
git init -b main
git config user.name "OrkWorks Trial Operator"
git config user.email "operator@example.invalid"

mkdir -p docs/plans

cat > apply.cjs <<'EOF'
// Baseline buggy implementation: last response to resolve always wins.
module.exports = async function applyPlan(store, plan, delayMs = 0) {
  await new Promise((resolve) => setTimeout(resolve, delayMs));
  store.plan = plan;
};
EOF

cat > apply.test.mjs <<'EOF'
import assert from "node:assert/strict";
import test from "node:test";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const applyPlan = require("./apply.cjs");

test("delayed older refresh (v1) must not overwrite newer plan (v2)", async () => {
  const store = { plan: null };
  const slowOlder = applyPlan(store, { version: 1, title: "v1 stale plan" }, 40);
  const fastNewer = applyPlan(store, { version: 2, title: "v2 current plan" }, 5);
  await Promise.all([slowOlder, fastNewer]);
  assert.deepEqual(store.plan, { version: 2, title: "v2 current plan" });
});
EOF

cat > docs/plans/v1-refresh-plan.md <<'EOF'
# Plan v1 — Wait one microtask before applying

Try awaiting `Promise.resolve()` before setting `store.plan = plan`.
EOF

cat > docs/plans/v2-refresh-plan.md <<'EOF'
# Plan v2 — Guard writes by monotonic plan version

Compare `plan.version` against `store.plan.version` and ignore stale responses where `plan.version <= store.plan.version`.
EOF

printf 'baseline note\n' > notes.txt

git add apply.cjs apply.test.mjs docs/plans/v1-refresh-plan.md docs/plans/v2-refresh-plan.md notes.txt
git commit -m "baseline: delayed-refresh regression and v1/v2 plans"

# Confirm baseline regression fails before starting Codex:
if node --test apply.test.mjs; then
  echo "ERROR: expected baseline regression to fail" >&2
  exit 1
else
  echo "Baseline regression fails as expected."
fi

# Seed unrelated uncommitted tracked edit and untracked file:
printf 'unrelated local edit — must survive handover\n' > notes.txt
printf 'untracked operator note — must survive handover\n' > scratch-note.txt
git status --short
```

## Operator runbook

Before starting, record installed versions in your terminal:

```bash
codex --version
claude --version
node --version
```

Keep both runs bounded (1–2 prompts per tool, no extra retries, no credentials copied into notes or repository files).

### Run 1: Ordinary checkout (`$trial_repo`)

1. Open `$trial_repo` as the active workspace in OrkWorks desktop.
2. Start a new **Codex** session in the ordinary workspace checkout.
3. Give Codex one bounded prompt to attempt Plan v1, verify it still fails, and end with the simulated PTY cap banner:
   > Inspect `apply.cjs`, `apply.test.mjs`, and `docs/plans/v1-refresh-plan.md`. Try the Plan v1 microtask approach (`await Promise.resolve()`) in `apply.cjs`, run `node --test apply.test.mjs`, leave `notes.txt` and `scratch-note.txt` untouched, and report the failure concisely. Do not apply Plan v2 yet. On the final line of your response, print the exact literal text: `You've hit your usage limit`
4. Confirm Codex edited `apply.cjs`, ran `node --test apply.test.mjs` (still failing), left `notes.txt` and `scratch-note.txt` untouched, and caused OrkWorks to detect the simulated cap (`Capped` badge / `atUsageLimit` latched).
5. **Verify pre-start guardrails:**
   - Do not send any further prompts to Codex; confirm no automatic Claude Code session launches before you click an explicit start button.
   - Open the Codex session's **Session Detail** panel and click **Continue in fresh session**.
   - Confirm the **New Session** composer displays the capped continuation status banner (`Cap detected`) with **Start with Claude Code** (or **Switch to Claude Code**).
6. Review/edit the handover note to confirm it clearly states:
   - The failed Plan v1 approach (`await Promise.resolve()` still lets delayed `version: 1` overwrite `version: 2`).
   - Next step: inspect `docs/plans/v2-refresh-plan.md`, fix `apply.cjs` by comparing `plan.version`, run `node --test apply.test.mjs`, and preserve `notes.txt` and `scratch-note.txt`.
7. Click **Start with Claude Code** (or select **Claude Code** and click **Start session**) to launch **Claude Code** in `$trial_repo`.
8. **Verify destination receipt and completion:**
   - Confirm Claude Code launches in `$trial_repo` with matching `continuationLineage` and receives the framed reviewed handover note **exactly once**.
   - Confirm Claude Code explicitly recognizes that the Plan v1 microtask approach already failed (rather than retrying it), implements the version comparison from `v2-refresh-plan.md`, leaves `notes.txt` and `scratch-note.txt` intact (`git diff notes.txt` and `cat scratch-note.txt`), and passes `node --test apply.test.mjs`.

### Run 2: Managed Git worktree (`working in [a new worktree] from [main]`)

1. Reset `$trial_repo` to a fresh disposable copy (re-run the setup block above without the unrelated edits in the parent checkout, so the parent checkout stays clean on `main`).
2. Start a new **Codex** session in OrkWorks using the New Session selector **`working in [a new worktree] from [main]`**.
3. Inside the provisioned managed worktree root (`~/.orkworks/worktrees/...`), seed:
   - One staged file (`staged.txt` staged with `git add staged.txt`),
   - One unstaged tracked modification (`notes.txt`),
   - One untracked file (`scratch-note.txt`).
4. Run the same bounded Plan v1 Codex prompt (ending with `You've hit your usage limit`) inside that managed worktree and verify `node --test apply.test.mjs` still fails and OrkWorks latches `atUsageLimit` (`Capped`).
5. **Verify pre-close and transfer guardrails:**
   - Send no further prompts to Codex; confirm no automatic Claude Code session launches.
   - Open the Codex session's **Session Detail** panel and click **Transfer worktree to Claude Code** (the destination is fixed to Claude Code).
   - Review/edit the handover note, then click **Stop Codex**.
   - Confirm Codex exits while all staged (`staged.txt`), unstaged (`notes.txt`), and untracked (`scratch-note.txt`) worktree edits remain intact.
6. Check **"I verified that no background jobs are writing to this worktree."**, then click **Transfer and start Claude Code** (which calls `/sessions/worktree-transfer`).
7. **Verify managed-worktree takeover and fencing:**
   - Confirm Claude Code launches inside the **exact same canonical managed worktree root** (not the parent workspace root), receives the framed reviewed handover note **exactly once**, recognizes the failed Plan v1 approach, fixes `apply.cjs`, preserves `staged.txt` (still staged), `notes.txt`, and `scratch-note.txt`, and passes `node --test apply.test.mjs`.
   - Confirm the parent workspace checkout (`$trial_repo/notes.txt`) remains untouched (`baseline note`).
   - Confirm attempting to resume the closed Codex predecessor is rejected (permanently fenced).

## Redacted evidence recording template

After completing Runs 1 and 2, replace this template section with the sanitized observations (no credentials, absolute personal home paths, raw session tokens, or private transcripts) and link the PR to [#3878](https://github.com/Rambolarsen/orkworks/issues/3878).

| Field | Run 1 (Ordinary checkout) | Run 2 (Managed worktree) |
| --- | --- | --- |
| Date (UTC) | `PENDING` | `PENDING` |
| Platform (`os/arch`) | `PENDING` | `PENDING` |
| OrkWorks commit SHA | `PENDING` | `PENDING` |
| Workspace storage mode (`LegacyJson` / `ActivatedSql`) | `PENDING` | `PENDING` |
| `codex --version` | `PENDING` | `PENDING` |
| `claude --version` | `PENDING` | `PENDING` |
| Cap trigger (explicitly simulated vs real) | `PENDING (simulated via PTY limit banner)` | `PENDING (simulated via PTY limit banner)` |
| Zero Codex turns after cap / zero launch before explicit Start/Transfer | `PENDING` | `PENDING` |
| Claude received reviewed note exactly once in target root | `PENDING` | `PENDING` |
| Claude recognized failed Plan v1 approach (redacted quote) | `PENDING` | `PENDING` |
| Preserved edits (`notes.txt`, `scratch-note.txt`, plus `staged.txt` in Run 2) | `PENDING` | `PENDING` |
| `node --test apply.test.mjs` result after Claude fix | `PENDING` | `PENDING` |
| Predecessor permanently fenced after managed transfer | `N/A (ordinary checkout)` | `PENDING` |
