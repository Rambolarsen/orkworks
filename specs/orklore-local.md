# Local measurement and consent for OrkLore

> Historical first-attempt exercise. Follow the [reported workflow outcomes](orklore-research.md#reported-workflow-outcomes)
> for new development. Existing restrictions on live use and runner execution remain in place.

**Proposed design · [#4080](https://github.com/Rambolarsen/orkworks/issues/4080)**

A maintainer wants to know whether moving instructions closer to the code
improved first-pass verification. The [research proposal](orklore-research.md)
defines the question, eligibility, report and privacy gates. This design
defines how to answer it locally for one repository in one study.

The [offline prototype](https://github.com/Rambolarsen/orkworks/blob/695bb70e1608e3dffef5cc231688e9ce5fa122a6/scripts/orklore/README.md) runs on invented records
with a simulated clock. It has no live repository adapter, production
enrollment, telemetry, network client or upload queue. The controls below
describe proposed product behavior. Approval of this design cannot enable it.

## Decisions and boundaries

Use a deterministic calculation over a small set of typed facts. A final
[completion packet](https://github.com/Rambolarsen/orkworks/blob/695bb70e1608e3dffef5cc231688e9ce5fa122a6/apps/desktop/src/api.ts) can describe a verification
result for a revision. It cannot establish the complete required suite, the
first attempt for each check or every eligible task. Reading history would
also cross the consent boundary. Do not reconstruct attempts from commands,
transcripts, terminal output, prompts, source, session status or score history.

For a future integration, the desktop renderer displays a view and requests
actions. Electron main owns the trusted confirmation flow and credentials.
The sidecar owns the authoritative decision, eligibility checks and local
counts. Treat renderer inputs as requests, never as evidence or authority.
Keep independent contracts across the Electron boundary. Follow the revision
checks in [provider controls](gdpr-provider-controls.md) without adding
research to a provider grant. Provider approval, installation, signing in,
reading a report and confirming adoption cannot grant research permission.

## Choices and revocation

The invitation starts off. Dismissal, decline and confirmed participation
all suppress further invitations across upgrades. Persist only a local
prompt decision for dismissal or decline. A failed read leaves sharing off
and suppresses automatic prompting until the user resolves it in Settings.
The invitation and synthetic example need no remote content.

| Action | Required decision | Result |
| --- | --- | --- |
| Review sharing | None | Name the current workspace. Cancel leaves participation unchanged. |
| Join and share | Confirm the exact study, notice, recipient, fields, retention and current eligible repository | Create one grant and start its baseline at confirmation |
| Add a repository | Open that workspace and confirm there | Start only the new baseline |
| Confirm adoption | Current grant and matching repository | Record the transition once. No change to consent |
| Exclude a repository | Always available | Block that repository immediately and erase its study state |
| Withdraw all | Always available, one action | Block all research and erase local measurements and pending reports |
| Rejoin | New explicit confirmation | Start from zero with a new grant generation |

For the future pilot, require an affirmative declaration of personal,
single-contributor use. Reject known shared, employer or client repositories.
Stop on uncertainty. A local repository binding must survive a rename only
when identity is independently established. A path, URL or workspace label
alone cannot establish it. Never inherit permission through a clone, fork,
new worktree or newly discovered workspace. Until reliable binding and
eligibility can be established, keep the repository ineligible.

Bind every confirmation to the exact reviewed selection and disclosure
revision. Recheck both at commit. A stale dialog must reopen for review.
Store the affirmative action, local binding, time, notice and study versions,
scope and generation separately from measurements. Reject stale positive
actions. A stale withdrawal must still block collection and refresh the view.
A material disclosure change invalidates affected grants before further use.

Serialize decisions and measurement commits for each repository. A global
stop takes precedence. Check the current grant and generation before reading
any research fact and again when committing counts, previewing or exporting.
Withdrawal first closes admission and invalidates outstanding work, then
purges the affected data. Do not report success until the block is durable.
On a failed write, stop work, show recovery required and forbid restart from
a possibly stale grant. A future implementation must demonstrate durable
revocation across crashes, unavailable storage and restored copies before
it can accept real grants. Restoring a backup cannot silently restore consent.

Preserve only separately justified evidence of consent and withdrawal and
the ability to exercise rights over prior submissions. Keep rights export
and deletion available after withdrawal. The parent proposal governs lost
acknowledgements and erasure. The local prototype has no prior submissions.

## Evidence needed for a comparison

Supply the following facts from synthetic fixtures. The labels below are
local concepts, not a wire format. Never pass arbitrary event bodies to
the calculator.

| Fact | Minimum information | If absent or inconsistent |
| --- | --- | --- |
| Study | Current generation, clock, baseline start and confirmed adoption time | No comparison |
| Eligibility | Task category, harness, model version, required suite definition and absence of competing interventions | Suppress pair on unknown or changed conditions |
| Task | Unique local task key, start, end or active state, applicable revision and repository binding | Suppress pair if boundaries or attribution cannot be trusted |
| Check | Task key, suite check key, applicable revision, attempt number, result and observation time | Missing or unlinked outcome stays unknown |
| Coverage | Evidence that all eligible starts and first attempts can be distinguished from retries | Skip repository if the source cannot establish this capability |

The suite is nonempty and fixed before baseline. Include every eligible
start, even a task with no check result. A retry, resumed session or
second observer does not create another task. A new revision cannot erase
an earlier failure. Match each check to the task revision it actually
verified. Deduplicate identical observations. Conflicting facts about a
first attempt leave that task unknown. A missing result for a known task
differs from losing the ability to enumerate tasks at all.

## Calculation and timing

Use elapsed 24-hour days and half-open windows. Let S be confirmation time
and A the time the participant confirms the guides took effect. Reject
backdating. Discard a pair if the participant reports an earlier unrecorded
change or if adoption occurs during baseline.

1. Baseline covers [S, S + 28 days). Wait for adoption without accumulating
   gap tasks. Follow-up covers [A, A + 28 days). At the exact boundary a
   start belongs only to the new window. Suppress the pair if an eligible
   task spans adoption. Check for active tasks at adoption, including tasks
   started in the gap. A task ending exactly at adoption does not span it.
2. Freeze each window seven days after its end. Admit results received before
   its freeze, never after or at it. A late result cannot rewrite a frozen
   count. If follow-up begins before baseline freezes, keep
   results assigned by task start. Later discovery of invalid eligibility suppresses the pair.
   Untrusted time, a clock rollback or an unexplained observation gap blocks
   the comparison. Never fill a gap by replaying pre-consent history.
3. For each eligible task, consider attempt one of each required check.
   Count a known failure if any trustworthy first attempt failed. Otherwise
   count a pass only if all first attempts passed. Missing, interrupted or
   unlinked evidence without a known failure leaves an unknown. Conflicting
   first-attempt facts take precedence over classification. Ignore optional
   checks and subsequent attempts.
4. Count eligible starts, known outcomes and first passes separately per
   window. Require at least 20 known outcomes in each. Validate the six
   counts against the [minimum report](orklore-research.md#first-study-and-minimum-report).
   Render rates and coverage locally. The 24-hour preview starts only when
   both windows are frozen and the report is available. If permission lapses,
   discard the preview. In the prototype the timer ends without any send.

Retain only the minimum facts needed to deduplicate, check overlap and
calculate counts. Drop per-task details at freeze, retaining only an active
task marker if needed to detect overlap until adoption. Delete that marker
when the task ends or the pair is discarded. Keep local reasons for a
suppressed comparison free of repository names and task details. Set finite
expiry for incomplete pairs and previews before any persistent pilot.

## Worked synthetic case

Set S to day 0 and A to day 35. The baseline freezes at day 35 and follow-up
at day 70. All tasks below finish within their assigned window. Each row
represents distinct tasks with two required checks. A duplicated delivery
of a result changes no count.

| First attempts and later events | Before | After | Classification |
| --- | ---: | ---: | --- |
| Both pass | 24 | 30 | Pass |
| One fails, then passes on retry | 10 | 6 | Fail |
| One fails, other missing | 6 | 4 | Fail |
| One passes, other interrupted | 1 | 2 | Unknown |
| No linked results before freeze | 1 | 2 | Unknown |

The preview shows **24 of 40 known tasks passed before (60%) and 30 of
40 after (75%)**. Coverage fell from 40/42 to 40/44. Counting all unknowns
as failures or successes bounds the before rate at 57.1–61.9% and the after
rate at 68.2–77.3%. The observed change is +15 percentage points. Task
difficulty and selection can still explain differences. The example cannot
establish causation or change the readiness score.

## Synthetic acceptance checks

| Given | When | Expected result |
| --- | --- | --- |
| Decline followed by upgrade | A task starts | No prompt, study read, measurement or request |
| A selected, B excluded | A delayed B result arrives | No B state is created |
| Two open confirmation views | One withdraws before the other confirms | The old view cannot reactivate sharing |
| A task began before S | It finishes after S | No baseline entry |
| A equals day 35 | Tasks start at days 28, 35 and 63 | Only day 35 enters follow-up |
| A task from the gap is active at adoption | The task finishes later | Suppress the pair |
| A first result arrives exactly at freeze | A retry passed earlier | The first result is excluded and the retry cannot prove success |
| 19 known and 50 unknown before | 40 known after | No report |
| The enrolled model version changes | All checks pass | No report |
| A preview is open | Withdrawal races a calculation and restart | No preview, restored grant or stale commit |
| The prototype reaches day 71 | The preview expires | Zero network calls and no queued upload |

## Decisions before implementation

The [evidence source proposal](orklore-evidence.md) describes how a future
workflow could supply these facts and when it must withhold a comparison.

Before any live adapter, identify
an authoritative source for each fact, design durable revocation and local
identity, and record the architecture and recovery decisions. Require the
[privacy and pilot gates](orklore-research.md#conditions-for-a-pilot) before
real participation. A passing fixture proves arithmetic and state transitions
only. It provides no evidence of consent enforcement in an installer.
