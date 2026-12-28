---
type: "Design"
title: "Skill delivery and usage evidence protocol"
description: "Design history: Skill delivery and usage evidence protocol."
tags: ["orkworks", "design"]
---

# Skill delivery and usage evidence protocol

> **Status:** Proposed component contract for written review. This document does
> not authorize runtime implementation or claim any coding-tool capability is
> verified.
>
> **Issue:** [#743](https://github.com/Rambolarsen/orkworks/issues/743) in the
> [agent hierarchy initiative (#738)](https://github.com/Rambolarsen/orkworks/issues/738).
> **Depends on:** [role configuration (#741)](https://github.com/Rambolarsen/orkworks/issues/741),
> [coding-tool capability research (#740)](https://github.com/Rambolarsen/orkworks/issues/740),
> and the [ordinary-child orchestration contract (#610)](https://github.com/Rambolarsen/orkworks/issues/610).
> **Product design:** [Agent hierarchy and configuration learning](2026-10-04-agent-hierarchy-and-configuration-learning-design.md).
> **Baseline:** [Taskmaster orchestration](../../../specs/taskmaster.md#proposed-ordinary-child-orchestration-extension)
> and [accepted ADR 0077](../../adr/0077-taskmaster-orchestrated-child-sessions.md).

## Scope and status

Define bounded, assignment-bound evidence for which skills were selected for a
child, confirmed delivered to it, reported as used by the child, and observed as
invoked by a verified coding-tool adapter. The protocol also defines unknown
coverage, replay handling, retention/deletion, recovery, and the renderer's
evidence projections.

The records are independent of existing workflow-friction observations. They
are inputs to later assignment evaluation and repository-scoped configuration
learning; they do not score work, establish causality, imply user acceptance, or
grant authority. Role/profile and skill identities are consumed from the
proposed immutable assignment contract in #741. All launch, exact-plan approval,
parent-only delegation, worktree, manual-integration, and single-selected-
terminal constraints in #610 remain binding.

No implemented initial role launch adapter is established by this contract.
The current #740 assessment is partial practical evidence under the
[native-guardrails amendment](2026-11-02-native-role-guardrails-design.md),
superseding its earlier all-role strict-profile no-go classification. Support
requires version-specific delivery and correctly applied native configuration
with disclosed instruction-only limits. Native invocation/event coverage is
required only for an observed-use claim, not for delivery or ordinary role
eligibility. Until the corresponding capability is evidenced, project it as
unavailable or unknown rather than inferring it from a source session.
All JSON examples below are synthetic contract fixtures; they do not claim that
Copilot or any other adapter is eligible.

## Terms and evidence semantics

Evidence is keyed by the approved #741/#742 identity tuple: `runId`, `planId`,
`planRevision`, `taskId`, `taskVersion`, `reservationId`, `childSessionId`,
`parentSessionId`, `configurationId`, `configurationDigest`, `sidecarGeneration`,
`launchGeneration`, `adapterGeneration`, and `evidenceStoreGeneration`. These
existing identities do not
introduce an `assignmentId`, `assignmentRevision`, or `taskAttempt`.
`configurationId` and its digest bind the selected skills; plan/task/reservation/
session identities bind the exact launched child. Retries or changed
assignments require a newly approved plan revision and configuration. A
logical skill name alone is not an identity. `skillSnapshotId` is exactly the
`SkillSnapshot.id` from #741, with no second ID namespace. That snapshot binds
skill version, canonical content digest, source reference, and the selected
content bytes/delivery form.

Evidence is historical per launch generation. The current projection is keyed
by `(configurationId, configurationDigest, skillSnapshotId,
sidecarGeneration, launchGeneration, adapterGeneration,
evidenceStoreGeneration)`. A resumed runtime
gets a new launch generation even when its session/configuration IDs stay the
same. Older events remain historical and cannot confirm that a skill is loaded
or used in the new runtime; the new launch needs its own delivery and usage
evidence. Context recall is not proof of continued loading.

| Term | Meaning | Producer and strength |
| --- | --- | --- |
| `selected` | The exact skill snapshot appears in the approved assignment configuration. | Derived by the sidecar from the approved configuration; not a report. |
| `loaded` | A verified adapter receipt proves the exact skill snapshot content was made available to the child through a reviewed delivery route. | Sidecar accepted delivery receipt from a capability-verified adapter; proves delivery only, never reading or use. |
| `reported_used` | An authenticated child report claims it invoked or followed the named skill. | Child self-report; retained as reported evidence, not promoted to observed evidence. |
| `observed_used` | A verified adapter emitted a recognized invocation event for the exact skill snapshot, and the event passed the reviewed observer contract. | Native adapter event with exact assignment/skill binding and documented coverage; stronger source provenance, not proof of useful application or quality. |
| `unknown` | Delivery or usage cannot be established for this skill and interval, including unsupported adapters, incomplete coverage, missing reports, or interrupted runs. | Derived state; absence of evidence is not evidence of non-use. |

`selected`, `loaded`, and usage are separate dimensions. A selected skill can
remain delivery-unconfirmed. A use report without a delivery receipt remains a
reported claim and cannot confirm delivery. An observation event cannot imply
delivery; loading requires a separate `delivery_receipt` event. For a skill
with `resourceIds`, that receipt binds every resource ID and content digest in
the approved transitive closure, as well as the canonical rendered-context
digest. Loading is confirmed only when the complete closure matches the
assignment snapshot; a partial resource set leaves delivery unconfirmed.
Neither `reported_used` nor inferred text may be relabeled
`observed_used`.

Usage records are append-only evidence events. The effective projection for a
skill retains separate `reportedUsed` and `observedUsed` summaries, each with
source, time, event count, and coverage. If evidence sources disagree, preserve
both. Do not collapse them into one confidence score or infer “unused” from a
zero count. A definitive negative-use result is outside this protocol.

## Assignment and reporter binding

An accepted report is bound to all of the following server-resolved values,
using the #741 configuration and #742 plan/task identity vocabulary:

- repository/workspace identity and its current local registration generation;
- approved `runId`, `planId`, and `planRevision`;
- `taskId`, `taskVersion`, `reservationId`, `parentSessionId`, and launched
  `childSessionId`;
- `configurationId`/`configurationDigest`, including role, coding-tool
  executable/version identity, model binding, and effective permission profile;
- skill snapshot ID, version, and content digest;
- adapter identity, version, capability-register revision, and coverage declaration;
- `sidecarGeneration`, `launchGeneration`, `adapterGeneration`, and current
  `evidenceStoreGeneration`.

The child cannot choose or override those authority-bearing fields. The
sidecar derives the reporting session from the same session-scoped bearer
capability used by the workflow-reporting pattern, then resolves that session
to its active immutable assignment. A `reported_use` event is therefore an
authenticated self-report from the assigned OrkWorks session. The bearer does
not prove which same-user process emitted the request: under #610 and ADR 0077,
same-user processes may inspect or replay environment bearers. Preserve this
limitation in provenance and UI copy; do not describe self-reports as
process-authenticated. A report is accepted only while the assignment is
admitted and its plan/run authority is current. The capability is not
serialized in configuration, report bodies, logs, or evidence records.

Every request carries expected values for the plan revision, task version,
reservation, child session, configuration identity/digest, and generation
identities, including `parentSessionId` and `evidenceStoreGeneration`.
`planRevision` uses #742's
1–64 range; `taskVersion` uses its
1–2^31−1 range. `sidecarGeneration` and `launchGeneration` are lowercase
64-character hex strings. `adapterGeneration` is #741's bounded ASCII identity
(1–128 bytes), not a numeric counter. New events must match the durable plan,
assignment and current live runtime binding. Exact replays are checked against
the immutable stored launch binding, so they remain verifiable after the child
runtime ends. A stale, superseded, foreign-workspace or mismatched tuple is
rejected without persistence. A completed assignment accepts only an exact
replay of an already committed event during its replay window. Reports never
reopen a task, resume a session, change a plan, or create launch authority.

The proposed report API is workspace-local and authenticated:

```http
POST /sessions/{childSessionId}/orchestration/skill-evidence
Authorization: Bearer <session-scoped report capability>
Content-Type: application/json
```

The child route accepts only `reported_use` and a correction of that same
session's self-reports. It rejects adapter-only event kinds. Adapter evidence
uses a separate sidecar-internal integration call bound to a server-held
adapter capability. That capability is never injected into the coding-tool
environment, prompt, terminal, or child report token. The sidecar assigns
adapter provenance only after checking the compiled integration identity,
exact adapter/version binding, capability evidence, launch generation, and
evidence-store generation. If an adapter cannot submit through this separated
route, it cannot report delivery or native invocation evidence and remains
unsupported. The #740 register currently verifies no adapter. The server
assigns provenance from the authenticated route/integration, never from
caller-supplied `source`, `confidence`, or `observed` fields.

## Event contract

Before ingestion, launch preparation provisions each eligible producer with an
assignment-bound stream descriptor containing its opaque `producerStreamId`,
initial sequence `1`, producer kind, and exact configuration, launch, adapter,
and evidence-store generations. The child reporter receives only its
self-report stream descriptor through the session-scoped reporting capability;
the adapter stream descriptor is delivered over the separate sidecar-internal
integration channel. Neither descriptor grants authority to select provenance
or event kinds. The sidecar records the provisioned descriptor durably before
launch and rejects unknown streams. A failed launch may leave an unused stream,
which is retained as bounded metadata and expires with its assignment binding.

The following JSON is illustrative. The stream descriptor was provisioned
before the first event. Server-owned IDs and bindings are returned in the
receipt and are not trusted from the request.

```json
{
  "schemaVersion": 1,
  "expected": {
    "runId": "run-123",
    "planId": "plan-456",
    "planRevision": 4,
    "taskId": "task-789",
    "taskVersion": 2,
    "reservationId": "reservation-abc",
    "parentSessionId": "session-parent",
    "childSessionId": "session-def",
    "configurationId": "config-ghi",
    "configurationDigest": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "sidecarGeneration": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "launchGeneration": "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
    "adapterGeneration": "copilot-cli-1.0.90-profile-v1",
    "evidenceStoreGeneration": 3
  },
  "producerStreamId": "rs_01J9EXAMPLE7N8R3Y6K2M4P0Q1A",
  "producerSequence": 18,
  "eventId": "rs_01J9EXAMPLE7N8R3Y6K2M4P0Q1A:18",
  "skillSnapshotId": "skill-snapshot-graph-planning-7f2a",
  "kind": "reported_use",
  "occurredAt": "2026-10-07T14:23:10Z",
  "evidenceRef": {
    "kind": "source_metadata_digest",
    "digest": "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"
  }
}
```

`producerStreamId` is an opaque ID issued by the sidecar for one configuration,
launch generation, evidence-store generation, producer kind, and adapter
generation; the authenticated route selects the
authoritative stream, and callers cannot create or reset it. `producerSequence`
is a positive, monotonically increasing integer in that stream. `eventId` is
the deterministic string `<producerStreamId>:<producerSequence>`, validated by
the server. The adapter and session reporter must persist and retry the same
sequence/event ID until acknowledged. A sequence gap is recorded as incomplete
coverage. The server records its own `receivedAt` and durable, workspace-
monotonic `workspaceSequence`, distinct from the producer's sequence. It
increments atomically for each newly persisted evidence event, survives sidecar
restarts and repository evidence clears, and is never reused. A replay or
cross-stream alias returns the original event's sequence and does not allocate
a new one. `occurredAt` is advisory; it must use
`YYYY-MM-DDTHH:mm:ss[.sss]Z` UTC RFC3339 syntax with at
most 32 ASCII bytes, no earlier than
the bound launch's `startedAt` minus five minutes, and no later than server
receipt time plus five minutes. The UI orders by durable `workspaceSequence`;
server `receivedAt` is its display timestamp, never producer-supplied
`occurredAt`. `reported_use` requires exactly one bounded `evidenceRef`
identifying where the assigned session applied the skill: a retained event in
this evidence store or an approved source-metadata record/digest already
present in the assignment snapshot. If no such application reference exists,
reject the report and leave usage unknown. For other event kinds, `evidenceRef`
is optional. It can never contain arbitrary transcript text. The server
returns the accepted event ID, workspace sequence,
effective provenance, and whether it was newly accepted or replayed.

The child event kinds are closed:

- `reported_use`: authenticated child reports usage;
- `correction`: authorized producer or user invalidates a specific accepted event.

The separate adapter integration can emit `delivery_receipt`,
`observed_invocation`, and `coverage_update`; those kinds are rejected by the
child HTTP route. The sidecar's Electron-authorized evidence-management action
can emit a user `correction`; renderer code cannot call it directly.

`correction` has this compact illustrative form (actor, source, and all
assignment fields remain server-resolved):

```json
{
  "schemaVersion": 1,
  "producerStreamId": "rs_01J9EXAMPLE7N8R3Y6K2M4P0Q1A",
  "producerSequence": 19,
  "eventId": "rs_01J9EXAMPLE7N8R3Y6K2M4P0Q1A:19",
  "kind": "correction",
  "targetEventId": "rs_01J9EXAMPLE7N8R3Y6K2M4P0Q1A:18",
  "reason": "misbound"
}
```

`correction` contains `targetEventId` and one closed reason: `duplicate`,
`misbound`, `source_invalidated`, or `user_correction`. It has no free-form
explanation. The assigned session may correct only its own `reported_use`; the
adapter integration may correct only its own adapter-origin events; an
Electron-main-authorized user action may correct any event in the current
repository. A correction cannot target another correction, cannot itself be
corrected, and cannot create or promote evidence. Each event may be corrected
once. The target remains in bounded history with its provenance; the active
projection and aggregates exclude it and mark it corrected.

Assignment closure fences all new child and adapter producer sequences.
Electron-main-authorized user corrections remain available afterward through a
separate repository-scoped correction operation that does not use a producer
stream or reopen assignment writes. The sidecar keys it by target event ID:
repeating the same correction returns the original receipt, while a different
reason for the already-corrected target returns `409 correction_conflict`.
Accept it only while the compact correction-target row and aggregate are
retained, apply the correction atomically, enforce workspace attempt/record
bounds, and record user provenance with a new workspace sequence. Renderer
code cannot invoke this operation directly.

Unknown event kinds and unknown schema versions fail closed. A delivery receipt
must include the exact delivery mechanism and content digest. A `reported_use`
event must include its required application reference. An observed event
must identify the adapter's documented invocation event type and a stable
source event reference. For native invocation events, this reference is an
adapter-issued immutable event ID in a documented namespace scoped to the
exact adapter identity/version, configuration digest, and launch generation;
the namespace and normalization are part of the verified capability entry.
Adapter source sequence maps to `producerSequence`;
coverage `fromSequence`, `throughSequence`, and gap ranges all use this same
stream-local sequence, while the returned sequence is workspace-local storage
order. One stream is scoped to one configuration, launch generation, producer
kind, and the approved `adapterGeneration`. That field is the immutable #741
adapter/capability identity and stays unchanged when its process restarts. The
server-issued `producerStreamId` is the observer-process incarnation identity
and restart fence: a restart receives a new stream ID, cannot reuse the old
stream, and cannot claim coverage across the restart. Sequences start at 1 and
are strictly increasing within each stream. Producers submit in sequence order. The server rejects a
lower sequence unless it is an exact replay with a retained matching event or
tombstone; a higher sequence is accepted and its skipped interval is marked as
a gap.

Skill mentions in prompts, terminal output, shell
history, logs, summaries, or arbitrary tool arguments do not qualify as an
invocation event. Adapters that cannot distinguish invocation from mention
must report no invocation coverage.

## Capability and coverage gates

The evidence register binds exact coding-tool version, launch configuration,
and role-specific permission profile. It evaluates content delivery and native
observation as separate capabilities:

**Delivery gate for `loaded`:** reproducible evidence must show how the exact
selected skill bytes and their complete transitive resource closure are
delivered, how the receipt binds those bytes and digests to the launched child,
and that the role-specific native settings and instruction-only limitations
match the reviewed configuration under the
[native-guardrails amendment](2026-11-02-native-role-guardrails-design.md).
Known ordinary same-user access does not require proof of impossible bypass;
unknown delivery or incorrectly applied required controls remain blockers.
The receipt path must have authenticated adapter provenance that the child
cannot invoke or impersonate. Until this delivery gate passes, the adapter
cannot produce `loaded` evidence for launch eligibility.

**Optional observation gate for `observed_used`:** when an adapter claims native
invocation coverage, evidence must identify the recognized invocation event,
where it is emitted, and how it binds to the child, skill version, and
assignment; establish coverage start/end, missing-event behavior,
duplicate/gap handling, stable source-event IDs, and restart fencing; exclude
full prompts, hidden reasoning, and transcript content; and use an ingress the
child route cannot invoke or impersonate. Until this separate gate passes, the
adapter may still confirm delivery if its delivery gate passed, while usage
observation remains `unsupported`/`unknown`. Native observation is optional;
it is not a prerequisite for delivery confirmation.

No implemented eligible role adapter is claimed here. #740's current practical
assessment replaces the earlier blanket strict-profile verdict without promoting
historical observations to launch support. A prompt instruction or successful
process start is not a delivery receipt. Unsupported usage
observation is not replaced with terminal parsing, model inference, or child
claims.

Coverage is explicit per assignment and producer stream. The adapter declares
its proposed final source sequence (`finalSequence`) through the adapter-only
channel before the child ends. This records a pending finalization request; it
does not close the stream, establish a terminal boundary, or mark coverage
complete. The sidecar accepts finalization only as part of, or after observing,
the authoritative terminal transition of the assigned child runtime. At that
transition it atomically closes event writes, records the boundary, compares
the adapter-declared sequence with accepted sequences, and returns a
finalization nonce. A boundary below any accepted sequence is invalid. The
adapter then submits one final coverage control record naming the nonce and
boundary. This bounded control operation consumes no producer sequence, cannot
add invocation or delivery events, and cannot reopen writes. It is permitted
after assignment closure only for the server-recorded stream, nonce, and
boundary. Coverage is `complete` only when every source sequence through
`finalSequence` is accounted for without gaps; missing sequences, an invalid
boundary, or declared gaps leave it partial/interrupted. Later child activity
cannot occur after the authoritative terminal transition and cannot be hidden
by adapter-requested closure. Repeating the exact finalization payload returns
the stored receipt; a changed payload for the nonce conflicts. Missing
handshake/coverage never defaults to complete. The operation is generation-
bound and idempotent.

Coverage is explicit per assignment and producer stream:

```json
{
  "coverage": {
    "delivery": "confirmed",
    "usageObservation": "partial",
    "fromSequence": 1,
    "throughSequence": 18,
    "finalSequence": 20,
    "finalizationNonce": "fin_01J9EXAMPLE7N8R3Y6K2M4P0Q1A",
    "gaps": [{ "from": 9, "through": 10, "reason": "adapter_restart" }]
  }
}
```

Allowed delivery coverage is `confirmed`, `unconfirmed`, or `unsupported`.
Allowed usage coverage is `complete`, `partial`, `unsupported`, or
`interrupted`. `complete` means the reviewed adapter contract covered the
entire launched assignment interval; it still does not make a missing event
proof of non-use. Any restart, dropped sequence, unavailable observer, or
unexplained interval marks coverage partial/interrupted and keeps the
projection unknown where evidence is absent.

## Replay, ordering, and conflicts

The pair `(producerStreamId, producerSequence)` determines a unique `eventId`.
For same-stream idempotency, the server stores a hash of the full canonical
validated request payload, including `producerStreamId`, `producerSequence`,
and `eventId`. Cross-stream deduplication uses a separate semantic payload hash
over the stable event fields: schema version, event kind, skill snapshot ID,
occurred time, adapter event type, evidence reference/digest, and the resolved
assignment/configuration binding. It excludes `producerStreamId`,
`producerSequence`, `eventId`, and server-assigned receipt fields. Therefore a
buffered invocation replayed into a restarted stream matches its original
semantic hash even though its transport identity changes; the alias receipt
retains the new stream's full request hash for retries on that stream.
For native `observed_invocation` events, the server additionally reserves a
cross-stream replay key `(adapter identity, adapter version, configurationDigest,
launchGeneration, sourceEventNamespace, sourceEventId)` for the full evidence
retention window. An exact replay under a restarted stream returns the original
receipt marked `duplicate_source_event` and stores a bounded alias receipt for
the new stream's `(producerStreamId, producerSequence)` with the incoming full
request hash and semantic payload hash. This consumes that sequence for
high-water/gap accounting and makes a retry on the restarted stream idempotent,
but does not append an
evidence event or change aggregates. A reused key with a different canonical
semantic payload hash returns `409 source_event_conflict` and marks adapter
coverage incomplete. The key is reserved atomically with the event and alias receipt,
survives event trimming as a bounded
tombstone, and is removed only when the corresponding assignment evidence and
replay retention expire or repository evidence is explicitly cleared. The
verified capability entry must guarantee source-event ID stability across
restarts; without that guarantee, cross-generation native deduplication cannot
be claimed and coverage remains partial.
The server stores the full request hash with each event/sequence receipt and
the semantic hash with each native source-event replay key:

- same event ID and same payload hash returns the original receipt as an
  idempotent replay; it does not append a second event or increment counts;
- same event ID with different payload returns `409 idempotency_conflict`;
- the same producer sequence with a different event ID or payload returns
  `409 producer_sequence_conflict` while its record/tombstone is retained;
- stale revision/generation returns `409 stale_assignment`; neither persists
  the event;
- a terminally closed assignment rejects any new producer sequence with
  `410 assignment_closed`;
- a lower producer sequence with no matching retained event/tombstone returns
  `410 producer_sequence_expired`; it cannot be accepted as a new event;
- a higher sequence is accepted with an explicit gap marker; producers cannot
  submit out of order or move a stream backwards.

Idempotency tombstones survive ordinary record trimming and assignment
completion for 24 hours. The durable per-stream high-water sequence survives
for the assignment's retention period, even after an individual tombstone
expires. Thus an old sequence whose tombstone has expired is rejected as
`410 producer_sequence_expired`, not accepted as a new event; the receipt is
available only while its matching event/tombstone remains. A new sequence
represents a new report even if its prose or evidence resembles an earlier
report. For an already committed event, authenticate and validate the request,
then compare its event/tombstone payload before checking whether the assignment
still accepts new writes. An exact same-payload retry returns the original
receipt for 24 hours even after assignment completion; a changed payload
conflicts. Keep only a hashed report-capability verification record for this
24-hour replay-only period. It cannot authorize a new sequence. Run cancellation
does not restore plan authority; workspace deletion/evidence clear revoke the
record immediately, and sidecar restart revokes old-generation capabilities.
A stale-generation retry then receives a fenced response while any already
committed event remains visible in the projection. A failed response after
durable commit is safe to retry with the same event ID and sequence. Persist
event, tombstone, high-water mark, and aggregate update atomically or recover
them from the durable event log before serving projections.

## Bounds, rate limits, and retention

These are proposed v1 contract limits, subject to reviewed implementation
capacity evidence. Requests over any limit are rejected before persistence;
the server must not truncate fields into a different accepted payload.

| Resource | Proposed bound |
| --- | ---: |
| JSON request body | 16 KiB |
| Event ID / opaque reference ID | 128 UTF-8 bytes |
| `producerStreamId` | ASCII `[A-Za-z0-9_-]`, 1–64 bytes; colon is reserved for the event ID separator |
| `producerSequence` | Positive canonical decimal JSON integer, no leading zeros |
| `occurredAt` | UTC RFC3339 `YYYY-MM-DDTHH:mm:ss[.sss]Z`, at most 32 ASCII bytes, launch start −5 minutes through receipt time +5 minutes |
| Skill snapshot ID | 128 ASCII bytes, matching #741's `SkillSnapshot.id` |
| Evidence digest | 128 ASCII bytes |
| Evidence reference object | 512 bytes |
| Retained assignment identity/binding row | 2 KiB |
| `planRevision` | Integer `1..=64`, matching #742 |
| `taskVersion` | Integer `1..=2,147,483,647`, matching #742 |
| `sidecarGeneration` / `launchGeneration` | Opaque lowercase 64-character hex strings, matching #742 |
| `adapterGeneration` | Nonempty ASCII identity, at most 128 bytes, matching #741 |
| `evidenceStoreGeneration` | Positive integer `1..=2,147,483,647` |
| Producer sequence | Integer `1..=2,147,483,647`; stream exhaustion requires a new launch/plan binding, never wraparound |
| Retained assignment bindings per workspace | 1,000 |
| Producer streams per workspace | 2,000 |
| Native source-event replay keys per workspace | 10,000 |
| Cross-stream alias receipts per workspace | 10,000 |
| Source-event namespace / ID | 128 UTF-8 bytes each |
| Finalization records per assignment | 1 |
| Finalization nonce | 128 ASCII bytes |
| Finalization payload | 1 KiB |
| Events in one request | 1 |
| Skills in one configuration | 16, matching #741 |
| Evidence events per assignment | 256 |
| Retained event bytes per assignment | 256 KiB |
| Retained events per workspace | 10,000 |
| Retained event bytes per workspace | 10 MiB |
| Per-skill aggregates per workspace | 10,000 |
| Aggregate assignment bindings per workspace | 10,000 |
| Aggregate bytes per workspace | 2 MiB |
| Compact correction-target rows per workspace | 100,000 |
| Compact correction-target bytes per workspace | 10 MiB |
| Accepted reports per workspace | 60 per rolling minute |
| Attempts per valid capability | 120 per rolling minute, charged before JSON parsing and assignment lookup; includes replay and rejected requests |
| Attempts per workspace | 600 per rolling minute, charged before JSON parsing and assignment lookup |
| Idempotency tombstones per workspace | 100,000 |

Count a report attempt after validating its bearer capability but before JSON
decoding, assignment/configuration lookup, or event/tombstone hashing. Charge
new events, exact retries, malformed payloads, conflicts, stale generations,
and other rejected authenticated requests. Keep rolling attempt counters in
bounded short-lived memory and return `429 rate_limited` with `Retry-After`;
attempt counters are not evidence history. The workspace accepted-event limit
counts only newly persisted evidence/correction events. Enforce the body byte
limit while reading the request, before buffering the complete payload.

On assignment/workspace count or byte pressure, trim oldest raw event payloads
first and preserve compact aggregates, per-stream high-water marks, and
event-ID tombstones through the 24-hour replay window. Raw history has a
30-day maximum TTL, not a minimum residency guarantee: workspace/assignment
byte or count pressure may evict raw events sooner. Do not trim the approved
assignment/skill identity, latest coverage state, deletion marker, active
high-water marks, or tombstones still within the replay window. The 180-day
aggregate/history TTL is also an upper bound; the 1,000 assignment and 10,000
aggregate caps take precedence. When no expired binding/aggregate/correction
target can be evicted, reject new evidence with `429 evidence_capacity`; do not
silently drop an unexpired aggregate, correction target, or weaken a replay
guarantee. If tombstone capacity
cannot preserve the full replay window under the rate cap, reject new events
with `429 evidence_capacity` before accepting them.
The workspace rate cap admits at most 86,400 IDs in a 24-hour window; the
100,000 compact-tombstone bound preserves headroom for clock and cleanup lag.
Apply this cap before allocating a tombstone or event record.

Retain raw bounded evidence events for at most 30 days after the assignment
reaches a terminal state, subject to earlier eviction under the stated storage
caps; then delete event payloads and evidence references. Retain a compact
correction-target row for every aggregate contribution for the full lifetime of
that contribution, up to 180 days after terminal state. Each row preserves the
event ID, aggregate key, provenance/source, and correction state needed to
remove the contribution without retaining raw evidence. Deleting raw event
content does not delete this correction index. When its aggregate expires, the
corresponding correction-target row expires atomically. Capacity pressure may
not evict an unexpired row; if its count or byte ceiling is reached, reject new
evidence/corrections with `429 evidence_capacity` before persistence. Retain
bounded per-skill aggregates and assignment/configuration identity for at most 180 days
after terminal state for local comparison, subject to the stated caps and
repository deletion. If assignment/aggregate capacity is full and all records
are still within their retention period, reject new evidence until capacity is
available or the user clears repository evidence history. Repository evidence
clear is an Electron-main-authorized operation scoped to the registered
repository. It atomically increments `evidenceStoreGeneration`, revokes all
report and adapter capabilities/streams, removes evidence records and
aggregates, and writes a 24-hour deletion fence. Existing live assignments
become evidence-disabled and cannot repopulate the cleared store; they may
continue under their existing execution authority. New evidence requires a
later approved assignment bound to the new evidence-store generation. This
operation leaves ordinary session history untouched. Repository/workspace
deletion performs the same evidence revocation and deletion, then removes the
rest of workspace history under its own contract. Retention is local to the
selected repository and does not synchronize across workspaces or installations.

Startup recovery validates schema versions, checksummed records, per-file and
aggregate bounds, tombstone deadlines, sequence counters, and assignment
bindings before loading projections. Malformed or over-limit state is quarantined
and reported as degraded; startup must not guess sequence numbers, silently
relabel evidence, or resume acceptance with reset replay state. Recovery may
rebuild projections from valid event records and their protected compact
aggregates. Writes remain disabled for the degraded evidence store until a
reviewed repair path restores a consistent sequence and tombstone set.

## Proposed launch history for usage rates

[Design #3855](https://github.com/Rambolarsen/orkworks/issues/3855) is pending
owner review. For the selected retained-child profile, derive the
[historical opportunity](2026-10-04-configuration-learning-design.md#proposed-usage-coverage-across-launches)
from existing [runtime attachments](2026-11-02-child-launch-control-design.md#runtime-attachment-history).
Keep no second launch log, session transcript, prompt, native identifier or
credential in learning history. This lookup grants no execution authority.

### Proving the launch set

1. Resolve the exact assignment, original successful spawn and
   [ordinary session state](2026-11-02-child-launch-control-design.md#task-launch-and-ordinary-session-controls)
   together. Require a terminal child for a terminal sample. On ordinary
   resume, withdraw the previous usage sample before serving another summary.
2. Require the lifecycle owner to attest complete publication from original
   spawn through the current producer revision, including recovery of any
   interrupted start. Enumerate all child runtime attachments for that exact
   workspace, run, assignment, reservation, attachment and session. Check
   the original and latest runtime references against the set. Neither those
   two endpoints nor the revision number prove that no middle launch is missing.
3. Validate each distinct RuntimeKey and attachment digest and join its
   sidecar and launch generations to the [full evidence binding](#terms-and-evidence-semantics).
   Count a silent attachment even when no producer ever reported. Ignore
   parent rows and proven never-started attempts. An unresolved spawn,
   conflicting row or incomplete enumeration leaves both series unknown.
   Never infer a launch from a pending reservation or a usage event.
4. Recheck the source snapshot and evidence generation before publication
   and reuse. A concurrent resume or clear invalidates the read. After a
   crash, require coherent recovery before recomputing. If the store itself
   is unavailable, preserve that error instead of returning an empty sample.

The [closed membership registry](2026-11-03-child-consumer-membership-design.md#direct-metadata-and-source-group-registry)
does not yet admit this consumer. Before activation, require a reviewed
source-owned completeness check, bounded lookup and dependency registration
covering every attachment, including silent ones. Without that contract
the lookup is unavailable. Do not scan ordinary session history as a fallback.

### Capacity and lifetime

Inspect at most 64 attachments per child, including the original. Require
the source to detect overflow without returning a truncated set. At the
limit, the existing hierarchy attachment fence still applies. If an ordinary
resume escapes that history, completeness is lost. Never recycle a generation.

The [current proposed limits](#bounds-rate-limits-and-retention) allow only
one finalization record per assignment. Even two successful launches cannot
prove two complete adapter streams under that limit. Keep observed coverage
unknown in that case. Reported coverage still depends on its own streams
and delivery evidence.

For owner review, a successor could instead allow one finalization per
attached generation, at most 64 per assignment and 1,000 per workspace.
At 1 KiB per payload this permits at most 64 KiB per assignment and
1,000 KiB per workspace, the same workspace payload ceiling as 1,000
single-launch assignments. This arithmetic excludes keys, nonces, indexes
and transaction overhead. Require a separate serialized capacity proof before
adoption. Keep all stream, event and replay limits. At capacity reject new
evidence under the existing capacity rule, preserve accepted receipts and
leave unproven coverage unknown. No new restriction on ordinary resumes follows.

Use the existing raw evidence window for any additional historical coverage
proof, with earlier eviction allowed. A resume or reread cannot refresh an
expired source. Invalidate dependent usage on expiry or evidence clear and
release only the usage dependency through the owning custody rules. Preserve
independent replay, correction and lifecycle obligations. Forgetting learning
cannot purge shared controls or reconstruct forgotten samples from them.

### Measured cost of the proposed finalization limit

[Offline sizing #3859](https://github.com/Rambolarsen/orkworks/issues/3859)
compares **1,000 records in both cases**. The resumed case fills 15 assignments
with 64 launches and one with 40. It saved just one 4 KiB index page in this
fixture. Keep the shared record ceiling for review. Budgeting only the
1,024,000 payload bytes would miss more than half the database file.

These are logical file lengths in bytes on local SQLite 3.54.0. The
[storage direction](2026-10-24-hierarchy-storage-contract-design.md) supplies
DELETE/EXTRA and the [proposed limits](2026-10-23-hierarchy-transaction-storage-design.md#proposed-finite-limits)
supply the page settings. The row layout, indexes, insertion order and
`secure_delete=ON` are experiment choices. The latter exercises page clearing
during deletion and makes no guarantee about physical erasure.

| Measurement | One launch each | Up to 64 each |
| --- | ---: | ---: |
| Serialized table records excluding the 1,024,000 payload bytes | 338,872 | 337,936 |
| Table including payloads, page structure and slack (501 pages) | 2,052,096 | 2,052,096 |
| Runtime lookup index | 172,032 | 167,936 |
| Stream lookup index | 86,016 | 86,016 |
| Schema page | 4,096 | 4,096 |
| Main file (table, indexes and schema) | 2,314,240 | 2,310,144 |
| Largest journal sampled just before an insert commit | 41,552 | 41,552 |
| Journal after deleting all rows before rollback | 2,319,272 | 2,315,168 |
| Main file plus journal at that deletion sample | 4,633,512 | 4,625,312 |

The first row subtracts the payload bytes from the table's `dbstat.payload`
sum. It is included in the second row. The synthetic integer binding points
to an assumed existing assignment. The fixture charges for both generation
strings, a stream ID, a separate nonce, a boundary and a full payload even
if fields overlap. It excludes the referenced bindings, producer state,
receipts outside that payload, membership, replay and other command effects.
The deletion probes rollback cost only. It grants no deletion authority.

**Adoption remains open.** These samples cannot cap journal growth during
commit or recovery, filesystem allocation, fragmentation or coupled writes.
Repeat with the reviewed row and dependency formats, realistic key order,
churn and instrumented file high-water measurements on each supported
build before relying on a disk budget. Check the complete command against
the logical row and byte limits separately.

#### Reproduce the sizing sample

Run with Python 3 and SQLite with `dbstat` enabled. Each case uses a fresh
temporary database. The first output line for each case gives the grouping
width, main bytes and largest sampled insert journal. The next two give
page counts and serialized bytes by object, then main and journal bytes
during the rolled-back delete.

```python
import sqlite3, tempfile
from pathlib import Path

print(sqlite3.sqlite_version)
for width in (1, 64):
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "size.db"
        journal = Path(str(path) + "-journal")
        db = sqlite3.connect(path, isolation_level=None)
        db.executescript("""
          PRAGMA page_size=4096;
          PRAGMA max_page_count=262144;
          PRAGMA journal_mode=DELETE;
          PRAGMA synchronous=EXTRA;
          PRAGMA temp_store=MEMORY;
          PRAGMA secure_delete=ON;
          CREATE TABLE f(binding INTEGER, sidecar TEXT, launch TEXT,
            stream TEXT, nonce TEXT, boundary INTEGER, payload BLOB);
          CREATE UNIQUE INDEX runtime ON f(binding,sidecar,launch);
          CREATE UNIQUE INDEX producer ON f(stream);
        """)
        for key, expected in dict(page_size=4096, max_page_count=262144,
                                  journal_mode="delete", synchronous=3,
                                  temp_store=2, secure_delete=1).items():
            assert db.execute("PRAGMA " + key).fetchone()[0] == expected
        peak = 0
        for i in range(1000):
            db.execute("BEGIN IMMEDIATE")
            db.execute("INSERT INTO f VALUES(?,?,?,?,?,?,?)",
                       (i // width + 1, "a"*64, f"{i:064x}", f"{i:064d}",
                        f"{i:0128d}", 2147483647, bytes(1024)))
            peak = max(peak, journal.stat().st_size)
            db.commit()
        print(width, path.stat().st_size, peak)
        print(db.execute("""SELECT name, count(*), sum(payload)
                            FROM dbstat GROUP BY name ORDER BY name""").fetchall())
        db.execute("BEGIN IMMEDIATE")
        db.execute("DELETE FROM f WHERE binding > 0")
        print("clear", path.stat().st_size, journal.stat().st_size)
        db.rollback()
        assert db.execute("SELECT count(*) FROM f").fetchone()[0] == 1000
        assert db.execute("PRAGMA integrity_check").fetchone()[0] == "ok"
        assert not journal.exists()
        db.close()
```

## Proposed finalization record

[Design #3862](https://github.com/Rambolarsen/orkworks/issues/3862) specifies
one internal record for the [per-launch alternative](#capacity-and-lifetime).
It awaits owner review. The single-record proposal above remains unchanged.
No storage registry, adapter capability or execution authority is added here.

### Identity and encoding

In one workspace database, `usage_finalizations` has exactly four non-null
BLOB columns. Encode each separately as compact UTF-8 JSON with sorted object
keys, literal ASCII strings from the alphabets below, decimal integers without
leading zeros, and no whitespace, escapes or trailing bytes. Reject duplicate
keys, unknown fields, extra elements, wrong types and noncanonical bytes.
A nullable array element is JSON null inside the BLOB.

| Column | Exact value | Maximum bytes |
| --- | --- | ---: |
| `k` (primary key) | `[1,sidecarGeneration,launchGeneration]`, both generations 64 lowercase hex characters | 137 |
| `stream` (unique) | Provisioned adapter `producerStreamId` as a JSON string, 1–64 ASCII letters, digits, underscores or hyphens | 66 |
| `state` | `[phase,finalSequence,nonce,requestDigest,observation]` as defined below | 226 |
| `lastCommit` | [CommitRef](2026-10-24-hierarchy-storage-contract-design.md#proposed-strict-storage-representation) with two 64-character lowercase hex digests and a positive canonical decimal u64 string | 205 |

Use byte equality. Require source-enforced workspace uniqueness of each
generation pair and each stream ID for the retained lifetime. Resolve both
through the immutable runtime attachment and provisioned stream to exactly
one matching [assignment binding](#assignment-and-reporter-binding), including
the evidence-store generation. Require a complete bounded reverse lookup to
charge the assignment. If these guarantees cannot be established, this key
design is ineligible. Never pick a matching row by recency. A missing or
ambiguous retained dependency degrades the store. A restarted observer cannot
replace the reserved stream or establish uninterrupted coverage.

### Transitions and replay

`finalSequence` is the declared boundary in 1–2,147,483,647. No declaration
means no row and no proof of completion. A stream with no accepted events
cannot obtain complete coverage by inventing sequence one.

1. **Declared (0).** The last three elements are null. Reserve the full slot
   on the authenticated pre-terminal declaration. An identical declaration
   is idempotent. A competing stream or different boundary conflicts. Event
   writes remain open.
2. **Closed (1).** Only the lifecycle owner can close writes at the
   [terminal boundary](#capability-and-coverage-gates). With a valid boundary,
   store the server nonce (1–128 ASCII letters, digits, underscores or hyphens)
   atomically with closure. The last two elements remain null. Redeliver that
   same nonce only to the authorized stream. If the declaration is below the
   accepted high-water mark, close writes anyway, retain phase 0 and issue
   no nonce. The authoritative closed stream prevents later promotion.
3. **Recorded (2).** Authenticate the same adapter, validate the generation,
   stream, nonce and boundary, and enforce the existing 1 KiB control limit.
   Set `requestDigest` to lowercase hex SHA-256 over ASCII
   `orkworks.usage-finalization-request.v1`, LF and the exact validated
   control payload bytes. Set `observation` to the server-checked
   `complete`, `partial`, `unsupported` or `interrupted` result under the
   coverage rules. Require the full interval and no recorded gaps or restart
   for complete. Keep gap accounting in the source stream. A finalization
   cannot confirm skill delivery.

The immutable internal receipt is exactly the canonical array
`[k,stream,state]` using decoded values. Persist these fields once. Recheck
authority before replay. A matching digest returns that original receipt,
a changed payload conflicts, and neither consumes a producer sequence.
Require the adapter to retry the identical bytes. A nonce alone grants
nothing. Later corrections change current eligibility without rewriting
the receipt. Never restore coverage from a digest after evidence loss.

Publish each transition, stream effects, quota and dependent invalidation
atomically. Recover the committed phase before retry. For the proposed
[row commitment](2026-10-24-hierarchy-storage-contract-design.md#commit-commitments-without-a-digest-cycle),
use table `usage_finalizations`, key `k` and body `{state,stream}` with
decoded values. This requires explicit registry approval to omit only
`lastCommit` and register the commands and dependencies. Never omit the
request digest from phase 2.

Charge every phase against 64 slots per assignment and 1,000 per workspace.
Reserve before admission and reject overflow without evicting a receipt.
Retain through the applicable 24-hour replay window unless revoked by clear
or deletion. After that window, release the row when its required evidence
expires, at latest 30 days after assignment termination. Never extend replay
authority by retaining the row. Fence the closed stream against recreation,
preserve independent high-water and correction obligations, and invalidate
dependent rates before release. Clear and deletion revoke access immediately.
Missing finalization leaves observation unknown and never blocks ordinary
runtime termination.

### Offline replay checks

Run `node --test docs/validation/fixtures/usage-finalization/replay.test.mjs`
from the repository root with Node 22.13 or later. The docs suite discovers
the same tests. [Fixture #3868](https://github.com/Rambolarsen/orkworks/issues/3868)
starts each synthetic stream with two accepted events in a temporary SQLite
database. It stops a writer immediately before and after each of the three
commits, reopens the database and checks integrity, phase, stream closure,
slot count, high-water mark and receipt bytes.

- Given a writer stops before commit, when the reader reopens the database,
  then it sees the preceding state and can retry the transition.
- Given a committed transition with a lost response, when the same authorized
  caller retries, then the revision stays fixed and any nonce or receipt
  stays identical. Changed control bytes conflict.
- Given a revoked or mismatched binding, when a caller retries with the
  original payload, then the fixture refuses replay.

The writer process models storage failure within the same authority generation.
Observer restart is a separate case that revokes the stream. The control array,
source flags and commit digests are test inputs. These checks leave production
authentication, commit proofs, production quota accounting, power
loss and failures inside SQLite commit unqualified.

[Retention checks #3974](https://github.com/Rambolarsen/orkworks/issues/3974)
use a synthetic clock. Assignment termination and successful recording share
a timestamp in the replay cases. The fixture treats the 24-hour and 30-day
limits as exclusive deadlines and evicts all raw events together.

- Given early eviction, an authorized retry can recover an existing receipt
  until hour 24. Usage becomes unknown immediately. The fixture refuses a
  first claim after eviction. At day 30 the reader hides expired coverage
  even if cleanup has yet to commit.
- Given a clear or deletion during any finalization phase, a crash before
  commit preserves the original state. After commit the evidence and stream
  are gone. Retrying with the original generation neither increments the
  generation again nor extends the 24-hour fence. The old stream stays
  unusable when the fence lapses.

Only the evidence portion of workspace deletion runs in this model. It
does not exercise ordinary history, independent correction records, real
clock changes, delayed first receipts or production provisioning.

#### Competing writers

[Contention checks #3979](https://github.com/Rambolarsen/orkworks/issues/3979)
open two SQLite connections to the same temporary file. While the first
writer holds its transaction just before commit, the second reads the last
committed state and attempts a write with a zero busy timeout. It must get
`SQLITE_BUSY`. After the first writer commits or rolls back, the second
retries on the same connection.

- Identical submissions return one receipt and advance the revision once.
  When payload bytes differ, the first committed bytes win. A rolled-back
  submission reserves nothing.
- If removal commits first, the blocked submission or replay loses authority.
  If the receipt commits first, removal clears it. Both orders leave the
  old stream unable to restore evidence.
- Two attempts to clear or delete the same generation advance it once and
  preserve the original fence deadline. A rolled-back removal leaves the
  previous receipt available.

These checks force specific transaction orders in one process. They do
not measure scheduler fairness, production retry delays or throughput.

#### Shared finalization capacity

[Capacity checks #3986](https://github.com/Rambolarsen/orkworks/issues/3986)
exercise the [per-launch alternative](#capacity-and-lifetime). The fixture
starts with a recorded receipt and seeds 62 declarations for the same
assignment or 998 across other assignments. The former leaves one of 64
assignment slots free. The latter leaves one of 1,000 workspace slots free.

- Given one slot, when two writers compete, only the first committed
  declaration takes it. A rollback leaves it available. Reopening after a
  crash recovers the count from the committed rows.
- Given a full limit, retries and phase changes for existing rows still
  work. A new declaration fails with `evidence_capacity`. A full assignment
  does not prevent a different assignment from using spare workspace slots.
- Given early eviction, the receipt occupies its slot through the replay
  window. After the deadline, committing cleanup frees exactly one slot.
  Retrying cleanup cannot free a second slot or erase another receipt.

The setup supplies synthetic assignment numbers and candidate streams
directly to isolate admission. It bypasses launch authorization and the
separate attachment limit. Counts cover finalization rows only. The tests
do not establish a disk budget or authorize another launch.

#### Workspace recreation

[Recreation checks #3992](https://github.com/Rambolarsen/orkworks/issues/3992)
model a later approved assignment in the same temporary file after the
24-hour fence lapses. The driver supplies a new launch key and deliberately
reuses a local stream label. This tests stale requests even when a lookup
by name would find a replacement.

- Given a full workspace, deletion releases all 1,000 slots and advances
  the evidence generation. Recreating the workspace and refilling it can
  use all 1,000 slots again.
- Given a crash before recreation commits, the workspace stays deleted.
  After commit, a duplicate request preserves the replacement and its
  receipts. An old deletion waiting on the writer lock cannot remove it.
- Given a replacement stream, earlier producer and lifecycle requests
  cannot close it, reclaim its evidence or consume capacity. Its own
  terminal timestamp starts the replay and expiry windows.

#### Replacing the database file

[File replacement checks #4003](https://github.com/Rambolarsen/orkworks/issues/4003)
close the connections and remove the temporary database after deletion
commits. The test owner keeps the generation and fence deadline in memory.
Ordinary retries leave the path absent. The owner stages an empty, deleted
database and links it into place only if the path is still absent.

An injected exception before publication leaves no database. After publication
the deleted state survives. The fixture waits for the fence to expire before
accepting the new assignment. Duplicate recovery cannot overwrite a live
receipt, and the owner rejects the previous generation after a second removal.

These checks assume a single surviving owner and a separately approved
assignment. They leave durable registration, concurrent file removal, power
loss and the earliest permitted production recreation time unresolved.

#### Losing the owner process

[Owner restart checks #4007](https://github.com/Rambolarsen/orkworks/issues/4007)
use a separate file in the temporary fixture directory. A child process
reads the committed deletion, writes and flushes the generation, deadline
and checksum, removes the database and terminates abruptly. A fresh process
receives only the expected generation and recovers the deadline from disk.

Recovery publishes an empty, deleted database. If the process dies before
removing the record, a retry accepts only a matching deleted generation
and deadline. A missing, truncated or altered record, an old request, an
active successor or a different deletion cannot authorize recovery.

This experiment assumes a trusted temporary directory. The
checksum detects accidental damage. It cannot detect rollback of the
whole directory or authenticate the record. The tests cover process loss,
leaving power loss and production registration unresolved.

#### Competing recovery processes

[Concurrent recovery checks #4015](https://github.com/Rambolarsen/orkworks/issues/4015)
use a separate SQLite file as a lock in the temporary directory. Its path
stays fixed when the workspace database is removed. The owner holds a
writer lock from recording deletion through removal. Recovery takes the
same lock before reading the record and holds it through publication and
record consumption.

A second Node process tries both operations before removal, after marker
validation and after publication. Each attempt returns `SQLITE_BUSY`.
Process death releases the lock, allowing another process to finish.
A late retry cannot consume a newer deletion or change an active successor.

#### Deletion with an open workspace connection

[Writer checks #4023](https://github.com/Rambolarsen/orkworks/issues/4023)
hold a shared lock on the same guard file from before opening the workspace
until after closing it. Removal and recovery require an exclusive lock.
A competing process receives `SQLITE_BUSY` even when the workspace path
is temporarily absent.

While a receipt transaction is writing, SQLite blocks logical deletion.
After commit or rollback, deletion can advance the generation and revoke
the old writer. Physical removal still waits for that connection to close.
If the deleting process dies before commit, a retry starts the deadline.
After commit, the retry preserves the original deadline.

[Multiple writer checks #4054](https://github.com/Rambolarsen/orkworks/issues/4054)
keep two connections open on distinct streams while a separate process
deletes the workspace. The writers take turns because SQLite allows only
one write transaction at a time. If the deleting process dies before commit,
both connections retain their earlier state. After commit, both see the
same deletion and retries preserve its deadline. Closing only one connection
still blocks removal. Once both close, recovery permits the new assignment
and rejects both earlier streams.

[Surviving writer checks #4059](https://github.com/Rambolarsen/orkworks/issues/4059)
keep one connection open while a peer process dies just before or after
committing a receipt. The survivor sees the last committed state, finishes
its own stream and retries the peer request without duplicating a receipt.
After logical deletion, the survivor rejects further writes and still
blocks physical removal until it closes.

[Interrupted replay checks #4075](https://github.com/Rambolarsen/orkworks/issues/4075)
also terminate the survivor while it retries the peer request. A fresh
connection sees the peer receipt if either attempt committed. Only two
pre-commit crashes leave that receipt pending. In all four cases, the
survivor’s own receipt remains intact, retries finish with exactly two
receipts, and both processes release their locks for workspace removal.

These checks cover cooperating processes on one machine. They assume the
guard file stays in place and do not establish production locking policy.

### Record size and physical comparison

The three state maxima are 29, 155 and 226 bytes. The four columns total
437, 563 and 634 bytes respectively. Reserving 634 bytes per slot costs
40,576 bytes for 64 slots or 634,000 for 1,000. The largest derived receipt
is 433 bytes including delimiters, with no second stored copy. These are
logical sizes before SQLite framing, indexes and related records.

For the [earlier SQLite experiment](#reproduce-the-sizing-sample), use the
following synthetic values. Digests and commit references are width fixtures
only. They do not form a valid commit chain.

```python
import json
def encode(x):
    return json.dumps(x, sort_keys=True, separators=(",", ":")).encode()

def record(i, phase=2):
    key = [1, "a"*64, f"{i:064x}"]
    stream = f"{i:064d}"
    state = [phase, 2147483647, None, None, None]
    if phase >= 1:
        state[2] = f"{i:0128d}"
    if phase == 2:
        state[3:] = ["b"*64, "interrupted"]
    commit = dict(storageEpoch="c"*64, commitSequence=str(2**64-1),
                  changeDigest="d"*64)
    return tuple(map(encode, (key, stream, state, commit)))

for phase in range(3):
    sizes = list(map(len, record(0, phase)))
    print(phase, sizes, sum(sizes))
```

Replace the sample table with `f(k BLOB, stream BLOB, state BLOB, lastCommit BLOB)`
and create unique indexes on `k` and `stream` in that order. Use the same
pragmas and one transaction per insert or update. For each successive
zero-based index insert `record(i, 0)`, then update state and lastCommit
by key for phases 1 and 2. Repeat in a fresh database completing each phase
for all rows before starting the next phase. Probe rollback with
`DELETE FROM f WHERE k IS NOT NULL`. The second order stresses row growth
without assuming that many simultaneous live children.

| SQLite 3.54.0 sample | Main bytes | Largest sampled write journal | Delete journal before rollback |
| --- | ---: | ---: | ---: |
| 64 rows, either order | 81,920 | 25,136 | 82,592 |
| 1,000 rows, finish each immediately | 958,464 | 41,552 | 960,848 |
| 1,000 rows, finish in phases | 1,032,192 | 41,552 | 1,034,720 |

At 1,000 rows both orders used 65 index pages and one schema page. The
table grew from 168 to 186 pages with phased updates. Both main files were
smaller than the earlier 2,310,144-byte resumed sample, which retained full
payloads and used different keys. The comparison changes multiple variables.
It does not establish a production ceiling. Before adoption qualify the
adapter's exact retry bytes, nonce alphabet, source uniqueness, registry
and retention joins, full transaction effects and peak disk use under churn
and recovery. If the original payload must be reproduced, reopen the format
and budget before implementation.

## Privacy and evidence references

Store only event kind, opaque skill/configuration references, source/coverage,
timestamps, sequence/generation bindings, bounded digests, and aggregate
counts. Never store bearer tokens, secrets, hidden reasoning, full prompts,
complete transcripts, arbitrary tool arguments, or unredacted terminal output
as skill telemetry. `evidenceRef` may point only to another retained event in
this same evidence store or a digest of source metadata already present in the
approved assignment snapshot. It cannot contain a path, URL, blob, transcript,
or pointer to separately stored content. References are workspace- and
assignment-scoped, require the same authorization as their source event, and
are removed when the referenced event/snapshot is deleted. No external evidence
artifact store is introduced by this contract. Hashes do not make sensitive
source material safe to retain.

## HTTP outcomes

| Status | Meaning |
| --- | --- |
| `201` | New event durably accepted. |
| `200` | Exact idempotent replay; includes the original receipt. |
| `400` | Malformed JSON, unsupported schema/kind, or invalid field. |
| `401` | Missing, invalid, or revoked report capability. |
| `403` | Authenticated session is not the assigned producer for this event kind. |
| `404` | Assignment or skill snapshot is not visible in this workspace. |
| `409` | Idempotency, producer-sequence, source-event, or correction conflict; or stale revision/generation. |
| `410` | Assignment closed for child/adapter event writes, producer sequence expired, or workspace deletion fenced the report. |
| `413` | Request exceeds a byte/count bound. |
| `429` | Rate or evidence capacity limit; includes bounded retry guidance. |
| `503` | Store degraded or durable commit unavailable; retry only with the same event ID. |

Responses contain no bearer data, prompt text, or raw evidence. Errors use a
stable machine code plus a short safe message. They do not expose filesystem
paths or on-disk storage details.

## Recovery and deletion examples

- A child submits `reported_use`, the server commits it, and the response is
  lost. Retrying the same event ID and payload returns `200` and the original
  sequence; the count remains one.
- An adapter stream reports sequence 12 after sequence 8. The server accepts
  sequence 12, records 9–11 as a gap, and marks that interval unknown; it does
  not infer no usage in the gap. The restarted adapter uses a new stream and
  cannot claim continuity from sequence 8.
- A parent proposes a revised plan after research. Reports tied to the prior
  assignment/plan revision fail stale-generation validation. The new assignment
  gets new IDs and cannot inherit prior reports.
- Workspace deletion revokes report capabilities before deleting records.
  Late retries receive `410`; they cannot recreate the assignment or aggregate.
- Startup finds a corrupt sequence counter. The evidence store enters degraded
  mode, preserves valid readable records for diagnostics, and rejects new
  evidence until explicit repair; it does not restart at sequence one.

## Proposed hierarchy counter encoding

The [#746 payload proposal](2026-10-17-hierarchy-projection-payload-design.md#skills-and-lossless-evidence-metadata)
defines durable workspace sequence as a checked positive u64 and aggregate usage
counts as checked nonnegative u64, separate from bounded producer sequences.
Persist source integers losslessly; display DTOs encode these values as canonical
decimal strings before JavaScript parsing. Existing lower event/collection limits
still apply. Counter exhaustion fences new evidence/aggregate mutation and exposes
unavailable current telemetry when reconciliation is needed; retain readable
history, never wrap/reset or infer non-use. This proposed producer refinement
requires written owner acceptance and establishes no runtime/capability approval.
The example below is logical source projection notation; #746's transport uses
its explicit display codec rather than parsing a large integer through Number.

## UI projections

The renderer receives a typed, read-only projection from the sidecar; it does
not inspect raw event files or authenticate producers. For each skill, expose:

```json
{
  "skillSnapshotId": "skill-snapshot-graph-planning-7f2a",
  "skillVersion": "v7",
  "skillContentDigest": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "binding": {
    "runId": "run-123",
    "planId": "plan-456",
    "planRevision": 4,
    "taskId": "task-789",
    "taskVersion": 2,
    "reservationId": "reservation-abc",
    "parentSessionId": "session-parent",
    "configurationId": "config-ghi",
    "configurationDigest": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "childSessionId": "session-def",
    "sidecarGeneration": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "launchGeneration": "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
    "adapterGeneration": "copilot-cli-1.0.90-profile-v1",
    "evidenceStoreGeneration": 3
  },
  "currentEvidenceRefs": [{ "eventId": "rs_01J9EXAMPLE7N8R3Y6K2M4P0Q1A:18", "workspaceSequence": 401 }],
  "label": "orchestrating-task-graphs",
  "delivery": { "state": "selected_unconfirmed", "source": null },
  "usage": {
    "reported": { "state": "recorded", "source": "assigned_session_self_report", "processOriginVerified": false, "count": 1, "countKind": "recorded", "lastAt": "2026-10-07T14:23:10Z" },
    "observed": { "state": "unknown", "source": "adapter_native_event", "count": null, "countKind": "unavailable", "coverage": "unsupported" }
  }
}
```

Badge behavior follows the parent design's refinement:

- selected badges are outlined;
- confirmed-loaded badges are filled;
- a recorded reported or observed use briefly highlights the badge, with a
  visible source label in details; self-report copy says “reported by assigned
  session” and does not imply same-user process identity verification;
- a usage report alone can highlight an outlined badge but cannot confirm load;
- delivery-unconfirmed has an accessible text label, not color alone;
- missing use remains `unknown`, never “unused” or numeric zero;
- reduced-motion settings replace the brief highlight with a static indicator.

The sidecar orders evidence by durable `workspaceSequence`; it uses the
corresponding server `receivedAt` only as the display timestamp for `lastAt`,
never producer-supplied `occurredAt`. The renderer projection includes the
validated plan/task/reservation/session tuple as well as the skill, configuration,
and generation bindings shown above. It exposes stable usage event IDs with
their workspace sequences, or an authoritative latest-workspace-sequence
dedupe cursor. The renderer must not join records using labels or infer missing
binding values. The projection reports accepted, uncorrected event counts. With
partial or interrupted coverage, a known count remains a lower bound and is
labeled `countKind: "lower_bound"` alongside the separate coverage state.
Return null with `countKind: "unavailable"` only when no countable producer
stream exists, such as unsupported observation. Known report counts remain
available independently of adapter coverage.
Only display zero for an explicitly counted event stream in a stated coverage
interval, and still label that interval's coverage. The UI does not convert
that local interval into a lifetime no-use claim. Loading and usage evidence
remain separate from quality/completeness scoring (#744) and from user
acceptance.

### Root evidence boundary

The proposed initial #746 projection defers root delivery/usage telemetry.
The root displays only selected skills from its exact #741 bootstrap, with
Delivery unconfirmed and Usage unknown; no count, usage event, or highlight is
manufactured. This is not a finding that parent delivery failed. Verified
parent content delivery remains a #741/#740 launch/resume prerequisite, but
this child protocol supplies no root badge receipt.

Reject root evidence submitted to the child route, including a root identity
with fabricated plan/task/reservation members. A later root protocol must bind
the immutable bootstrap/root identity and actual parent runtime, define its own
authentication, correction, replay, retention and resume rules, and receive
separate written review and capability evidence before runtime planning. No
such extension is introduced here. The
[#746 mapping](2026-10-15-hierarchy-projection-mapping.md#generation-and-root-evidence-boundaries)
consumes this limitation explicitly; it does not widen this protocol's scope.

### Proposed hierarchy publication participation

The [producer reconciliation](2026-10-20-hierarchy-read-recovery-design.md#producer-reconciliation--2026-10-23)
places event/receipt/high-water/aggregate publication, correction, retention,
evidence clear and detected store degradation under the hierarchy read boundary
when they change visible skill data. Recover their existing atomic state before
serving it; no event notification proves completion. An exact replay with no
visible change creates no new snapshot content, while changed visible coverage
must invalidate the snapshot. Existing source quotas, replay-only authority,
launch/store generation fencing and degraded-store behavior remain unchanged.

Skill telemetry is not a #744 evidence-source variant and cannot directly alter
quality/completeness or durable result material. Root telemetry remains deferred.
Producer agreement on the full recovery material/budget/publication/detail scope
and concrete storage/writer qualification remain pending. The four owner-accepted
recovery choices do not establish an eligible adapter or runtime implementation.

## Contract verification and implementation gates

Before runtime planning, written review must resolve field compatibility with
#741, obtain eligible exact-version delivery and invocation evidence from #740,
and confirm the report/session-generation seam against the ordinary-child
authority model in #610. The initial supported adapter set may remain empty.
No automatic fallback, terminal scraping, model-inferred invocation, prompt-only
permission substitute, or new authority is introduced to fill that gap.

The future implementation plan must cover at least these contract cases:

- selected but unconfirmed delivery; confirmed delivery without usage;
- reported use without delivery receipt; observed event with valid coverage;
- invocation-looking terminal mention that must be rejected as observed use;
- unsupported, partial, interrupted, and complete adapter coverage;
- wrong workspace/session/assignment/skill/configuration digest;
- stale plan revision, taskVersion, reservation/child binding, runtime, and
  adapter generations;
- same-key same-payload replay and same-key different-payload conflict;
- rate, request, per-assignment, and workspace bounds before persistence;
- trim with tombstone replay, expired replay, deletion, late retry, restart,
  malformed state, and durable-commit response loss;
- read-only renderer projection, source labels, delivery badge distinctions,
  unknown values, and reduced motion.

This remains specification-only until the component contract, capability
register, authoritative specification alignment, and a scoped implementation
plan are reviewed and approved. It does not enable launches or describe any
coding-tool profile as verified.
