# OrkLore research on repository readiness

**Proposed for review in [#4076](https://github.com/Rambolarsen/orkworks/issues/4076).**
This proposal authorizes no collection, upload, hosted service or experiment.
Use synthetic fixtures until the pilot gates below are met.

The [local measurement and consent design](orklore-local.md) works through
the first study with synthetic inputs. It leaves live sources and transport closed.

## Reported workflow outcomes

[ADR 0171](../docs/adr/0171-orklore-reported-outcomes.md) selects this
offline exercise for new work. The first-attempt study and its report
format below remain historical. Keep their results separate.

Compare two fixed groups of invented recommendations in one simulated
workspace before and after adopting scoped instructions. Include each
recommendation once, even when it has no [completion packet](taskmaster.md).
Represent its history by an ordered sequence of invented summaries. Assume
Taskmaster already validated each packet. Keep only numeric revision and
snapshot labels, verification result, independent review outcome and a
flag for usable evidence. No actual packets or identifiers enter the exercise.

- Use the latest revision. Ignore identical repeats. Reject conflicting
  repeats and out-of-order histories. A missing, conflicting, ambiguous or
  stale report leaves the recommendation in the denominator with unknown
  outcomes. Never fall back to an older pass.
- Show reported passes over passes plus failures. Show known verification,
  explicit `not_run` and missing verification over all recommendations.
  An empty denominator has no rate.
- Count recommendations with findings among those with a usable independent
  review. Count each at most once, even after repeated findings. Also show
  how many of those have a later clean independent review on a different
  snapshot. A new revision alone establishes no fix. Report review coverage.
- Print local aggregates only. The synthetic flag cannot authorize real
  observation. No file import, persistence, backfill, upload or execution of
  commands from reports. Future live work requires separate review, explicit
  workspace consent, withdrawal and deletion controls. Preserve the privacy
  gates below.

These observations describe reported outcomes within the selected groups.
They cannot establish first-attempt success, completed fixes, comparable
task difficulty or the causal effect of repository changes.

## Local development trial

[ADR 0172](../docs/adr/0172-orklore-local-trial.md) adds a separate
development-only exercise under Settings → Privacy. Keep it off by default
and unavailable without a connected, admitted workspace. Identify the
workspace using the existing Privacy view. Only an explicit start creates
an empty trial. Never treat that action as consent for real collection.

Use a finite sequence of invented Taskmaster completions. Advance only on
request after start. Count each completed recommendation once. Use the
latest applicable verification result and the independent review history
under the counting rules above. Show passes, failures, explicit skips,
missing verification, reviewed recommendations and findings. No event
source may read real sessions or stored recommendations.

**Stop and clear** immediately discards the run and its totals. A new start
begins at zero. Leaving Privacy, closing Settings, switching workspace or
generation, losing admission, disconnecting or restarting also ends the
run. Never backfill or restore counts. A stale action from a previous run
cannot advance its successor. Leave existing preferences and ordinary
Taskmaster data untouched. Exclude the feature from production builds.

## Disabled session trial

[ADR 0173](../docs/adr/0173-orklore-session-trial.md) extends the exercise
to an app session under disabled development gates. Only invented inputs
are approved for tests. Keep the sample trial and saved interest independent.

Require explicit confirmation in Privacy for the current personal,
single-contributor workspace. Start empty. Show a visible running indicator
and **Stop and clear** outside Settings as well as controls in Privacy.
Closing Settings keeps this run active. Stop, workspace or generation change,
disconnect, window loss or restart clears it. Do not restore, export, enroll,
retry or share. Ordinary Taskmaster records are unaffected.

Count direct workflow recommendations admitted during the run at delivery
reservation and acknowledged by the target tool. Count once only after a
successful completion history write in the same run. Ignore indirect
completion, retries, cancelled delivery and earlier acceptances. Use only
packet revisions reported during this run. Omit recommendations relying on
an older packet. Count packetless completions as missing. Display completed,
passed, failed, not run, missing, independently reviewed and with findings.
Use the final applicable report for checks. An earlier independent finding
in the same observed history still counts once. New work means newly
accepted work, even when the original suggestion is older.

Keep only aggregate counters and bounded ephemeral matches needed for
attribution. No prompts, commands, output, paths, reviewer names or
summaries in trial results. Invalidate stale and queued work on stop.
Live activation remains subject to the pilot and processing reviews below.

## Local desktop preference

[Issue #4279](https://github.com/Rambolarsen/orkworks/issues/4279) covers
only an expression of interest in **Settings → Privacy**. Show the current
Git workspace and start off. Save immediately on explicit action. Never
prompt on startup. Turning it off removes the matching local preference.
Show save failures and keep the last confirmed state visible.

The desktop profile stores a versioned marker keyed by a digest of the
canonical workspace path. Match local checkout and Git metadata before
displaying a saved choice. These checks can miss a restored backup or
reused filesystem identity. This preference is never evidence of consent.
Do not import demo choices or use this marker for eligibility, invitation
analytics, collection, queues or transmission. Require a separate review
and explicit agreement before any study begins.

## Shared repositories in the synthetic preview

The [standalone preview](https://github.com/Rambolarsen/orkworks/blob/main/apps/desktop/tests/fixtures/orklorePreview.html)
models a proposed sharing choice for [#4207](https://github.com/Rambolarsen/orkworks/issues/4207).
Use invented projects and counts only. Keep the initial selection empty.
Offer sharing only for the named current example workspace. Each fictional
workspace represents a distinct repository. A separate demo control switches
context without changing participation. Require a fresh confirmation per
workspace without an ownership check. **Manage sharing** lists only opted-in
workspaces for report review and withdrawal. Stopping one leaves the others intact.
Combine withdrawal and local deletion in one action. List the affected
workspaces before confirmation. Cancel and Escape leave
the selection unchanged. Confirming for all clears the full selection.
Explain that the demo sends nothing. Distinguish clearing local study data
from requesting erasure of linkable reports and retaining irreversibly
anonymous totals. The demo cannot prove that any aggregation is anonymous.

In the desktop development server, **Settings → Sharing demo** shows this same
page in a sandbox without access to the desktop bridge or real workspaces.
Leaving the demo discards the simulation. Exclude this entry from builds.

An explicitly launched **restart demo** uses an isolated Electron profile
outside the desktop app. Store only the last decision for each of the three
invented workspaces. Do not store reports, task activity or real identifiers.
Restore simulated opt-in only for the same fictional workspace and scope.
Ask once per workspace, including across restarts and routine app updates.
Change the scope revision when the purpose, recipient or data materially
changes. A different revision or an earlier unversioned opt-in leaves that
workspace off until the user reviews and confirms again. Declines and
withdrawals stay off. A failed withdrawal write attempts to clear all demo
choices and warns if removal cannot be confirmed.

This is a simulated preference only. [ADR 0167](../docs/adr/0167-orklore-local-authority.md)
still requires a real study authority to start closed after restart. A demo
preference cannot start collection, restore a comparison or grant permission.
An unreadable or unwritable record stops the simulation and offers a local
reset. Reset removes the demo decisions. This exercise tests preferences only, without qualifying
durability or authorization for a real study.

No workspace name goes in a report. A real workspace label cannot establish
repository identity or transfer consent to another checkout.

Under **Learn more**, remind users to share only with permission. Never
infer organizational policy from a
repository name, hosting provider or account. The preview has no source
for administrative restrictions, so it shows none.

For a future shared-project study, count only the participant’s own
explicitly admitted tasks and aggregate on device. Use the same report
fields below. Omit repository, organization and contributor identifiers.
Access to code alone cannot establish sharing permission. One person’s
choice cannot enroll colleagues. Suppress a comparison if attribution
is unclear, including when overlapping work cannot be separated.

An organization must be able to disable participation. A restriction
overrides individual opt-in and must stop collection and pending sends.
It cannot opt anyone in. Before live use, review authorization, attribution
and policy enforcement, including policy changes while offline. Demonstrate
that a blocked report stays blocked on retry and after restart.

This example does not expand pilot eligibility. The existing single-contributor
[local qualification](orklore-producer.md#pilot-decision) and the gates below
remain in force pending separate review.

## Research question

Does changing a repository help coding agents complete comparable work correctly?
A maintainer might split a large root guide into instructions beside the code
they cover. OrkWorks could compare verification outcomes locally before and
after that change. OrkLore would pool those comparisons and report where the
evidence supports the practice, where it suggests harm and where it falls short.

Use the fourteen [readiness concepts](repository-agent-readiness.md) to name
interventions. Keep the existing rubric, manual assessment and history intact.
A score increase, recommendation acceptance or [Taskmaster completion](taskmaster.md)
alone cannot establish effectiveness. Joining never triggers an assessment,
provider request, repository edit or change to signed guidance.

## What the participant chooses

[ADR 0170](../docs/adr/0170-orklore-local-preference.md) proposes remembering
the local choice once per workspace for the same study and scope. Routine
updates and restarts would leave it unchanged. Restoring an older profile
could undo a withdrawal. Resolve this risk in privacy review before live use.
The [current recovery rule](orklore-producer.md#durable-consent-and-recovery)
still applies to real measurements.

Offer one locally rendered invitation during onboarding or the first eligible
upgrade. Give both choices equal prominence, with neither preselected.

> **Help improve how repositories support coding agents?**
>
> OrkWorks can compare verification results before and after you change
> repository instructions. With your permission it will send a summary for
> the current workspace to OrkLore for this study. The report excludes
> code, prompts and repository names. You can use every feature if you decline
> and stop sharing at any time in Settings → Privacy.
>
> [See an example and privacy details] [No thanks] [Review sharing for this workspace]

Name the current workspace in the invitation and confirmation. Open another
workspace to opt it in separately. **Manage sharing** allows review and
withdrawal across participating workspaces without adding any. Show the
study, exact fields, operating legal entity, recipients, retention, risks,
rights and contact details before **Join and share**. Explain automatic
submission 24 hours after both windows have final results. Offer a synthetic
preview before joining and the actual report during that 24-hour period. Require no account.

- Until confirmation, create no study measurements, identifiers or queues and
  make no research requests, including invitation analytics. Store the decision
  locally. Dismissal and refusal leave sharing off and suppress repeat prompts.
  Users may independently open Settings → Privacy later.
- Record affirmative action, time, notice and study versions, selected scope
  and withdrawal locally. Keep repository mappings on device. Bind permission
  to the selected repository. New, replaced or ambiguously matched repositories
  stay off. Exclusion overrides enrollment. Start from consent with no history
  import, including when rejoining.
- Start with personal, single-contributor repositories. Exclude shared,
  employer and client work from the pilot. Stop if eligibility becomes unclear.
  A participant cannot enroll colleagues. Prohibit employee monitoring,
  individual comparisons, advertising, model training and unrelated analytics.
- Offer preview, export, exclude, withdraw and delete in Settings → Privacy.
  Withdrawal must be as easy as joining. A material change to purpose, fields,
  recipients or retention stops affected processing until fresh agreement.
  Persistent cross-report tracking requires a separate proposal and opt-in.

## First study and minimum report

Proposed pilot parameters are testable defaults pending review. Register the
hypothesis, eligibility, windows, exclusions, minimum useful effect, guardrails
and analysis before enrollment. Freeze the definition for the study version.

For `instruction-scoping`, compare the first 28 days of enrolled baseline
with 28 days beginning when the participant confirms the scoped guides are in
use. Exclude any intervening gap. If adoption interrupts baseline, discard the
pair. Count each eligible coding task once in its start window. Require an
unchanged task category, harness, model version and required verification suite
within the pair. Check these locally. Omit pairs with unknown comparability,
overlapping interventions or tasks spanning the change. No parsing of prompts,
terminal output or source for research is permitted.

Use structured task and check results. The first complete required suite
passes only if every required check passes on its first attempt. A known
failure remains a failure after a successful retry. Missing, interrupted or
unlinked results count as unknown. Freeze outcomes seven days after each
window closes. Suppress reports with fewer than 20 known outcomes in either
window. If trustworthy task boundaries or result signals are unavailable,
skip the study for that repository. Do not infer success from a closed session.

Example of the entire analytical payload, using invented counts:

```json
{
  "study": "instruction-scoping-v1",
  "before": {"eligible": 42, "known": 40, "passed_first": 24},
  "after": {"eligible": 44, "known": 40, "passed_first": 30}
}
```

Both ends reject extra fields, unrecognized studies and impossible counts.
Require nonnegative integers with passed_first ≤ known ≤ eligible. Bound
counts and review rare combinations before launch. Exclude free text,
names, paths, content, prompts, commands, commits, secrets, timestamps,
stable user or repository IDs and hashes of those values. Add coarse
repository characteristics only through a separately reviewed study revision.

The example moves from 60% to 75% (+15 percentage points). Coverage falls
from 40/42 to 40/44. Show both. Check sensitivity by counting all unknowns
as failures and then as successes in each window. Flag selective dropout,
changes in task difficulty and unobserved confounding. No conclusion about
all developers follows from volunteers who completed both windows.

Give each pair equal weight. Report the distribution of paired differences,
coverage, sample size in reports, uncertainty and limitations. Reports can
come from the same person. Do not claim independent participants or publish
precision estimates that assume independence without supporting evidence.
Suppress small groups and overlapping breakdowns that reveal contributions.
Predefine a disclosure threshold and test differencing attacks before release.

Label untested practices **hypotheses** and descriptive findings **observed**.
Reserve **validated** for independently reviewed, replicated evidence with
a credible causal comparison and no material guardrail regression. Publish
negative and inconclusive results under the same rules. Keep a versioned
evidence record with methods, scope and review date. Any change to guidance
follows the [existing knowledge review](taskmaster-knowledge.md).

## Withdrawal, erasure and recovery

Treat submissions and transport metadata as potentially personal. Prefer a
single paired report over a stream of events. Avoid a global installation ID.
Prepare a separate receipt before each upload so participants can access, export
and request deletion without an account. Separate rights handling and
consent evidence from analysis. Never log receipt secrets. Provide a way to
save receipts and explain recovery limits before submission. A missing receipt
routes to the operator for proportionate verification without promising lookup
of an unidentifiable report.

Recheck current consent and repository scope at capture, enqueue, dispatch
and retry. On withdrawal or exclusion, stop immediately, cancel pending work,
clear affected local study data and invalidate queued retries across restarts.
Keep rights requests available. Reconcile in-flight deliveries and request
erasure of affected linkable reports, including uncertain deliveries. Show
pending status while offline until the service confirms the outcome. Document
any lawful retention exception. Never treat a timeout as proof of deletion.

Delete expired records from working stores, caches and derived datasets.
Reapply deletions before restored copies can serve data. Explain when a
verified anonymous published statistic can no longer be linked or reversed.
Aggregation alone gives no assurance of anonymity.

## Conditions for a pilot

Follow the [GDPR readiness process](gdpr-readiness.md) and
[processing register review](../privacy/README.md). Block real participation
until the owner and privacy reviewer record the following decisions.

1. Identify the controller, processors and affected people. Review the basis
   for each operation, including consent evidence, rights handling and logs.
   Assess device access under Norwegian law, transfers and subprocessors.
   Prefer EEA hosting. Screen for a DPIA and complete it before processing
   where required. Resolve residual risk and any prior consultation.
2. Approve the hosted boundary, recipient list, consent proof, authenticated
   receipt and recovery design, abuse controls and incident procedure. Set
   enforceable expiry periods for incomplete studies, queues, reports, logs,
   receipts, proof and backups. Review IP handling at every intermediary.
3. Approve the field list, study protocol, disclosure thresholds and notice.
   Include complaint channels, withdrawal effects and retention limits.
   Update the register and recipient assessment before enabling the route.
   Require separate approval for implementation and activation.
4. Verify the named macOS and Windows builds and service with synthetic data.
   Record fresh-install and upgrade traces, outbound destinations and bodies,
   deletion and restore drills, and unresolved gaps. Any failed gate keeps
   research disabled.

Legal review should cover the [GDPR](https://eur-lex.europa.eu/eli/reg/2016/679/oj/eng),
[Datatilsynet guidance on lawful bases](https://www.datatilsynet.no/rettigheter-og-plikter/virksomhetenes-plikter/om-behandlingsgrunnlag/)
and [Nkom guidance on device access](https://nkom.no/informasjonskapsler).

## Acceptance scenarios

| Given | When | Then |
| --- | --- | --- |
| A fresh install or upgrade | The user ignores or declines the invitation and restarts | No study traffic or measurements appear and ordinary features still work |
| Only repository A is enrolled | A and B both complete tasks | Only post-consent eligible tasks in A enter the comparison |
| A report is queued offline | Consent expires or the user excludes A before reconnecting | Restart and retry transmit no report |
| A send races with withdrawal | The service accepted the report but the reply was lost | Reconciliation resolves deletion without a duplicate upload |
| A receipt holder requests erasure | An older backup is restored | The erased contribution stays unavailable |
| A report contains a path or impossible count | Either endpoint validates it | The endpoint rejects it without logging the payload |
| The score rises but checks are missing | OrkLore evaluates the intervention | The pair contributes no unsupported success claim |
