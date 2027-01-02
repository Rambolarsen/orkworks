---
type: Contract Investigation
title: First research-report producer and publication contract
description: Source-traced first-report admission, history and effect obligations, with explicit research-profile and storage-catalog prerequisites instead of synthetic producer adoption.
tags: [orkworks, reports, preparation, producers, history, qualification]
status: draft
workflow_status: gate-2-investigate-research-source-closure
---

# First research-report producer and publication contract

Tracking: [#1089](https://github.com/Rambolarsen/orkworks/issues/1089),
[#742](https://github.com/Rambolarsen/orkworks/issues/742),
[#744](https://github.com/Rambolarsen/orkworks/issues/744),
[#746](https://github.com/Rambolarsen/orkworks/issues/746).
Source-owned specification gap: [#1689](https://github.com/Rambolarsen/orkworks/issues/1689).
Inspection base: `ae5e04cdbbd70c368c704c5086932d54dae2d57a`.

**Disposition: Gate 2 remains Investigate.** This derives the first-report
producer contract from accepted sources and identifies the concrete missing
research source/control profile. It chooses no new codec, default, command tag,
authority cutoff, migration or storage format. It supplies no dependent fixture,
runtime/native execution, model probe, adapter or executable plan. Existing
protocols, caps, source bytes and validation artifacts remain unchanged.

## What the earlier acceptance supplies

| Accepted input | Usable contract | Qualification limit |
| --- | --- | --- |
| [#742 report submission and correction](../superpowers/specs/2026-10-04-orchestrator-preparation-design.md#authenticated-report-submission) | Assignment-bound child capability, original runtime generation, stream/head/request rules, rate-before-lookup and atomic publication | A logical operation is not a closed research assignment/control producer or a native commit fence |
| [ResearchReport source codec](../superpowers/specs/2026-10-28-research-report-source-codecs-design.md#closed-descriptor-and-inherited-scalar-types) | Exact descriptor/findings/reference leaves and existing source digest, question/scope and excerpt joins | Valid report bytes cannot supply missing approved research source/custody |
| [Terminal storage registry](../superpowers/specs/2026-10-29-report-publication-profile-design.md#report-head-and-receipt-registry) | Compact head and v1 historical child request/receipt mapping, exact closed response | New writes in that profile are terminal user corrections only; it does not authorize initial child publication |
| [Fresh report-ledger acceptance](../superpowers/specs/2026-11-11-report-retention-initialization-design.md#scoped-owner-acceptance--2026-11-12) and [offline witnesses](report-ledger-initialization.md) | Explicit fresh workspace/run report zero-ledger creation and original proof joins | Every witnessed report balance is zero; no legal report-producing history or full child-profile initializer |
| [Terminal UI authority protocol](../superpowers/specs/2026-11-10-terminal-ui-authority-protocol-design.md#scoped-protocol-acceptance-and-component-handoff--2026-11-10) | Exact terminal/evaluation-only user-correction admission and receipt-v2 metadata | Cannot create an initial report, authenticate a child or extend child persistence past revocation |

## Source/control boundary found by inspection

The accepted [retained child source slice](../superpowers/specs/2026-10-31-child-review-source-preparation-design.md#outcome-and-selected-slice)
supports a verification worker or review/verification reviewer, not a research
producer. Its ability to consume existing report evidence is not the ability to
produce research reports. ChildSourcePlanV1 carries no research-question/task
grammar. The accepted [selected controls](../superpowers/specs/2026-11-02-child-launch-control-design.md#decision-and-selected-scope)
are explicitly direct execution: DirectDecisionV1 has researchNeeded false;
material research blocks that variant. ChildRunControlV1 has no researching or
synthesizing state. Do not relabel these records, set a new role/tag or substitute
an empty reviewInput to manufacture research eligibility.

The initial run_states snapshot is historical under that selected child profile;
current runVersion belongs to child_run_controls. The terminal report profile
instead defines its own terminal run_states variant as sole mutable version owner.
These placements are independently scoped contracts, not two counters that can
be updated interchangeably. A real research/terminal path must close its current
owner and full transition effects before either placement can be reused.

| Current source seam | Observed fact | First-report consequence |
| --- | --- | --- |
| [hierarchy_storage/mod.rs](../../crates/orkworksd/src/taskmaster/hierarchy_storage/mod.rs), mechanics module | Generic hierarchy mechanics are cfg(test); module states they cannot admit/publish an accepted production profile | A dormant helper is no real first-report publisher |
| [schema.rs](../../crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/schema.rs), CATALOG | Partial 17-family test fixture, explicitly not the accepted 33-family profile; no report_heads/report_receipts families | Empty tables or generic heads cannot establish this compact report registry |
| [reload.rs](../../crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/reload.rs), CLOSED_COMMAND_KINDS | Recognizes the string report-publication | Recognizing a tag supplies neither a producer nor its complete effects |
| [publication.rs](../../crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/publication.rs), journal_object / journal_child_metadata / journal_dependency | Separate generic object/metadata/edge journal operations, as bounded by the [accepted seam audit](../superpowers/specs/2026-10-31-child-review-source-preparation-design.md#merged-kernel-seam-check-and-handoff) | Sequential calls cannot stand in for one atomic report/head/receipt/run/preparation/resource outcome |

This is bounded source inspection, not proof that every differently named or
external writer has been inventoried. No Rust, database, native process or
application runtime was executed.

## Producer-owned admission and immutable history joins

The missing research profile must supply the following original records and
current controls. These are required joins, not newly defined record bodies.

| Producer-owned input | Exact obligation before first acceptance |
| --- | --- |
| Run/root | Original UI-admitted run, immutable bootstrap/configuration and run definition; workspace, current admissionEpoch/runSequence and retained current run/version owner agree |
| Research plan/task | Exact approved plan revision/digest and task, assigned sorted question IDs, question/source/stopping scope, report contract, configuration and approval history; retain full definitions rather than a report-shaped context |
| Reservation/allocation/attachment | One original attempt, successful reservation and frozen assignmentTaskVersion, original childSessionId/configuration/worktree allocation and unique lineage attachment; neither an ordinary session nor matching IDs reconstructs them |
| Current child runtime/report authority | Actual active sidecar/launch generation and assignment-bound ResearchReportCapability, checked before receipt lookup. This is separate from parent run/grant, ordinary workflow report and #744 evaluation authority |
| Live task versus frozen identity | expectedTaskVersion compares the actual live task control. Frozen assignmentTaskVersion remains the successful reservation snapshot; do not recapture/reset it to fit a report request |
| Source custody and complete membership | Approved question/scope/reference bindings, exact retained excerpt/revision or retrieval facts and source-owner inventory; neither a URL/path nor digest authorizes a fetch or proves bytes retained |
| Report resources and originals | Existing workspace/run report ledgers and all applicable preparation/control/source resources reconcile complete retained ownership, with legal original initialization proofs |

### Retained R2 requests do not close the live task-version join

Inspection of `r2-report-vectors.json` finds c1-v1, c2-v1 and o-v1 each use
expectedTaskVersion **1** with reportVersion 1. The component model's
[emptyCapturedState](r2-report-components.mjs) supplies task version 1, rather
than deriving it from actual reservation/start history. By contrast, the accepted
[selected reservation contract](../superpowers/specs/2026-11-02-child-launch-control-design.md#task-launch-and-ordinary-session-controls)
requires expectedTaskVersion+1 = frozen assignmentTaskVersion; its task versions
are positive. A successful reservation in that selected chain has version at
least 2, before any later live-control advances.

Those retained requests therefore cannot be adopted as evidence of that real
selected reservation chain. This does not invalidate their documented synthetic
source/CAS/correction tests or choose a new research task-version rule. The
research owner must close its actual current-version trace under the unchanged
reservation/one-attempt contract. A future producer witness needs its own exact
normalized request and fingerprint for that trace; never edit/reset counters or
silently rewrite the original R2 vectors to advertise admitted history. Report
descriptor bytes have separate source/lineage joins and are not automatically
qualified by changing the request's expectedTaskVersion.

## Exact first-report request and acceptance order

Use the existing child submitResearchReport operation, not terminal UI correction.
The normalized fingerprint remains schemaVersion 1, operation submitResearchReport,
the complete eight-field stream S, expectedTaskVersion, expectedRunVersion null,
expectedReportHead null and the complete accepted ResearchReport. reportVersion
is exactly 1; child author and runtime generations are sidecar-derived. The
descriptor includes contentDigest; request and descriptor independently fit 32 KiB.
No new route, transport field, token or digest domain is selected here.

1. Validate current assignment/child/runtime authority, current epoch, original
   owner/lease/health and authenticated child request rate before lookup. Ten
   requests per rolling minute per child still includes duplicates. Completed/
   cancelled final runs and ended/replaced child runtimes cannot replay a child
   receipt through a revoked capability. Stage completion alone retains the
   existing active-run reporting rules; a missing stage codec grants nothing.
2. Validate complete bounded schema, approved identity/question/scope/custody and
   sidecar-derived provenance. Reconstruct canonical request bytes and compare
   any accepted binding exactly, not just its digest. For initial publication,
   derive identity from original research assignment/runtime, not a predecessor
   report because none exists.
3. A proven authorized identical accepted request returns its original receipt
   before live task/head CAS, even after later correction. It changes no stored
   row, run/task counter, charge, material, snapshot or event. Changed bytes for
   the same accepted key conflict. Missing head/history/proof is not permission
   to manufacture an accepted retry or recreate version 1.
4. For a genuinely new request, prove complete stream/history absence, compare
   the actual live task version, then enforce exact initial version, all caps,
   full read-set/current source/consumer fences and the owning child cutoff.
   Any source/control drift denies this attempt; do not retarget the request.
5. Commit the complete source-owned effect below before success. New acceptance
   is 201 and exact accepted retry is 200 with identical closed response bytes
   `{schemaVersion:1,acceptedHead:H}`. Receipt inspection is not current-head
   proof, task success, capacity release, grant restoration or viewed marking.

This is the accepted logical order, not proof of its physical enforcement.
#744 claim-first remains excluded. The narrow terminal UI exception gives no
initial-child write permission after child revocation; transport abortion or
suppressed response cannot prove persistence denial. The actual research producer
must qualify its original cutoff without holding input-critical locks through
SQL/fsync or making ordinary stop wait for it.

## Complete publication responsibilities

These groups describe the required union, not an executable generic row list or
an approved complete command with a fabricated total. The report side has closed
shapes; active research/control/preparation/custody effects still require #1689.

| Effect group | Required source-owned change / preserved invariant |
| --- | --- |
| Immutable report | Insert exactly one research-report object for the validated descriptor and full #744 ReportIdentity. First acceptance fixes reportId for this exact stream; no overwrite or alternate-ID bypass |
| Authoritative head | Insert the compact report_heads[S] pointing to that version/digest; no duplicate generic head or maximum-version selection |
| Original receipt | Insert the original v1 submit request/response binding for `{stream:S,reportVersion:1}`. expectedTaskVersion is the original live CAS value, expectedRunVersion/expectedReportHead null. Do not add terminal v2 authorization or #744 slots/claim/lookup |
| Current run owner | Checked runVersion+1 once in the actual research current-state owner; no second mutable counter beside an initial seed or terminal cache. Terminal state is not created by report publication |
| Active preparation/collection | For every source-owner-identified affected active preparation, create its exact immutable input revision and current pointer/fences atomically as #742 requires. Report receipt itself creates no successful coordination outcome, task-version advance, plan completion, launch or capacity refund |
| Consumers/custody/dependencies | Include all actual source/custody and dependency effects identified by complete owning inventories. Preserve exact retained old references; do not invent report credibility/evaluation edges merely to populate a graph |
| Resources | Charge full new report object/head/receipt occurrences to existing run and workspace report ledgers; coalesce actual preparation/control/source/summary/custody owner deltas once per key. Do not initialize/reset a missing resource in this command |
| Publication controls | One header/new proof outcome with every logical before/after effect, required original proof links and physical lookup maintenance; no later journal call or post-commit registration to complete the command |

No new #744 evaluation, result, disposition, artifact, receipt credit or material
revision follows merely because a report exists. A research finding is not a
required-rework finding. Derive any genuine affected aggregate/lineage protection
from its exact source owners; unchanged material creates no revision. If required
unavailable/reconciling protection cannot commit, reject source publication rather
than expose a partial head. Source-run and dependent tracked-run detail snapshots
invalidate for visible changes even without a material change, before another
current read. Commit notifications are bounded hints after publication, not
history reconstruction or authority for automatic execution approval.

### Why first-report absence does not settle consumers

In a coherent store, an exact retained evidence reference cannot already resolve
an unaccepted/missing version-1 object. Such a dangling reference is corruption;
first publication cannot repair it by creating the target. However, active
research can already have task/report expectations, collection selections or
preparation relationships that are **not** references to an existing immutable
report. Absence of a head or incoming evaluation edge therefore proves neither
an empty active affected set nor that preparation/input updates are unnecessary.

The research owner must define those expectation/selection owners and complete
membership under the workspace boundary. Exact immutable evidence retention and
prospective stream/collection state are distinct responsibilities. Do not invent
a new dependency purpose, infer an empty set from a caller list or apply the
terminal evaluation-only exclusion to an active researching run. Read-only peers,
historical consumers, concurrent insertion/removal and purge must participate.
Count full discovery, repeated lookups and final validation under 100,000 visits;
overflow denies without truncation or split publication.

## Accounting, format and recovery boundaries

Preserve the independent 32 KiB descriptor/request ceilings, 512-byte complete
head-value ceiling, 2 KiB complete receipt key/value ceiling and eight total stream
versions; head keys still count in aggregate/command storage. Charge report
resource occurrences with only their named outer links
excluded; descriptor/request/response bytes and hashes retain accepted domains.
Run preparation/report still share 32 MiB, workspace report usage stays within
256 MiB and each smaller applicable source/control/preparation limit also wins.
Excerpt custody is additional real ownership/accounting, not made free by a
descriptor's digest or charged to #744 protected receipt pools by analogy.
Keep complete 16 MiB/4,096 changed-row and all retained logical/proof limits.
No complete byte/row total is qualified until all effect groups are enumerated.

The accepted terminal and fresh-ledger witnesses use **format-3** storage domains.
The accepted selected child/control catalog uses **format-4** and one complete
mandatory catalog, not alternative profiles chosen from present rows. A source
digest staying equal does not make differently committed rows, receipts or
manifests interchangeable. The fresh-ledger acceptance does not initialize the
full child/source/control/artifact resource set. #1689 must reconcile the chosen
research catalog, version placement, resource creation and command effects with
their owners before dependent complete-state fixtures. This document chooses
neither conversion nor a new/partial format-4 catalog.

Recovery must yield complete old/new state or unavailable reconciliation, preserving
original report/request/receipt/source/custody/proof/resource history. Never elect
the largest version, synthesize receipts from objects, backfill zero ledgers,
retoken old proofs, reset counters or restore volatile credentials. A proof tag,
receipt-only manifest, seed subject-preparation command or model-supplied producer
boolean cannot establish a legal creation/acceptance history. Denied operations
preserve retained bytes and do not opportunistically repair corrupt state.

## Required next source closure and review disposition

[#1689](https://github.com/Rambolarsen/orkworks/issues/1689) requests one concrete
source-owned research profile: question/task/configuration/plan grammar; original
approval/reservation/attachment/runtime joins; current research control/version
ownership; active preparation/collection/custody membership; and a complete
catalog/initialization/first-report effect and recovery map. Preserve accepted
report protocols and child cutoffs. Any new codec/default or semantic choice
needs scoped owner acceptance before dependent fixtures. This is a missing source
contract, not a request to reopen #740 research or run a native probe.

That closure must identify exact durable record families/keys, their source-owner
modules, complete indexes and transaction read/write sets. Repeating the abstract
owner obligations here is insufficient; it must make each affected set and
resource occurrence derivable without a caller-supplied completeness flag.

Real finish/cancel effects and complete terminal consumer/index membership remain
separate Gate 2 requirements. Existing R2 C1-required versus O-optional corrections
and current C2 failure retain their exact accepted bytes/material/snapshot oracles;
this investigation does not rewrite them or add production provenance. Keep
#1089/#742/#744/#746 open. This document is ready as a written contract investigation,
not a closed producer profile, Gate 2 completion or executable handoff.

Two bounded fresh read-only Luna reviews found no material correctness or builder
handoff defect. The correctness pass checked the captured-version inference,
authority/effect distinctions and accepted source citations. The builder pass
identified exact record-family/owner/index/read/write mapping as the next source
contract's central obligation; the author made that requirement explicit above.
No fixture, native process or runtime was executed by either reviewer. Review
qualifies this written investigation only, not the missing research producer.

## Immutable research-source proposal — 2026-11-12

The [research source-codec proposal](../superpowers/specs/2026-11-12-research-source-codecs-design.md)
under #1689 supplies concrete new immutable source grammar, distinct from the
accepted direct-execution variants. Captures/questions/excerpts, scope/configuration/
plan approval and original reservation/allocation/attachment identities are proposed
for scoped review. No source component fixture precedes acceptance. Prepared-input/
current-control/catalog/consumer/atomic publisher closures above remain open;
this is no complete producer or Gate 2 qualification.

## Accepted capture/scope component evidence — 2026-11-12

The owner has accepted the four immutable research-source choices for offline
source-component fixtures only. The [first bounded packet](research-capture-scope-components.md)
checks captures, questions, excerpts and immutable task scope against supplied
synthetic bindings. It does not close configuration/startup, original approval/
launch sources, prepared input, current controls, report consumers, accounting,
catalog or atomic first-report publication. #1689 remains open and Gate 2 remains
Investigate. All earlier source/control/report vectors retain their original bytes.

## Research configuration/startup component continuation

The [synthetic configuration/startup packet](research-startup-components.md) adds
complete v3 research source-shape, common evidence and startup composition checks
under the existing scoped acceptance. Actual capture/admission/model delivery and
tool mapping remain unqualified, as do the original source chain and all current
control/catalog/consumer/atomic-publication obligations above. Gate 2 remains
Investigate and #1689 remains open.

## Original research-source chain component continuation

The [source-chain packet](research-chain-components.md) supplies independent
synthetic original plan/approval/reservation/allocation/attachment/assignment
bytes, exact expected/frozen identity joins and research source-domain denials.
It embeds the startup packet unchanged. Prepared input, symbolic commit links,
native events and legal command history remain unqualified. Next written closure
is prepared input/current controls with exact original-versus-live version and
source-owner effect ownership; complete catalog/accounting/consumer/atomic
publication closure still follows. #1689 remains open and Gate 2 Investigate.

## Prepared-input/current-control prefix proposed

The [written prefix proposal](../superpowers/specs/2026-11-12-research-input-control-prefix-design.md)
now specifies a research decision/input variant, original-versus-live version
rules, sole current run owner, positive prospective collection/expectation
membership, local source/control row effects and planned module ownership.
Its normal no-intervening-event trace freezes assignment identity at 2 while
live task version reaches 7 before report admission; neither is a wire default.
Report-induced input revisions retain the old parent decision as stale.
All new choices await scoped review. Complete consumer/index/catalog, actual
ordinary/native bridge, report cutoff and first-report transaction/history
qualification remain open; earlier protocol/artifact bytes are preserved.

## First offline prepared-input and current-control component packet

The owner accepted the four [prefix choices](../superpowers/specs/2026-11-12-research-input-control-prefix-design.md#scoped-owner-acceptance-and-first-prefix-component-packet)
for offline fixtures only. The [new bounded packet](research-prefix-components.md)
builds a separate input-2-bound synthetic chain, retains parent assessment and
child invalidation origins in separate immutable rows, and compares four finite
current-control/collection views. Its report/head and CommitRefs remain supplied
assumptions. Earlier artifacts remain unchanged. This does not close legal event
history, actual currentness/authority, consumer/index completeness, shared resource
accounting, report cutoff, ordinary-session bridge or atomic publication. Gate 2
remains Investigate; no runtime/native work or executable product plan follows.

## Written membership and publication follow-up

The [research membership/publication proposal](../superpowers/specs/2026-11-12-research-membership-publication-design.md)
names the exact research source/control and compact report-registry reference
recipes, separate prospective versus immutable consumers, and original-to-final
first-report effect/accounting ownership. It proposes the existing child discovery
discipline for research and a narrow one-local-collection positive slice; unknown
or unsupported consumers remain unavailable. These new choices await scoped owner
review. The prefix fixture remains a component packet, not a consumer-completeness
proof. No catalog/version, actual producer/index/cutoff/ordinary bridge or runtime
qualification follows; accepted protocols and earlier artifact bytes are unchanged.

## Offline research membership and local-effect packet

The owner accepted the three [membership/discovery choices](../superpowers/specs/2026-11-12-research-membership-publication-design.md#scoped-owner-acceptance-and-offline-component-handoff)
for offline fixtures only. The [component packet](research-membership-components.md)
derives separate forward/reverse sets from unchanged prefix examples, retains
original assessment/runtime references, distinguishes inline from standalone
report sources, and compares four local input/control values. Its synthetic
request/head/receipt and supplied coverage/header assumptions qualify no global
consumer completeness, legal event history, real CAS or publication. Full catalog/
initializer/accounting/index/proof/cutoff/ordinary-bridge and runtime gates remain
open. Gate 2 stays Investigate; earlier protocols and artifact bytes are preserved.

## Fresh research initializer and catalog boundary proposed

The [written initialization/catalog proposal](../superpowers/specs/2026-11-13-research-initialization-catalog-design.md)
reconciles fourteen fresh workspace resource names, nine run names and five
assignment names, and proposes the original root admission as the initial
research current-control creation boundary. These new creation choices await
scoped owner review. The additive fifty-family inventory is a candidate, not a
complete catalog: direct-execution child authorization/control snapshots cannot
be cast into research preparation evidence. No format number/domain, physical
catalog, ordinary-lineage extension, initializer code or full-state/history
fixture is selected. Gate 2 remains Investigate; original artifact bytes and
accepted protocols remain unchanged.

## Offline research initializer values and charges

The owner accepted the two [initializer choices](../superpowers/specs/2026-11-13-research-initialization-catalog-design.md#scoped-owner-acceptance-and-offline-initializer-components)
for offline components only. The [value/charge packet](research-initialization-components.md)
compares fourteen workspace resource values, thirteen fresh admission resource
values, initial research current control, exact occurrence projections and
conditional logical counts. Origin/header/proof entries are unqualified labels;
there is no new header, manifest, row/change hash, complete store or legal
creation/publication history. The catalog/version, research original authority/
ordinary lineage and broader Gate 2 obligations remain open. Accepted protocols
and earlier artifact bytes are preserved; no runtime/native work follows.

## Research original-preparation authorization proposed

The [written research preparation proposal](../superpowers/specs/2026-11-13-research-preparation-authorization-design.md)
defines a new scoped late-saving/no-spawn policy, exact research intent/control
snapshots and authorization family, and original-commit source-kind resolution
through unchanged ordinary lineage bytes. These choices await scoped owner review;
the accepted direct-execution authorization is not broadened implicitly. The
candidate family count becomes 51 only conditionally and selects no format or
actual publisher. Catalog/index/proof/source/ordinary/native and complete history
qualification remain open. Gate 2 stays Investigate; accepted report/request/
head/receipt protocols and earlier artifacts remain unchanged.

## First-report readiness on current main

### Offline check of the input and run changes

The [private Rust codec](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/input.rs) checks two changes for the
[first retained-file report](../superpowers/specs/2026-11-12-research-membership-publication-design.md#first-report-read-set-and-original-to-final-effects).
It reconstructs the current input from the original parent assessment,
configuration, scope and captures. The next input adds the bound report
and records the reporting child as producer. The decision still names the
parent’s revision. Only the input pointer and version change in the run body,
so a paused run stays paused.

The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/input_tests.rs) compare the two format-7 row commitments
with the [membership example](research-membership-components.md). They use
distinct synthetic commit links for the [before and after views](research-prefix-components.md)
and exercise the 32 KiB input limit and the last permitted revision.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- \
  first_report_codec::tests::input_tests::
```

The reader still has to prove the original rows and runtime history, absence
of an earlier selection, and complete consumer membership. These checks
neither write rows nor establish a [recoverable outcome](#classifying-a-storage-outcome).

### Checking the four local research changes together

The [selection check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_consumers.rs) uses the same assignment and
predecessor for the [input and run](#offline-check-of-the-input-and-run-changes)
and the [collecting task](first-report-outcome-inventory.md#local-collection-membership).
The expectation selects the report added to the new input. Both the expectation
and collection advance once from their own versions. Shared commit numbers
must have matching digests. The run version must allow for preparation,
spawn intent and successful spawn within the intervening commits. The
[combined reader](first-report-outcome-inventory.md#original-child-start-at-h)
checks the original proofs for those [individual events](../superpowers/specs/2026-11-12-research-input-control-prefix-design.md#proposed-normal-version-trace-and-local-effect-contract).

The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_selection_tests.rs) compare all four original and final
row commitments with the [membership example](research-membership-components.md).
They use synthetic commit links. If any row differs, a version is exhausted
or the supplied lookup runs out of budget, the check returns no changes.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- \
  report_consumers::tests::selection::
```

The reader still owes physical coverage, original proofs, other consumers
and resource accounting. These four commitments alone cannot establish
[publication or recovery](../superpowers/specs/2026-12-30-first-report-transaction-design.md#what-commits-together).

### Checking for a task missing from both lookups

The expectation rows and the collection index can agree while both omit the
same task. Before returning any of the four changes, the
[selection reader](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_coverage.rs) compares the ordered plan
references at the report with those recorded before child preparation.
It checks the [retained inventory](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/retained.rs)
and its index against the preparation view, charging both ranges to the
same discovery budget as the report lookups.

Each submitted plan must resolve to its own source, plan control, task
control and original expectation. The reader compares the full task key,
configuration, scope, reservation and unchanged expectation body. For a
[superseded proposal](../superpowers/specs/2026-11-12-research-input-control-prefix-design.md#positive-prospective-collection-ownership)
it requires the unreserved pending task and a retired expectation. A pending
replacement or a cancelled plan needs separate disposition evidence.

The [tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_coverage_tests.rs) rebuild the index and byte
totals after changing the supplied rows. They cover omissions, invented
tasks and conflicting origins. The [direct proof check](first-report-outcome-inventory.md#original-proposals-and-retirements)
compares the supplied proposal, retirement and reservation changes with
these owners and the original inputs. The storage owner still has to
authenticate those commits and prove complete ranges and other consumers.

### Checking an empty stream before publication

A report with a different ID, version or runtime generation can occupy
the same stream. The [private stream check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_stream.rs)
uses the eight fields of the original reservation and assignment. At the
[predecessor H](../superpowers/specs/2026-12-30-first-report-transaction-design.md#what-commits-together)
it checks report keys for the producer run independently of the exact
stream lookup. Both ranges need a final empty probe for each of the four
families. These are the immutable objects, compact heads, receipts and
any competing generic heads. Every page, row and final probe shares the
selection budget. Selectors and owned key copies count toward the byte limit.

An older retained row or direct change for this stream defeats even two
empty answers. At publication C, inserting a report can agree with absence.
Replacing one proves it was already present at H. The
[tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_stream_tests.rs)
change only the reservation to distinguish a different stream. A
[later parent assessment](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_proof_tests.rs)
still uses the original H.

This checks supplied evidence offline. A storage owner must still prove
complete ranges, authenticate the history and recheck it through commit.
The [registry check](first-report-outcome-inventory.md#registry-commitments-and-report-charges)
separately verifies the insertions and report charges at C. Neither check
establishes other consumers, custody or durable recovery.

### Comparing the registry with the selected report

The [private publication check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/publication.rs)
requires both projections to name the same H, C and original manifest.
It rebuilds the request and receipt with the supplied original task
version. Selection must then use that report. The [approved scope](../superpowers/specs/2026-11-12-research-source-codecs-design.md)
fixes the complete question list and the exact excerpts a finding may cite.
A source can support a finding if one of its questions names that source.

Suppose the retained rows at H charge an older object for the same stream
but the owner range is empty. Each projection can pass separately. The
check compares every report key for the producer run in both directions.
Other runs still count toward workspace usage. The same read budget
covers the [original balances and their proofs](first-report-outcome-inventory.md#control-charges-at-publication),
both reads of the publication manifest, the [SQLite report ranges](first-report-outcome-inventory.md#report-ranges-at-h),
the [quota and proof lookups at H](first-report-outcome-inventory.md#quota-rows-and-direct-proofs-at-h),
the [ten control tables](first-report-outcome-inventory.md#physical-control-rows-at-h),
the [original run records](first-report-outcome-inventory.md#original-run-records-at-h),
the [draft and artifact histories](first-report-outcome-inventory.md#draft-creation-and-capability-artifacts-at-h)
and the [physical evidence and dependencies](first-report-outcome-inventory.md#physical-evidence-and-dependencies-at-h).

The [offline tests](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/report_publication_tests.rs)
alter each of eleven effects and recompute the manifest digest. These
effects cover three registry inserts, four local controls and four
balance changes. After a later parent assessment the tests read the same
request, receipt and source twice. The in-memory SQLite fixture checks
the original report, run, control and evidence rows, every
[quota owner](first-report-outcome-inventory.md#quota-rows-and-direct-proofs-at-h)
and each required direct proof through H against the supplied records.
It reconstructs the earlier report and assignment record charges at their
original commits and checks each run's control balance at H. The reader
still owes the provenance of that snapshot, coverage of the remaining
families, live ordinary-session evidence and shared custody. Durable
acceptance and crash recovery remain open.

### Retained report evidence

The [custody check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/custody.rs)
starts with retained assignment evidence sources at H, including sources
that no evaluation cites. For a report source it resolves the full report
identity and validates the immutable descriptor against its original
profile. It checks the canonical byte count, content digest and source
key, then derives the exact `evaluation-evidence` dependency. Both lookup
directions must return that same set. The profiles and both lookups share
the original discovery budget and each requires an end probe.

A reference to the first report before publication cannot resolve at H.
Publication cannot create or delete report evidence to repair that gap.
Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- report_proofs::stream::publication`.

The [source-to-report mapping](../superpowers/specs/2026-10-29-report-publication-profile-design.md#complete-consumer-discovery-and-retained-edges)
must agree with the original SQLite rows. The link must be present when
the source is inserted and the report must exist by then. This check
cannot establish repository-wide shared custody or which dependent runs
require invalidation.

### Retained evaluation citations

At H the [citation check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/citations.rs)
reads every supplied retained evaluation, including earlier revisions.
It binds the evaluation reference to the body, owner run and exact
[earlier result](first-report-outcome-inventory.md#assignment-objects-and-heads-at-h).
It recomputes the approved criteria and rubric digests and checks all
outcome IDs, including optional criteria. A rework finding must point to
one or more failures in that revision. Only required criteria, quality
dimensions and the rating qualify. An informational finding has no targets.

Each distinct source key cited by an outcome or finding must resolve to
the exact retained evidence object. Repeating a citation across locations
creates one dependency per revision and source. The [physical reader](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/physical_owners.rs)
requires empty payload and evaluation artifact tables. That rules out
output sources, even uncited ones, child reviews and performance reviews.
Each result can have one user review and one correction. A replacement
stream requires a separate invalidation record. A dispute requires another
eligible review of the same result. This snapshot supports neither.

Both dependency lookups must contain the full set of evaluation-to-source
and source-to-report keys. The same keys must exist in storage, with a
direct insertion proof for every link and each immutable endpoint.
The [assignment history check](first-report-outcome-inventory.md#assignment-objects-and-heads-at-h)
requires each evaluation and result revision to advance its own head in
the insertion proof. The reader compares the stored target and commit
link with that history. First publication cannot change these records,
sources or their links at C. The reader checks the stored user identity
and reporter fields. It still needs independent evidence of authorization,
candidate finalization, output provenance, disposition and eligibility.

### Original proposal for a retained result

The [candidate comparison](first-report-outcome-inventory.md#original-result-candidates)
checks what was proposed for each stored assignment result. It uses the
root bootstrap's output declarations or the frozen research child's empty
output contract. It cannot establish that a producer held a result grant.
The [research role](../superpowers/specs/2026-11-12-research-source-codecs-design.md)
permits report actions only. Synthetic assignment histories exercise the
record checks and confer no authority on that child.

To establish [finalization](../superpowers/specs/2026-10-25-hierarchy-candidate-command-manifests-design.md#exact-state-lookup-and-index-contract),
the owner still needs the original admission and outcome receipts, claim
and retry lookup, candidate work, reserved credits and related accounting
changes. The offline reader requires empty `candidate_work`,
`receipt_slots`, `claim_proofs` and `mutation_lookup` tables.
Neither the result revision nor a matching proposal identifies a receipt
slot or proves acceptance. Keep production publication and recovery closed.

### Retained report and assignment runs

The [owner check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/owners.rs)
checks each [historical seed](../superpowers/specs/2026-10-28-root-preparation-effects-design.md)
against its workspace, run, initial input and input digest. Every retained
report, assignment result and evaluation needs a run admitted before its insertion.
The report producer and evaluation subject can belong to different runs.
The assignment must name its run's parent. A root assignment must match
the full identity in that run's preparation receipt. A child assignment
must match the single frozen child in the supplied preparation. These
checks also apply to an unassessed review with no citations.
First publication cannot change these seeds.

The [physical check](first-report-outcome-inventory.md#original-run-records-at-h)
joins the complete `run_states` range at H to the earlier inventory and
direct insertion proofs. It checks the publisher's last selector write.
For each retained research root, the [admission check](first-report-outcome-inventory.md#original-research-admissions)
compares the original controls, fresh balances, summary capacity decision
and charges with the complete set of changes in that admission. The
[root and parent check](first-report-outcome-inventory.md#root-preparations-and-parent-attachments-at-h)
joins each original preparation to the draft deletion, approval fields,
parent reservation and subsequent runtime proofs. Each retained capability
reference also needs the [original draft insertion](first-report-outcome-inventory.md#draft-creation-and-capability-artifacts-at-h)
and a separate charge.

For the publishing child, the [launch records](first-report-outcome-inventory.md#original-launch-records-at-h)
must link the proposed plan, original approval, task reservation,
allocation intent and recorded allocation to the same preparation.
The reader compares their source insertions, control transitions and
charges with the original proofs. The
[attachment check](first-report-outcome-inventory.md#original-child-attachment-at-h)
requires the original assignment, authorization and ordinary lineage in
the same snapshot. It compares the preparation proof, initial summary,
five assignment balances and source charges. The
[start check](first-report-outcome-inventory.md#original-child-start-at-h)
requires a separate intent and successful start. The physical task
version must match the report receipt, and the session must match the
reporting runtime. The reader checks [each launch step](first-report-outcome-inventory.md#separate-launch-outcomes)
against its own set of changes. Even a valid peer report needs a
separate commit. The stored links cannot establish live child authority.

The [named owner check](first-report-outcome-inventory.md#named-owner-tables-at-h)
requires the 30 unsupported tables to be present and empty. The
[local publication](first-report-outcome-inventory.md#control-charges-at-publication)
must account for the entire effect set. A missing table, an undisclosed
consumer in one of those tables or a separate write in the same proof
makes this example unavailable.

Given a second snapshot at the original publication, the
[stored change check](first-report-outcome-inventory.md#stored-changes-from-h-to-c)
also compares each physical effect with the proposal. It requires the
original receipt, the retained proofs and the exact run and workspace
balances. The comparison grants no retry or delivery authority.

The [retained acceptance check](first-report-outcome-inventory.md#retained-acceptance-at-a-later-header)
also compares the original submitted bytes against a later SQLite
snapshot after consecutive assessments by the same parent. It requires
the original predecessor and direct proofs for publication and every
later assessment. Reading the receipt leaves the newer input, header
and balances in place.

Profile selection, predecessor provenance, fresh
ownership and command dispositions still require independent evidence.
The seed cannot establish live tracking or a visible change. The
[membership contract](../superpowers/specs/2026-11-12-research-membership-publication-design.md#complete-discovery-and-the-positive-first-report-slice)
requires separate proof of repository-wide custody, current tracked runs
and snapshot invalidation before activation.

### Snapshot invalidation at first publication

The private [snapshot check](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/first_report_codec/snapshots.rs)
compares two supplied observations bracketing one invalidation step after
commit C, or one exact retry in the same sidecar lifetime. Both sets of
pages identify C as the committed position. Each pairs owner-validated
visible inputs with independent tracking observations by run in the
report workspace. A missing lookup cannot stand for an untracked run.
The four ranges, their end probes and both generation observations share
the discovery budget.

First publication must change the producer’s visible inputs. A change
in detail, navigation or availability advances a tracked run once, even
if its summary is unchanged. Historical retention alone leaves the
version intact. A change at the maximum version requires the terminal
exhaustion fence. Publication cannot allocate or discard slots. An exact
retry preserves all observed inputs and slots.

Run `cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- first_report_codec::tests::snapshots`.
This checks the supplied transition only. The [projection owner](../superpowers/specs/2026-10-20-hierarchy-read-recovery-design.md#coherent-publication-and-reads)
still owes authoritative dependency coverage, exact visible input bytes,
live tracking and ordering before current reads resume. A dependent run
omitted from all supplied ranges cannot be discovered by this comparison.
No runtime caller, notification, storage or transport change is included.

### Ordinary child and report candidate on 2027-01-01

The ordinary owner can identify one attempt in the model. The hierarchy
writer still has no qualified route from that attempt to a durable report.

1. [`OriginalSession::capture`](../../crates/orkworksd/src/session_application/research_bridge.rs)
   retains the creation identity, directory, Codex model, runtime identity
   and references to the original workspace adoption and lease.
   `bind_research` consumes that admission and checks the reviewed startup.
   [`ResearchPreparation::verify`](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research.rs)
   checks the reservation, plan, allocation, ordinary lineage and original
   preparation proof. The launch pairs the verified assignment with a
   fresh 32-byte generation and checks ownership around delivery.
2. [`PendingStart::confirm`](../../crates/orkworksd/src/session_application/research_bridge/start.rs)
   requires a matching successful start. It builds the [session body](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/startup.rs)
   outside the workspace and session locks. A report needs the revocation
   handle captured from that runtime at confirmation. `observe_report`
   rechecks the executable, catalog, directory, workspace, session and
   runtime. `ReportObservation::source` lends the assignment, generation
   and body together only when the run's cancellation handle and the captured
   handle belong to the same open waiter. No production owner supplies `Spawned`.
3. [`ResearchRun::apply_report`](../../crates/orkworksd/src/taskmaster/orchestration.rs)
   checks the current binding. [`check_observation`](../../crates/orkworksd/src/taskmaster/orchestration/ordinary.rs)
   joins the assignment and generation to the run, approval and exact child. `stage_report`
   requires the running child and charges its rate before receipt lookup.
   For a new report, `install` asks the
   [waiter](../../crates/orkworksd/src/runtime/session_runtime/waiter.rs)
   to reserve the staged run, order it against Stop and cancellation and
   settle it in memory. Delivery and replay require another open check.

The [offline comparison](first-report-outcome-inventory.md#first-submission-from-the-ordinary-child)
checks that source and the submitted bytes against the same proposal and
stored successor. A fresh disposable child cannot claim another child's
report. The checked submission ties [later reads](first-report-outcome-inventory.md#retained-acceptance-at-a-later-header)
to the original member, binding and direct proofs. A separate
[prior-state check](first-report-outcome-inventory.md#checking-for-unchanged-prior-state)
can compare two supplied views at H. Neither comparison establishes the
writer's decision. The [in-memory transaction tests](first-report-outcome-inventory.md#reading-after-commit-or-rollback)
pair an explicit commit or rollback with a fresh read on the same
connection. No production call keeps the ordinary observation valid through
commit or passes it into a hierarchy transaction. The
[approved design](../superpowers/specs/2026-12-30-first-report-transaction-design.md#one-writer-and-two-decisions)
gives that transaction to the hierarchy writer.
[ADR 0090](../adr/0090-workspace-hierarchy-sqlite-transactions.md) describes
its private worker. [ADR 0106](../adr/0106-joint-child-preparation.md)
allows a shared connection on the ordinary worker only for a separately
qualified linked workspace. The [production opener](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs)
still refuses before path access.

The [cutoff](../superpowers/specs/2026-11-30-first-research-report-cutoff-design.md#publication-order-to-qualify)
requires the owners to cover the interval after the last check, including
after the commit hook returns. Each check below ends before durability.

| What could change | What the model checks | What the writer still needs |
| --- | --- | --- |
| Resume or replacement | `OriginalSession::inspect_at` checks identity, generation, lifecycle and resume state under short guards. [Resume](../../crates/orkworksd/src/session_application.rs) can replace the handle under its own guards. | Exclude replacement through settlement. Restoring the original handle or lease cannot revive an observed mismatch, even within one callback. Changes between samples can still escape detection. |
| Exit, driver loss, Stop or cancellation | The waiter orders reservation against observed exit and the decision against revocation. Driver loss can veto installation in memory. [Runtime finalization](../../crates/orkworksd/src/runtime/session_runtime.rs) runs separately. | Attach those decisions to the exact staged transaction. Preserve a winning reservation across natural exit, deny delivery after closure and keep Stop responsive. |
| Final completion or loss of authority | The run checks its binding and closes the report handle on completion or workspace loss. | Order the original grant, epoch, owner and health checks against durable acceptance. A borrowed source grants no authority. |
| Workspace lease or namespace | The bridge checks adoption and lease identity, the allocation, directory and executable. | Prove the same owner and namespace through commit. Holding a reference alone cannot prevent replacement. |
| Ordinary lineage or revision | The reader matches the preparation member and the confirmed session body at revision 2. | Prove the ordinary record and lineage remain current. The model has no durable revision owner. |
| Hierarchy header or read set | The offline checks compare H with a second view at H, the publication at C or a later parent assessment. | The qualified writer must serialize the original reads, including absences, and all effects under the same header. |

Input and lifecycle locks cannot span storage I/O or delay Stop. Keep
publication, fault trials and restart qualification gated.

### Restart check on 2026-12-30

**Durable first-report recovery remains unverified** at
[56a327d5](https://github.com/Rambolarsen/orkworks/commit/56a327d58aebe21a5db953c5a4487212a5433145).
The [production opener](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs)
still refuses the profile before path access. The
[route preflight](../superpowers/specs/2026-11-30-first-research-report-cutoff-design.md#scoped-approval-and-qualification-plan)
stops here. No production owner can reopen a report transaction for the
original child and attempt.

All 125 selected tests passed on macOS 27.2.1 arm64 with no skips.
The suites exercise separate paths.

| Tests | What survived or was refused |
| --- | --- |
| 3 admission | The opener refused a fresh path and preserved existing files on refusal. |
| 55 [journal mechanics](../../crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/tests.rs) | Process exit inside the commit hook rolled back a configuration write. Exit after commit preserved the object, both quota charges and one new proof across reopen and exact retry. The [journal](../../crates/orkworksd/src/taskmaster/hierarchy_storage/mod.rs) compiles only in tests. |
| 5 [waiter cutoff](../../crates/orkworksd/src/runtime/session_runtime/waiter/cutoff_tests.rs) | Stop or cancellation before the decision left no synthetic row. A winning commit preserved one row on reopen. |
| 13 [ordinary bridge](../../crates/orkworksd/src/taskmaster/orchestration/tests/ordinary_cutoff.rs) | Publication and replay required the original cancellation handle. The [report decision](../../crates/orkworksd/src/taskmaster/orchestration.rs) installed state in memory. |
| 49 [one-file trial](../../crates/orkworksd/src/taskmaster/orchestration/challenge/tests.rs) | The trial checked exact retries in memory. After dropping a trial that had read the file, a fresh trial could not use the file or request to reconstruct that read. |

Run from the repository root at the pinned revision.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- \
  taskmaster::hierarchy_storage::admission_tests:: \
  taskmaster::hierarchy_storage::mechanics:: \
  runtime::session_runtime::waiter::cutoff_tests:: \
  taskmaster::orchestration::tests::ordinary_tests:: \
  taskmaster::orchestration::challenge::tests::
```

The earlier name search below is historical. The [one-file decoder](../../crates/orkworksd/src/taskmaster/orchestration/challenge/submission.rs)
now recognizes `submitResearchReport`. The [retained-row accounting](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection/research/retained.rs)
recognizes lineage, collections and expectations. Neither writes a transaction.
Reopen qualification when the original assignment and current runtime can
be tied to one owning transaction and its recovery reader. After restart,
check the [complete effects](#complete-publication-responsibilities) and
original receipt before retry. An [uncertain outcome](#classifying-a-storage-outcome)
keeps the slot occupied.

The [first-report evidence inventory](first-report-outcome-inventory.md)
traces each required effect at a later revision and checks whether the
saved examples can establish one original acceptance.

### Earlier source inspection

Inspected main at [`52c49f47`](https://github.com/Rambolarsen/orkworks/commit/52c49f475bb124016385c438c2ead8d6559bdfbd).
This checkpoint is limited to the accepted single retained-file research task
and its first child report. Gate 2 remains **Investigate**.

| Area | Verified evidence | Missing qualification |
| --- | --- | --- |
| Original child and live version | The [prefix](research-prefix-components.md) links the approved source, reservation, attachment, original child runtime, and before-selection controls. The [membership packet](research-membership-components.md#synthetic-registry-and-finite-effect-comparison) uses live task version 7 and preserves frozen assignment version 2. | The actual child producer must supply current authority, ownership, and cutoff. The retained R2 request with expectedTaskVersion 1 remains a separate synthetic example. |
| Request and first selection | The membership packet retains a normalized first request, compact head, and original receipt example. Its finite comparison moves run 10→11, input 2→3, and collection and expectation 2→3. Task version stays 7. | Prove absent report history and derive the complete consumer set from owning indexes, including prospective expectations. New input, report, head, receipt, custody, and every affected fence must publish in the same outcome. |
| Preparation and resources | The [authorization packet](research-authorization-components.md) checks original intent and ordinary lineage with supplied provenance. The [initializer contract](../superpowers/specs/2026-11-23-research-initializer-manifest-design.md#scoped-owner-acceptance--2026-11-23) requires resource creation at the original owning outcomes. | Resolve actual prepared-child lineage and each original ledger. Derive full occurrence charges from the publication's before and after records, including required indexes and proof links. |
| Command and storage | The [accepted command recipe](../superpowers/specs/2026-11-23-research-command-proof-design.md#scoped-owner-acceptance--2026-11-24) covers capture, revalidation, one atomic publication, and operation-specific historical retry. The [accepted format 7 boundary](../superpowers/specs/2026-11-24-research-physical-profile-design.md#scoped-owner-acceptance--2026-11-24) supplies the written storage and proof mapping. | A complete history must join the original admission and first acceptance to real before and after commits, retain direct proofs and the original receipt, and account for the complete command. Physical storage cost and crash recovery remain unqualified. |

The [stage-cancelled report witnesses](research-stage-report-components.md)
show report selection and explicit continuation under a supplied historical
cancellation. The [execution-launch packet](research-execution-launch-components.md)
exercises the later execution branch after separately approved research.
Neither establishes the original research child or the first report's atomic
publication. The component packets preserve the accepted request, head, and
receipt bytes. Their measurements cover represented records, so they establish
no complete command budget.

The inspected [production storage opener](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs)
returns `unqualified profile` before reading the storage path. The exact names
`submitResearchReport`, `research_expectations`, and `research_collections` had
no matches in the inspected Rust and Electron-main source. This is a bounded
source observation.

The missing evidence must join original ordinary-session lineage, the
child runtime and the owning transaction for the same first acceptance.
Keep runtime, native work, complete history fixtures and activation behind
their existing approvals.

## Cutoff qualification evidence

For one retained-file first report, distinguish the [waiter reservation](../superpowers/specs/2026-11-30-first-research-report-cutoff-design.md#accepted-natural-exit-cutoff)
from the [transaction decision](../superpowers/specs/2026-11-30-first-research-report-cutoff-design.md#accepted-stop-and-cancellation-cutoff).
Delay waiter observation and driver delivery separately. For both explicit
stop and run cancellation, prove zero report effects if the veto wins before
the decision. If the decision wins, prove independent stop progress and no
stale delivery, replay or run revival. On recovery require either the complete
original outcome or proven rollback. Retain ownership and capacity while
uncertain. Actual lineage and durable publication remain unqualified.
Gate 2 stays Investigate.

## First-report transaction and recovery evidence

**Verdict for [#3352](https://github.com/Rambolarsen/orkworks/issues/3352) at
[4c226988](https://github.com/Rambolarsen/orkworks/tree/4c2269887e9f1a4e975270ae82a0b1e295c1ea5b) — unavailable.**
The [production opener](https://github.com/Rambolarsen/orkworks/blob/4c2269887e9f1a4e975270ae82a0b1e295c1ea5b/crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs)
refuses the profile before touching the path. The [mechanical store](https://github.com/Rambolarsen/orkworks/blob/4c2269887e9f1a4e975270ae82a0b1e295c1ea5b/crates/orkworksd/src/taskmaster/hierarchy_storage/mod.rs)
is compiled only for tests. Inspection of Rust and Electron main found no
`submitResearchReport`, `ResearchReportCapability`, `orkworksHierarchyPreparation`
or `ordinary_child_lineage` entry point under those names. No identified
owner joins an original child, its live attempt and a durable report.
Stop qualification here under the [route preflight](../superpowers/specs/2026-11-30-first-research-report-cutoff-design.md#scoped-approval-and-qualification-plan).

### What the existing tests establish

On macOS 27.2.1 arm64, all 66 selected tests passed with the locked
dependencies and disposable test directories. These covered three admission
tests, 53 mechanical storage tests and ten runtime tests. No live report,
native coding session, new fault injection or platform durability trial ran.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- \
  taskmaster::hierarchy_storage:: session_runtime::waiter:: \
  backpressure_flooding_runtime waiter_closes_before_driver \
  runtime_exit_reports_nonzero_child_status evaluation_close_driver_task_abort
```

| Observation | Limit of the evidence |
| --- | --- |
| [Production admission tests](https://github.com/Rambolarsen/orkworks/blob/4c2269887e9f1a4e975270ae82a0b1e295c1ea5b/crates/orkworksd/src/taskmaster/hierarchy_storage/admission_tests.rs) check fresh paths and byte preservation for partial, empty and unknown files. | Preserving an adjacent journal file on refusal never exercises hot-journal recovery. |
| [Waiter and driver tests](https://github.com/Rambolarsen/orkworks/blob/4c2269887e9f1a4e975270ae82a0b1e295c1ea5b/crates/orkworksd/src/runtime/session_runtime/waiter.rs) cover one candidate, exit, veto and replacement. | No transaction consumes the reservation. They cannot order run cancellation and Stop against the later decision. |
| [Mechanical reopen tests](https://github.com/Rambolarsen/orkworks/blob/4c2269887e9f1a4e975270ae82a0b1e295c1ea5b/crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/tests.rs) accept a clean chain and reject deleted proofs, altered bodies and a superseded quota row even when totals match. | The [verifier](https://github.com/Rambolarsen/orkworks/blob/4c2269887e9f1a4e975270ae82a0b1e295c1ea5b/crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/reload.rs) walks a contiguous fixture chain. Recognizing `report-publication` supplies neither report history nor a recovered receipt. |

At the inspected revision, `mid_command_failure_rolls_back_every_row`
checked only the injected error and a fixed maximum proof sequence on the
original connection. The [injection point](https://github.com/Rambolarsen/orkworks/blob/4c2269887e9f1a4e975270ae82a0b1e295c1ea5b/crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/connection.rs#L226-L262)
precedes proof insertion, so that sequence alone could miss a surviving
object or quota charge.

The [#3354 regression test](https://github.com/Rambolarsen/orkworks/issues/3354)
reopens the same epoch after the injected failure. It checks that the
configuration object is absent and both quota rows, the latest header
reference and the complete proof history are unchanged. It then commits the
same configuration and reopens again to verify the object, both byte
charges and one new proof linked to the previous header. This covers an
injected failure before commit in the test journal.

The [#3369 test](https://github.com/Rambolarsen/orkworks/issues/3369)
exercises process exit inside SQLite’s commit hook. A child opens the same
temporary database and uses a one-page cache with spilling enabled. It exits
without dropping the transaction. Before reopening, the parent requires the
hook’s exit code, a nonempty rollback journal and a changed database file.
This last check rules out a pass with all changes still in memory. SQLite
must remove the journal on recovery and satisfy the same rollback and
successful-write checks as above.

The hook runs before SQLite completes the commit. This case cannot establish
the outcome of interruption at a later sync or journal deletion, power-loss
durability or first-report publication.

The [#3374 test](https://github.com/Rambolarsen/orkworks/issues/3374)
covers the other side of commit. The child exits after the configuration
write succeeds, without returning its commit reference. Before retrying,
the parent reopens the same epoch and verifies the exact object, both
quota charges and one new proof extending the original history. It then
repeats the identical write and checks the returned commit reference.
A second reopen must show the same header, object, quotas and proofs.

No other write intervenes. The test journal returns its current head for
an identical object. This case cannot establish historical receipt lookup
after a later commit, authority to retry a report or power-loss durability.

### Ordering a reserved candidate against stop and cancellation

The [#4232 waiter tests](https://github.com/Rambolarsen/orkworks/issues/4232)
exercise the [accepted cutoff](../superpowers/specs/2026-11-30-first-research-report-cutoff-design.md#accepted-stop-and-cancellation-cutoff).
The waiter consumes one reservation for the original runtime and compares
the complete staged bytes. Explicit stop and the cancellation handle set
the same revocation bit that the decision checks atomically. An observed
exit after reservation closes delivery. Losing the driver, the waiter or
the original runtime still invalidates the candidate.

Run the five focused tests with the locked dependencies.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- \
  runtime::session_runtime::waiter::cutoff_tests::
```

Two tests stage one synthetic row in a disposable SQLite transaction.
Each runs the following cases with a separate thread issuing either the
ordinary stop signal or a close on the captured cancellation handle.

| When the other thread acts | What the test requires |
| --- | --- |
| Inside the commit hook before the decision | The veto completes while the hook waits. SQLite rejects the commit and a read-only reopen finds no row. |
| Inside the hook after the decision | The veto completes before the hook returns. Reopening finds exactly the staged row and the original runtime rejects delivery. |
| After commit returns | The row survives reopening. A second reservation and delivery both remain closed. |

Only tests attach this waiter and supply candidate bytes. The fixture
has no authenticated report, receipt, hierarchy writes or live run owner.
It neither stalls disk I/O after the hook returns nor exercises crash
recovery. The [remaining gates](#remaining-gates-transferred-unchanged)
still apply before a real report can use this order.

The [ordinary bridge tests](../../crates/orkworksd/src/taskmaster/orchestration/tests/ordinary_cutoff.rs)
use the same waiter with a disposable session and the complete staged Rust
run state. The bridge moves that state into the reservation. No second
candidate or serialized report is supplied. Tests interrupt before admission,
after reservation, after the decision, after installation and during receipt
replay. They check the saved report, run versions, charge count, occupied
slot and whether the caller receives a response. The
[waiter test](../../crates/orkworksd/src/runtime/session_runtime/waiter.rs)
checks that the decision alone cannot open replay. Waiter or driver loss
before atomic installation restores the original state. Later loss closes
replay and preserves the installed state. A separate
[owner check](../../crates/orkworksd/src/session_application/research_bridge/start/tests.rs)
changes the runtime or workspace lease and restores its earlier identifiers.
The old observation stays retired. These are in-memory decisions only.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd -- \
  taskmaster::orchestration::tests::ordinary_tests:: session_application::research_bridge::start::tests:: \
  runtime::session_runtime::waiter::tests::only_an_installed_report_opens_replay_and_survives_later_failure
```

### Classifying a storage outcome

The journal fixture maps a failed commit to `physical database`. Both
[rusqlite 0.32.1](https://docs.rs/rusqlite/0.32.1/src/rusqlite/transaction.rs.html#186-247)
and the [locked version](../../crates/orkworksd/Cargo.lock) used by the
in-memory check (0.41.1) execute SQL on commit. Drop attempts cleanup for
an active transaction and discards the cleanup result. A commit error
alone cannot certify rollback. The in-memory check requires a successful
explicit rollback and an unchanged prior state to confirm that outcome.
The fixture opener also initializes zero-length stores. Recovery of a known
attempt must never create a replacement epoch to infer absence.

| Owner evidence after reopening | Disposition |
| --- | --- |
| Same workspace and epoch, exact original request and predecessor H, complete successor C and all [publication effects](#complete-publication-responsibilities) with original proof links | Preserve that acceptance once. Require current authority and rate checks before retry lookup. Suppress stale delivery and preserve cancellation. |
| Proven rollback or complete absence of every attempted effect, accounting separately for independent lifecycle writes | Deny the attempt. Stop or cancellation before the commit decision requires this result even if reservation won. |
| Missing store, wrong epoch, incomplete proof, ambiguous order, partial effects or uncertain commit | Keep the original owner and capacity, block dependent work and reconcile. Never infer success or replay from a changed head, error or timeout. |

The [fixture settings](https://github.com/Rambolarsen/orkworks/blob/4c2269887e9f1a4e975270ae82a0b1e295c1ea5b/crates/orkworksd/src/taskmaster/hierarchy_storage/mechanics/schema.rs)
request DELETE journaling and EXTRA synchronization. Physical verification reads
page size and journal mode. It does not verify effective synchronization or
macOS fullfsync. No storage adapter qualifies from these tests. The
[crash evidence requirements](hierarchy-writer-storage-qualification.md#storage-and-crash-evidence-packet)
still apply to the actual transaction, including interrupted journal writes,
sync and deletion. Exercise both vetoes separately before and after the
decision, retain proof of ordinary control progress during stalled I/O and
classify each restart using the same attempt. A clean close and reopen cannot
establish power-loss durability.

## #1689 specification-scope closeout — 2026-12-13

Disposition: **the requested source-owned research profile specification is
complete in canonical contracts; the remaining obligations are qualification
and runtime gates owned elsewhere.** Gate 2 stays **Investigate**. This section
records the verified dispositions behind the five checklist items in
[#1689](https://github.com/Rambolarsen/orkworks/issues/1689) and transfers the
remaining gates unchanged to their owners, following the
[#742 / PR #2858](https://github.com/Rambolarsen/orkworks/pull/2858) and
[#744 / PR #3038](https://github.com/Rambolarsen/orkworks/pull/3038) closeout
pattern. It creates no new codec, default, route, activation, migration or
runtime authority, and does not reopen closed research or an accepted protocol.

Each accepted item below covers written contracts and offline documentation
component fixtures under its own scoped acceptance. A checked specification
item is not a production qualification, a legal creation history, or an
executable handoff.

| #1689 checklist item | Verified disposition |
| --- | --- |
| Research question/task/configuration/plan/approval source grammar and immutable scope/question/reservation/lineage joins, without widening the direct-execution profile | Accepted in the [source codecs](../superpowers/specs/2026-11-12-research-source-codecs-design.md#scoped-owner-acceptance-and-first-component-packet) (2026-11-12), the [chain and startup packets](research-chain-components.md), and [research preparation authorization](../superpowers/specs/2026-11-13-research-preparation-authorization-design.md#scoped-owner-acceptance--2026-11-15) (2026-11-15). The [research prefix](../superpowers/specs/2026-11-12-research-input-control-prefix-design.md#scoped-owner-acceptance-and-first-prefix-component-packet) is a separate profile; the accepted [direct-execution codecs](../superpowers/specs/2026-11-02-child-launch-control-design.md#decision-and-selected-scope) remain unwidened. |
| Run/plan/task/runtime controls, actual current versus frozen task-version ownership, initial report admission/first-history effects and recovery | Written closure accepted in the [prefix](../superpowers/specs/2026-11-12-research-input-control-prefix-design.md#scoped-owner-acceptance-and-first-prefix-component-packet) (sole current run owner, original-versus-live versions), the [command recipe](../superpowers/specs/2026-11-23-research-command-proof-design.md#scoped-owner-acceptance--2026-11-24) (2026-11-24), and the [accepted natural-exit and stop/cancellation cutoffs](../superpowers/specs/2026-11-30-first-research-report-cutoff-design.md#accepted-natural-exit-cutoff) (2026-12-12), already applied in the [preparation contract](../superpowers/specs/2026-10-04-orchestrator-preparation-design.md#authenticated-report-submission) and [command contract](../superpowers/specs/2026-11-23-research-command-proof-design.md#capture-derive-and-revalidate-one-complete-outcome). Actual admission/history/recovery qualification remains open below. |
| Complete active preparation, stream-expectation/collection and source/custody/index membership | Accepted for offline fixtures in the [membership/publication contract](../superpowers/specs/2026-11-12-research-membership-publication-design.md#scoped-owner-acceptance-and-offline-component-handoff) and [discovery/invalidation](../superpowers/specs/2026-11-23-research-discovery-invalidation-design.md#scoped-owner-acceptance--2026-11-23) (2026-11-23). Global consumer completeness against real owners remains a qualification obligation. |
| Fresh report ledgers, complete accounting, publication domains/catalog and exact source-owner command effects | Accepted in the [initialization/catalog contract](../superpowers/specs/2026-11-13-research-initialization-catalog-design.md#scoped-owner-acceptance-and-offline-initializer-components) (2026-11-13), [initializer manifest](../superpowers/specs/2026-11-23-research-initializer-manifest-design.md#scoped-owner-acceptance--2026-11-23), [catalog closure](../superpowers/specs/2026-11-23-research-catalog-closure-design.md#scoped-owner-acceptance--2026-11-23), and the [format-7 physical profile boundary](../superpowers/specs/2026-11-24-research-physical-profile-design.md#scoped-owner-acceptance--2026-11-24) (2026-11-24). Physical storage cost, activation and crash recovery remain unqualified. |
| Preserve existing codecs, caps, child revocation and terminal UI exception scope; scoped acceptance for new choices before dependent fixtures | Process constraint, satisfied: every new choice above obtained its own scoped acceptance before its dependent fixture, and accepted protocols, R2 vector bytes, caps and the terminal UI exception are unchanged. |

## Remaining gates transferred unchanged

| Gate | Owner / home | Status |
| --- | --- | --- |
| Supported child report route and revocation owner | Production source and its owning contracts | None identified at [d28eee10](https://github.com/Rambolarsen/orkworks/commit/d28eee10127adab17fdadcfaf7278392c147c419): no `submitResearchReport`, `ResearchReportCapability` or research reports route in inspected Rust/Electron source. Required before the [route preflight](../superpowers/specs/2026-11-30-first-research-report-cutoff-design.md#qualification-route-preflight) can name both evidence owners. |
| Original ordinary lineage and current runtime owner | [Session storage spec](../../specs/session-storage.md) implementation and the [planned ordinary bridge](../superpowers/specs/2026-11-12-research-input-control-prefix-design.md#inspected-owners-and-proposed-responsibilities) | `orkworksHierarchyPreparation` / `ordinary_child_lineage` unimplemented; session-storage contract pending implementation/rollout. |
| Hierarchy storage activation and durable publication | [Format-7 profile](../superpowers/specs/2026-11-24-research-physical-profile-design.md#scoped-owner-acceptance--2026-11-24) qualification and the [production opener](../../crates/orkworksd/src/taskmaster/hierarchy_storage/connection.rs) | The opener refuses the profile before path I/O; physical cost and crash evidence remain open. |
| Cutoff qualification evidence | [Cutoff design](../superpowers/specs/2026-11-30-first-research-report-cutoff-design.md#required-observations-and-outcomes) | Waiter/receiver delay isolation, competing first submissions, strict stop during publication, and crash on each side of durability remain unexercised; the post-commit exit case is tracked separately under #3374. |
| Real finish/cancel effects and complete terminal consumer/index membership | [#1089](https://github.com/Rambolarsen/orkworks/issues/1089) Gate 2 | Unchanged; this closeout is not Gate 2 completion. |
| Dependent runtime/qualification work | #742, #1176, #610, #738 | Unchanged; their own approval and capability gates remain binding. |

This closeout changes no store, artifact byte, protocol, cap or fixture input.
Reverting it reverts documentation only. The owner approved this recorded
disposition in-session on 2026-12-13 (explicit approval of the closeout,
including checking the five checklist items and transferring the remaining
gates unchanged). Gate 2 remains Investigate.
