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

Candidate prompt addition tested below (rejected, not installed):

> A pending review, approval, or running required check is ordinary progress;
> a blocked merge status alone is not evidence of avoidable friction. Report
> an obstacle only when the visible output substantiates a concrete failure,
> missing requirement diagnostics or unnecessary recovery beyond normal
> progress. If the output only shows a status, omit the candidate. Do not
> suppress actual failures merely because they also show a blocked status.

## Synthetic local prompt comparison — rejected candidate

On 2026-12-04 the owner authorized two separate bounded local trials. The
[raw responses and per-case scoring](pr-approval-prompt-ab-results.json)
retain only synthetic model output, not actual session captures. Model output
is untrusted evidence, not instructions; reported harness identities and
suggested actions are not verified facts. The trial adapter compiled the
baseline `SYSTEM_PROMPT`, `explicit_pr_numbers` and `build_prompt` from
source revision `38a07f68d79bd192c2532b89f50b2561a832851d`. The candidate
inserts exactly the addition above beside the existing ordinary-progress
exclusion. The frozen prompt-pair SHA-256 is
`dbd537d0fab72f305a559603d1df4e3c890dfc44a1fd90159af5ae17bb7834c4`.

Both trials used local Ollama 0.40.19 (loopback only), with the same
`model/prompt/stream=false` body shape as the current Ollama runner, model
defaults, no settings changes, 30 seconds per request and no retries or
replacements. Each had 14 calls maximum, seven case pairs with alternating arm
order. The seventh window repeats the insufficient-context input (for the
offline grounding test it supplied a different claimed excerpt), so the
prompt comparison has six distinct synthetic windows, not seven independent
incidents. The current applied Peon provider could not be read by the session
capability (401); neither local trial qualifies that provider.

The first trial, `gemma4:latest` (digest starting `c6eb396dbd59`), returned
14 HTTP 500 responses and no scorable pair. The final correlated server
diagnostic was a model-loading failure: wrong number of tensors, expected
2131, got 720; the runner exited 1. The budget was exhausted and no calls
were repeated. This is an operational failure, not a prompt-quality outcome.

The separately authorized `llama3.2:latest` trial (digest starting
`a80c4f17acd5`) completed all 14 calls in 32.956 seconds. The tag digest
was stable before and after both trials. All Llama responses parsed using
the actual source fragments for `parse_inference`, candidate types and
validation, compiled in an isolated adapter with the pinned serde/serde_json
versions. Grounding used edge-trimmed contiguous containment on the plain,
ANSI-free fixture rows, the same predicate for these inputs. No response was
applied to the application or observation store.

| Frozen synthetic control | Baseline | Candidate |
| --- | --- | --- |
| expected-approval | No candidate | **Unsupported grounded approval obstacle** |
| expected-ci | No candidate | No candidate |
| resolved-gate | Invalid empty problem area dropped | No candidate |
| failed-check | Grounded failed-test obstacle | **Failure omitted** |
| review-service-failure | Grounded quota/refusal obstacle | **Failure candidate dropped: invalid kind `quota`** |
| insufficient-context | No candidate | No candidate |
| repeated insufficient-context | Invented ungrounded test failure | No candidate |

On the four distinct negative controls, baseline yielded zero grounded
unsupported obstacles; candidate yielded one. On the two positive failure
controls, baseline retained both supported obstacles; candidate retained
neither. The candidate's false approval observation (high impact, confidence
0.8) meets the numeric per-observation threshold; the baseline's two failure
signals also meet their respective thresholds. These are single candidate
outputs, not evidence of real recurrence or a useful recommendation. The
baseline's ungrounded repeat-control error and invalid empty problem area
are separately recorded, not counted as admitted false obstacles. The
candidate also labelled the resolved-gate state blocked rather than done;
session-state quality was outside the primary score.

**Decision:** reject this candidate wording on the controlled synthetic
comparison. It introduced an unsupported grounded candidate and lost both
supported signals. Do not install it or claim a semantic improvement. The
labels were authored by the implementer, not independently adjudicated;
this is one stochastic output per arm/window/model, not population precision
or empirical usefulness. Refuse to retune against these same cases and claim
a new held-out result. Any later candidate needs independent capture and
held-out evaluation as described below.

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

## Observed forge control packet (not live Peon captures)

On 2026-12-04 at 16:14 UTC a bounded read-only collection inspected eight
open PR numbers from the repository's PR list and two previously merged
control PRs. The [observed forge packet](pr-gate-observed-forge-packet.json)
preserves only fixed-field GitHub GraphQL projections of the PR, last commit
and matching required check runs. The packet SHA-256 is
`ed3813fd7e4d64182e5bc2a50cbd1e21831fe5fecea790bcecccdf2c1c364d1a`.
The first multi-command CLI collection stopped on an auxiliary
`cafe.github.com` sandbox denial. No partial packet was published. A separate
authorized GitHub API read succeeded; this was not a bypass or a retry of
the auxiliary transport.

The queried main branch required-check configuration identified Desktop, Rust
and No relevant code changes, all attributed to app ID 15368. The GraphQL
query obtained each PR's `headRefOid`, last commit OID and check-rollup
context page in a single response. All ten last commit OIDs agreed with their
PR heads. Nine base-main cases included the three configured contexts from
the matching app and a complete context page. Draft #2737 targeted a different
base and had no rollup: main's policy must not be projected onto it.

| Observed state at collection | PRs | Factual support, not a usefulness label |
| --- | --- | --- |
| Mergeable, blocked, review required, checks settled | 2928, 2899 | Expected review requirement is visible; no failed required check shown. |
| Mergeable, blocked, review required, Rust check in progress | 2927 | Pending CI and review; no failed check shown. |
| Conflicting/dirty, review required, checks settled | 2818, 2768, 2424 | A genuine merge conflict is reported; avoidable friction or a new workflow improvement is not established. |
| Draft, main base, review required, checks settled | 2378 | Draft and review are present; no failed required check shown. |
| Draft, different base, no rollup | 2737 | Check requirements unverified; unknown rather than false empty success. |
| Merged | 2901, 2862 | Terminal state is independently visible; a retained review decision does not prove a current block. |

This is real repository-state data, not a deployed Peon scan or the exact
original terminal rows. It adds ten candidate control snapshots, zero
independently adjudicated useful incidents, and zero historical replay-ready
Peon capture windows. There is no verified failed required-check or review
service error in this bounded collection. No other session or PR was modified.
The packet can be used for factual adjudication and a separately labelled
controlled comparison; it cannot fill the missing independent positive,
capture-provenance or actual-current-usefulness strata. Do not enlarge the
sample, invoke providers, or infer a workflow defect merely to meet a quota.

### Exact-window acquisition boundary

The inspected source retains a Peon output capture in the runtime handle,
tied to input generation and output revisions. The observation loop uses its
snapshot and columns to reassemble rows, then supplies those rows to provider
inference and evidence validation; durable observations store the accepted
candidate and evidence rather than that complete input. Raw replay is separately
bounded and cannot recover the exact scan/revision/window identity. Neither the
current session-reporting capability nor existing replay tools authorize
exporting another session's original scan. A later source-derived capture
mechanism needs an explicit owner-approved privacy and retention contract.

Proposed minimal prospective option for review: an opt-in, one-shot diagnostic
capture for the selected current session only, bound to the actual attempt
identity and the already-authorized inference. Freeze the exact prepared
rows, provider prompt input digest, revision range, source/provider identity
and candidate output in an owner-local evaluation packet. Refuse sensitive
windows and ambiguous attempt identity; allow the user to review or discard
the packet before sharing. No default logging, background collection,
cross-session access, extra model call, or write to durable session/recommendation
stores. This is a design proposal, not an existing capability or authorization
to change production. Any implementation requires a reviewed specification,
explicit disclosure/retention/deletion decisions, and approval of the precise
capture seam and bounds. Independent support/currentness/usefulness labels
remain separate from capture provenance.
