---
type: "User Guide"
title: "Turn workflow friction into a next step"
description: "User guide to turn workflow friction into a next step in OrkWorks."
tags: ["orkworks", "user-guide"]
---

# Turn workflow friction into a next step

Taskmaster looks across recorded workflow observations and suggests
improvements to the way you work. For example, repeated missing context may
lead to a suggestion to improve repository instructions.

In current source builds, **Recommendations** is workspace-scoped and remains
reachable from the sidebar and its keyboard shortcut whenever a workspace is
open—even when no session or only a generic shell session is selected—without
selecting or starting a session. It opens in the main view at every window
width. Use the back arrow beside **Recommendations** or press Escape within
the page to return to Terminal, Review, or New session. The toolbar stays on
one row. Hover over the heading to see the full workspace path. In narrow
windows, scroll the toolbar horizontally or press Tab to reach more controls.
Selecting a session opens its terminal. Sessions keeps its normal responsive
placement. Published installers may still show Recommendations in the inspector
or hide it when no coding-tool session is selected.

Current source builds use a single Brain analysis flow on the **Recommendations**
page: choose **Analyze repo** to inspect the workspace read-only with Codex or
Claude Code, score the repository across the 14 Brain readiness concepts, and
generate concrete improvement cards in the **Analysis** tab alongside Peon's
session-driven **Observations** tab and **History**. Published installers may
still show the earlier multi-option assessment menus.

In current source builds, recommendation cards start collapsed. Scan the title,
impact, confidence, status and any reported benefit; warnings stay visible.
Choose **Show details** on a card to inspect its evidence, proposed change and
available actions. Opening details is read-only. Only one card expands at a time,
and its expansion is remembered while navigating within the current workspace.

The expanded card distinguishes recorded observations, repository snapshots and
Brain guidance from the proposed change and its verification instructions.
Missing or redacted sources remain clearly identified. When advice returns
after dismissal, the earlier recommendation and available qualifying evidence
explain the recorded lineage. Review the action explanation before choosing
**Fix with AI**, **Investigate with AI**, **Run cleanup**, or **Dismiss**.

In current source builds, completed cards in **History** distinguish recorded
completion from verification and measured benefit. Expand a card to see its
record update time, available handling-session link and recorded packet checks
for the captured snapshot. Completion-report text belongs to the handling
session’s retained Activity checkpoints. In source builds with indirect
completion support, an agent can record independently verified ordinary work
without sending a new Fix with AI prompt; this remains an agent report, not
user approval or proof of independent review. A completed cleanup does not state
which originally flagged entries were applied or skipped. Later recurrence and
readiness changes are not automatically attributed to a completion. In current
source builds, a later recommendation in the same observation family can show
**Retained evidence dated after recorded completion** in its expanded lineage.
That comparison counts only the later-dated observations retained in that card;
it is not proof of when friction occurred, that the improvement failed, or that
no other observations exist. If the comparison is unavailable, the panel does
not report zero recurrence or success.

The compact **Agent readiness** summary shows the latest saved assessment, its
date, coverage and whether inputs changed. **View report** opens ratings,
evidence, confidence and model limits; **History** opens saved assessments and
comparison controls. Opening a report or history never starts an assessment.
In current source, expand **Individual scores** to see exact links from each
readiness capability to the recommendations loaded in the selected lifecycle
view. Open a linked card to inspect it without running analysis or approving
work. A card's **View saved assessment** opens the exact retained source if
available. Lack of a link is not proof that an improvement is absent, and a
proposed change does not predict a score increase.

The **••• Recommendation maintenance** menu contains **Check recommendation
backlog**, **Refresh list**, and **Taskmaster settings**. Backlog checking looks
for outdated or duplicate recommendations and proposes cleanup for your review;
it never silently dismisses them. Refresh list loads saved results without
starting analysis. Older installers may retain the previous layout and labels:
Assess and suggest, Assess workflow, Assess readiness, Analyze now and Run audit.

## Two kinds of recommendations

Recommendations from either pipeline carry an origin badge (anything with an
unrecognized history shows none), and the Recommendations panel header has an
All · Analysis · Observations · Cleanup filter so you can focus on one kind at
a time.

- **Analysis** — recommendations produced by the Brain's model analysis,
  which looks for missing agentic-workflow capabilities by comparing your
  setup against signed reference knowledge, repository facts, and current
  best practices — sometimes grounded in repository facts alone, without
  any recorded session observation. The Analysis badge also covers
  model-assisted rollups that group several similar recommendations into
  one card; such a rollup draws on observed friction rather than purely on
  best practices. These appear from the Background discovery poll or when
  you press **Run discovery** — either way they are the same kind of
  recommendation.
- **Observations** — recommendations built deterministically from problems
  actually observed in your sessions: friction that coding agents or Peon
  recorded while work was happening, such as repeated obstacles or
  workarounds.
- **Cleanup** — maintenance proposals Taskmaster generates about its own
  backlog. A Cleanup card lists its observation-based recommendations that
  no longer qualify for their evidence (too little support, probable noise,
  stale, or duplicates), so you can dismiss several stale cards at once with
  **Run cleanup**.
  Nothing is dismissed until you approve the card.

  If a later audit finds that every recommendation is healthy, it retires the
  older cleanup proposal without dismissing its listed recommendations.

In current source builds, use **Problem area** alongside the origin filter to
find cards about agent instructions, skills and workflow, verification and
testing, context and documentation, configuration and tooling, or backlog
maintenance. The counts reflect the selected origin. **Group by area** organizes
the visible list without duplicating cards; a recommendation spanning several
areas appears under **Multiple areas** and matches each relevant area filter.
**Other / unknown** means the existing structured metadata does not establish
an area. These labels describe the reported target and observation types, not
proven root causes. Linked and blocking recommendations remain visible even
when they do not match. **Clear filters** restores all origins and areas.
Older installers may not have these controls.

Current source builds also separate **To review**, **In progress**, **Needs
attention**, and **History**. In progress means the record is accepted or
executing, not that OrkWorks proved a coding tool is running. Failed records
need attention; completed, dismissed, superseded, and expired records appear
in History. History loads up to 50 of the most recent accessible records;
the loaded/total notice explains when older records are not loaded, and the
origin and area counts apply to the loaded cards. Missing or inaccessible
records are not reported as zero history. During a same-view background
refresh, counts are labelled as last loaded rather than current. Protected
card details and actions wait for revalidation. Selecting a view or a known
handling/source session does not start an assessment or resume work.
Older sidecars may only support the existing actionable list.

In current source builds, **Best next improvement** may highlight one matching
proposed improvement in To review, using the recorded impact, confidence, and
available observation reports or repository snapshots. An observation-only tie
may be broken by supported recorded recurrence. Equal or insufficient evidence
means no highlight; sensitive, blocked, cleanup and completion-packet decisions
remain in the ordinary inbox. The suggestion is for review, not proof of
comparative benefit or successful checks. **Review details** opens the existing
card; approval and all other recommendations remain unchanged. The highlight is
not shown while a current inbox read is pending or unavailable, or on older
sidecars without lifecycle views.

In current source builds, the compact Taskmaster status area distinguishes
recorded discovery, workflow review, readiness and improvement investigation
states. Expand discovery or workflow review details to inspect the saved result;
readiness score, reports and history remain separate. A loaded empty inbox does
not mean a failed or incomplete assessment produced no proposal. Loading,
partial evidence, unavailable prerequisites, cached outcomes and explicit
failures are labeled according to the available status. Taskmaster settings and
refresh controls do not start analysis. Disabled background discovery alone
still permits the separately governed manual modes. When advice blocks another
request, **Review blocking recommendation** opens its exact visible card without
approving it.

Analysis recommendations judge what your workflow is missing; Observations
recommendations target what already went wrong (and an Analysis rollup may
bundle both angles). Both are suggestions you review and act on yourself.

Current source builds require at least two confidence-qualified reports from
the last fourteen days when creating a new observation recommendation. Existing
cards and their historical evidence are preserved; nothing is automatically
dismissed. Ordinary **Run discovery** uses up to sixteen recent textual reports
and rejects a result if that selected input changes before it can be applied.
A recent report still needs your judgment: its wording does not prove the
problem remains unresolved. Older installers may retain the earlier selection
behavior.

## Stored provider authorizations

In current source builds, **Settings → Model providers → Workspace permissions**
shows Peon, Taskmaster on request and automatic Taskmaster separately.
While Taskmaster refreshes permissions in the background, **Last checked**
shows the time and results of the previous check for this workspace, when
available. Wait for the refresh to finish to see current permissions.
OrkWorks checks permissions independently before sending data.
**Approval needed** means there is no permission for this workspace and use.
**Review changed setup** means a permission exists but no longer matches.
A tool update can cause this even if the model name stays the same. If the
check is unavailable, refresh and follow the setup or recovery message.

Review and confirm only the uses you want. Changes apply immediately,
independently of **Save recommendation settings**. Expand **What data can be
sent?** for a preview. Expand **Stored provider authorizations across all
workspaces** to inspect and revoke saved grants, including older setups.
Revocation blocks future sends and discards pending results. It cannot recall
data already sent. Older installers may have different controls.

## Model choices and analysis status

In current source builds, **Settings → Recommendations** keeps configuration
separate for [automatic knowledge updates](taskmaster-knowledge.md) and
Brain analysis. The latter has an opt-in **Run Brain analysis automatically in the background** toggle
(default off), provider selection (**Codex** or **Claude Code**), model dropdown
with editable model ID (Codex loads live suggestions with **Refresh model
suggestions**), and optional reasoning effort. Changes wait for **Save
recommendation settings**. Older installers may require manual refresh.

Current source builds show a discovered model's display name alongside its ID
when they differ. Selecting that suggestion saves the ID. A custom entry is
saved literally and marked unverified by the current suggestions; display names
are not automatically converted into IDs. Provider readiness and model discovery
do not establish that a model has successfully run. If failure details report a
model or request validation error, refresh suggestions, check the exact ID,
provider login and reasoning effort, save any changes, then retry analysis. The
error alone does not establish which setting caused it. Older installers may not
show these distinctions.

Taskmaster shows analysis activity separately from provider readiness. The
Settings page and Recommendations panel report when an analysis is queued or
running, and its latest success, failure, or interruption. A failure includes
the provider/model and a short error summary, so you can distinguish a failed
analysis from a provider that is simply not configured. Current source builds
report recognized unsupported-model CLI responses as model failures without
exposing raw provider output.
New successful analyses also report how many recommendations were created or
suppressed as duplicates. A confirmed cache hit reports unchanged inputs and
keeps the previous analysis result. A successful run with no new proposals is
a valid outcome; older saved results without counts remain generic success.

If the model's rollup grouping could not be used, the analysis still succeeds
with your individual recommendations and the status reads `Rollups degraded`
followed by a short reason code.

A rollup card also shows a proposed change: the model's suggested edit or new
file targets and how to verify the change. It is a suggestion for the
receiving session to check, not evidence; paths that look sensitive are
flagged.

**Upgrade cost:** Moving from a build with the earlier rollup prompt changes
the rollup evaluation cache key. Each affected workspace may need a one-time
re-evaluation on its next eligible analysis, using your configured Taskmaster
provider; a metered provider may charge for that run. Automatic analyses still
count against the daily allowance.

## Assess one next improvement

Current source builds offer **Review workflow** and **Run discovery** in the
**Other assessment options** dropdown beside **Find next improvement**.
Review workflow uses
your selected Taskmaster model, current context settings, and signed assessment
guidance to assess one next workflow improvement. Its report explains the
observed state and presents one grounded proposal or a reason why the supplied
evidence does not justify a proposal. It starts with current instructions,
manifests, workflow guidance and CI, then may select one bounded set of related
permitted files before judging the candidate. It makes at most two calls through
the same selected model, without retries. Progress shows discovery, reading
evidence and assessment. Workflow-context access supplies workflow files;
source-code access also permits related code and tests. Observation-only access
cannot supply the repository facts this action requires.

The report shows cited repository excerpts, Brain page provenance, and checks
that remain unverified. Bounded excerpts establish what was supplied; omitted
files remain unknown. A reused report is labeled explicitly. Review workflow
works with Background discovery off and does not spend its daily allowance or
cooldown. An active Brain recommendation must be handled first. **Retry workflow review**
starts a fresh attempt after interruption; discovery is never replayed after
restart, and a live run is not started twice.

A proposed improvement uses the existing recommendation card and **Fix with AI**
action. Assessment itself does not edit files, run repository checks, or start a
session. Changed inputs hide an old report and prevent stale recommendations
from being handed off; reducing context access redacts saved assessment evidence
and generated text, including dismissed or completed recommendations.

## Inspect before acting

A workflow-improvement card includes the proposed change, its target, and
supporting observations. Read that evidence before deciding whether the
suggestion is useful. Observations can come from coding agents or Peon;
their confidence is evidence to weigh, not a guarantee.

- **Dismiss** declines the suggestion.
- **Fix with AI** opens a confirmation modal with a **Target session** picker
  listing the workspace's live coding-tool sessions (defaulting to the currently
  selected session when it is a live coding-tool session, and requiring an
  explicit choice when no session, a stopped session, or a generic shell is
  selected). Confirming sends a scoped fix prompt only to the exact live session
  you chose. It is disabled when no live coding-tool session exists in the
  workspace. Older published installers may send only to the currently active
  session without a picker.
- **Draft in New session…** (in current source builds, for eligible ordinary
  unbound recommendations—not packet-backed proposals) opens the ordinary **New
  session** composer prefilled with the recommendation prompt and optional
  suggested coding tool/model when available and enabled in the workspace. It
  keeps the location defaulted to **Current workspace**, never accepts the
  recommendation or starts a session automatically, and requires your explicit
  **Start**.
- **Run discovery** asks the Brain to look for an improvement on demand when a
  supported Taskmaster model and verified signed knowledge are available.
  Current source builds include an eligible offline starter. If an improvement
  is already proposed or being implemented, Taskmaster asks you to handle that
  recommendation first. It works even when automatic Background discovery is
  off, and manual analyses are not limited by the daily analysis allowance —
  that limit governs automatic Background discovery only.

If a saved analysis attempt remains queued or running, **Retry discovery** asks
the app to recover its status and try again. A live run is not started twice.
A skipped request keeps the previous actual analysis outcome.

This action does not start a new session. The coding agent in your selected
session carries out the work under your repository’s normal instructions.
Taskmaster does not merge changes or accept work on your behalf.

## Current scope and future direction

The current workflow-improvement surface is one part of the broader
[Taskmaster design](/specs/taskmaster). That specification also describes
review and verification chains and approved session transitions. Treat it
as design scope, not a checklist of features available in an installer.

## Agent-readiness score and history

Current source offers **Check agent readiness** in Recommendations’ **Other
assessment options** dropdown. It assesses only
the selected workspace and shows an overall score out of 100, with fourteen
individual 0–4 maturity ratings, confidence, saved evidence and suggested next
improvements. Run it manually after repository changes to compare assessments.
The overall score weights every area equally; a partially assessed repository
shows coverage and individual ratings without an overall number.

Each completed result retains its date, commit/worktree state and evaluation
conditions. Select an older assessment or a comparison baseline in history.
Deltas appear only for full assessments with comparable rubric, model and access
conditions. An unchanged-input rerun is a new model judgment; a higher score does
not prove that one particular fix caused the improvement. Saved evidence is a
historical excerpt, not a claim that current tests passed. The action itself
does not execute repository commands.

History retains up to 100 snapshots locally for this canonical workspace. Failed
attempts preserve previous results; repository changes mark the last assessment
for a rerun. Reducing Taskmaster context access redacts affected historical scores
and evidence, and expanding access again does not restore them.

Current source reports the failed stage and a safe reason when a readiness
attempt cannot finish, such as a model timeout, invalid response, changed inputs,
or unavailable history storage. Older attempts with only a generic failure code
remain generic. Input changes interrupt an attempt; they do not replace a saved
score. Workflow assessments likewise retain safe provider and validation reasons
without exposing raw provider output.

This feature requires complete verified signed Brain rubric guidance and an
available configured Taskmaster model. Signed publication and the generated
starter are verified. The [earlier qualified fixture configuration](../validation/repository-readiness-runtime.md#collector-3-prompt-v2-calibration-1097)
used native Codex **GPT-6.1-Sol with low reasoning effort**, collector 3,
readiness prompt v2 and the reviewed brain-3 rubric/guidance. Ratings can vary on
unchanged evidence; that qualification does not establish accuracy for every
repository. Current source uses collector 4 and readiness prompt v5, which have
no retained qualification, including for GPT-6.1-Sol low. The model-profile note
labels this configuration as unqualified; GPT-6-Luna medium is labeled as having
failed retained qualification. Treat current ratings as evidence-limited
estimates. The original collector-2/prompt-v1 qualification remains separate;
collector-3/prompt-v1 is also unqualified. Select the desired model in Taskmaster settings, which are shared
with other Taskmaster analysis. The feature does not change your model selection.
Source validation does not establish availability in an existing installer. Existing **Review workflow** continues
to suggest one bounded improvement separately.


### Get a concrete next step after scoring

Current source adds **Find next improvement** as the primary readiness action. It
first saves the score, then asks the existing workflow assessment for one
improvement supported by current repository evidence and signed Brain guidance.
The combined action can make up to four model calls with your configured
Taskmaster model. **Check agent readiness** remains available for scoring alone.

The result shows a recommendation, an existing active recommendation, or a reason
why no supported change was identified. Review a recommendation before choosing
**Fix with AI**. A low score may reflect missing evidence rather than a defect;
it does not require a recommendation. If finding a suggestion fails or is
interrupted, the saved score remains available. Changes of workspace, evidence
or Taskmaster configuration interrupt the continuation instead of carrying it
into another workspace or model selection.

**What to improve next** exposes the lowest-rated or unassessed areas and their
evidence limits beside the score. These are investigation needs, not confirmed
fixes. The model-profile note describes retained qualification limits; OrkWorks
does not change your model automatically. Historical assessments keep their own
model and evidence identity. Source delivery does not establish availability in
your installed release.
