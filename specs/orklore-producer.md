# First local verification producer for OrkLore

**Proposed for review in [#4114](https://github.com/Rambolarsen/orkworks/issues/4114).**
This is a design for a future local pilot. No producer, runner, consent store
or deployment is approved here. Keep all qualification synthetic until the
[research gates](orklore-research.md#conditions-for-a-pilot) are satisfied.

[Proposed ADR 0167](../docs/adr/0167-orklore-local-authority.md) describes
who can authorize observation, how to recover after withdrawal and what
the independent runner must prove before any live study.

## Pilot decision

Start with one personal, single-contributor repository, one selected checkout,
one coding harness and model version, and one fixed verification suite per
enrollment. Measure whether the first submitted candidate passes that suite
before and after the participant adopts scoped instructions. Count only tasks
explicitly started through the designated workflow. Report the number of
starts, the number with known outcomes and the number that passed first time
for each window. Show coverage beside the rates.

For the first qualification target, use a Python bug-fix workflow with one
predeclared unit-test suite. A participant already runs that suite through
an independently installed local verification runner. The runner must expose
structured execution evidence and isolate the candidate from its control
channel. No existing runner has been qualified. Repositories without such a
runner stay ineligible. Test the design first with an invented repository,
a fixed test manifest and a simulated runner.

This measures performance on submitted work in that workflow. Participants
choose which tasks to start there and may check work privately before
submission. Publish those limitations with any analysis. A passing suite
does not prove correctness or establish the effect of instructions by itself.

## What the participant controls

Use a separate **Local study** choice in Settings → Privacy. Keep it off on
install and upgrade. Explain the study duration, measured facts, local limits,
exclusions and withdrawal before selecting a repository. Require the personal
use declaration and explicit confirmation of the exact selection. Show the
following text for the proposed local stage.

> **Compare verification results on this device?**
>
> Count tasks you start in this study and record whether their first submitted
> changes pass the selected checks. Results stay on this device. You run your
> checks as usual. You can stop and delete the study in Settings → Privacy.
>
> [Review local data] [No thanks] [Start local study]

The user can decline and keep every ordinary feature. Do not prompt again
after dismissal or refusal. Never use the hosted **Join and share** disclosure
for this local purpose. No account, automatic submission, network request,
upload queue or server receipt exists in this stage. A later hosted study
requires its own disclosure, approval and new enrollment without backfill.
The [existing grant rules](orklore-local.md#choices-and-revocation) apply
to repository scope, rejoining, disclosure changes, exclusion and withdrawal.

## Where the evidence comes from

Use a sidecar observer beside the existing session admission path. Keep
verification execution in the participant's runner. Research cannot start
a process, submit a candidate, change the suite, install hooks or grant a
provider access. No command input field or general command endpoint is needed.

The following distinctions come from source at
[ee925c4d](https://github.com/Rambolarsen/orkworks/tree/ee925c4d4226b3b58f928ab721477fe0095ea94b).

| Existing component | Proposed use and limit |
| --- | --- |
| [Session application](https://github.com/Rambolarsen/orkworks/blob/ee925c4d4226b3b58f928ab721477fe0095ea94b/crates/orkworksd/src/session_application.rs) | Observe successful admission before runtime startup. Creation and resume alone cannot identify a logical task. Add a separate local task binding for the designated workflow. |
| [Completion packet](https://github.com/Rambolarsen/orkworks/blob/ee925c4d4226b3b58f928ab721477fe0095ea94b/crates/orkworksd/src/taskmaster/completion.rs) | Keep existing recommendation evidence separate. A supplied result with a matching revision does not establish first execution. |
| [Repository verification script](https://github.com/Rambolarsen/orkworks/blob/ee925c4d4226b3b58f928ab721477fe0095ea94b/scripts/verify-repo.sh) | Its selected commands illustrate different checks. Mutable inputs, conditional selection and console output make it unsuitable as the authority for this pilot. |
| [Provider authority](https://github.com/Rambolarsen/orkworks/blob/ee925c4d4226b3b58f928ab721477fe0095ea94b/crates/orkworksd/src/privacy_authority.rs) | Reuse the [durable denial principles](gdpr-provider-controls.md#revocation-concurrency-and-recovery). Research requires a separate purpose, store and decision. |

### Task admission

1. Electron main confirms a reviewed choice against the current sidecar
   revision. The renderer may request the action and display the result.
   A renderer message, agent assertion or session bearer alone cannot
   authorize research. Establish the repository and checkout using verified
   local identities independent of path, branch, URL and display name.
2. The user explicitly starts a study task through ordinary session creation.
   Bind a new local task key to the accepted launch exactly once. A rejected
   launch contributes nothing. A cancellation or startup failure after
   admission remains a start, even without a submission. Keep the task
   through an explicit resume or handoff. Never derive it from prompt text.
3. Allow only one active study task in the selected checkout. End it through
   an explicit finish or abandonment action. In an existing eligible session,
   **Start another study task** must pass the same admission checks and issue
   a fresh key without launching a session. Deduplicate retries of either
   action using a local request identity tied to the current grant. A task
   cannot join retrospectively. Other work can proceed outside the study.
   If concurrent work makes attribution ambiguous, suppress the pair. Never infer task end from idle
   time, terminal exit or a closed window.
4. Serialize admission, end and adoption decisions. Require proof of a clear
   adoption boundary, including active work from the gap or preceding consent.
   Record only the overlap decision for that other work. Never read history
   to reconstruct it. If the boundary cannot be established, withhold the pair.

Keep the normal launch independent of research availability. A failure to
reserve an eligible admission must invalidate the comparison even when normal
work succeeds. Require a durable indication that an observation interval is
open before any eligible work can proceed under that interval. Close it only
after the launcher's independent admission totals and the observer's records
agree. A crash, storage fault or skipped admission cannot silently close it.

### Runner and candidate

The participant submits through the runner's existing interface. A trusted
local integration must bind the submission to the active task, checkout,
study generation and reviewed runner instance before dispatch. Reject ambient
workspace matches. Do not pass credentials through the terminal, repository,
environment inherited by test processes or ordinary session metadata.

Require a protected local channel with independently verified peer identity,
a fresh connection bound to the current grant and strict event types and size
limits. Reject stale connections, unrecognized versions and messages from
candidate processes. A loopback address or a path to a binary alone cannot
establish authority. If supported platforms cannot separate the runner from
the code being tested, the pilot stays unavailable there.

Acceptance is the point at which the runner takes responsibility for a
verification request. Record the ordered submission at that point, before
snapshot preparation or dispatch. A failed snapshot leaves the first
submission unbound and its outcome unknown. A later success cannot replace
it. If the acceptance record is lost, suppress the pair. The synthetic
adapter now exercises an accepted but unbound submission and rejects any
reservation against it. This exercise supplies no live runner authority.

The runner must freeze its first submission in a read-only snapshot with
the exact test manifest, dependencies, interpreter and runner version.
Use an opaque local reference. OrkWorks must never inspect source to infer
a snapshot. Isolate writable test output and exclude candidate-controlled
configuration that could alter the suite or falsify results. A changed suite,
hidden retry policy, unverified model version or uncertain input identity
invalidates the comparison.

Record a reservation before each required check runs. Observe completion
outside the candidate process. Only a positively identified test failure
counts as failure. Setup failures, skips, timeouts and crashes stay unknown
unless another required first check failed. Reject an empty test run as
success. A result printed by candidate code carries no authority. If the
runner cannot prove the declared tests ran, do not count a pass.

Reconcile the four [evidence sequences](orklore-evidence.md#one-task-from-admission-to-freeze)
at each freeze. Preserve the first submission even if no check ran. A retry
or new candidate cannot erase a failure. A known reservation with no terminal
outcome is different from a terminal event the observer lost. The latter
invalidates the pair. When the runner is unavailable, ordinary verification
continues under its existing permissions.

## Durable consent and recovery

One sidecar authority serializes all study decisions across local instances.
Use private, bounded storage outside the repository and independent of
session history, provider grants, settings backups and the database used
for ordinary sessions. Store the purpose, disclosure and study versions,
binding, reviewed profile, decision time, expiry, unique generation and
revocation state. Store observations separately under that generation.

- **Grant.** Recheck the reviewed selection, personal declaration, eligibility
  and expected revision under exclusive ownership. Publish a durable pending
  marker, then the new decision, then a matching completion marker. Only a
  complete matching pair may authorize a current process. Never reuse a
  generation after deletion. No capture before confirmation completes.
- **Use.** Check current authority before receiving research facts and again
  before committing, calculating, previewing or exporting a study report. Bind every operation
  to the original generation. Keep only local task and candidate references,
  ordered positions, coarse study-relative times and fixed outcome categories.
  Never store commands, logs, paths, prompts, source, raw output or stable
  cross-study identities in study records.
- **Stop.** Withdrawal takes precedence over stale views. Block new work
  immediately in all instances, close the observer channel and invalidate
  queued operations. Serialize the durable denial against admission. Purge
  measurements, derived previews and temporary copies. Distinguish a saved
  denial from completed erasure. Show pending cleanup until verified. Neither
  withdrawal nor erasure cancels the participant's running checks.
- **Write failure.** On an unavailable store, leave the running authority
  blocked, report that durable denial is unconfirmed and offer retry. Never
  fall back to cached permission. If any process can continue capturing after
  denial fails, that configuration cannot qualify.
- **Restart.** Start closed even with an apparently valid grant. Require
  explicit local confirmation to continue and independent proof of unchanged
  authority, uninterrupted producer coverage and current bindings. If any
  proof is unavailable, discard the pair. A supported restore, import or reset
  invalidates all prior authority before reading observations. Missing,
  malformed, conflicting or pending state permits only denial and recovery.
  Recover to empty, never to an earlier grant.

A whole-profile rollback could restore both the decision and its marker.
Neither can prove freshness alone. Require an independently protected
freshness record outside that rollback boundary before allowing continuation.
Until it is qualified, treat a restart as ending the pair and require fresh
enrollment. Never claim to erase external copies outside operator control.

## Proposed storage limits

Keep the [existing windows and minimum counts](orklore-local.md#calculation-and-timing).
Allow up to seven days after baseline closes to confirm adoption. At the
latest this gives 28 days of baseline, seven days of gap, 28 days of follow-up
and seven days to freeze. End collection by day 70. Expire the local preview
24 hours after it becomes available and no later than day 71. Never send it.
These limits are proposed for review, not shipped defaults.

Measure days as elapsed 24-hour intervals from confirmation. Accept adoption
exactly at day 35. If it is still missing after that deadline, discard the pair.
At final freeze, immediately discard any pair with fewer than 20 known outcomes in
either window or no valid preview. Purge all incomplete pairs by day 70.
On expiry delete preview data and remaining counts, including cached copies.

Delete per-task details at each freeze after reconciliation. Keep only the
minimum active marker needed to decide overlap until adoption. Purge abandoned
or invalid comparisons immediately. Enforce expiry before any read on restart
and retry interrupted deletion before another enrollment. Document and
approve any separate retention of consent proof before activation.

Keep a separate local rights action available after withdrawal. Verify the
local owner independently of study permission. Allow inspection, export and
deletion requests for remaining records, including retained consent and
withdrawal evidence. Explain any justified retention exception. This action
cannot restart recording, reconstruct a purged report or issue a grant.
Disclose that user-controlled exports remain outside the app's deletion boundary.

## Qualification and release decision

Use disposable fixtures on both macOS and Windows. Require the following
outcomes in addition to the [adapter cases](orklore-evidence.md#synthetic-qualification-before-a-live-adapter).

| Given | When | Required outcome |
| --- | --- | --- |
| A fresh install, upgrade or declined invitation | Ordinary work runs | No study subscription, measurements, runner launch or research traffic |
| A permitted study launch | The client disconnects after admission and retries | Exactly one eligible start, even if no candidate appears |
| A task ends and another starts in the same session | The second start is retried | Two distinct starts in total |
| A first request is accepted but snapshot preparation fails | A later candidate passes | Unknown first outcome, or no comparison if the acceptance record was lost |
| A second checkout or replacement repository | A matching name or path appears | No inherited grant |
| An untrusted test process | It emits a pass or imitates a producer | No accepted result or disclosure of authority |
| A changed snapshot or empty suite | The process exits successfully | No credited pass |
| Two app instances and a live check | One withdraws while the other commits | No stale write or preview, and ordinary checks keep running |
| A crash at each publication step or a failed denial write | The app restarts | No automatic capture, explicit recovery and no resurrection by backup |
| One window has 19 known outcomes | The final freeze occurs | No preview and no remaining pair data |
| The participant has withdrawn | They request a copy of retained consent evidence | Rights access works without activating research |
| An interrupted purge or an expired study | The app reopens offline | No readable expired report and no automatic re-enrollment |

Before implementation, approve this scope, the separate local notice and
retention limits. Record the architecture decision, concrete runner and
platform trust model, storage and recovery design, and implementation plan.
Before any real participant use, complete the privacy register, recipient and
risk review, deletion drills and build-specific evidence required by the
[GDPR readiness specification](gdpr-readiness.md). A later hosted transfer
remains a separate decision. Failure of any gate leaves collection disabled.
