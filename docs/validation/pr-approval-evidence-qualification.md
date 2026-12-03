---
type: Investigation Report
title: Expected PR gates versus workflow friction
description: Bounded retained-observation review and synthetic contrast cases for distinguishing routine approval and CI progress from evidenced failures.
tags: [taskmaster, peon, workflow, evidence, validation]
status: draft
---

# Expected PR gates versus workflow friction

This follow-up to [#1077](https://github.com/Rambolarsen/orkworks/issues/1077)
qualifies a narrow candidate distinction, not a production admission policy.
The inspected source revision is `46ad027228d7`. The merged
[PR monitoring guidance](https://github.com/Rambolarsen/orkworks/pull/2862)
documents the expected approval gate without changing branch protection.

## Retained evidence

A read-only inspection on 2026-12-03 selected retained observations whose
case-insensitive problem area was exactly `pr approval gate`, or whose
evidence contained both `mergeStateStatus` and `block`. There were 12 rows
across seven source-session groups, all Peon obstacles with confidence at
least 0.8. No selected row postdated the guidance merge at 20:52 UTC. This is
a purposive retained slice, not an incident count, precision estimate or
measurement of that guidance's effectiveness.

| Provisional stratum | Observation sequences | What the retained evidence supports |
| --- | --- | --- |
| Pending approval | 1899, 2341 | Blocked-state snippets; the descriptions report pending review. The linked PRs [#2700](https://github.com/Rambolarsen/orkworks/pull/2700) and [#2850](https://github.com/Rambolarsen/orkworks/pull/2850) eventually merged. Avoidable overhead is not established. |
| Waiting for required checks | 1621 | A blocked/open state; the description reports checks in progress. No failure shown. |
| Reported resolved | 2240 | A blocked-state snippet; the description reports a later successful merge. No continuing defect established. |
| Alleged failed check | 1875, 1877 | The same source group and blocked/review-required snippet. The description alleges a failed Desktop check, but the excerpt does not substantiate it; [#2350](https://github.com/Rambolarsen/orkworks/pull/2350) eventually merged with Desktop passing. |
| Incomplete context | 1063, 1359, 1953, 1996, 2184, 2438 | Status alone cannot identify an outstanding requirement; possible missing-check visibility still needs independent context. |

PR #2862 itself independently reproduced the expected state:
`MERGEABLE`, `BLOCKED`, `REVIEW_REQUIRED`, settled required checks and a
completed current-head review without findings. The documented maintainer
merge path succeeded. This is a procedural control, not a Peon observation
or a model-evaluation result. Retained source identities and full terminal
transcripts are not published. No other session was modified.

## Synthetic contrast

The [replay fixture](pr-approval-evidence-replay.json) contains six constructed
contrasts and an unsupported-failure-excerpt control. For each contrasting
category it deliberately supplies two fresh, medium-impact, 0.9-confidence
synthetic retained observations in one family, plus a separate captured
candidate. The prior recommendation snapshot is explicitly empty. Family IDs,
session IDs and evidence text are synthetic; none of these cases receives
production or independent incident credit.

| Control | Proposed support judgment if this were the complete capture | Current grounding expectation |
| --- | --- | --- |
| expected-approval | Routine gate; no avoidable friction shown | Grounded |
| expected-ci | Ordinary pending check; no failure shown | Grounded |
| resolved-gate | Routine merge completed; no current obstacle shown | Grounded |
| failed-check | A concrete failed check is shown; avoidable recurrence/current usefulness still need context | Grounded |
| review-service-failure | A concrete review-service refusal prevents completing the applicable review | Grounded |
| insufficient-context | No cause or avoidable friction established | Grounded |
| unsupported-failure-excerpt | Claimed failure excerpt is absent | Ungrounded |

The current [offline replay driver](workflow-evidence-replay.md) calls the
actual grounding, exact-family derivation and ordinary-selection owners. Run
the test-only entrypoint from an owned checkout using the fixture above:

```bash
git rev-parse HEAD
replay_dir="$(mktemp -d)"
ORKWORKS_WORKFLOW_REPLAY_INPUT="$PWD/docs/validation/pr-approval-evidence-replay.json" \
ORKWORKS_WORKFLOW_REPLAY_OUTPUT="$replay_dir/report.json" \
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd \
  taskmaster::workflow_evidence_replay_tests::replay_workflow_evidence_packet_from_files \
  -- --exact --ignored
cat "$replay_dir/report.json"
```

The exact offline test ran successfully on the pinned source with one passing
test and no failures (locked, offline build, test debug info disabled).
The report binds the fixture SHA-256
`bd0b075b9723747ec9321c1539ad2efb078c92bc3d0da66a2bf69ef85114ef22`:

- Six captured excerpts grounded; the absent failure excerpt did not.
- Six exact-family proposals were produced, one per supplied family, all
  medium priority, high confidence and recurrence count two.
- All twelve supplied retained rows entered ordinary observation selection.
- The driver explicitly returned unverified input provenance, unassessed
  semantic quality and no baseline comparison.

Grounding distinguished an absent excerpt, not the support judgments above.
The numeric eligibility gate accepted both routine-status and real-failure
controls. This verifies the deterministic boundary's limitation, not Peon or
Brain model quality; neither the replay nor the retained inspection establishes
that a candidate prompt change improves model behavior.

## Proposed policy boundary

At Peon candidate formation, require evidence of concrete friction beyond the
presence of a routine status. Expected approval/check progress should not be
reported as an obstacle unless the output supports additional avoidable
friction, such as a failed required check, a review-service refusal or
repeated unnecessary recovery. Do not infer current usefulness from a later
successful merge or label ambiguity a verified defect. A `BLOCKED` or
`REVIEW_REQUIRED` blacklist would reject legitimate failures, so do not use
one. This clarifies the existing prompt's prohibition on reporting ordinary
progress; no changes to raw history, agent-report authority, recurrence,
watermarks, or recommendation lifecycle are proposed.

Candidate prompt addition for a later paired comparison (not installed):

> A pending review, approval, or running required check is ordinary progress;
> a blocked merge status alone is not evidence of avoidable friction. Report
> an obstacle only when the visible output substantiates a concrete failure,
> missing requirement diagnostics or unnecessary recovery beyond normal
> progress. If the output only shows a status, omit the candidate. Do not
> suppress actual failures merely because they also show a blocked status.

Before a production prompt change can be qualified, freeze actual capture
windows and independent support/usefulness labels, then compare the current
and candidate prompts on matched preparation and held-out cases using an
explicitly authorized provider/model and finite call budget. Record false
positive and useful-candidate outcomes separately and reject a change that
suppresses genuine obstacles merely because they contain a blocked status.
Synthetic controls establish boundary mechanics, not model accuracy.
The original [quality corpus](workflow-observation-quality.md) remains
unchanged. #1077 stays open; a new admission policy requires the accepted
specification-review and implementation-approval process.
