---
type: Validation Evidence
title: Evidence for the first research report
description: Maps the required publication effects to the available Rust checks and shows why the saved examples cannot establish a single committed report.
tags: [orkworks, taskmaster, research, storage, recovery]
---

# Evidence for the first research report

**First-report recovery is unavailable at [c109d90f](https://github.com/Rambolarsen/orkworks/tree/c109d90faf9024d2a7acf79b567c3eea37310c3a).**
The [first step for #610](../superpowers/plans/2026-12-30-first-report-transaction.md)
stops before `report_outcome.rs`. No reader supplies the original report rows,
complete membership and direct proofs for one attempt. The
[production opener](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs)
refuses the profile before inspecting the path.

## What the writer would have to prove

Use the [publication contract](first-report-producer-contract.md#complete-publication-responsibilities),
[report registry](../superpowers/specs/2026-10-29-report-publication-profile-design.md#report-head-and-receipt-registry)
and [research keys](../superpowers/specs/2026-11-23-research-catalog-closure-design.md#metadata-families-24).
H is the captured `header.latest` before publication. C is its checked
successor in the same workspace and epoch. Derive the stream S from the
original assignment and reservation, then join the allocated child and
runtime generations. Resolve `ordinary_child_lineage`, the original
`research_preparation_authorizations` record and assignment source at
their preparation commit. Verify the live task version, ordinary producer
revision and current runtime separately at H.

| Logical key or control | Independent expectation from the request and reads at H | Evidence still needed |
| --- | --- | --- |
| `objects` with kind `research-report` and full `ReportIdentity` | Validate the exact descriptor, evidence and author against the original capture and runtime. Derive the object key and content digest. | The object reader must prove empty stream history across all IDs and versions at H, then resolve the immutable body and its insertion at C. |
| `report_heads[S]` | Derive the compact head from the descriptor's report ID, version 1 and digest. | Prove absence at H and the exact inserted value at C. A later head cannot identify the original acceptance. |
| `report_receipts[{stream:S,reportVersion:1}]` | Bind `submitResearchReport`, live `expectedTaskVersion`, null `expectedRunVersion` and `expectedReportHead`, the canonical request digest and the closed `{schemaVersion:1,acceptedHead}` response. | Prove absence at H, resolve `lastCommit` to C and join the original object to recover the exact request bytes. A live retry must compare bytes after authority and rate checks. |
| `research_control_inputs` keyed by `RunKey` plus `preparationRevision` and `inputRevision` | Increment both revisions once. Derive records and input digest with the selected source. Bind the child's `RuntimeRef` as producer. | Prove the new key was absent. Resolve the retained assessment at its own revision and parent origin, preserving the decision unchanged. |
| `research_run_controls[RunKey]` | Point `currentInput` at that input and advance `runVersion` once. | Verify the original run, pointer and versions. Preserve unrelated state, gates and plan references. |
| `research_collections[RunKey]` and `research_expectations[TaskKey]` | Set the collecting task's null `selectedReport` to the derived source and increment both versions once. | Prove one active local collection and one collecting expectation for S across all owners, including retired expectations. Check both collection and stream lookups. |
| Consumers, custody, protection and indexes | Derive summary, proposal, tracking and protection changes from the [complete membership](../superpowers/specs/2026-11-12-research-membership-publication-design.md#complete-discovery-and-the-positive-first-report-slice). Preserve historical inputs and exact references. | Check both lookup directions, empty ranges, #744 evidence, #741/#742 consumers, #745 repository custody and #746 dependent runs. Reject unsupported consumers and pre-existing dangling references. Verify final indexes and count their physical costs. |
| `quota_usage[{owner,resource}]` | Charge object, head and receipt to run and workspace `report-retained-bytes`. Charge the new input and net control replacements to both `child-control-retained-bytes` ledgers. Coalesce each affected key once. | Resolve original balances and retained occurrences, including actual source and custody effects. Enforce shared and individual limits. A missing ledger stays unavailable. The #744 `reporting-receipt-bytes` pool is separate. |
| Header and complete proof | Compare the independently derived changes with C's [manifest](../superpowers/specs/2026-11-23-research-command-proof-design.md#original-proof-closure-retries-and-uncertain-disposition). Require each key once with exact original and final commitments and a null prior value for each insert. | Resolve C's predecessor H, registration, original preparation and all retained links under their own codecs. Keep the header and proof outside their own manifest. |

The writer must revalidate the full read set and membership at the decision.
Report arrival alone preserves the ordinary revision, task version and
outcome, plan, launch rights and slot. After commit, invalidate affected
detail snapshots before the next current read.

## Where the Rust checks end

- The [one-file decoder](../../crates/orkworksd/src/taskmaster/orchestration/challenge/submission.rs)
  verifies a held file and calls the [descriptor checker](../../crates/orkworksd/src/taskmaster/child_sources/reports.rs).
  Its `Report.head` holds a digest. The [trial](../../crates/orkworksd/src/taskmaster/orchestration/challenge.rs)
  keeps exact request bytes in `Source::Accepted`. [RunState::publish](../../crates/orkworksd/src/taskmaster/orchestration.rs)
  records a decision in memory and uses a supplied input ID. Neither path
  produces the durable registry rows or a producer-bound input revision.
- [ResearchPreparation::matches_proof](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/proof.rs)
  accepts only `research-source-attach`. Its [control changes](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/prepared.rs)
  describe attachment. The test journal's [command list](../../crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/reload.rs)
  includes `report-publication`. Its [object kinds](../../crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/rows.rs)
  omit research reports. The [format 7 profile](../superpowers/specs/2026-11-24-research-physical-profile-design.md#scoped-owner-acceptance--2026-11-24)
  leaves the executable report command codec open.
- [Retained accounting](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/retained.rs)
  compares projected rows and index entries at the attachment predecessor.
  It relies on the reader to validate codecs, report histories and origins.
  [Discovery](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/discovery.rs)
  requires complete ranges from that reader. [Attachment accounting](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/accounting.rs)
  leaves report usage unchanged. None supplies the report's before and
  after balances or proves the absence of other consumers. For example,
  the [retained-row test](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/retained_tests.rs)
  uses an older child's projected receipt without a request digest. It
  checks run ownership and byte counts.

## Offline first report codec

The [Rust codec](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec.rs)
checks supplied descriptor bytes and both original registry key/value pairs.
Given the original task version, commit reference, stream, lineage, questions
and captures, it reconstructs the canonical request, response and source
identity. It compares both rows exactly, including the request digest and
commit links. Use the original head at publication even after a correction.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- first_report_codec`.
The tests use the JavaScript registry sample for byte agreement only. They
reject changed keys, lineage, author, version, digest, response and origin.
A 32,768-byte request fits. One more byte fails even when the descriptor fits.

The caller still needs independent evidence for those inputs, a complete
history and consumer inventory, and the original proof of every change.
The codec performs no storage lookup and grants no replay authority.

## Registry commitments and report charges

The [private registry check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/registry.rs)
compares the original object key and value with the full report identity,
descriptor, digest and commit C. It requires three insertions at C for the
object, head and receipt. Each contributes its canonical key and body
length, excluding only the outer storage link. The same manifest must
replace both existing report balances with that exact increase and zero
reserved bytes. Both supplied snapshots must fit the individual pools and
the shared 32 MiB run limit.

The [retained row check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/retained.rs)
recounts the report balances at H from two supplied workspace ranges.
Each projected object, head and receipt must match one independent index
entry by table, canonical key, run and row digest. Rows from other families
must also match their index entries and contribute zero report bytes.
Both ranges must end
with an empty page at H, even for zero usage. Other runs contribute only
to workspace usage. An existing key cannot be inserted again at C.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- registry_tests`.
The isolated registry test covers these five changes only. Its paired
ranges alone cannot expose an omission common to both. The publication
check also requires [original report proofs](#original-report-proofs-at-h)
and [control charges](#control-charges-at-publication). It compares the
whole set of local publication changes, including changes outside the
registry that an isolated registry lookup would ignore.

## First submission from the ordinary child

A consistent proposal can name the wrong launch. The private
[`capture_submission` check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/publication.rs)
takes the ordinary startup assignment, launch generation, current session
body and complete submitted request together. It checks the proposal
against H and requires its history to end at the proposed successor C.
An assessment after C belongs to the
[retained acceptance check](#retained-acceptance-at-a-later-header).

The [startup comparison](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/startup.rs)
requires the whole ordinary member, including its preparation commit.
It also checks every startup field derived from the original preparation,
including the parent and sidecar generations, approved plan and task,
review context, worktree group, allocation and child attachment.
The child's launch generation must equal the one in the proven runtime
reference and report. The request must match the canonical bytes
reconstructed from the report and receipt.

The [ordinary bridge](../../crates/orkworksd/src/session_application/research_bridge/start.rs)
builds the canonical [session body](../superpowers/specs/2026-11-02-child-launch-control-design.md#task-launch-and-ordinary-session-controls)
once at the confirmed start. It uses the verified member, original
reservation digest, sidecar and launch generation. It computes the child
runtime attachment independently of the hierarchy. The reader compares
the full body byte for byte with the verified `research_session_states`
body for the reserved task at H. The hierarchy owns the outer commit link.

The caller can keep a checked submission after closing the read transaction
and releasing the ordinary observation. It borrows H, the verified member
and the required proof bytes through C. It keeps the proposed binding
private, including the request, response, source, version and origin.
It carries no waiter or authority to send the response.

`verify_stored_submission` also requires the [stored changes at C](#stored-changes-from-h-to-c).
One discovery budget covers the ordinary evidence, request and both
snapshots. A missing receipt prevents a match even when the proposal
passes. A later assessment can still support a historical read without
supplying a current child.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::attempt:: session_application::research_bridge::start::tests::`.
The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_attempt_tests.rs)
use separate synthetic preparations and in-memory snapshots. The
same run, reservation and child can occur in two examples with different
preparation commitments. Only the matching example passes. The frozen
assignment uses task version 2 while the submission must name version 7.
The [successful start](#original-child-start-at-h) sets the session
revision to 2. Revisions 1 and 3 both fail against that same report.

The generated body matches the independent prefix fixture. Both the
proposal and stored checks accept that fixture and reject the same request
from a different disposable child with an open waiter. Only test code can
assemble a source from separate values. The [bridge tests](../../crates/orkworksd/src/session_application/research_bridge/start/tests.rs)
use a fresh child and launch for publication and replay. No matching
live child has submitted to a durable store. The
[owner trace](first-report-producer-contract.md#ordinary-child-and-report-candidate-on-2027-01-01)
identifies the missing production evidence.

## Stored changes from H to C

A correct proposal can still be missing its stored receipt. The private
[`verify_stored_submission` check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/publication.rs)
requires two open read transactions. One holds the original predecessor H.
The other must hold its immediate successor C. The reader first derives
the [eleven local changes](#control-charges-at-publication) from the
proposal and H. It then checks the header, named tables and required
direct proofs through C, including the original publication proof.

The [comparison](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/physical_stored.rs)
scans each of the 32 active data tables in both transactions. It pairs
canonical rows by key, independent of scan order. Every changed row must
name C in its value, link column and sequence. The stored before and after
commitments must account for every expected change exactly once. A missing
replacement, an unrelated insert, a deletion or a change to another run's
receipt makes the evidence unavailable. The 30 other tables must stay
empty. Both reads draw on the same discovery budget.

The reader also compares both `commit_proof` tables in sequence order.
Each row through H must keep its sequence, body and format 7 digest,
including rows between required lookups. The reader checks their size,
storage types and digest without replaying unrelated commands. Only
the publication and any [later assessments](#retained-acceptance-at-a-later-header)
can append proofs. Both scans charge each row and probe for the end.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::stored::`.
The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_stored_tests.rs)
populate separate in-memory databases from the component examples and
independent byte counts. They read the original pair twice after a later
parent assessment. Its newer header cannot stand in for C.

The test-only `verify_stored` comparison can also inspect staged changes.
It can see a complete receipt that the writer later rolls back. The stored,
retained and prior-state submission checks require both transactions to
hold isolated SQLite read snapshots. They reject an open writer on either
side, even after an update that left every value unchanged. Each check
charges both `read_uncommitted` results to the discovery budget.

## Reading after commit or rollback

The [private reader](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/settlement.rs)
keeps the original submission, independent reference at H and owning
connection together. Each lookup opens fresh read transactions on those
two idle connections and closes them before returning. The caller cannot
supply a different owner or select a different outcome.

Only a disposable [test fixture](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_settlement_tests.rs)
can supply this evidence. It compares the writer's starting rows and
proofs with H before staging the eleven changes. The writer checks the
complete successor before committing. An ended or replaced transaction
cannot supply the result. The explicit SQLite operation determines which
comparison the reader can use.

| Writer result | Evidence required on each read |
| --- | --- |
| Commit succeeded | Verify the [original acceptance](#retained-acceptance-at-a-later-header) at C and all supported changes through the current header. |
| Rollback succeeded | Verify the [unchanged prior state](#checking-for-unchanged-prior-state) with no receipt. A later identical submission cannot turn this result into acceptance. |
| Unknown or contradictory | Return no evidence. Never try the opposite comparison. |

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::attempt::`.
The tests read twice at C and twice after each of two parent assessments.
The original response stays the same and the reads leave the current
header and charges intact. A missing proof or receipt blocks the read.
These databases live in memory. The [recovery check](../superpowers/specs/2026-12-30-first-report-transaction-design.md#recovery-after-an-interrupted-reply)
still needs a qualified writer and independent validation after reopen.

## Checking for unchanged prior state

`verify_unchanged_submission` rechecks the original proposal ending at C,
then requires a distinct open transaction at H. It compares both supplied
views at H with no changes allowed in the rows or proof history. A match
returns no receipt. Only the writer can establish that it rolled back the
attempt. A missing receipt never selects this check.

The [attempt tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_attempt_history_tests.rs)
leave each of the eleven changes behind in turn, with its outer link set
to H. Every partial write fails. They also remove the receipt or proof at
C and after a later assessment. Neither remaining view proves an outcome.
Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::attempt::history::`.

## Retained acceptance at a later header

The private [`verify_retained_submission` check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/publication.rs)
requires the [checked submission](#first-submission-from-the-ordinary-child).
The original member, H, complete binding and every original direct proof
must still agree. Two histories can have identical requests and receipts
under different preparations. Even matching headers can miss an earlier
proof separated by a gap. The test-only `verify_retained` comparison
isolates the history checks without identifying the submitting attempt.

The caller supplies H and a current read transaction. Its header must
match the supplied history. At C the
same eleven changes apply. At a later header D the check still needs
the direct proof at C, but it needs no separate database snapshot at C.

The [later input check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/reassessment.rs)
accepts only consecutive parent reassessments that preserve the report
selection, scope and parent runtime. Each proof must insert one immutable
input, advance the run version and pointer once, and replace both control
balances. The reader counts the input and the change in run size. It
checks each intermediate charge even when a later change would restore
the expected total. Original rows keep their own commit links. The run
and control balances must name their latest write.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::retained::`.
The [in-memory tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_retention_tests.rs)
read the original response twice while the later input stays current.
They also check the shared discovery budget and changes in encoded size
when the revision reaches 10.

A gap, another command's effects or a label reserved for a different
operation makes the result unavailable. The check leaves snapshot
provenance and command dispositions open. It cannot authorize a retry,
select an executable command tag, restore a grant or publish a result.

## Original report proofs at H

The [history check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_history.rs)
reads supplied canonical key and value bytes at H for report objects,
compact heads and receipts across the workspace. Each range needs its
own empty end probe. Each key and committed value must match a retained
row and its index entry. The check shares the selection and accounting
budget.

The compact head determines the exact prefix from version 1 through 8
at most. Each version needs one immutable object, one receipt and its
original source profile, even if no evaluation cites it. The check
reconstructs the normalized request and accepted head under the
[v1 report registry](../superpowers/specs/2026-10-29-report-publication-profile-design.md#report-head-and-receipt-registry).
A child submission carries the original task version. A user correction
carries the original run version and copies the previous report's
generations. The report ID and question IDs stay fixed. A competing
generic head for the same stream makes the result unavailable.

The [origin check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_origins.rs)
requires each version's original proof in the same workspace and epoch.
That proof must insert the object and receipt and advance the compact
head from its exact predecessor. A gap between proofs cannot excuse a
different prior head digest. The paired preparation snapshot must match
the versions accepted by then. Later proofs can contradict the history
at H but cannot supply a missing version.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- report_proofs::stream::publication::origins`.
The tests rebuild balances, indexes and proofs around an incomplete
version or altered receipt. They check child and user corrections across
preparation and read the original acceptance twice after a later assessment.

The combined publication check also requires a [physical comparison](#report-ranges-at-h).
The command owners still have to prove authorization, original counters,
complete effects and disposition. These checks grant no publication,
correction or recovery authority.

## Report ranges at H

The private [SQLite comparison](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/physical.rs)
borrows one transaction at H. It checks the single format 7 header,
workspace, epoch and exact predecessor. In that transaction it scans
every key in `main.objects`, `main.heads`, `main.report_heads` and
`main.report_receipts` through the end of each table. The keys must match
the paired retained index in both directions, including other runs.
A stream present in those tables cannot disappear from all supplied
ranges together.

For each report object, compact head and receipt the check reads the
value by primary key and compares the exact bytes, including `lastCommit`.
The separate `last_commit` BLOB and integer `sequence` must agree with that
link. The reader also checks [assignment objects and heads](#assignment-objects-and-heads-at-h)
and [evidence links](#physical-evidence-and-dependencies-at-h).
Schema checks, pages, keys, repeated lookups, values, links, sequences
and end probes share the discovery budget. A later header cannot
substitute for the original snapshot.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- report_proofs::stream::publication::physical`.
The [in-memory tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_physical_tests.rs)
change SQLite independently of the supplied evidence. They exercise a
whole omitted stream, a substituted link, competing heads, missing tables
and a transaction that has already ended.

The tests use the [mechanical fixture](../../crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/schema.rs)
for the header, objects, dependencies, generic heads, summaries, quotas and proofs.
They add two report tables, [original run records](#original-run-records-at-h),
[drafts and capability artifacts](#draft-creation-and-capability-artifacts-at-h)
and ten [control tables](#physical-control-rows-at-h) in memory with the
same four columns and no rowid.
They change the link and sequence independently while preserving the value.

## Quota rows and direct proofs at H

The reader scans `main.quota_usage` in the same transaction. It pairs the
publisher's four report and control balances with their supplied values.
Every other key must belong to the [initializer](#original-workspace-registration),
[draft history](#draft-creation-and-capability-artifacts-at-h),
[root admissions](#original-research-admissions) or
[child attachment](#original-child-attachment-at-h). The
[resource catalog](../superpowers/specs/2026-11-13-research-initialization-catalog-design.md#exact-fresh-owner-resource-recipe-proposed)
requires fourteen workspace counters, nine per admitted run and five per
assignment. A pending draft has only its preparation byte counter at run
scope. Even a zero balance needs its original row. This projection requires
an empty `pending_material` table and a zero pending count.

The [balance check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_balances.rs)
compares the value, last write and sequence. It rejects a missing or
unrecognized owner even when both snapshots agree. Every visible quota
change through publication must have a corresponding row at H.

The [history check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_origins.rs)
combines each ledger's changes at the same commit. It starts from the
proven zero and checks both commitments at each original write, including
across gaps in unrelated proofs.

| Retained data | Charge |
| --- | --- |
| Earlier report versions | Charge the original run and workspace for each object and receipt. Include the key and committed value. Replace the previous head's charge once. |
| Result candidates, accepted results and evaluations | Charge the [canonical body](../superpowers/specs/2026-10-29-assignment-aggregate-budgets-design.md) to the subject assignment, its run and the workspace. Earlier revisions still count. |
| Receipt slots, payloads, evaluation artifacts and read debits | This example requires their storage ranges to be empty. A balance increase would have no supporting record. |

For [controls](#physical-control-rows-at-h), the reader also compares each
other run's retained bytes at H with its own ledger, including the runtime
attachments. A matching workspace total cannot cover an unadmitted run.

For each distinct [required proof](#direct-proofs-for-local-changes)
through H, the reader compares the exact manifest bytes and format 7
change digest in `main.commit_proof`. An empty range probe above H rules
out a publication or later commit already present in that snapshot.
Direct lookups skip unrelated proofs. The [two-snapshot comparison](#stored-changes-from-h-to-c)
also checks that those rows survive unchanged. All lookups,
proof bytes, digests and the end probe share the discovery budget.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- ::publication::physical::`.
The [ledger tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_ledger_snapshot_tests.rs)
remove all fourteen workspace balances one at a time and add identical
unexpected keys at H and C. They also change the proof while holding the
stored balances fixed. The [report tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_origin_tests.rs)
recompute proofs after omitting or changing another run's debit.

The comparison cannot establish the provenance or durability of H. The
owner still needs a qualified full catalog, evidence of the original
commands and their outcomes, coverage of other source and index ranges,
and bounded SQL work. The [production opener](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs)
still refuses the profile before accessing a path.

## Named owner tables at H

The private [owner check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/physical_owners.rs)
compares the original SQLite snapshot with the names in the one-child
example. For example, a review record could introduce another consumer.
Empty report lookups cannot show that the review table itself is empty.

| Source of the names | Tables |
| --- | ---: |
| [Inherited inventory](child-preparation-catalog-reconciliation.md#full-logical-inventory-and-original-attach-applicability), including the header and proof | 35 |
| [Research metadata](../superpowers/specs/2026-11-23-research-catalog-closure-design.md#metadata-families-24) | 24 |
| [Execution reservations](../superpowers/specs/2026-11-29-research-execution-launch-chain-design.md#new-catalog-and-discovery-entries) | 1 |
| Research objects, report heads and report receipts | 3 |
| [Workspace profile registration](#original-workspace-registration) | 1 |

The reader checks all 64 names in the same transaction. It reads the
header, direct proofs and 32 data tables. The remaining 30 tables need
their expected shape and an independent end-of-range probe. Any row in
one of those tables requires a history this example cannot verify, even
if every supplied lookup omits it. The reader also checks the reverse
direction. An unknown application table or view in `main` invalidates
the projection. A temporary table cannot supply a missing owner.

Both retained indexes and the direct proofs through H must use data
tables with an active reader. Registration, quota balances, summary checkpoints
and dependency edges have separate projections. Neither retained index may
claim keys from those tables. The original preparation also needs both
empty lookup directions for payloads, receipt slots, artifact streams
and artifact read debits at its own predecessor. The fifth pair of
lookups covers [assignment objects](#assignment-objects-and-heads-at-h).
The catalog scan and all end probes count against the shared discovery
budget.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::owners::`.
The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_owner_coverage_tests.rs)
remove and populate each of the 30 tables independently. They also
substitute a view, omit earlier probes and change retained and proof
records without changing the physical snapshot.

## Original workspace registration

The disposable projection covers a fresh workspace. Its
[registration](../superpowers/specs/2026-11-24-research-physical-profile-design.md#profile-registration)
for `retained-file-research-v1` must point to the original `initialize-store`
proof at sequence one. That proof has a null predecessor and exactly 15
insertions. It creates the registration and all fourteen workspace counters
at zero. A later balance change cannot retire this proof.

The [catalog](../superpowers/specs/2026-11-23-research-catalog-closure-design.md#enumerated-logical-catalog)
and [execution additions](../superpowers/specs/2026-11-29-research-execution-launch-chain-design.md#initializer-commandproof-and-accounting-deltas)
require 36 distinct names in the registration. They comprise nine object
kinds, 25 metadata families and two shared report families. Empty families
count. The shared object envelope and individual resource names do not.
The reader checks membership and hashes the supplied list in its original
order. It checks the excluded `admittedBy` link separately. The complete
row must stay unchanged at publication and through later assessments.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::registration::`.
The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_registration_tests.rs)
use `profile_registrations` keyed by `{"profile":"retained-file-research-v1"}`
only in this projection. They change the physical row independently and
also recompute proofs for invalid lists. These examples select no production
storage layout or family order. They confer no authority to admit a profile.
Adding research to an existing store and reading older formats still need
separate qualification.

## Physical control rows at H

The [reader](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/physical.rs)
captures runtime attachments before selecting the direct proofs. The
[control reader](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/physical_controls.rs)
scans the other nine tables in the same transaction as the report and balances.
Together they compare every key and committed value with the paired workspace
inventory in both directions, including other runs. They also check the
producer's run control, lifecycle selector, collection, expectations,
inputs and runtime attachments against their supplied records. The
[original child start](#original-child-start-at-h) supplies the expected
active plan, task, launch and session controls. Each outer `lastCommit`
must match its own origin. A later history page can describe the new input at C
or a parent reassessment. Neither belongs in the database at H.

Each key and value must be a canonical BLOB. Together they must fit the
[wrapper limit for that family](../superpowers/specs/2026-11-12-research-input-control-prefix-design.md#proposed-logical-families-accounting-and-recovery-boundary).
The [lifecycle selector](../superpowers/specs/2026-11-15-research-completion-design.md#shared-types-and-the-new-lifecycle-selector)
has a 16 KiB limit.
The separate link and sequence must agree with the value and the link
must resolve to the same epoch at or before H. Only the outer link is
excluded from the commitment used to recount bytes.

A supplied proof through H can expose a row missing from both the
database and the inventory. Each visible write must have a retained row.
Its original commit must agree with known links and any supplied proof
for that commit must record the same key and final digest. A later
visible write invalidates the origin. Across consecutive proofs, a
replacement must start from the last known value. A gap can hide an
intervening replacement. It cannot justify a second insertion. Inputs
and runtime attachments allow only insertion.

The schema checks, scans, terminal probes and
another pass over the supplied proofs use the same discovery budget.
The reader still needs independent source validation and original
proofs for other owners before it can establish the full outcome.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::controls`.
The [snapshot tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_control_snapshot_tests.rs)
change the stored rows independently of the supplied evidence. They
also cover a collection charged only to workspace usage and an attempted
replacement of an immutable runtime attachment.

## Assignment objects and heads at H

The [assignment history check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_assignment_heads.rs)
orders each result stream by its original commits. Evaluations have
separate streams for each result and reviewer. Revision 1 must name
no predecessor. Each later revision must name the exact preceding
revision and digest. An evaluation starts without a correction reason.
Corrections require a nonempty reason of at most 2 KiB.

For every evaluation, the reader looks up the full assignment identity,
result revision and result digest among the retained result insertions.
The insertion must precede the evaluation. A result for the publishing
child must also follow its attachment. For example, a review of result 1
can still resolve after result 2 becomes the head. Substituting result 2
for the missing original fails, even if the review and its evidence
links agree with each other.

Each result or evaluation insertion must advance the matching generic head in
that same proof, using the preceding target's commitment. The current
head must match the final target, owner run and original commit link.
For example, a stored head pointing to revision 2 cannot cover an
omitted head write for revision 1. A generic report head has no owner
in this projection. Research reports use the compact head table.

At preparation, both assignment object lookups must agree with the
candidate, result and evaluation insertions proven by that checkpoint.
If the proposal preceded preparation and the result followed it, only
the proposal belongs in the earlier index.

At H the physical objects and heads must match the retained rows and
their index. Only report rows count toward report usage. The reader
rejects objects and heads without a supported owner. A result must
cover every original output declaration by ID and kind in order. Even
an empty present output requires a payload row. This projection
requires the payload table to be empty.
An elapsed observation must name the result's generation. No cost source
is approved in the [evaluation contract](../superpowers/specs/2026-10-04-assignment-evaluation-design.md).

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::custody:: publication::physical::evidence`.
The [revision tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_citation_tests.rs)
rebuild commitments after changing predecessor data. The
[subject tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_subject_tests.rs)
vary the result insertion order and change one review at a time. The
[snapshot tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_evidence_snapshot_tests.rs)
check results from another run, a child result before attachment, missing
proofs, the original receipt after a later assessment and a replaced head
link. The reader can establish which stored result a review names.
Reviewer authority, eligibility and disposition still need independent
evidence.

### Original result candidates

For each retained result, the reader requires an independent
`assignment-result-candidate` object. It checks the exact key, body and
[candidate digest](../superpowers/specs/2026-10-04-assignment-evaluation-design.md#candidate-result-and-evidence-sources).
The candidate has no head. Its original proof must follow run admission,
child attachment when applicable and the preceding result. It must
precede this result. Each assignment can use a generation only once.
The reader checks all revisions, even when no review cites them.

The [candidate tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_candidate_tests.rs)
change the proposal, then update the result's reference and recalculate
the commitments. A different assignment, generation, predecessor or
output still fails. The snapshot tests remove each insertion proof in
turn from the supplied history and from SQLite.

This comparison covers only proposals with matching results and unchanged
outputs. A proposal without a result needs separate evidence of pending
work, rejection, supersession or abandonment. A change from present to
missing needs proof that the sidecar confirmed the absence. Both cases
remain unavailable here.

## Physical evidence and dependencies at H

The [SQLite reader](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/physical_evidence.rs)
scans every key in `main.objects` and `main.dependencies` in the original
transaction. A single dependency row represents both lookup directions.
The reader checks every key, value and origin. Only the two supported
`evaluation-evidence` mappings have independent lookups in this example.
A different purpose, even one recognized by storage, cannot establish
membership here.

Every retained assignment evaluation and evidence source must match its
stored committed body, including older revisions and uncited sources.
Each `evaluation-evidence` link must have exactly one value field,
`lastCommit`. Its key must match the [source or citation](first-report-producer-contract.md#retained-report-evidence)
that requires it. A missing link fails even if both supplied lookups agree.
An extra link also fails. The complete key and value must fit 2 MiB.
The redundant link and sequence must match the original value.

The reader requires a [direct proof](#quota-rows-and-direct-proofs-at-h)
for the original insertion of every selected object and link. One proof
can cover several rows. It must bind each exact key and committed body.
Another visible write or a known insertion missing from
both the database and the supplied inventory invalidates the history.
A link must originate with its consumer. Its target must exist by that
commit. For example, a source inserted at commit 10 cannot cite a report
first stored at 11.

The shared budget includes the physical keys, the saved object keys,
each repeated lookup, the proof reads and the end of each scan.
Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::evidence`.
The [in-memory tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_evidence_snapshot_tests.rs)
also remove the result insertion proof from the supplied history and
from SQLite in turn. Either omission fails. Synthetic insertion proofs
cannot establish a producer's authority or disposition.
Other dependency owners still owe complete membership and source checks.

## Original run records at H

The [reader](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/physical.rs)
scans every row in `main.run_states` in the same transaction. Each initial
value must fit 4,096 bytes including its outer commit link. The key has a
separate limit. The [owner check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/owners.rs)
compares those records with the retained rows and index at H. The earlier
preparation inventory must contain exactly the runs already admitted at
that checkpoint, with the same immutable bodies. Two runs cannot claim
the same parent.

Each run needs a direct insertion proof. Its commit must precede the
reports it produced and the evaluations of its assignments. The publishing
run must also predate its runtime attachments and inputs. Its goal, parent,
definition and bootstrap configuration must match the selected root.
The [admission check](#original-research-admissions) rebuilds the initial
controls and charges for every retained research root.

The publisher's selector at H needs its own last-write proof, even when
admission is already proven. Its summary version cannot fall below the
version observed at preparation, even across a gap in the proofs.
The scans, selector and proof reads share
the original discovery budget. Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::runs:: run_value_limit_excludes`.
The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_run_snapshot_tests.rs)
alter SQLite separately from the supplied records and also recompute
indexes and proofs around conflicting histories.

Only the historical initial state fits this profile. A terminal run record
cannot substitute for that state.

## Original research admissions

The [reader](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_admission.rs)
requires a separate capture for each research root. It binds the run,
workspace control usage and three summary counters to that admission's
immediate predecessor. The [original workspace registration](#original-workspace-registration)
and the fourteen zero counters share the same initializer.

The [resource recipe](../superpowers/specs/2026-11-13-research-initialization-catalog-design.md)
and [lifecycle selector](../superpowers/specs/2026-11-23-research-initializer-manifest-design.md)
give the following exact change counts for `subject-preparation`.
The header and proof stay outside their own manifest.

| Changes | Initialized | Never initialized |
| --- | ---: | ---: |
| Consume draft, insert preparation, seed and parent reservation | 4 | 4 |
| Insert run control, lifecycle selector and root summary state | 3 | 3 |
| Create eight run and five root assignment ledgers | 13 | 13 |
| Replace both preparation byte counts and workspace control bytes | 3 | 3 |
| Replace summary row count, row bytes and lineage bytes | 3 | 0 |
| **Total** | **26** | **23** |

Both control keys and committed values count toward the run and workspace.
Every other fresh ledger starts at zero. Each ledger needs a physical row
at H and a proof of its last write. The [balance check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_balances.rs)
compares consecutive writes and checks unchanged summary balances even
when admission makes no counter changes.

The [summary calculation](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/prepared.rs)
uses the root's criteria and rubric. If any of the three increments would
exceed capacity, the reader requires a stored `never-initialized` marker.
Otherwise the unassessed row and checkpoint must match the original
material. The outer link and the checkpoint's applied link must both
identify the insertion. A missing table, missing root or later summary
without an original history leaves the report unavailable.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::admissions::`.
The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_admission_snapshot_tests.rs)
use the [published resource rows](research-initialization-components.json)
and [root summary examples](root-preparation-effects.md). They change
SQLite independently of the proofs and recompute proofs with altered effects.
The caller still owes the original profile, authoritative predecessor
captures, complete evidence of fresh ownership and the command disposition.
Later root summary transitions require their own checks.

## Original launch records at H

The [report reader](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_proofs.rs)
follows the publishing run from admission through its parent's first
proposal. In this [one-task history](../superpowers/specs/2026-11-12-research-input-control-prefix-design.md#proposed-normal-version-trace-and-local-effect-contract)
the first parent attachment advances the run once and preserves the
initial input. Its proof needs seven changes. It replaces the reserved
parent, inserts the immutable runtime, updates the run with that runtime
and charges both the run and workspace for preparation and control bytes.

The [parent check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_parent.rs)
starts with the run and balances from the [original admission](#original-research-admissions).
The [proposal check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_proposals.rs)
requires that parent to produce input 2. It advances the pointer and
run version, records the pending plan and checks the full run again at
approval. Two matching commitments can both be wrong. The reader derives
the expected run from the original bodies before comparing the proofs.
The reservation must bind the task and the collecting expectation. A
separate allocation intent must precede the recorded outcome.

The [physical scan](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/physical.rs)
reads `research_objects`, `research_plan_approvals`,
`research_reservations` and `research_allocations` in the same snapshot.
Each original source needs the same key, committed body and insertion
proof as the retained inventory. The approval receipt’s excluded
`commit` must match the outer `lastCommit`, stored link and sequence.
The [control check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/ledger.rs)
uses the captured run before reservation, intent and outcome. It compares
the run, plan, task and launch controls with their own direct proofs.

For one run with no peers, the [prefix](research-prefix-components.json)
and [authorization](research-authorization-components.json) examples
give these cumulative byte counts for both the run and the workspace.

| Step | Source bytes | Control bytes |
| --- | ---: | ---: |
| Admit the root | 0 | 1,578 |
| Attach the parent | 0 | 2,914 |
| Propose the plan | 2,016 | 9,056 |
| Approve the plan | 3,416 | 9,395 |
| Reserve the task | 4,784 | 11,700 |
| Record allocation intent | 4,784 | 11,702 |
| Record allocation | 6,726 | 12,518 |

The [charge check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_attachment.rs)
counts immutable source insertions in commit order. For controls it
works back from the measured inventory before child attachment through
the proposal. The run total must agree with the forward count at parent
start. In the example, the runtime adds 936 bytes and the run grows by
400. The proposal adds 6,142 bytes, including the 2,751-byte input.
Another run can change the workspace total between startup and proposal
without changing this run's balance.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::launch::`.
The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_launch_snapshot_tests.rs)
remove individual proofs, effects and physical records. They also replace
both sides of an intermediate balance and recompute the linked proofs.

## Separate launch outcomes

The [offline check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_launch_effects.rs)
checks the first parent attachment, proposal, approval, reservation,
allocation intent, allocation, spawn intent and child start separately.
It uses the original input, approval, reservation,
allocation and runtime identities together with the expected controls
and charges. The [attachment](#original-child-attachment-at-h) has its
own exact proof between allocation and spawn intent. Each step needs
every expected change exactly once. An extra write invalidates the
proof even when its row and both balances agree with the snapshot.

The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_launch_outcome_tests.rs)
add an unrelated balance change at each step and recompute the links.
They also substitute a different parent generation of the same size in
both the startup and proposal proofs. Neither the stored receipt nor a
later assessment can repair that substitution. A peer can change its own
run and the workspace total. A peer write to the publisher's control or
run balance before proposal invalidates the history. Labels reserved for
other operations also fail. Run
`cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::launch_outcomes::`.

This comparison covers one uninterrupted parent start and first proposal.
Other histories need their own original transitions. The
[retirement checks](#original-proposals-and-retirements) cover membership
separately. These synthetic histories cannot prove the UI decision, actual
allocation, native start or a live grant. The command owner still
has to establish each original command and its disposition.

## Original child attachment at H

The [attachment check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_attachment.rs)
follows the frozen reservation to the original `research-source-attach`
commit. The same SQLite transaction that supplies the report history must
contain that exact proof, the child’s ordinary lineage, authorization,
attachment and assignment source. The reader checks the excluded
`linkage.preparationCommit` against the outer commit and both stored link
columns. An alternative child source, authorization or attachment cannot
claim the same assignment.

For the single-task example, the [preparation proof](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/proof.rs)
derives the following changes from the allocated controls and original
counters. The command has a null claim.

| Effect | Initialized | Never initialized |
| --- | ---: | ---: |
| Insert lineage, attachment, assignment source and authorization | 4 | 4 |
| Create five zero assignment balances | 5 | 5 |
| Advance run, task and launch controls and create the prepared session | 4 | 4 |
| Insert the initial summary or its capacity marker | 1 | 1 |
| Update the three workspace summary counters | 3 | 0 |
| Charge source and control bytes to run and workspace | 4 | 4 |
| **Total** | **21** | **18** |

The reader compares the complete `research_objects` range with the
retained rows and direct insertion proofs. The earlier source occurrences
must survive at H. Only the four new assignment occurrences may increase
source usage in this example. The report itself leaves those bytes
unchanged. The [start check](#original-child-start-at-h) follows this
preparation to two later commits.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::attachment::`.
The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_attachment_snapshot_tests.rs)
use the [prefix](research-prefix-components.json) and
[authorization](research-authorization-components.json) examples. With
two-digit links, the four earlier source occurrences occupy 6,726 bytes
and the four inserts add 16,285 bytes. The initial child summary adds
1,485 row bytes and 955 lineage bytes. The tests remove each effect and
recompute the proof and its links. They also change the stored rows while
leaving the logical evidence intact.

This projection requires one prepared child. A second child, later
summary transition or additional source change needs its own evidence.
The storage owner still has to qualify the original reads, paired ordinary
session, live authority and command dispositions. A retained permit cannot
authorize a new launch.

## Original child start at H

The [start check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_spawn.rs)
rebuilds the prepared controls from the allocation and authorization.
It requires a separate intent link and a later runtime insertion for
the reporting child. Both proofs must follow preparation in the same
epoch and precede publication. A gap in the sequence alone proves neither
event. The active plan still points to approval.

The [prefix](research-prefix-components.json) and
[authorization](research-authorization-components.json) examples give
these values for a single run. Control bytes include the keys and
committed values. They exclude the outer links.

| Event | Run version | Task version | Session revision | Control bytes |
| --- | ---: | ---: | ---: | ---: |
| Prepare the child | 8 | 5 | 1 | 13,810 |
| Record spawn intent | 9 | 6 | 1 | 13,985 |
| Record successful start | 10 | 7 | 2 | 15,500 |

Intent records the proposed sidecar and launch generations. Success
keeps that pair, marks the task and launch running, advances the session
to nonterminal and inserts the runtime. The session and the input must
identify the same child runtime, including its attachment digest.
The reader compares the resulting task version with the one bound into
the request and receipt. The assignment keeps its reservation version of 2.

Both steps charge the run and workspace. Only success adds the 1,116
runtime bytes. An earlier peer contributes to the workspace total.
A later peer can move that balance without moving the child's start.
The [control scan](#physical-control-rows-at-h) requires the original
task, launch and session rows at H to point to that start.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::spawn::`.
The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_spawn_snapshot_tests.rs)
alter the proof, retained row, index and SQLite record together. They
also change the task version in a matching request and receipt.
This check covers one uninterrupted start. A restart, interrupted launch,
later task change or different attempt needs its own evidence.
The examples cannot prove an ordinary process ran. The ordinary owner
still has to establish its original outcome, revision and authority.

## Root preparations and parent attachments at H

Each run needs a matching row in `main.root_preparations` and a unique
parent in `main.parent_attachments`. The [root check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_roots.rs)
rebuilds the reviewed draft, approval request and receipt from the stored
fields. The source and receipt must point to the same commit. Its proof
must consume that exact draft, insert the source and run, and reserve the
parent. The source value can occupy up to 1,081,344 bytes. The nested
receipt and parent value each have a 4,096-byte limit including their links.

The [bootstrap check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/root_artifacts.rs)
resolves every capability reference in the paired retained inventory.
It checks each occurrence's Base64, byte count and digest before passing
one copy per digest to the private v2 validator. That validator accepts
only its unverified profile, with up to 64 KiB per artifact. A root
assignment in an evaluation must match the full identity in the receipt.

Every runtime at H needs a direct insertion proof. Starting with the
reservation, the reader orders parent runtimes by commit and checks
each replacement against its predecessor. The earlier inventory must
contain exactly the parent generations already present at preparation
and the attachment then in effect. The publisher's preparation authority
must name that generation. At H the stored parent and its last write must
match the final generation, or the original reservation for a run that
never started. A report requires an earlier parent start in its own run.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::roots:: run_value_limit_excludes`.
The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_root_snapshot_tests.rs)
combine retained examples with partial synthetic manifests in memory.
They exercise missing tables, reindexed substitutions, an omitted runtime
and a resume across preparation.

## Draft creation and capability artifacts at H

Admission deletes the workspace draft. The remaining capability rows
still point to its creation. The [draft check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_drafts.rs)
reads all of `main.root_drafts` and `main.preparation_artifacts` in the
same transaction. Each reference needs its own immutable insertion in
the same `root-draft-prepare` proof as the exact draft. That proof must
precede the `subject-preparation` that consumed it. A later draft may
reuse the workspace key only after the previous one has been consumed.

If another run was awaiting approval at child preparation, the earlier
inventory must contain that draft and its artifacts. Admission between
then and H keeps the artifact rows and their original commit links. A
draft still pending at H owns its references without an admitted source.
Both tables must exist even when no draft remains.

The [charge check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_preparation_charges.rs)
applies the [preparation limits](../superpowers/specs/2026-10-29-root-preparation-budgets-design.md#named-proposed-decisions).
It counts each canonical key and committed body, including repeated
content under different reference IDs. Draft creation adds one run.
Admission replaces the draft charge with the source, initial state and
reserved parent. A later parent attachment changes the byte counters only
when its size changes. The last actual writes must agree with the stored
run and workspace byte counters and workspace run count. Publication
preserves the recounted preparation totals.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- publication::physical::drafts:: run_value_limit_excludes`.
The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_draft_snapshot_tests.rs)
use in-memory tables and partial format 7 histories. The target draft in
the [root examples](root-preparation-effects.md) charges 19,259 bytes
for the draft and five references to four distinct contents.
The check covers retained owners. It cannot reconstruct discarded drafts,
prove UI authorization or native startup, or establish the complete
admission outcome. Contradictory or missing required evidence leaves
the report unavailable.

## Control charges at publication

The [control accounting check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/control_charges.rs)
derives the four selection changes from the original preparation,
consumer pages and input history using the registry's report binding.
The registry and selection must name the same H and supply identical
publication proof bytes for C.

At H the check recounts control usage for the run and workspace from the
same paired ranges used for report usage. It matches the collection, expectation and
run before-images by commitment. Earlier immutable inputs and producer
attachments must still be present. The new input key must be absent.

For each owner, the [balance check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_balances.rs)
requires both the report and control quota rows. Each row must match its
owner, resource, recounted usage and zero reservation. Its `lastCommit`
must resolve in the same epoch at or before H. The original proof must
commit that balance. Across consecutive proofs, a commit that leaves a
row untouched preserves its last known balance. A gap leaves any
intervening writes unknown. A later change visible through H invalidates
the supplied origin even if the totals agree. Selection, direct proofs
and retained ranges share one discovery budget.

At C the new input adds its entire key and committed value. Each mutable
replacement contributes its final size less its original size. The same
manifest must replace both control balances by this net amount, within
8 MiB per run and 64 MiB per workspace. The local proof must contain
exactly the three registry inserts, four selection changes and four
balance replacements derived for this case. Any extra effect, even an
unrelated debit, makes this publication unavailable. The header and
commit proof stay outside their own change set.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- report_proofs::charges`.
These tests isolate the eleven changes across the registry, local
controls and four balances. Only registry unit tests can omit the
control evidence from the registry check.

The [publication check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/publication.rs)
uses that same accounting result to check the approved scope, match the
producer's retained keys and verify [report evidence](first-report-producer-contract.md#retained-report-evidence).
One discovery budget covers all of these reads. An extra byte in both
control balances still fails even when the report and its evidence match.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- report_proofs::stream::publication`.
The tests change each commitment, omit a quota origin and swap the custody
ranges between two different predecessors. They also verify the original
receipt twice after a later assessment and reject its use as a balance
origin at H.

The [ledger checks](#quota-rows-and-direct-proofs-at-h) and
[physical control rows](#physical-control-rows-at-h) must agree at H.
The storage owner still owes complete coverage and authority for the
original commands. This check cannot establish shared custody, dependent
consumers or authorization to recover.

## Local collection membership

The [private Rust check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_consumers.rs)
compares five supplied ranges for the producer run at one predecessor.
It checks the collection and expectation rows against the task keys by
collection, the collecting task and the resolved stream lookup. The original
reservation and configuration determine the stream. Only the matching
active collection and collecting expectation with no selected report can
advance. Non-collecting rows must appear on both sides. A second reserved
task requires independent resolution and blocks this narrow case.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- report_consumers`.
The tests place the supplied examples at a synthetic view after the ledger
fixture's preparation. They check mismatched ownership, duplicate and
missing entries, stale pages and the shared budget through the final probe.

The [retained plans and preparation inventory](first-report-producer-contract.md#checking-for-a-task-missing-from-both-lookups)
can reveal a task omitted from both projections. The storage owner still
owes complete physical ranges, authenticated origins and the [other consumer
families](../superpowers/specs/2026-11-12-research-membership-publication-design.md#complete-discovery-and-the-positive-first-report-slice).
This check grants no publication or recovery authority.

## Retained input consumers

The [history check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/history.rs)
uses one supplied view of the producer run. It follows
the paired preparation and input revisions from 2 through the supplied
current pointer. Revision 1 belongs to the root. For every input that
contains the first report it requires a matching reverse lookup by the full
report source and input key. A later assessment cannot replace an earlier
consumer, even when both select the same report.

The check reuses the [original input and run transition](first-report-producer-contract.md#offline-check-of-the-input-and-run-changes).
The original parent runtime must resolve through the retained assessment.
The reporting child produces the next input with that decision unchanged.
A new parent generation can reassess the same selection at its own revision.
Each producer must match its retained attachment and the ordering of its
commit. A sequence within the epoch can identify only one change.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- input_tests::history`.
The tests use synthetic commit links. The reader still has to establish
complete ranges, original proofs, root and current pointer authority, and
custody. Corrections, changes of scope after reservation and other consumer
families remain outside this check. It neither writes storage nor restores
a live session.

## Direct proofs for local changes

The [offline verifier](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_proofs.rs)
checks supplied format-7 manifests against the commit links in the retained
history. Each input and runtime attachment must appear as an insertion at
its own origin. The collection, expectation and run must each have a prior
commitment that matches the corresponding before-image. One manifest at C
must then contain all four local changes, including the new input, with H
as its predecessor. Reading at a later header D still returns the changes
at C. A later assessment needs its own proof.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- report_proofs`.
The tests use partial synthetic manifests and a test-only command label.
They establish membership against supplied links. They cannot authenticate
the links, prove complete storage reads, authorize a command or account for
the remaining registry, custody and accounting effects. The production
writer and recovery path remain disabled.

### Original proposals and retirements

The [proposal check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_proposals.rs)
uses the plan order captured before preparation. For each submission it
resolves the plan's input revision and digest. The same commit must insert
the parent assessment, immutable plan, proposed plan control, pending task
and collecting expectation. The first submission creates the collection.

A replacement must switch the collection to the new task and retire the
previous plan and expectation together. Earlier assessments use the scope
and configuration of their own task. An approval or reservation for a
retired task contradicts this history, even if the short task ID matches.
Only the final proposal can reach reservation. Its reservation proof must
insert the original reservation and bind the same collection and expectation
from their unreserved values.

The [replacement tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_proposal_tests.rs)
use two synthetic plans and rebuild the commit links after changing effects.
All lookups and proofs share one discovery budget. These checks cover
[pre-reservation replacement](../superpowers/specs/2026-11-12-research-input-control-prefix-design.md#positive-prospective-collection-ownership).
They cannot establish a live grant, prove the complete command history or
resolve a pending replacement of a reserved task.

## Why the saved examples cannot form one history

The [authorization](research-authorization-components.md#ordinary-member-and-supplied-original-command-lookup),
[prefix](research-prefix-components.md#producer-and-historical-assessment-joins)
and [membership](research-membership-components.md#synthetic-registry-and-finite-effect-comparison)
examples agree on the frozen assignment. Each example supplies its
own assumptions. Run this read-only comparison from the repository root
to see why combining them would give misleading evidence.

1. The supplied preparation has sequence **4**. The receipt has sequence
   **1** in the same example epoch. Both sides of every replacement and
   the new input, head and receipt share one placeholder link. A first
   report cannot precede the preparation that authorized its child.
2. The sample request has **2 questions, 0 findings and 0 evidence references**.
   The one-file decoder requires one of each, including the exact file
   reference. This sample cannot demonstrate the one-file round trip.

```sh
node --input-type=module <<'JS'
import { readFileSync } from 'node:fs'
import { deepStrictEqual, notDeepStrictEqual } from 'node:assert'
function read(name) {
  const path = 'docs/validation/research-' + name + '-components.json'
  return JSON.parse(readFileSync(path, 'utf8'))
}
const member = read('authorization').ordinaryMember
const prefix = read('prefix')
const { registryComponents, effectComparison } = read('membership')
const { request, headRow, receiptRow } = registryComponents
deepStrictEqual(member.assignmentIdentity, prefix.chain.assignment.assignmentIdentity)
for (const [key, value] of Object.entries(request.stream)) {
  deepStrictEqual(member.assignmentIdentity[key], value)
}
deepStrictEqual(headRow.key, request.stream)
deepStrictEqual(receiptRow.key, { stream: request.stream, reportVersion: 1 })
const example = prefix.context.unqualifiedCommit
for (const row of [headRow, receiptRow]) deepStrictEqual(row.value.lastCommit, example)
deepStrictEqual(member.preparationCommit.storageEpoch, receiptRow.value.lastCommit.storageEpoch)
console.log(member.preparationCommit.commitSequence, receiptRow.value.lastCommit.commitSequence)
const { questionIds, findings, evidenceReferences } = request.report
console.log(questionIds.length, findings.length, evidenceReferences.length)
const bytes = x => Buffer.byteLength(JSON.stringify(x))
function size(key, value) {
  if (!value) return 0
  const { lastCommit, ...body } = value
  return bytes(key) + bytes(body)
}
for (const { location, before, after } of effectComparison.changes) {
  if (before) deepStrictEqual(before.lastCommit, example)
  deepStrictEqual(after.lastCommit, example)
  notDeepStrictEqual(before, after)
  console.log(location.table, size(location.key, before), size(location.key, after))
}
JS
```

The last four lines measure UTF-8 bytes of each sample key plus its value
with only the outer `lastCommit` removed. Changing field order leaves
these lengths unchanged. The run (2,061 bytes) and collection (470 bytes)
both change without growing. The expectation grows from 1,485 to 2,193
bytes and the input adds 3,503 bytes. The **4,211-byte increase** covers
only those four control examples. Comparing lengths alone would miss two
required replacements. The comparison omits report inserts, ledger changes
and the complete proof, so it establishes no transaction budget.

## Checks and restart condition

At the pinned revision the [baseline command](first-report-producer-contract.md#restart-check-on-2026-12-30)
passed 126 tests, including 50 one-file cases. The first command below
passed 88 more. The `report_outcome` filter selected **zero** tests.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- \
  taskmaster::hierarchy_storage::connection::research:: taskmaster::child_sources::
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- report_outcome
```

Start the verifier when the storage owner can supply the missing codecs,
independent reads and complete proofs from one attempt. The
[recovery check](../superpowers/specs/2026-12-30-first-report-transaction-design.md#recovery-after-an-interrupted-reply)
must resolve C twice after a later change D, preserve D and all charges,
and leave the child without inherited authority. Only the writer can
establish rollback. Missing evidence keeps the attempt and capacity fenced.
