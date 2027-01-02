# Evidence for an orklore verification study

> Historical first-attempt exercise. Follow the [reported workflow outcomes](orklore-research.md#reported-workflow-outcomes)
> for new development. Existing restrictions on live use and runner execution remain in place.

**Proposed for review in [#4103](https://github.com/Rambolarsen/orkworks/issues/4103).**
No live source is qualified. This design grants no authority to observe work,
run checks, change repository settings, persist records or transmit data.

## What the result would mean

For the [instruction-scoping study](orklore-research.md#first-study-and-minimum-report),
ask how often the first candidate submitted for verification passes every
required check on its first attempt. Include every eligible task started
through one explicitly designated workflow, even if it never submits a
candidate. Show both the pass rate among known outcomes and the fraction
of eligible starts with known outcomes. An improvement in the first measure
alongside declining coverage warrants investigation.

This is a proposed restriction of the study population. It cannot describe
every task in a repository, informal checks run in a shell or how often an
agent needed a correction before submission. Register the workflow boundary
and the definition of first submission before enrollment. Compare only like
workflows. If the question requires all development activity, withhold the
comparison until a source can establish that coverage.

## Why existing records fall short

Source review at [695bb70e](https://github.com/Rambolarsen/orkworks/tree/695bb70e1608e3dffef5cc231688e9ce5fa122a6)
found useful evidence for individual facts.

| Source | What it can establish | Missing evidence |
| --- | --- | --- |
| [Session workflow](../docs/agents/development-workflow.md) and [Taskmaster task keys](https://github.com/Rambolarsen/orkworks/blob/695bb70e1608e3dffef5cc231688e9ce5fa122a6/crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/rows.rs) | A session can host sequential tasks. A hierarchy key identifies work within a particular run and plan revision. | Continuity across handoffs and a complete count of eligible starts outside that run |
| [Completion verification](https://github.com/Rambolarsen/orkworks/blob/695bb70e1608e3dffef5cc231688e9ce5fa122a6/crates/orkworksd/src/taskmaster/completion.rs) | A supplied verification revision must match the packet snapshot. | Independent execution, earlier failures, tasks without packets and the full required suite |
| [Repository verifier](https://github.com/Rambolarsen/orkworks/blob/695bb70e1608e3dffef5cc231688e9ce5fa122a6/scripts/verify-repo.sh) | Changed-surface selection considers staged, unstaged and untracked files. | A commit alone cannot identify all the inputs a local check saw. |
| [Actions job evidence](https://github.com/Rambolarsen/orkworks/blob/695bb70e1608e3dffef5cc231688e9ce5fa122a6/scripts/actions-job-evidence.py) | A job and check run can be matched to the same head, with an attempt number for that workflow run. | A new run can start at attempt one again. The job cannot enumerate tasks or rule out earlier runs. |

Reconstructing a cohort from completed packets or pull requests would omit
abandoned work. Monitoring shell commands would expose sensitive content
and still miss other ways to run checks. Prefer a prospective workflow whose
task launcher and verification runner can account for their own decisions.
Do not repurpose the [retired ordinary verification suggestion](taskmaster.md)
or introduce a second way to initiate checks.

## Who can attest to each fact

The following roles describe required behavior for a future source. They
do not prescribe a storage engine, wire protocol or new service.

| Fact | Proposed authority | Qualification test |
| --- | --- | --- |
| Current permission and scope | Local sidecar applying the [consent rules](orklore-local.md#choices-and-revocation) | Match study, disclosure, verified repository binding and current grant generation before every research read and commit |
| Eligible start and end | Workflow launcher that admits every task in the declared population | Allocate one local task key at admission, before work starts. Reconcile every start, including cancellation and work without checks. |
| Category, harness and model version | Fixed workflow definition and actual execution environment | Compare observed values with the enrolled profile. A preference or a guessed model is insufficient. |
| Required suite | Reviewed workflow definition frozen before baseline | Enumerate a nonempty set of required check identities, versions, applicability and result meanings. Reject hidden retries and changes in membership or semantics. |
| Candidate | Workflow submitting the first verification request | Bind that submission to one immutable set of tested inputs before any required check starts |
| Attempt and result | Runner that directly schedules and observes each required check | Reserve the attempt before execution and bind its terminal result to that reservation. Qualify the runner separately from the agent and repository under test. |
| Adoption | Participant confirmation against the current selection | Use the local confirmation instant. Never infer adoption from edits, commits or score changes. |
| Ordering and coverage | Sidecar checking the authorized producers’ continuity and local receipt times | Detect unexplained gaps, resets, duplicates, stale grants and impossible ordering before publishing a preview |

The launcher and runner must be able to distinguish their own events from
agent assertions, repository output and renderer requests. A repository
script that prints “passed” cannot issue a result. The runner must observe
the declared executable and its completion, and qualify how it distinguishes
a failed check from setup or infrastructure failure. A pass establishes only
what that fixed check tested. It cannot establish general code correctness.

## One task from admission to freeze

1. **Admit once.** After confirmation, observe only new eligible starts.
   A resume, retry or explicit handoff keeps the original key. A distinct
   admitted task gets a fresh key even in the same session. Reconcile child
   work under the parent unless independently admitted under the registered
   rule. If continuity cannot be established, suppress the pair. The ordinary
   workflow must remain usable when research is off or recording fails.
2. **Pin the first candidate.** Bind the first submission to a local opaque
   snapshot reference supplied by the existing workflow. Require that the
   runner can attest to the same immutable inputs for all checks, including
   relevant generated inputs and configuration. Never read source to build
   research evidence. A mutable checkout or a head SHA alone is insufficient.
   A task without a submission remains eligible with an unknown outcome.
3. **Count attempts at dispatch.** For each task and required check, assign
   attempt one before starting it. Parallel checks have independent counters.
   A retry, replacement run or later candidate cannot replace the first
   reservation. If the runner crashes after reservation and execution is
   uncertain, keep that result unknown. Never promote a later pass.
4. **Join locally.** Require the current scope, task, first candidate, check
   and reservation to agree. Deduplicate identical observations. Hold an
   out-of-order result only within the authorized window until its reservation
   can be confirmed. Contradictory results for the same first attempt make
   the task unknown. An unrelated result cannot overwrite a linked failure.
5. **Freeze by receipt.** Apply the [window rules](orklore-local.md#calculation-and-timing).
   A first result received exactly at freeze is late even if the producer
   claims an earlier finish. A known first failure survives missing peer
   results. Otherwise every required first attempt must pass for success.
   A skip, interruption or missing check cannot count as a pass. Later
   evidence of compromised coverage suppresses the comparison without
   rewriting frozen counts.

Order adoption and task transitions together. Require an atomic active-state
decision at confirmation or an equivalent ordering guarantee. A later poll
could miss a task that finished just after adoption. For tasks already active
at enrollment and those started in the gap, retain only the overlap decision.
Never backfill pre-consent tasks. If overlap cannot be determined without
history access, withhold the pair. A task ending exactly at adoption does
not overlap. A task starting then belongs to follow-up.

## What to do when evidence is missing

| Observation | Decision |
| --- | --- |
| An enumerated task ends with no verification, or a linked first attempt never reports a result | Retain the start. Mark unknown unless another trustworthy first check failed. |
| A specific submission cannot be linked to its tested inputs | Disregard the unlinked result. Do not select a later submission to replace it. |
| The source cannot bind revisions in general, enumerate starts or distinguish attempts | Disqualify the source. Produce no comparison. |
| A restart may have lost starts, an identity becomes ambiguous, or the model, suite or intervention changes unexpectedly | Suppress the entire pair. Do not silently drop affected tasks. |
| Consent is withdrawn during processing | Stop admission, invalidate outstanding work, purge affected measurements and prevent preview or retry under a replacement grant. |

Require an independent completeness check at each freeze. For example,
reconcile the launcher's count and ordered sequence of eligible admissions
against the locally observed task keys. Reconcile candidate submissions,
runner reservations and terminal results separately against each producer’s
ordered record through the freeze boundary. Require explicit evidence that
each sequence is complete, including when empty. A reservation with no
terminal outcome at the producer can stay unknown. A recorded failure lost
in transit, a missing first submission or any other unexplained sequence
gap invalidates coverage. Never promote the next observable candidate.
Failure to record must never block the user's work or allow a biased partial report.

## Privacy and recovery

Keep bindings, candidate references, event order and task keys local to one
grant. Accept only the minimum structured facts above. Exclude commands,
logs, prompts, source, paths, account names, raw CI responses and stable
cross-study identifiers. No background polling of GitHub or terminal hooks.
No identifier or diagnostic reason may enter the [six report counts](orklore-research.md#first-study-and-minimum-report).

Recheck permission at capture, reconciliation, calculation and display.
After a crash require proof of uninterrupted scope and complete recording.
A restored or stale grant cannot authorize replay. If proof fails, discard
the affected comparison and show a local reason. Apply the parent retention
and rights rules. No external route is part of this proposal.

## Synthetic qualification before a live adapter

| Given | When | Expected evidence decision |
| --- | --- | --- |
| One admitted task moves between sessions and a second starts in the same session | The second task ends without checks | Two eligible starts, one without results |
| The first candidate fails lint | A new workflow run passes on another revision | One known failure, even if both runs call themselves attempt one |
| Unit passes on candidate A | Lint passes only on B | Unknown. Never combine passes across candidates. |
| A reserved check loses its terminal result | A retry succeeds | Unknown unless a different required first attempt failed |
| Two matching results arrive before their reservation | Their reservation is confirmed before freeze | Count the linked result once |
| A task ends between confirmation and a later active-state poll | Ordering at confirmation cannot be proven | Suppress the pair |
| The first submission is lost before dispatch | A later candidate passes | Detect the submission gap and suppress the pair |
| The runner recorded a failure before freeze | The local result sequence lacks that event | Suppress the pair instead of counting an unknown |
| An admission is lost while the recorder is offline | All observed tasks pass | No comparison |
| A repository emits a fabricated success or a previous grant replays a result | The runner supplies no matching evidence | No accepted result |
| Withdrawal races a late result | The user rejoins | The old result cannot enter the new baseline |

The [offline exercise](https://github.com/Rambolarsen/orkworks/tree/main/scripts/orklore)
uses invented producer records and local deliveries. It represents a task
without a submission using a missing revision and retains that task in the
denominator. The exercise assumes trustworthy fixture inputs. It cannot
establish the authority or completeness of a live source.

The [local producer proposal](orklore-producer.md) narrows the first
workflow, separates study permission from execution authority and specifies
the evidence needed to resume after a restart.

Before live use, approve the population and runner trust boundary, choose
and qualify a concrete producer for every row, record architecture and
recovery decisions, and satisfy the [privacy and pilot gates](orklore-research.md#conditions-for-a-pilot).
No live participant data is needed to test the proposed rules.
