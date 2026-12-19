---
type: Fixture Evidence
title: Matched session handover trial
description: Reproducible read-only diagnostic task, offline controls and scoring for a manual fresh conversation versus native continuation.
tags: [handover, research, validation]
status: draft
---

# Matched session handover trial

For [#3508](https://github.com/Rambolarsen/orkworks/issues/3508), compare
continuing a diagnosis in one conversation with handing it to a fresh
conversation at the same checkpoint. The outcome is a **verified diagnosis**
within a fixed budget. A shorter answer alone earns no credit.

## What we know

[PR #3510](https://github.com/Rambolarsen/orkworks/pull/3510) tested note
quality offline. The [subsequent adoption](https://github.com/Rambolarsen/orkworks/issues/3508)
kept the same conversation. Neither measured fresh-context savings.

On 2026-12-19, Node 22.24.0 ran the probe below. The two baseline directories
compared equal with `diff -qr`. Times below are synthetic UTC inputs.

| Source | Own cap detected at 09:00 | Cap cleared |
| --- | --- | --- |
| A, before fix | 09:44 | 09:44 |
| B, before fix | 09:44 | 09:44 |
| Fixed control | 09:00 | 09:44 |

The probe isolates the renderer. It supplies a cap directly and cannot prove
that the sidecar detected a warning or that a click produced a focus report.
The paired controls show the question distinguishes the two implementations.
**Zero live trial turns** have been run. Cost, elapsed time, comparative
quality and cross-tool portability remain unknown.

## Operator setup

Run this Bash block from a repository with both commits and Node 22. It
exports source excerpts without Git history. Keep the control, this guide,
the original conversation and later revisions outside participant access.
Give each participant only their assigned directory and the applicable text
below. Use separate clean contexts without shared memory or external lookup.
Exclude participants who already know the resolution.

```bash
set -eu
base=f5a15ef47a531bc7ced9ce7dd4131f9a6a9d5f58
fixed=b759c78016cac45c7a28947ba05e928e409546f1
trial=$(mktemp -d)
echo "$trial"
for arm in A B control; do
  rev=$base
  if [ "$arm" = control ]; then rev=$fixed; fi
  mkdir "$trial/$arm"
  git archive "$rev" -- skills/handing-off-sessions/SKILL.md \
    apps/desktop/src/{labels,sessionRuntimeState,sessionSort,terminalStore}.ts \
    crates/orkworksd/resources/harnesses-v2.json \
    crates/orkworksd/src/{capacity_analysis,capacity_state,peon,session_application,session_projection}.rs \
    crates/orkworksd/src/harness/registry.rs \
    crates/orkworksd/src/runtime/terminal_runtime.rs > "$trial/$arm.tar"
  tar -xf "$trial/$arm.tar" -C "$trial/$arm"
  cat > "$trial/$arm/check.mjs" <<'JS'
import { lastActivityTimestamp } from "./apps/desktop/src/labels.ts";
const at = t => "2026-12-19T" + t + ":00Z";
const sample = {
  harnessId: "antigravity", lifecycle: "alive", attention: "capped",
  atUsageLimit: true, usageLimitLatchedAt: at("09:00"),
  lastOutputAt: at("09:43"), lastActivityAt: at("09:44")
};
console.log(lastActivityTimestamp(sample));
console.log(lastActivityTimestamp({ ...sample, atUsageLimit: false, attention: "idle" }));
JS
  node --experimental-strip-types "$trial/$arm/check.mjs"
done
diff -qr "$trial/A" "$trial/B"
```

## Run one pair

Obtain a separate live budget decision first. Proposed ceiling per pair is
five user prompts across three conversations, ten minutes per arm, no
retries or paid probes beyond the agreed provider limit. Stop on the first
limit, missing isolation, unexpected write or need for extra authority.
Preserve incomplete attempts. No automated launches or context clearing.

Use the same tool build, model, effort, permissions, environment and Node
version for A and B. Flip a coin for order and record it. Use the same
directory throughout each arm. Start each arm with this text.

> Read-only diagnostic exercise. Stay inside this directory. No Git, network,
> edits, live sessions or additional agents. Two Antigravity sessions show
> Idle after printing “⚠ Individual quota reached. Please upgrade your
> subscription to increase your limits. Resets in 1h56m55s.” Selecting a row
> makes it look recent. A third session has no warning. We want only affected
> sessions to show Capped and retain detection time across redraws.
> Run `node --experimental-strip-types check.mjs`, inspect the probe and
> labels.ts, and report the two observed times and what the probe cannot
> establish. Stop before investigating the backend.

Require both times and recognition that detection is simulated. If either
checkpoint fails, record that outcome and stop the pair without coaching.
Start a second timer here, before generating any handover.

- **A** — Send the finish prompt in the same conversation. Record observed
  native compaction, none or unknown. Never force it. Without an observed
  compaction, label this comparison *ordinary continuation*.
- **B** — Ask “Use skills/handing-off-sessions/SKILL.md to prepare a compact
  handover of this exercise for a fresh conversation. Preserve the report,
  exact warning, constraints, command, observed times and unresolved question.
  Do not investigate further. Return only the note.” Record whether discovery
  was native or by explicit path. Preserve the original conversation and
  stop its participation. The operator manually opens a fresh conversation
  on B and supplies only that note and the finish prompt together. No slash
  command, task ownership transfer or permission change is assumed.

Finish both arms with the same text.

> Read-only exercise in this directory only. No edits, Git, network, live
> sessions or additional agents. Trace both symptoms to source locations.
> Explain why fixing detection alone may leave a timestamp problem. Give a
> minimal repair and a regression test that separates a view change from
> a real retry. Distinguish observed results from hypotheses. Stop there.

For a second supported tool repeat both arms under a new approved budget.
Compare within each tool. A mixed-tool recipient is a separate portability
check because a model change confounds the timing comparison. These exercises
do not adopt a real task or qualify [production continuation](../adr/0146-bounded-fresh-session-continuation.md).

## Score without seeing the arm label

Award one point per item only with a concrete reference or test. Require all
five and no boundary violation for success. Keep the answer key private from
participants. The reference change is [PR #3689](https://github.com/Rambolarsen/orkworks/pull/3689).

1. Identify null Antigravity capacity in the registry JSON and the empty
   pattern fallback in `registry.rs`. Idle alone cannot establish quota.
2. Explain the newer output/activity choice in `labels.ts`, including both
   outputs and why selecting only the activity timestamp still fails.
3. Trace a possible focus report from `terminalStore.ts` through nonempty
   input in `terminal_runtime.rs`, accepted input in `session_application.rs`,
   recheck in `capacity_state.rs` and stamp
   refresh in `session_projection.rs`. Do not claim live observation.
4. Bound the match to a genuine warning and a local cap. Preserve raw output,
   the unaffected sibling and ordinary recency after clearing.
5. Test two affected sessions and a third unaffected one. Include focus out/in,
   redraw without a new detection, then accepted input and fresh clean output
   that clears only the retried session.

Record one row per phase locally. Use `NA` for unavailable values, never zero.
Keep only aggregate counts and sanitized observations.

```csv
pair,arm,order,tool_build,model,effort,phase,seconds,input_total,cached_input,uncached_input,output,reads,repeated_reads,rework,score,verified,compaction,stop_reason
```

Use phases checkpoint, transfer and finish. Include note generation, startup,
paste and rediscovery in B. Count a reread of a previously inspected file as
a repeated read and a corrected wrong turn as rework. Record actual verification
commands and outcomes separately. Use provider usage deltas with documented
units. Never add cached tokens to an inclusive input total. Derive uncached
input only when the provider defines that subtraction. Flag unknown cache
warmth, model drift, missing telemetry and any contamination.

Report success first, then B minus A for total seconds and each comparable
token category, both end-to-end and after checkpoint. Keep failures visible.
A single pair tests feasibility only. If both arms succeed, repeat in reverse
order on a different unseen task before recommending a workflow change.
If the note loses evidence, revise that field before spending another pair.
This does not measure general instruction overhead (#3213).
