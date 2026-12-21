---
type: "Design"
title: "Agent role configuration and coding-tool permissions"
description: "Design history: Agent role configuration and coding-tool permissions."
tags: ["orkworks", "design"]
---

# Agent role configuration and coding-tool permissions

- Status: logical role/configuration core accepted 2026-11-02; scoped #744 technical amendments accepted 2026-10-24; producer/storage/native/runtime gates remain open
- Date: 2026-10-04
- Tracking: [#741](https://github.com/Rambolarsen/orkworks/issues/741)
- Product direction: [Agent hierarchy and configuration learning](2026-10-04-agent-hierarchy-and-configuration-learning-design.md)
- Launch baseline: [Orchestrated child sessions](2026-09-26-taskmaster-orchestrated-child-sessions-design.md)
- Eligibility evidence: [Coding-tool role capabilities](../../validation/agent-role-capabilities.md), [Claude Code 2.1.287 static assessment](../../validation/claude-code-role-capability-evidence.md), [#740](https://github.com/Rambolarsen/orkworks/issues/740)

## Scoped technical acceptance — 2026-10-24

The owner accepted the reviewed #744-facing admission identity, typed read input,
output-bearing child v3/root-bootstrap v2, reporting-action/envelope and quota
amendments in the
[canonical acceptance record](2026-10-04-assignment-evaluation-design.md#technical-contract-acceptance--2026-10-24),
following PR #1019. This supersedes pending-owner wording only for those named
amendments. Broader #741 role/configuration choices, profile evidence, native/
storage/consumer qualification and executable implementation approval remain
separate gates. SQLite mechanism/limits and runtime work are not accepted here. The later
[logical core acceptance](#component-review-after-740-close-out--2026-11-02)
resolves the core component decision only; it does not expand this technical
acceptance into independent qualification or runtime approval.

## Practical assurance amendment — 2026-11-02

The owner approved [native coding-tool guardrails](2026-11-02-native-role-guardrails-design.md).
This scoped decision supersedes earlier requirements for universal native scope/
effect denial or an empty-start environment receipt for every vendor command.
Roles use available native controls plus delivered instructions and explicit
limitations, under the same ordinary-session risk model across harnesses.
Historical no-go/deferred notes and strict-profile examples below retain their
original evidence context; they are not current proof that practical roles are
unsupported. Reassessment still needs actual delivery/configuration evidence.
No wire field/digest, storage contract or runtime implementation changes here.

## Component review after #740 close-out — 2026-11-02

#740 completed its bounded research in PR #1290 with partial practical evidence:
an allowed read was observed, native write-denial was not observed, and no
production role adapter was enabled. It is no longer a deferred research task.
The owner accepted the existing logical core and defaults summarized in the
[component review brief](2026-11-02-role-configuration-component-review.md)
with “keep going” after the exact acceptance question for draft PR #1298.
Reviewed source: `8759dded4fa312bb06110f98211684fa0e873ab1`. Scope: immutable
configuration/content/digest records, deterministic composition, six role
ceilings and mandatory skills, native guardrails with visible instruction-only
limits, model/approval/drift, finite logical bounds, retirement and ordinary-
session compatibility. The separate bootstrap/plan binding is part of the written
core; this does not establish its actual native delivery or continuation.

This supersedes earlier pending-owner/keep-#741-open wording only for the core
written specification and its handoff. Prior typed/output/reporting technical
amendments retain their own accepted scope and version routing. Independent
producer/source/storage/native qualification and executable implementation
approval remain separate. No field, canonical domain, bound or runtime source
is changed by recording this acceptance. The empty supported production-role set
and partial Copilot evidence are preserved. No new probe authority is created.

## Scope and status

Define the configuration selected by an orchestrator for one assignment:
role instructions, task inputs, skills, rubric, coding tool/model, and effective
coding-tool permissions. Configuration is immutable once approved. Evidence
about delivery, usage, and outcomes lives in separate records.

This is an accepted logical core contract, not an implemented API or a declaration
that a coding tool is eligible. The authoritative ordinary-child scope is aligned
under accepted ADR 0077 and PR #747; #610 remains open for gated runtime work.
The capability
register currently supplies no verified launch slice. The core written review
and owner acceptance are complete; any code still requires its own scoped
executable plan and the applicable upstream/qualification gates. No accepted ADR
is amended or superseded by this acceptance record.

### Current source and intended seam

| Source | Established behavior | Proposed extension |
| --- | --- | --- |
| `crates/orkworksd/src/taskmaster/coordinator.rs:181` | Data-only `PlanNode` records contain role, context digest, criteria, scope, tools, and provider choices | Bind a separate versioned configuration into the approved definition; do not reinterpret existing tool lists as enforcement |
| `crates/orkworksd/src/taskmaster/coordinator_store.rs:50,76` | `StoredPlan` and `CoordinatorStore` retain durable definitions and approval state, with no runtime authority | Persist immutable configuration snapshots with definitions and mutable delivery evidence separately |
| `crates/orkworksd/src/session_application.rs:298` | `CreateSessionCommand` carries harness, model, initial prompt | A separately reviewed orchestration launch path consumes a validated configuration; ordinary creation remains unchanged |
| `crates/orkworksd/src/harness/definition.rs:12` | Harness definition declares launch/resume/integration capabilities | Versioned adapter eligibility evidence and deterministic role/permission mapping |
| `crates/orkworksd/src/harness/registry.rs:44` | Resolved definition and effective capabilities snapshot | Pin that definition plus executable/version/configuration evidence; registry membership alone is insufficient |

These source seams were rechecked at
`0d43ed6770eddc60edbe13fa74cae8accdd9ca30` for the #741 component review.
PlanNode/StoredPlan remain data records; ordinary CreateSessionCommand has
harness/model/prompt inputs, and registry capabilities do not implement the
proposed RoleTemplateSnapshot/AssignmentConfiguration/CapabilityEvidenceSnapshot
records. These are intended seams, not new production types. A later implementation plan
must choose exact modules and wire routes after contract review.

## Configuration identity and canonical digest

### Approved logical records

Wire names below use camelCase. Version 1 rejects unknown fields, duplicate JSON
keys, duplicate IDs, unsupported enum values, non-finite numbers, and oversized
input before persistence or process creation. There are no numeric floats in
the definition. IDs are nonempty ASCII `[A-Za-z0-9._-]`, at most 128 bytes.
Content digests are lowercase SHA-256 hex, exactly 64 characters.

| Record | Required fields and meaning |
| --- | --- |
| `RoleTemplateSnapshot` | `id`, `version` (positive integer), `role`, `instructions`, `instructionsDigest`, `contentDigest`, `provenance` |
| `SkillSnapshot` | `id`, `version` (nonempty UTF-8 label, at most 128 bytes), `content`, `contentDigest`, `requirement` (`mandatory` or `optional`), `selectionReason`, `requirementSources`, `resourceIds`, `provenance`; referenced instruction resources use the separate records below |
| `SkillResourceSnapshot` | `id`, `skillId`, `sourceReference`, `content`, `contentDigest`, `provenance`; an instruction resource owned by exactly one selected skill, with no independent rule authority |
| `RuleSnapshot` | `id`, `sourcePath`, `content`, `contentDigest`, `precedence` (unique integer `0..31`), `authority` (always `binding`), `provenance`; scoped applicable instruction files are explicit inputs; `(provenance.sourceIdentity, sourcePath)` is unique |
| `RequirementManifest` | `sourceId`, `sourceDigest`, `taskId`, `requiredSkillIds`, `sourceLocations`, `applicabilityReason`; resolved requirement annotations separate from source snapshot content |
| `CriterionSnapshot` | `id`, `requirement` (`required` or `optional`), `description` |
| `RubricSnapshot` | `id`, `version` (positive integer), `dimensions` (ID/description pairs), `evaluatorRole`; rating/calculation belongs to #744 |
| `AdapterBinding` | `harnessId`, `definitionDigest`, `adapterId`, `adapterVersion`, `executableIdentity`, `toolVersion`, `platform`, `instructionMechanism`, `effectiveSettingsDigest`, `evidenceId`, `evidenceDigest` |
| `ModelBinding` | `schemaVersion` (1), `mode` (`pinned` or `tool-managed`), `modelId` (required for pinned, null for tool-managed), `policyId` (adapter-recognized policy), `policyDigest`, `adapterGeneration` (opaque adapter/capability identity, stable across observer restarts); part of the immutable configuration |
| `AssignmentConfiguration` | `schemaVersion`, `configurationId`, `repositoryId`, `repositoryBinding`, `sourceWorktreeBinding`, `workspaceId`, `parentSessionId`, `planId`, `planRevision`, `taskId`, `assignmentKind`, `roleTemplate`, `taskCategory`, `assignment`, `rules`, `requirementManifests`, `skills`, `skillResources`, `rubric`, `harness`, `capabilityEvidence`, `model`, `permissions`, `renderedInstructions`, `renderedInstructionsDigest`, `configurationDigest` |
| `VersionRetirement` | Separate source-catalog tombstone, never part of an assignment digest: `schemaVersion`, `sourceIdentity`, `artifactKind`, `artifactId`, `version`, `snapshotDigest`, `retiredAt`, `reason` |
| `RetirementLedgerControl` | Workspace-scoped state, separate from assignment digests: `schemaVersion` (1), `retirementSelectionAvailable` (boolean; initially true), `exhaustedAt` (UTC or null) |

`configurationId` is stable only within the immutable plan revision. A changed
configuration gets a new ID and digest. Repository/workspace/plan/task identities
are those supplied by the approved baseline, never guessed from a display name.
The [repository-identity portion of #745](2026-10-04-configuration-learning-design.md)
is accepted by [ADR 0080](../../adr/0080-repository-identity-across-worktrees.md);
an unresolved binding prevents comparison and launch. The accepted contract
requires `repositoryBinding` and `sourceWorktreeBinding` in child and bootstrap
configurations and their digests in the run and every exact plan/parent binding.
The complete descriptor participates in canonical digests, inclusive byte
bounds and protected snapshot retention; `repositoryId` must match it. The
source worktree snapshot binds the existing root and private Git directory
objects; another same-family worktree cannot replace that source. Existing
records without the binding cannot become eligible through path/name inference.
This identity sub-contract does not accept the rest of #741: consumer review,
platform evidence, and adapter eligibility remain gated.

`assignmentKind` is `child` for the plan-bound `AssignmentConfiguration`. The
parent uses the separate run bootstrap and plan binding below. `assignment` includes a short
label, description, input references/content digests, expected output contract,
criteria, dependencies, and approved worktree-group/base/scope bindings. A child
has the baseline task identity. The parent has one immutable run assignment
across its research and execution plans; per-plan identity is coordination data,
not a replacement startup instruction set. The [preparation contract](2026-10-04-orchestrator-preparation-design.md) defines the proposed authority lifecycle.

`AdapterBinding.executableIdentity` records canonical executable path and the
content identity of the executable/runtime package actually invoked. Interpreter
or wrapper-based tools must pin the resolved wrapper, interpreter and package
manifest/content identities; a path or version label alone is insufficient.
`effectiveSettingsDigest` covers the enumerated launch flags and nonsecret
applicable startup settings. It does not include credential values.

`provenance` records `sourceKind` (`repository`, `bundled`, or `user-approved`),
a stable `sourceIdentity` for the owning catalog, `sourceRevision`, and, for a
local file, its canonical source path. It contains no credential. Skill ID denotes
a logical skill; version plus content digest identifies the content actually
approved. Same name/version with different bytes is drift, not the same historical
configuration.

`model` is a `ModelBinding`, never an implicit default. In `pinned` mode, the
adapter must establish the requested model ID; if it cannot, that combination
is unverified and cannot launch as pinned. In `tool-managed` mode, `policyId`
names an explicit approved adapter policy (for example that tool's `auto`), and
`policyDigest` binds its nonsecret settings and supported semantics. It does
not promise a fixed inference backend. `adapterGeneration` is the opaque,
bounded ASCII identity for the exact adapter-capability snapshot resolved for
this configuration, including its adapter/tool binding, profile/evidence
identity, and supported model policy. It is the immutable adapter/capability
identity consumed by #743, not a model observation or a process counter. It
stays unchanged when an observer process restarts; #743 uses
`producerStreamId` for that producer-process incarnation, while
`launchGeneration` identifies the child runtime. Changing the adapter, tool
version, effective profile, evidence snapshot, or supported model policy
requires a new configuration and `adapterGeneration`. A model observation
within an unchanged approved tool-managed policy does not change this identity.

A separate version-1 `ModelObservation` records `configurationDigest`,
`sessionId`, `launchGeneration`, `observationId`, `observedAt` (UTC), `state`
(`known` or `unknown`), `modelId` (required only for known), `source`
(`adapter-reported`, `agent-reported`, or `unavailable`), and bounded `reason`.
Each observation is at most 4 KiB, has IDs/field limits below, and contains no
provider credential. Unknown has null `modelId` and a reason; `unavailable` source
requires unknown state. Only adapter evidence can establish pinned delivery; an
agent report cannot promote an unverified model into a verified binding. Unknown is explicit; tool-managed does not establish which
model was used. Agent claims stay reported. These mutable observations do not
change the configuration digest; #743/#745 define bounded aggregate persistence.

Launch/resume revalidates the binding's ID/policy, capability generation and
settings. A changed pinned model, changed policy/settings or incompatible
capability generation needs a revised proposal. An observed model change within
the verified semantics of an approved tool-managed policy stays in that policy,
with separate observation provenance; it does not silently become pinned or
cross into another provider policy. An unknown actual model under tool-managed
is allowed only if unknown visibility was part of approval; under pinned it
blocks verified delivery. Evaluations/learning retain approved binding and
observations separately, never pooling unknown into a known-model cohort.

Each root/child assignment contains 1–32 criterion snapshots, including at least
one `required` criterion. Optional-only or empty sets fail validation before
approval; optional criteria cannot become a zero-denominator completeness rubric.

### Referenced skill instruction resources

Both child and bootstrap configurations contain `skillResources`, an inline
array of `SkillResourceSnapshot` records (empty when none are needed).
`SkillSnapshot.resourceIds` names that skill's complete context-relevant
resource closure, including transitive references, sorted by resource ID.
Every resource has one selected `skillId`; its ID must occur exactly once in
that skill's list. Reject dangling, duplicate, unowned or cross-skill references.
The same source needed by two skills gets distinct owner-bound resource IDs.
Resolve the declared closure before approval; cycles are visited once, and an
unresolved reference or excess closure blocks approval. A runtime reference
cannot fetch additional instruction bytes or broaden access without a revised
configuration. Non-instruction code/data inputs use the declared assignment
input/permission contract and cannot serve as hidden instruction resources.

`sourceReference` identifies the reviewed locator relative to the skill source
or an explicitly approved source URI; `provenance` retains its resolved source
identity. These references do not grant permission to read or fetch a source.
`content` is the exact retained UTF-8 instruction text; `contentDigest` hashes
those exact bytes without a prefix or normalization, as for skill content.
Resources inherit the containing skill's composition position and conflict
checks; they cannot become binding repository rules by being placed in `rules`.
Render a skill followed by its resources in resource-ID order. Include every
resource descriptor and byte in canonical configuration/bootstrap serialization,
rendered-context and inclusive descriptor limits, source drift revalidation,
delivery receipts and protected snapshot retention. A changed resource byte or
source binding changes the configuration digest and needs new approval.

### Canonicalization

1. Validate the complete descriptor and each referenced snapshot. Hash snapshot
   content as exact UTF-8 bytes; preserve Unicode, line endings, and whitespace.
   `instructionsDigest` is SHA-256 of the exact `RoleTemplateSnapshot.instructions`
   UTF-8 bytes, with no prefix, newline insertion, normalization or JSON quoting.
   `renderedInstructionsDigest` likewise hashes exact rendered UTF-8 bytes.
   Resolve files once before approval and retain their exact bytes.
2. Build the definition object without `configurationDigest`. No bearer tokens,
   this assignment's launch reservations/child IDs, timestamps of execution,
   telemetry, evaluator outcomes, or mutable support state are included.
   A v2 review input includes the completed source assignment's immutable IDs
   as approved input identity; these are not the reviewer's runtime metadata.
3. Normalize only collections declared as sets (skills and skillResources by ID,
   each skill resourceIds list by ID; tool/action and
   permission path entries by their full validated identity) before rendering.
   Reject duplicate entries, including duplicate
   `(provenance.sourceIdentity, sourcePath)` rule locators even when their
   snapshot IDs differ. The `rules` array must be in ascending `precedence`
   order with positions exactly `0..rules.length-1`; reject another array order or
   gaps. Preserve meaningful instruction precedence,
   command argv, criteria and dependency ordering; do not silently reorder them.
   Snapshot `contentDigest` for skills/rules/resources is the digest of exact content bytes;
   a role template's `contentDigest` hashes its canonical descriptor excluding
   that field. Profile digests hash their normalized canonical profile bytes.
4. Serialize recursively: object keys sorted by UTF-8 byte order; arrays retain
   their validated order; compact JSON with UTF-8 strings and deterministic JSON
   escaping; integers decimal, no leading zero. This matches the existing
   coordinator's recursively sorted JSON approach without implying a generic
   floating-point canonicalization standard. Version 1 pins the serializer;
   cross-language implementations need shared byte fixtures.
5. Compute SHA-256 of `orkworks.assignment-configuration.v1\n` followed by those
   bytes. The prefix is a literal UTF-8 newline, not backslash-n in the hashed
   stream. Include this digest and the referenced snapshots in the immutable
   plan definition, so the existing exact-plan approval covers them.

### Run-bound orchestrator bootstrap

`OrchestratorBootstrapConfiguration` uses `schemaVersion` (1), `bootstrapId`,
`repositoryId`, `repositoryBinding`, `sourceWorktreeBinding`, `workspaceId`, `parentSessionId`, `runId`, `rootAssignmentId`,
`goalDigest`, `roleTemplate`, `taskCategory`, `assignment`, `rules`,
`requirementManifests`, `skills`, `skillResources`, `rubric`, `harness`,
`capabilityEvidence`, `model`, `permissions`,
`renderedInstructions`, `renderedInstructionsDigest`, and
`bootstrapConfigurationDigest`. It has no future plan/task revision or bearer.
The assignment describes the immutable user goal and coordination outputs,
including clarification, research synthesis and preparation of execution.
Its requirement manifests use `rootAssignmentId` as their `taskId`; it cannot
be mistaken for a launchable child task. Role must be `orchestrator`.

For the proposed #746 projection, the bootstrap supplies selected root skills,
not delivery or usage evidence. The initial projection defers root telemetry:
#743's child binding cannot be populated with bootstrap or future-plan values.
Root badges remain Delivery unconfirmed and Usage unknown. This presentation
does not relax mandatory verified parent content delivery at launch/resume;
adapter eligibility still requires it. See the
[root evidence boundary](2026-10-04-skill-usage-evidence-design.md#root-evidence-boundary).

Apply the composition, byte/digest and bounds rules above, excluding the
bootstrap digest field before canonical serialization. Hash
`orkworks.orchestrator-bootstrap.v1\n` (one literal LF after `v1`) plus those
canonical bytes. The run definition binds this digest; the UI approves the
bootstrap, goal and run ceiling at parent creation. A child configuration keeps
the assignment prefix and exact plan/task bindings above.

Each `ParentPlanBinding` includes `runId`, `parentSessionId`, `planId`,
`planRevision`, `runDefinitionDigest`, `bootstrapConfigurationDigest`,
`repositoryBindingDigest`, `sourceWorktreeBindingDigest`, `preparationRevision`, and `inputDigest`. It is part of that plan's immutable
approved definition. It reuses the original startup bytes, permission profile,
skills and model policy; reports and approved tasks are dynamic coordination
inputs, not system-prompt/configuration replacement. Both the 2 MiB plan limit
and retained bootstrap validation apply to its referenced snapshots.

An already running parent cannot change its instructions, loaded skills or
permissions through a new binding. A change fences/cancels that run and requires UI-authorized creation of a new
run under a reviewed bootstrap; no old plan approval transfers. Exact resume
of the current run requires unchanged verified bytes/settings, exact delivery
and fresh runtime identity. No child receives coordination rights merely from a role name.
The preparation contract's run bearer is planning authority; a matching current
exact-plan execution grant is separately required to launch a declared child.

### Instruction-byte fixture

For instruction text exactly `Delegate.` followed by one LF, the UTF-8 bytes
are `44 65 6c 65 67 61 74 65 2e 0a`, length 10. Its `instructionsDigest` is
`52bd270085f34b76516831f685fe272ee7b36f45ff3ff6a37abfbdd66b4942d3`.
Removing that LF changes the digest. The fixture is a specification value,
not a runtime test or a skill invocation. Full descriptor/serializer fixtures
are required in the later scoped implementation plan.

## Repository, role, and assignment composition

The sidecar renders OrkWorks-supplied instructions deterministically, in this
order, with labeled section boundaries and content identities:

1. Coordination/reporting boundaries and applicable repository instruction
   snapshots in their declared precedence order, including scoped rules.
2. Selected role template.
3. Assignment inputs, scope, dependencies, acceptance criteria, output contract,
   rubric, and access-escalation/reporting requirements.
4. Mandatory skills, then optional skills, each ordered by ID; referenced
   instruction resources come from the explicit `skillResources` array and are
   rendered immediately after their owning skill.

Every `RuleSnapshot` is binding; advisory research/context belongs in assignment
inputs, not a downgraded rule snapshot. `authority` must equal `binding`. Discover
applicable repository rules from the approved root router and scoped instruction
paths for the assignment, recording each resolved source and precedence. Version 1
defines no rule-override operation: scoped rules add constraints to inherited
rules, and a contradiction between simultaneously applicable binding rules blocks
approval with the conflicting source IDs. A later section or deeper path cannot
silently erase or weaken an inherited rule. Resolving a conflict requires changing
the source rules and proposing a new configuration. The stored `precedence` is a
unique zero-based render-order index assigned from the root router's declared
order, followed by applicable scoped sources from shallowest to deepest; sources
at the same scope without a declared order are sorted by `sourcePath` bytes, then
by `sourceIdentity` bytes to break any path tie. A
`RuleSnapshot.sourcePath` is a nonempty UTF-8 path relative to the root identified
by `provenance.sourceIdentity` (the repository root for repository sources, or
the declared catalog root for other sources). Its wire form uses `/` separators,
the exact on-disk component spelling, and no Unicode normalization or case
folding. Reject absolute paths, `\\`, empty, `.` or `..` components, NUL, and
invalid UTF-8. Applicability is determined by the root router's declared source
and path scopes plus the captured rule content; render order alone does not make
two rules conflict. A conflict exists only when both applicable rules prescribe
incompatible outcomes for the same action and affected resource. If the relevant
scope cannot be resolved from those sources, block approval. This order is
digest-bound but never resolves a contradiction.

Each applicable rule and role template has one reviewed `RequirementManifest`
for this assignment. Its `sourceId`/`sourceDigest` bind the exact source snapshot;
its `requiredSkillIds` may be empty only with an explicit applicability reason.
The mandatory set is the union of those manifests, resolved
to exact selected skill snapshots. Each mandatory skill's `requirementSources`
references all contributing rule/template IDs and bounded source locations;
optional skills have no requirement source. The validator rejects a missing
mandatory ID, an optional label for a required skill, an unresolved source, or
an unapproved manifest change. Manifests and precedence are digest-bound configuration inputs. Assignment-specific
manifest resolution does not mutate a reusable source template or its content digest.

Determining applicability/conditional requirements in natural-language source
rules is a planning responsibility proposed by the orchestrator and reviewed
with the configuration. Structural validation does not prove that an agent
correctly interpreted arbitrary prose. A requirement that cannot be resolved
with a source-backed manifest is a clarification blocker, not an optional skill.

Order is not permission to override mandatory instructions. A conflicting role,
skill, or assignment is rejected with the conflicting source IDs and explanation;
the system does not delete a binding repository rule to make a launch possible.
Report substantive conflicts to the user for a revised proposal. Optional skill
selection cannot waive a mandatory skill.

Pin the instruction files that the selected tool automatically discovers, in
addition to supplied sections. If a tool independently loads additional global,
ancestor, nested, agent, or skill instructions, the adapter must enumerate their
identities and precedence or mark delivery/launch unverified. Unknown private
vendor system instructions are outside the snapshot; preserve the vendor's
policies and never claim to capture or replace them.

`instructionMechanism` is `native-agent` or `startup-context`. UI details state
which was used. A startup prompt is not described as a native system prompt.
The adapter supplies approved content before substantive assignment work; a
failed/unknown required delivery prevents execution. Optional skill delivery is
also required when the skill is in the approved configuration; dropping it needs
a revised configuration. Automatic tool-side compaction or context recall is
not proof that the skill remains loaded for the entire run.

Configuration snapshots may contain local source/task instruction text and are
private approval artifacts, governed by bounded local storage. They are not
usage telemetry and are not copied into usage/evaluation reports. Secret values,
full conversation transcripts, hidden reasoning, and private vendor instructions
are forbidden. References to credentials state the required access mechanism,
never the secret. Reject inputs containing a known secret reference that cannot
be represented without its value; do not promise perfect secret detection.

## Role templates and mandatory skills

Templates are reusable and versioned. Their task-specific fields are filled
from the approved assignment. Role is independent of visual portrait and skill
usage/evaluation; no role accumulates permanent XP.

| Role | Required output and stopping conditions | Default capability ceiling |
| --- | --- | --- |
| `orchestrator` | Material questions, bounded proposals, configuration choices, approved coordination, synthesis of declared child reports; stop for changed scope or missing authority | Declared coordination metadata/report reads and approved plan operations only; no codebase investigation, product editing, shell, external research, or review work |
| `research` | Answer declared questions with source references, findings, uncertainty; stop at unknowns that need broader access | Declared repository/source reads and, if explicitly approved, external search/fetch; no edits, arbitrary shell or native agent delegation |
| `implementation` | Deliver declared changes and evidence against acceptance criteria; report missing permission rather than widening it | Declared file reads/edits and approved development commands with stated effects; no Git mutation or native agent delegation |
| `review` | Findings with locations, severity, evidence, and result revision; never evaluate itself | Declared artifact/evidence reads; no product edits, shell by default, or native agent delegation |
| `verification` | Declared check result, inspected revision, evidence and limitations; missing checks stay unassessed | Declared checks and explicitly approved generated/build/test output; no unrelated product edits or native agent delegation |
| `remediation` | Resolve exactly the declared finding scope and provide evidence; new findings/access need escalation | Same controls as implementation narrowed to the finding; no additional undeclared repair task |

For a parent proposing parallel work, the orchestrator template's required-skill
manifest includes `orchestrating-task-graphs`, with its version/content digest
and selection reason. Include it in the reviewed bootstrap configuration for
such a parent. Its product-facing instruction composition preserves parent-only
delegation, ordered batches, exact approval, coding-tool permissions and manual
integration. Guidance to synthesize reports is coordination; guidance cannot
grant rights to merge code or perform child implementation/review work.
A conflicting raw skill instruction must be resolved in a reviewed role-compatible
version before launch, not treated as broader authority.

Mandatory skills come from the applicable repository instructions and approved
role template. The orchestrator may add optional task-fit skills and record
selection reasons. A skill can supply guidance and referenced data; invoking its
script is a command request subject to the permissions profile. It cannot add
shell, connectors, native subagents, or broader filesystem access.

For a role whose required repository workflow entails forbidden effects, reject
the combination until a reviewed role-specific workflow or revised assignment
resolves the conflict. For example, a verification role requiring build output
cannot be represented as a profile that denies all writes. A repository mandate
to commit from a child is incompatible with the launch proposal's no-Git-mutation
contract and must be resolved before launch, not silently ignored.

## Requested and effective permission profiles

`permissions` contains `requested` and `effective` profiles. A requested profile
expresses the assignment's intended actions/resources. The adapter produces the
effective profile, concrete tool settings, and evidence of their mapping before
approval. Requested scope describes intended work; effective controls describe
actual native settings/tools and instruction-only limits, not guaranteed host
containment. Disclose broader native access and residual risks before approval,
with immutable surface reasons and rendered instructions under the
[native-guardrails amendment](2026-11-02-native-role-guardrails-design.md).
Unresolved loss of required functionality remains ineligible. Both profiles and
their limitations are visible in approval details; no silent widening is allowed.

| Profile field | Contract |
| --- | --- |
| `tools` | Allowlist of adapter-recognized action IDs; unknown or wildcard tool entries rejected |
| `readPaths`, `writePaths` | Exact file or explicit subtree entries, bound to an approved repository/worktree root; canonical paths shown in approval |
| `commands` | Intended executable/argv/cwd and declared outputs/effects, digest-bound explicit environment settings and known native inheritance/approval limits; native command restrictions applied where available, without claiming exact effect containment |
| `externalSources` | Explicit source/host and action policy for search/fetch; redirected destinations must satisfy the same policy |
| `connectors` | Exact server/connector identity and approved read/action scope; absent means denied, not inherit unrestricted MCP |
| `coordinationActions` | Only declared parent-plan operations; child reports have assignment-scoped identity, not launch rights |
| `nativeDelegation` | `denied` in version 1, including skill-triggered or tool-native subagent execution |
| `accessChanges` | `request-only`; no child modifies approval, permission settings, profile, tool/model choice, or its own effective instructions |

### Command environment policy

Every command-enabled requested/effective profile includes an explicit
`CommandEnvironmentSnapshot`: `mode` (exactly `explicit`), `nonsecretBindings`
(name/exact value pairs), `credentialBindings` (name, stable `slotId`,
`sourceIdentity`, allowed consumer/scope and `rotationPolicyId`), and
`policyDigest`. Hash its canonical descriptor excluding `policyDigest`; include
that digest and descriptor in the approved command/profile/configuration.
A credential slot identifies an approved source and use, never a secret value.
Secret bytes are resolved at execution and excluded from digests, reports and
logs; a slot/source/scope/rotation-policy change requires a revised approval.
Rotation within its explicitly approved policy does not expose secret bytes.
The snapshot binds environment settings explicitly constructed by OrkWorks.
It does not attest to every vendor-native subprocess environment. Record normal
native inheritance, unknown values and credential-access limitations in the
commands surface reason and approval details; do not claim those bindings absent.

### Safe permission defaults

Role capability ceilings above are maximums, not defaults or grants. The
version-1 default requested profile for every role has empty allowlists for
tools, filesystem paths, commands, external sources, connectors, and coordination
actions; `nativeDelegation` is `denied` and `accessChanges` is `request-only`.
A proposal may add only the task-specific resources and actions needed to satisfy
the declared assignment, and must name them explicitly in the requested profile
before approval. For example, a research proposal names its exact repository
paths or external sources; an implementation proposal names exact read/write
paths and command invocations; a review proposal names the artifact/evidence
paths; a verification proposal names each allowed check and its declared
outputs; and a remediation proposal names the finding-scoped paths and commands.
The orchestrator may name only
coordination metadata/report reads and plan operations needed for the declared
parent assignment. These additions remain within the role ceiling, are subject
to capability evidence, and require user approval. Missing task-specific scope
stays denied; neither role selection nor task text creates ambient access.

When OrkWorks constructs a command environment, it applies its approved explicit
snapshot and checks its own construction. Native coding-tool shell execution may
inherit ordinary vendor/user environment and login behavior. Apply native
restrictions where available and disclose inherited/unknown bindings and effects
in the commands evidence reason. A per-command native pre-dispatch empty-start
receipt is not an ordinary-role eligibility requirement. Exact argv or a prompt
does not establish effect containment. A task explicitly requiring such a
stronger guarantee remains unsupported without suitable evidence; do not silently
weaken that requirement. No command broker or OS confinement is introduced.

Provider inference traffic inherent in the approved coding tool is described
in adapter evidence, separate from agent-requested external search, shell
networking, and connector actions. This contract does not proxy credentials or
control the provider's internal infrastructure. Inherited ordinary-session
credentials remain governed by the baseline; they do not grant connector or
agent-requested network actions in the effective profile.

Permission path entries are tagged descriptors: `{ "kind": "worktree-root" }`
means the entire exact approved worktree/repository root and has no `path` field;
`{ "kind": "file" | "subtree", "path": "..." }` names a descendant.
Reject unknown fields/kinds. Show the canonical absolute bound root in approval;
the root descriptor cannot mean another worktree, a home directory or the
filesystem root. Descendant paths are root-relative, use `/`, and reject absolute,
empty, `.`/`..`, NUL, and drive-qualified components. Canonical launch paths are
resolved against the approved exact worktree root and recorded separately.
Reject symlink/reparse-point escape from the approved scope, including a missing
write target whose nearest existing ancestor resolves outside it. Case and
filesystem identity follow the launch platform. Canonicalization does not create
an OS sandbox: after-launch race/effect coverage must be stated in the adapter
matrix. If an assignment requires a guarantee that the tool cannot enforce,
it is unavailable under that tool/profile.

Do not infer command effects from executable names. Arbitrary shell can write,
read credentials, call network endpoints or start processes. Denying edit tools
while leaving arbitrary shell is not read-only. A check command can execute
repository-authored scripts and produce generated files: its intended effects
must be declared and the coding-tool mapping must apply available controls and
disclose native versus instruction-only limits. Unknown required mapping or
functionality remains ineligible; a known limitation is not a universal no-go. No server broker, OS process isolation, or
hard CPU/token/cost ceilings are added by this contract.

Coding-tool controls apply to the selected tool's actions. They do not protect
against a same-user process directly calling ordinary sidecar endpoints, reading
another process's environment, or spoofing a same-session report. UI permission
details state that boundary. Authenticated reports prove session association,
not instruction adherence or work quality.

## Adapter eligibility and drift

Eligibility is a persisted evidence decision, not a checkbox inferred from
login, a resume recipe, model availability, tool installation, or working hooks.
Key it by exact tool version/executable identity, adapter version, platform,
instruction mechanism, effective settings digest, role, and profile digest.
`verified` requires primary references, exact version/settings evidence and
bounded reproducible cases for the declared practical mapping and
`effectiveProfileDigest`. It can make that exact configuration eligible for user
approval, subject to launch checks; it never certifies non-bypassability. Each
surface reason distinguishes native controls, instruction-only limits, observed
behavior and unknown coverage. Known limitations may coexist with passed checks
when the available controls were applied correctly, necessary content delivered,
ordinary acceptance cases passed and the user sees the limitations before
approval. A requested hard guarantee is not silently downgraded.

`limited` means required mapping, functionality or practical evidence covers only
part of the declared configuration and needs reassessment; `unverified` means
that evidence is absent, incomplete, ambiguous or stale; `unsupported` means a
required functional capability or explicitly requested stronger guarantee is
unavailable. These decisions cannot launch as a verified configuration. A known
native limitation described in an otherwise evidenced practical mapping is not
alone a reason to assign one of these non-eligible decisions. Historical strict-
profile decisions require reassessment; none becomes verified automatically.

### Immutable capability evidence snapshot

`capabilityEvidence` is one inline `CapabilityEvidenceSnapshot`, separate from
mutable delivery/usage observations. Required fields are `schemaVersion` (1),
`evidenceId`, `harnessId`, `definitionDigest`, `adapterId`, `adapterVersion`,
`executableIdentity`, `toolVersion`, `platform`, `instructionMechanism`,
`effectiveSettingsDigest`, `role`, `requestedProfileDigest`,
`effectiveProfileDigest`, `decision` (`verified`, `limited`, `unverified`, or
`unsupported`), `checks`, `references`, `assessedAt` (UTC), `assessorIdentity`,
and `evidenceDigest`. The executable/settings fields use exactly the same
representations as `AdapterBinding`; profile digests use the canonical normalized
requested/effective permission profiles defined above. `evidenceId` equals the
binding's `evidenceId`, and every shared key plus the role/profile digests must
match the configuration. Do not include a configuration digest in this snapshot:
that would create a circular hash dependency.

Each check contains `surface`, `result` (`passed`, `failed`, `unverified`, or
`not-applicable`), `reason`, and unique `referenceIds`. Required unique surfaces
are `instructions`, `skills`, `tools`, `commands`, `filesystem`, `network`,
`connectors`, `delegation`, `startup`, and `model-policy`. A passed check requires
retained reproducible practical fixture evidence and a primary reference. Its
reason must state native controls and any instruction-only/residual limitations;
passing does not assert that every prohibited host action is impossible. Not-applicable
requires a source-backed reason and fixture confirming the surface is absent or
denied; it is not a way to omit an untested control. A failed or unverified check
requires a nonempty bounded explanation and source references for the observed
limitation or evidence gap. A `limited` decision requires at least one failed or
unverified check whose reason identifies the narrower evidenced capability set;
`unverified` requires at least one unverified check; and `unsupported` requires
at least one failed check for a required behavior. Thus every non-verified
snapshot has at least one failed or unverified check and cannot produce empty
support reasons. Those support reasons are the failed/unverified check reasons in
surface order; consumers must preserve each surface and its reference IDs rather
than inventing a single summary or dropping the reason. If no exact snapshot
exists, the proposal reports `unverified` with a
bounded reason that cites the capability register or other reviewed source, and
cannot advance to approval. `verified` requires all surfaces passed or legitimately
not-applicable; failed/unverified coverage cannot be authenticated as verified
merely by hashing it. Native usage observation is optional and separate from the
mandatory skill-delivery check.

Each reference contains `id`, `kind` (`primary-reference` or `fixture`),
`sourceReference`, and `contentDigest` (SHA-256 of exact retained artifact bytes).
Checks may only name references in this snapshot. Artifact content is retained
locally and protected with the referencing evidence/configuration; URLs or file
names alone are insufficient. No secrets, hidden reasoning or full production
transcripts are retained. The capability register is source evidence for a
future snapshot; a research classification alone is not an implemented launch
adapter or evidence that every scope entry is technically enforced.

Reject unknown fields, duplicate surfaces/references and dangling reference IDs.
Sort checks by surface, references by ID and referenceIds by ID; use the same
recursive canonical JSON serializer defined above. Exclude only evidenceDigest
and hash `orkworks.capability-evidence.v1\n` (one literal LF) plus those bytes.
`AdapterBinding.evidenceDigest` must equal the recomputed snapshot digest.
Include the complete snapshot in the approved configuration/bootstrap digest.
At approval and launch/resume, recompute the digest, check exact binding/profile
coverage, verify retained reference content and current evidence eligibility.
Changed evidence yields a new ID/digest and proposal, never an in-place patch.
Revocation/invalidation is separate mutable support state checked on every
launch; the immutable historical verified decision cannot override it.

Evidence inventories all applicable startup configuration, tool allow/deny
behavior, shell effects, filesystem access, network actions, connectors, native
subagents, and permission-changing controls. A flag's existence proves only that
its parser/help exposes it. Current hooks prove neither skill delivery nor
invocation coverage. The evidence register retains historical strict-profile no-go findings for
Copilot and Claude Code. Its current practical assessment is partial, with no
implemented eligible role adapter inferred from the changed assurance bar.
The same practical standard applies to every tool, with no assumed parity;
 see the [capability register](../../validation/agent-role-capabilities.md)
and [Claude Code assessment](../../validation/claude-code-role-capability-evidence.md).

A native skill invocation observer is optional for eligibility if instructions
and permissions are verified: lack of observation remains unknown usage.
Content delivery confirmation is mandatory for every selected skill. An adapter
may confirm supplied startup content without claiming native skill invocation.
Skill state projections belong to #743 and must retain that distinction.

## Approval binding, launch validation, and escalation

1. Resolve applicable rules/template/skill content and adapter capabilities.
   Validate requested/effective profiles and produce rendered bytes/digests.
2. Show role, task, selected mandatory/optional skills, instruction mechanism,
   coding tool/model policy, exact paths/actions, effective permissions, support
   limitations, and configuration digest with the plan proposal.
3. Parent creation first requires Electron-authorized approval of the immutable
   bootstrap/goal/run ceiling; later plans bind the unchanged bootstrap.
   Accept only Electron-authorized approval of the exact immutable plan revision
   and its configuration references. An agent report or terminal text cannot
   approve any snapshot. Do not create a worktree or launch a research child
   earlier.
4. Immediately before the existing reserved launch, re-resolve executable and
   version, definition/adapter/config sources, scoped repository instructions,
   template/skill bytes and requirement manifests, approved model binding/capability
   generation, path/base/worktree bindings, requested/effective
   settings, approval generation, and current evidence eligibility. Resume
   performs the same checks; a resumed tool must not reuse an old broad profile.
5. A mismatch, revoked/expired approval, or unknown mandatory delivery blocks
   launch with a bounded reason. Changed content/settings/tool/model/scope
   produces a new proposal; no silent provider or profile substitution.
6. Apply the approved profile before task content is delivered. Record a delivery
   receipt linked to configuration digest, launch reservation, session, and
   generation; retain each supplied skill/content digest. Failed/unknown delivery
   stops substantive work and becomes a blocker, never an automatic retry.
7. During execution, detected settings/instruction drift invalidates eligibility
   for further coordination/launches and marks the affected assignment as
   requiring user attention. Do not pretend detecting drift guarantees immediate
   process quiescence. Ordinary session stop/lifecycle behavior remains the
   baseline's; no new process-tree termination guarantee is implied.

A child needing access sends a bounded blocker containing assignment/configuration
identity, missing action/resource, reason, and evidence reference. It does not
include a credential value. The orchestrator may synthesize a revised proposal;
only the user approves the new revision. Existing children do not have their
instructions or access changed in place. A replacement/retry follows the baseline's
new-revision, terminal-child and quiescence gates. A prompt asking the user to
allow a broader coding-tool action is not OrkWorks plan approval.

A denied or interactive permission prompt leaves the managed assignment blocked
under its current profile. Apply available native approval restrictions and
instruct the child to stop rather than grant itself broader access. If the native
tool can still expose a prompt that broadens policy, disclose that limitation
before approval; do not require proving the prompt impossible under the practical
guardrail standard. A native prompt approval is not an OrkWorks plan revision.
Detected policy drift blocks further managed launches/coordination and requires
user attention and a revised proposal; detection does not guarantee immediate
native-process quiescence. Result acceptance, scores and reported completion do
not authorize additional tasks or revise the approved configuration.

## Bounds, compatibility, and persistence

Proposed version-1 limits, measured as UTF-8 bytes unless stated otherwise:

| Subject | Limit / behavior |
| --- | --- |
| IDs/digests | 128-byte IDs; 64-character digests; v1 `schemaVersion` exactly 1; the separately proposed typed-review extension uses configuration version 2 |
| Generation identities | `adapterGeneration` is a nonempty ASCII ID within 128 bytes; runtime `launchGeneration` follows the preparation contract's opaque generation encoding, never a JSON numeric counter |
| Numeric revisions | `planRevision` and `preparationRevision` are integers 1–64, matching #742; `RoleTemplateSnapshot.version` and `RubricSnapshot.version` are integers 1 through 2^31−1; source revision identities retain their declared string representation |
| Version labels | `SkillSnapshot.version` is a nonempty UTF-8 string at most 128 bytes, compared byte-for-byte without normalization; `AdapterBinding.adapterVersion` and `toolVersion` are nonempty labels within the 512-byte label bound, not numeric revisions |
| Labels/reasons | 512 bytes per label; 2 KiB per reason/source reference |
| Skills/rules/inputs | 16 skills, 32 rule/resource snapshots combined (including skillResources), at most 32 resourceIds per skill, and 32 input references per configuration; 33 requirement manifests, at most 16 requiredSkillIds and 32 sourceLocations/requirementSources per record, each source location at most 512 bytes; unique IDs within each namespace |
| Criteria/dimensions | 32 acceptance criteria and 16 rubric dimensions; 2 KiB per description and output-contract text, 4 KiB assignment description |
| Paths/tools/actions | 64 read paths, 64 write paths, 64 tools, 32 commands, 32 source policies, 16 connectors, 16 coordination actions; path/reference 2 KiB, policy text 2 KiB; dependencies at most 128 unique task IDs |
| Commands | 64 argv elements, 2 KiB per element, 32 environment bindings per command, 128-byte names, 2 KiB nonsecret values; credential slot/source/scope/policy references at most 512 bytes each; no credential values retained |
| Supplied instructions | 256 KiB total rendered context, including all selected instruction content; individual skill/rule/template cannot exceed this total |
| Configuration | 1 MiB serialized descriptor plus its inline snapshots; rendered content counts within that bound |
| Plan | 128 tasks and 2 MiB total approved definition, inclusive of every configuration; lower existing/upstream limit always wins |
| Template catalog | 64 role-template versions per workspace, including pinned historical versions; 1 MiB total |
| Version retirement ledger | 4,096 role-template/skill retirement entries per workspace and 1 MiB serialized including reserved fail-closed control-marker capacity; never evict tombstones |
| Capability evidence | One inline snapshot, at most 64 KiB included in the 1 MiB configuration; ten surface checks, 16 references, 2 KiB per reason/source reference; fixture artifacts at most 64 KiB each / 1 MiB total per snapshot, retained separately; no raw production transcripts |
| Blocker/delivery records | At most 16 KiB per record, 16 evidence references and 16 skill delivery entries; idempotency/rate/aggregate retention belong to #742/#743 |
| Admission | Reject oversized/unsupported input before writing or launching; never truncate mandatory content or evict referenced snapshots |

The 256 KiB rendered-context ceiling accommodates the checked-in mandatory
rules: at reviewed commit `e111fd6c`, root `AGENTS.md` is 48,894 bytes, desktop
rules 3,248 and sidecar rules 2,698 (54,840 combined), before role/assignment/skill
content. Include every applicable byte; never truncate rules to fit. A complete
configuration includes snapshots and rendered bytes within its 1 MiB cap.
The 2 MiB plan ceiling still applies to all configurations together, so the
maximum task count is not a promise that every maximum-sized descriptor fits.

These are record/admission bounds, not coding-tool context guarantees or runtime
resource ceilings. A tool with a lower verified startup/context limit lowers
eligibility. Large required skills need a reviewed composition adjustment or
cannot launch; do not silently summarize away mandatory instructions.

Keep immutable configurations with their plan definitions under the existing
workspace metadata owner/lease. Content-addressed deduplication may share bytes,
but changing or deleting a source file does not rewrite an approved snapshot.
Ordinary sessions without orchestration metadata keep their current behavior;
absence of a configuration never opts them into orchestration or restricted roles.
Existing dormant coordinator records are read under their original version and
are never auto-promoted into approved role configurations.

Editing a template/skill creates a new version/digest. Separate, bounded
`VersionRetirement` tombstones use a discriminated union with `schemaVersion` 1,
`sourceIdentity`, `artifactKind`, `artifactId`, `version`, `snapshotDigest`,
`retiredAt` (UTC), and a bounded non-secret `reason`. For
`artifactKind: role-template`, `version` is an integer from 1 through
2^31−1, matching `RoleTemplateSnapshot.version`. For `artifactKind: skill`,
`version` is a nonempty UTF-8 string of at most 128 bytes, matching
`SkillSnapshot.version`; compare it byte-for-byte without normalization. Reject
any variant whose kind and version type/range do not match. The retirement lookup
key is `(sourceIdentity, artifactKind, artifactId, version)`;
`snapshotDigest` records the exact retired artifact snapshot for audit, but is not part of
the lookup key because provenance/source revisions can change a snapshot digest
without changing its artifact version. Once this key is retired, any later
snapshot with the same key is ineligible, even if its digest differs; changed
content requires a new version. The stable `sourceIdentity` is the catalog
identity in snapshot provenance, not its changing source revision or file path.
A `snapshotDigest` is a lowercase 64-character SHA-256 hex digest of
`orkworks.retirement-artifact-snapshot.v1\n` followed by the canonical JSON
bytes of exactly this version-1 object shape, with no additional properties:
`{"artifactKind": <kind>, "snapshot": <catalog-owned snapshot>, "resources": <array>}`.
`artifactKind` is `role-template` or `skill`. For `role-template`, `snapshot`
contains exactly `id`, `version`, `role`, `instructions`, `instructionsDigest`,
`contentDigest`, and `provenance`, copied from the selected
`RoleTemplateSnapshot`; `resources` is empty. For `skill`, `snapshot` contains
exactly the catalog-owned fields `id`, `version`, `content`, `contentDigest`,
`resourceIds`, and `provenance` from the selected `SkillSnapshot`;
`requirement`, `selectionReason`, and `requirementSources` are assignment-only
annotations and are excluded. `resources` contains the complete validated
`SkillResourceSnapshot` closure named by `resourceIds`, sorted by resource ID;
each resource object contains exactly `id`, `skillId`, `sourceReference`,
`content`, `contentDigest`, and `provenance`. Preserve every included field,
including source provenance and existing content digests, and exact content
bytes as UTF-8 strings. Canonicalize object properties recursively and serialize
with the key ordering, JSON escaping, and integer rules in Canonicalization step
4; arrays retain the specified resource-ID order. The retirement record itself
is not included. The tuple fields are derived from and must equal the embedded
snapshot: `sourceIdentity` equals `snapshot.provenance.sourceIdentity`,
`artifactId` equals `snapshot.id`, `version` equals `snapshot.version`, and
`artifactKind` must match the snapshot variant. Validate the skill resource
closure and ownership before hashing. The source snapshots' `contentDigest`
semantics remain unchanged: for skills and resources it hashes content bytes
only. A same-key retry is idempotent only when this catalog-owned payload has
the stored `snapshotDigest`; a different digest is rejected as version reuse,
including changed catalog provenance or resource closure. Assignment-only
annotation changes do not change the retirement digest.
A tombstone is written only through an Electron-authorized user action; callers
cannot supply or claim retirement authority. There is at most one tombstone per
lookup key. Repeating a retirement for an existing key returns that immutable
record unchanged, without appending or changing its timestamp, digest, or reason;
a conflicting `snapshotDigest` for the same key is rejected as version reuse.
Retirement writes, proposal invalidation, and approval checks serialize under the
workspace mutation transaction. The workspace lease prevents a second sidecar
owner; it does not serialize concurrent request handlers in that owner. A
process-local/store transaction lock must cover proposal creation, retirement,
pending-proposal invalidation, and approval check through durable commit. Proposal
creation checks `retirementSelectionAvailable` and each selected key while holding
that lock. Retirement appends its tombstone and invalidates every pending
unapproved proposal containing the key in one durable transaction. Approval holds
the same lock while it rereads the proposal, rechecks each selected template/skill
key and ledger availability, and commits the approval; reject approval if any key
is retired or selection is unavailable. Persist each transaction atomically so a
crash cannot publish only its tombstone, invalidation, or approval subset. Do not
hold the lock while waiting for user input. Tombstones are durable and monotonic:
a retired identity cannot be reactivated; corrected or replacement content needs
a new version/digest. The
catalog/source identity is taken from snapshot provenance, so retirement does not
affect a same-named skill from another source. Missing or unreadable catalog state
blocks new proposals that depend on it and is reported as an unavailable
retirement check; it is never treated as active.

Retirement blocks selection in new proposals. It does not rewrite or erase an
approved configuration or its history; an existing launch/resume still requires
the exact retained bytes, approval, and current capability evidence to validate.
A reviewed capability-evidence invalidation can independently make an old version
ineligible for resume. Retired versions remain available for interpreting retained
history. The catalog owner is the source identified by provenance, with state
stored under the existing workspace metadata owner/lease; restart cannot restore
an active version from a stale source file. The workspace's
`RetirementLedgerControl` starts with `retirementSelectionAvailable: true` and
`exhaustedAt: null`; proposals and the UI read it from that lease-protected
state. If adding a tombstone would exceed either ledger bound, reject the
retirement action, preserve all tombstones, and
persist a workspace-level `retirementSelectionAvailable: false` marker from
capacity reserved inside the 1 MiB bound, and set `exhaustedAt` to the current
UTC time. While false, block every new role-template or skill selection and every
new proposal that depends on one; report the exhausted retirement ledger in the
proposal UI. Existing approved configurations and history remain readable and
subject to their normal launch/resume checks. A later
versioned migration may restore selection only after validating and preserving
every tombstone within a newly declared bounded ledger; until that migration
commits atomically, selection remains unavailable. Never evict tombstones or
referenced snapshots.
Referenced snapshots survive normal session retention while their plan/allocation
records remain protected. On explicit eligible plan deletion, remove unreferenced
configuration blobs after ownership checks; never remove plan-owned worktrees
or branches through snapshot deletion. Storage exhaustion with pinned records
blocks admission, not proof retention. Broader learning-history retention and
repository identity across worktrees belong to #745.

## Contract examples and verification cases

### Permission projection example

The following is a proposed fragment, not a callable endpoint. Snapshot digests
and full definition are supplied separately; this fragment cannot authorize a
launch. It illustrates a review assignment that inspects only declared files:

```json
{
  "schemaVersion": 1,
  "configurationId": "review-config-1",
  "assignmentKind": "child",
  "role": "review",
  "permissions": {
    "requested": {
      "tools": ["read-file"],
      "readPaths": [{"kind": "file", "path": "apps/desktop/src/sessionSort.ts"}],
      "writePaths": [],
      "commands": [],
      "externalSources": [],
      "connectors": [],
      "coordinationActions": [],
      "nativeDelegation": "denied",
      "accessChanges": "request-only"
    },
    "effective": null
  },
  "eligibility": "unverified"
}
```

`effective: null` is allowed only in a draft projection. The approved full record
requires a complete effective profile and verified binding; this example is
**denied** for approval/launch. A hypothetical verified read-file adapter can
supply a matching effective profile, skills, and complete digest-bound definition;
that configuration is accepted only after exact-plan approval. This is a contract
example, not evidence that such an adapter exists.

### Accepted contract path (synthetic fixture only)

This scenario pins the positive eligibility path in the contract; it does not
describe a real supported coding tool. Given a disposable fixture adapter for a
review assignment, accept it as **eligible for exact-plan approval** only when:

1. Its version, executable identity, platform, instruction mechanism, effective
   settings, role, and requested/effective profile digests exactly match the
   immutable configuration.
2. Every required evidence surface is `passed` or has a source-backed,
   fixture-confirmed `not-applicable` result, with retained referenced bytes
   matching their recorded digests.
3. The snapshot decision is `verified`, the snapshot and current support state
   validate, no revocation or invalidation is present, and all approved rule,
   skill, resource, model, and path bindings still match.
4. These checks make the assignment eligible for approval; they do not approve
   or launch it. The user must still approve the exact plan revision before a
   launch grant exists. A missing or unknown delivery receipt after launch
   blocks substantive work; approval does not waive the delivery gate.

The accepted result is limited to that synthetic fixture and exact profile.
The earlier strict-profile capability register marked all six Copilot roles
unavailable and the six sampled Claude Code roles no-go. Those classifications
are historical under the 2026-11-02 amendment; no implemented role adapter or
new verified configuration is inferred from the practical reassessment. This example
tests the contract's acceptance conditions only; it cannot populate the
register or authorize a production launch.

| Case | Required outcome |
| --- | --- |
| Root/scoped rules larger than former 16 KiB cap | Full applicable bytes admitted only within the new bounds and verified adapter context capacity; never truncated |
| Whole worktree scope | Explicit `worktree-root` descriptor resolves to that approved canonical root, with normal escape/adapter checks |
| Empty/optional-only acceptance criteria | Reject approval; at least one required criterion needed |
| Skill version `v6.3.0` | Accept as a label within 128 UTF-8 bytes; reject empty or oversized labels and non-string versions |
| Template/rubric numeric version | Reject non-integers and values outside 1 through 2^31−1 |
| Version-retirement discriminator/type mismatch | Reject a string role-template version, numeric skill version, empty/oversized skill label, or out-of-range template version |
| Duplicate rule locator | Reject duplicate `(sourceIdentity, sourcePath)` pairs before precedence assignment, even with distinct snapshot IDs; discovery order cannot assign precedence to duplicate locators |
| Same-scope rule path ordering | Normalize to the specified source-root-relative UTF-8 wire form and byte-sort; reject invalid paths; use `sourceIdentity` bytes as the tie-breaker |
| Rule path uses absolute form, `\\`, empty/`.`/`..` component, or invalid UTF-8 | Reject before precedence assignment; do not case-fold or Unicode-normalize valid path components |
| Role profile with unspecified task scope | Keep every permission denied; role ceiling alone grants no paths, commands, sources, or tools |
| Referenced resource missing, changed or placed in rules | Reject missing/invalid closure or drift; preserve skill ownership and include exact resource bytes in digest/delivery |
| Evidence digest valid but fixture missing, binding different or revoked | Reject approval/launch; a matching hash alone cannot establish verified eligibility |
| Same logical skill/version, different bytes | Different configuration; old approval cannot launch new bytes |
| Reordered object keys | Same canonical bytes/digest; duplicate keys rejected |
| Reordered skills in input | Validate canonical skill ordering before rendering; equivalent sorted definition produces same digest |
| Changed task criteria, model policy or permissions | New definition/digest and approval required |
| Rules array order differs from computed precedence | Reject; the configuration array must already be contiguous precedence order |
| Advisory input conflicts with binding repository rule | Reject the conflicting assignment; cannot relabel binding authority as advisory |
| Mandatory manifest ID missing or labeled optional | Reject before approval; preserve source references |
| Changed pinned model or model policy/generation | Revalidate; changed approved identity/settings require new proposal |
| Tool-managed model changes within approved policy | Preserve known/reported/unknown observation; no change to immutable policy and no known-model cohort inferred |
| `planRevision`/`preparationRevision` boundaries | Accept 1 and 64; reject 0 and 65, matching #742's shared identity bound |
| Binding repository rules conflict at root and scoped path | Block the configuration with both source IDs; version 1 has no scoped override operation |
| Root requires pnpm for repository dependencies; desktop scope bootstraps Corepack with global `npm install -g corepack` | Treat as different effect scopes; do not infer permission to use npm/yarn for project dependencies |
| Root requires pnpm for repository dependencies; scoped source requires npm for project dependencies | Block the conflict; the nested source itself states that the root owns the pnpm-only rule |
| Retired skill/template version selected for a new proposal | Reject selection with the retirement reason; preserve existing approved snapshot/history |
| Retirement races approval of a pending proposal | Use the shared workspace transaction: retirement first invalidates/rejects approval; approval first commits, then the existing approved configuration remains under normal launch checks |
| Retry retirement for an existing key | Return the original tombstone unchanged and consume no additional ledger capacity for an identical catalog-owned digest; assignment-only skill annotations do not change it, while changed catalog fields, resource IDs, closure, or provenance conflict at the same key |
| Retirement key does not match snapshot | Reject unless source identity, kind, artifact ID, and version are derived from and equal the embedded snapshot variant |
| Retirement digest payload shape | Use exactly `artifactKind`, `snapshot`, and `resources`; reject unknown payload fields and use the versioned cross-language byte fixture |
| Retirement ledger reaches either bound | Preserve tombstones, persist unavailable-selection marker, and block all new skill/template selections until bounded migration succeeds |
| Retired artifact reappears after a source revision or with changed bytes at the same version | Reject by `(sourceIdentity, artifactKind, artifactId, version)`; digest change does not reactivate the version |
| Acceptable effective profile is narrower than requested | Verify against the exact effective-profile digest and allow approval only after user sees and approves that effective profile |
| Non-verified capability decision has only passed/not-applicable checks | Reject the snapshot; require a decision-compatible failed or unverified check with its bounded reason and references |
| Missing mandatory skill, conflicting repository rule, oversized context | Reject; no automatic skill removal or truncation |
| Selected optional skill supplied in startup context | Loaded receipt only after adapter confirms delivery; no native invocation claim |
| Hook records a terminal mention or unknown tool event | Unknown/reported usage; cannot create a native observed-use record |
| Unlisted ambient native command environment or unbound startup/wrapper value | Apply explicit OrkWorks-owned environment settings; disclose native inheritance and unknown wrapper effects. Block an assignment requiring an unestablished hard guarantee, not every ordinary shell-enabled role |
| Edit tool denied, unrestricted shell available | Ineligible for research/review; do not label read-only |
| Undeclared MCP/server, external redirect or native subagent | Apply available native disable/approval controls and deliver the prohibition; record known limits. Missing/failed required mapping blocks support; do not claim universal prevention |
| Test output needed but write policy empty | Invalid verification configuration; declare generated paths/commands and obtain approval |
| Approved worktree subtree resolves outside via symlink | Reject canonical path binding; do not widen root |
| Executable/configuration/support evidence changes before launch | Block and propose reviewed revision; no substitution |
| Same config resumed after sidecar restart | Revalidate, rotate baseline capability, pause/reapprove; no automatic launch |
| Child requests additional write path or approves a tool-side broadening prompt | Block; user-owned revised plan required |
| Ordinary session has no config | Ordinary behavior; not a restricted agent and no configuration score invented |
| Retired snapshot or corrected history | Preserve historical identity; use only eligible versions in future proposals |

## Review handoff — 2026-10-08

Historical handoff: its all-role no-go and complete-restriction conclusions are
superseded only for practical role assurance by the 2026-11-02 amendment above.
The source/implementation observations and independent contract/authority gates
remain valid; use the register's current assessment for new research decisions.

The author-level correctness/completeness pass checked this contract against
#741, the product direction, accepted ADR 0077, the #610 scope alignment, and
the listed source seams at the current `origin/main` base above. The source
inspection confirms that the current coordinator, session creation, and
harness registry do not enforce role profiles or skill delivery; the draft
defines a proposed seam and does not claim that these runtime capabilities
exist.

The capability-independent audit against the #741 acceptance criteria and the
consuming #742/#743 contracts aligned `planRevision` to #742's `1..64` range,
removed the undefined version-1 scoped-rule override, and defined durable,
source-scoped retirement plus support-reason projection. These are contract
clarifications only; they add no capability evidence and do not change the #740
no-go disposition.

The merged #740 capability register records the current capability-status and
evidence disposition for this handoff: all six Copilot roles are unavailable,
and all six Claude Code 2.1.287 roles remain no-go for the sampled macOS
26.6.2 (Darwin 25.6.0) arm64 platform. The [Claude assessment](../../validation/claude-code-role-capability-evidence.md)
is static and does not qualify another platform. No tool has a verified
substitute profile. Eligibility still requires an exact-profile immutable
`CapabilityEvidenceSnapshot` plus current support-state validation. Draft PR
#765 contains additional Copilot Probe 0 transport observations, but remains a
draft and does not establish complete content delivery, response exclusion, or
permission enforcement. Do not promote those observations into eligibility
until their research handoff is reviewed and the required snapshot and support
checks pass.

Usage contract #743 merged in PR #785. Its report binding consumes
`ModelBinding.adapterGeneration` as the stable adapter/capability identity;
observer restarts instead receive a new `producerStreamId`. The two contracts
now state this distinction explicitly. This alignment adds no capability
evidence: the #740 register still marks all six Copilot roles unavailable and
links a static Claude assessment that leaves all six sampled-platform roles
no-go. No substitute tool profile is verified.

No runtime execution plan is ready to write. The next gates are written owner
review of this proposed contract and the reviewed #740 evidence disposition. If
that evidence still yields no eligible profile, preserve the no-go and do not
create a runtime launch plan. This handoff is not approval of an API, runtime
implementation, or coding-tool profile.

## Consumer interfaces and implementation gate

Preparation #742 consumes role/assignment/configuration identities and
eligibility, defines multi-plan parent authority, and owns the mutable
`taskVersion` state counter. `taskVersion` is not an
`AssignmentConfiguration` field or part of its immutable digest; #743 consumes
the exact #742 task-state version in its evidence binding. For #744, the
[proposed admission-version snapshot](2026-10-04-orchestrator-preparation-design.md#proposed-evaluation-admission-version-snapshot)
adds `assignmentTaskVersion` to durable reservation metadata, not to this
configuration or its approved digest. #744 copies that frozen value into its
child identity's `taskVersion`; mutable task-state CAS remains separate.
This proposed mapping does not change #743 evidence bindings or imply owner
acceptance of the amendment. Usage #743 also
consumes configuration and skill digests, the immutable `adapterGeneration`, and
adapter delivery/observation coverage; producer-process restarts are fenced by
`producerStreamId`. Evidence records are not part of the immutable
configuration. Evaluation #744 consumes approved
criteria/rubric and result identity, not just role labels. Learning #745 consumes
versioned configuration plus independently assessed outcomes. UI #746 consumes
bounded descriptors, permission reasons, and actual delivery/evaluation evidence;
it never grants permissions or decides adapter eligibility.

The logical core is reviewed and accepted for the #741 specification handoff.
#610's ordinary-session architecture alignment remains accepted in PR #747;
#740's final research classification is partial, with no implemented role adapter.
Neither is a runtime launch grant. A separately scoped data-only validation/
canonical-rendering plan can be prepared from this core without inventing a
supported native launch. An actual launch integration additionally requires
correct adapter mapping/delivery, #742/#610 authority and applicable source/
storage qualification. Preserve those specific gates rather than reopening the
completed written core for every downstream producer task.

#741's specification disposition completes through the owner-acceptance/handoff
PR; consumer implementation and qualification retain their own issue scopes.
No code execution, schema migration, native probe or new UI/server authority is
authorized by accepting this document.

## Proposed exact-result reviewer timing — 2026-10-24

The [#744 timing proposal](2026-10-04-assignment-evaluation-design.md#proposed-exact-result-review-approval)
records the owner's 2026-10-24 acceptance of requiring an already accepted
exact target before a reviewer configuration is approved. A future-result review intention supplies no executable
assignment or deferred selector. The proposed typed target/read authorization
must join the worker's full retained assignment/result identity independently
of the reviewer's own identity and participate in the immutable configuration
digest. Existing text inputs do not implement that schema.

For a result produced after its worker plan was approved, the proposal uses a
separate explicitly UI-created review run and exact-plan approval, retaining
ADR 0077's terminal-run fences. Same-workspace retained-result read/custody
mappings need explicit agreement; no old worktree is adopted. The timing/user-flow choice is accepted; producer reconciliation remains
pending. This supplies no adapter eligibility or runtime schema amendment. Keep #741 and the existing implementation gates open.

## Proposed typed reviewer input — 2026-10-24

This is the proposed #741 producer contract for #744's
[accepted exact-result timing](2026-10-04-assignment-evaluation-design.md#proposed-exact-result-review-approval).
The timing choice and reviewed wire/read-authority/custody amendment have the
scoped owner acceptance recorded above; joint producer/storage qualification
remains required. They
supply no runtime implementation, endpoint, adapter eligibility or migration.

### Configuration version and placement

Introduce `ReviewAssignmentConfiguration` with exactly the fields of the v1
child `AssignmentConfiguration`, except `schemaVersion` is `2` and one required
top-level `reviewInput` contains the `ReviewTargetInput` below. Its role is
`review` or rubric-eligible `verification`, its assignment kind is `child`, and
its declared evaluation output is required. It is used for child assignments
that publish #744 evaluations, not for research-report review or reviewer
performance assessment. A v1 configuration cannot carry `reviewInput` or obtain
an evaluation capability. Other child configurations and the run bootstrap
remain v1 under this scoped amendment. The later
[structured-output amendment](#proposed-structured-output-contract--2026-10-24)
combines this input with output-bearing child v3; this typed input alone does
not supply a structured output/result grant.

Apply the existing canonical serializer, configuration/plan byte bounds,
required-rule/skill/model/permission checks and snapshot retention. Hash the
complete v2 definition excluding `configurationDigest` with
`orkworks.assignment-configuration.v2\n` (one literal LF), including the entire
inline `reviewInput`. Its bytes count within the existing 1 MiB configuration
and 2 MiB plan caps, not the 2 KiB output-contract text allowance. Version is
explicit at every configuration consumer; do not relabel, rehash or silently
upgrade stored v1 definitions. Shared byte fixtures and consumer-version
support remain executable-handoff gates. The v1 digest/domain is unchanged.

`ReviewTargetInput` has exactly these properties, all required:

| Property | Exact value / bound |
| --- | --- |
| `schemaVersion` | Integer `1`, independently versioning this input record |
| `kind` | Exactly `accepted-child-result` |
| `target` | Exactly `assignmentIdentity` (the complete #744 child variant), `resultRevision` (1–32) and `resultDigest` (64 lowercase hex characters) |
| `outputDeclarationIds` | Set of 0–32 unique worker output declaration IDs, sorted by UTF-8 bytes; each resolves in the exact target result |
| `evidenceSources` | Set of 0–113 complete canonical #744 `EvidenceSource` records, sorted by their #744 source-key digest; reject duplicate keys and require each descriptor's identity/size/digest to resolve exactly |
| `evaluationOutputDeclarationId` | One ID resolving to this reviewer's own required `assignment_evaluation` server-artifact declaration; one target, declaration and reviewer stream |
| `maxReadBytes` | Positive lossless JSON u64; approved finite total size of the readable input set, subject to lower server/adapter limits |

The `target` must be workspace-local and have the same registered repository
identity as the review run. Its run may differ; its identity comes from the
worker's accepted result and retained reservation/configuration proof, never
from the reviewer. Root subjects and reviewer-performance subjects are denied.
Every selected output and evidence source must also resolve to the same
workspace and registered repository through retained ownership/configuration
proof; an ID or source-key digest alone grants no access. Only existing #744
eligible evidence variants are admitted; selection cannot bypass their
source authorization, freshness or content-safety rules.
No selector, nullable target, future worker, `latest`, free path or arbitrary
artifact ID is an input variant. The frozen task-version mapping retains its
separate acceptance gate; the new schema cannot manufacture missing proof.

### Exact retained read scope

The input authorizes reading the exact accepted result manifest, its verified
frozen criteria/rubric snapshots, the present immutable output objects selected
by `outputDeclarationIds`, and the explicitly enumerated immutable evidence.
It grants no worker configuration/prompt transcript read, source worktree access,
artifact listing, source-run coordination access or transitive evidence crawl.
Missing output entries expose manifest metadata only; they supply no bytes.
A selected output/evidence object's stored path is provenance, never a locator
for live filesystem reads. Authorizing reads does not let another assignment's
artifact satisfy the reviewer's own output declaration.

Before proposal publication, compute a checked conservative sum of the complete
canonical manifest and criteria/rubric snapshot bytes, every selected present
output size, and every evidence-source size. Count each listed occurrence even
when storage deduplicates bytes. Reject overflow, unresolved objects or a sum
above `maxReadBytes`, server limits or verified delivery limits; no truncation
or external-fetch fallback. This is a bound on the approved input set, not an
unlimited retry/transfer budget. Request/rate/response/aggregate storage limits
and transport-specific action IDs still need separate agreement before code.
An empty selection does not waive the scope needed to assess required criteria:
validate that the declared review can access its required evidence before
approval, or block the proposal rather than requesting broader access at launch.

Requested/effective profile mapping must demonstrate delivery of this exact
read scope and deny other sources. Existing `readPaths`, `connectors`, shell
access and `coordinationActions` do not imply server-snapshot access. The
[proposed #742 review-read binding](2026-10-04-orchestrator-preparation-design.md#proposed-retained-review-input-admission)
issues only the scoped read authority after approval/admission; an inline
reference alone is not a bearer. Unknown mapping keeps the profile no-go.
The input grants no result/evaluation write operation; those remain separate
capability classes and reporting-action gates.

## Proposed structured output contract — 2026-10-24

This is the proposed #741 producer amendment for #744's declared outputs and
[snapshot/finalization budget](2026-10-04-assignment-evaluation-design.md#proposed-output-byte-and-rehash-accounting).
The reviewed output schema/defaults have the scoped owner acceptance recorded
above; joint consumer/native/storage qualification remains required. The limits
are logical defaults, not observed tool capacities or runtime support. The
reviewed typed-input and frozen-version choices share that scoped acceptance;
none establishes adapter eligibility or runtime implementation authority.

### Placement, versions and canonical bytes

`OutputAssignmentConfiguration` has exactly the v1 child configuration fields,
except `schemaVersion` is `3`, plus required top-level `outputContract` and
`reviewInput`. `outputContract` is the object below. `reviewInput` is either
`null` or the exact proposed `ReviewTargetInput` from the v2 amendment. A non-null
value retains its eligible review/verification role and independence rules and
must resolve its `evaluationOutputDeclarationId` in this output contract.
A null value cannot obtain child-evaluation authority or declare an
`assignment_evaluation` output. The v3 object uses
`orkworks.assignment-configuration.v3\n` plus its canonical bytes excluding
`configurationDigest`, with one literal LF after `v3`.

`OutputOrchestratorBootstrapConfiguration` has exactly the v1 bootstrap fields,
except `schemaVersion` is `2`, plus required top-level `outputContract`. There
is no root `reviewInput`; root review remains user-only. Hash the complete
bootstrap excluding `bootstrapConfigurationDigest` with
`orkworks.orchestrator-bootstrap.v2\n` plus the canonical bytes. The full
contract is bound at run creation; a later plan cannot add/change root outputs.
The root retains the orchestrator role and its existing coordination-only scope.

Use these output-bearing versions for #744 result-producing child/root
assignments and child-evaluation publication. Legacy v1 configurations and the
proposed v2 reviewer configuration retain their original exact shape/domain;
they cannot obtain #744 output/reporting grants by interpreting text as a
structured contract. They are not auto-upgraded. The prior v2 proposal defines
the typed review input; v3 combines that input with the structured outputs needed
for result/evaluation production. Versioned consumer dispatch and cross-language
byte fixtures are prerequisites before implementation, not a deployed migration.

Keep the existing explanatory output-contract text and its 2 KiB bound. It
cannot add declarations, change limits or grant access. Contradictions between
that text, required criteria, rendered instructions and the structured contract
block approval. Render the exact declarations/limits as assignment context;
retain the canonical inline object in the approved descriptor and digest. Its
bytes count toward the existing 1 MiB configuration/bootstrap bound and 2 MiB
approved plan bound; referenced bootstrap bytes obey the existing plan accounting.
No separate uncounted attachment or mutable artifact lookup supplies the contract.

### Exact output object and validation

`OutputContract` has exactly `schemaVersion: 1`, `declarations`,
`maxSnapshotBytes`, and `maxRehashBytes`. Every property is required; reject
unknown properties and duplicate JSON keys. `declarations` is a set of 0–32
`OutputDeclaration` objects sorted by ascending UTF-8 `id` bytes. Each has
exactly `id`, `kind`, `maxBytes`, and `source`, preserving #744's existing shape.
IDs/kinds obey the 128-byte ASCII ID rule. IDs are unique; kind labels may repeat
for distinct outputs. Each positive `maxBytes` is a lossless plain decimal JSON
integer. `source` is exactly `{"kind":"workspace-path","path":<exact root-relative file>}`
or `{"kind":"server-artifact"}`, with no extra locator/owner fields. Paths obey
#741's exact descendant-path and 2 KiB bound; duplicate path sources are rejected,
not charged once under different IDs. Existing no-alias/no-follow/hard-link proof
still applies when opening files; text comparison alone cannot prove it.

Every declared output is required to pass; there is no optional-output flag.
Do not reorder meaningful criteria, instructions or command arrays when sorting
declarations. A declaration's ID/kind/source/limit change changes the containing
digest and requires fresh approval. Numeric fields use lossless integers,
without fractions, exponents, signs or rounded JavaScript Numbers.

| Limit | Proposed value / rule |
| --- | --- |
| Path output `maxBytes` | 1–8,388,608 bytes (8 MiB) per regular file |
| Server-artifact `maxBytes` | 1–524,288 bytes (512 KiB), including `assignment_evaluation` canonical content |
| `maxSnapshotBytes` | 0–16,777,216 bytes (16 MiB); checked sum of all declaration `maxBytes` must not exceed it |
| `maxRehashBytes` | 0–67,108,864 bytes (64 MiB); at least twice `maxSnapshotBytes` for a nonempty declaration set |
| Empty declaration set | Both aggregate caps are exactly zero; existing required-criterion/quality rules still govern the result |
| Plan-declared snapshot capacity | Sum of child `maxSnapshotBytes` in one exact plan revision at most 67,108,864 bytes (64 MiB) |
| Plan-declared rehash capacity | Sum of child `maxRehashBytes` in one exact plan revision at most 268,435,456 bytes (256 MiB) |

An empty contract is allowed only when the approved assignment/criteria require
no materialized deliverable. Criteria/rubric validity, independent/user review
and current evidence requirements still apply; an empty array is never proof of
success. A task requiring an artifact or workspace change cannot omit its
corresponding output declaration. Child evaluation producers always have their
required evaluation declaration and therefore cannot use an empty contract.

A nonempty set requires positive aggregate caps. Reject arithmetic overflow or
any declaration/aggregate beyond the smaller approved, server or verified
adapter limit; never truncate. The root contract has its own per-candidate
16 MiB/64 MiB ceiling and is not multiplied/changed per plan. Plan sums are
derived from included child contracts, not a reporter-controlled summary or a
mutable post-approval field. A plan containing repeated identical configurations
still charges every task separately. Shared storage/content deduplication gives
no source-capacity admission discount. These are producer limits, not proof that
the full source transaction fits the
[proposed storage-command budget](2026-10-23-hierarchy-transaction-storage-design.md#proposed-finite-limits).
New snapshot bytes plus mandatory metadata/receipts/edges/lineage must fit that
complete-command cap too; a maximum-size source contract is not automatically
an eligible profile. No output bytes may be silently placed in an unreviewed
external store to bypass it.

Reserve `assignment_evaluation` for one server-artifact declaration matching
the non-null review input and its one target/stream. Reject a path-backed or
second evaluation declaration, and reject it on a root bootstrap. Other
server-artifact kinds still require their separately approved producer/artifact
wrapper; this schema is not an arbitrary upload API. A research report remains
evidence until such an assignment/declaration-bound wrapper exists. Path outputs
still require effective read scope, appropriate worker write scope and the exact
allocated root. No declaration grants tools, shell, source reads or reporting
capabilities; unsupported access/production contracts block approval.

## Proposed assignment reporting actions

The [#744 reporting protocol](2026-10-04-assignment-evaluation-design.md#proposed-result-and-evaluation-reporting-protocol)
defines proposed immutable action IDs and bounded request/receipt shapes.
Select producer actions in both requested/effective `permissions.tools`, with
verified exact adapter mapping and only the actions required by this assignment:

| Action set | Required assignment binding |
| --- | --- |
| `orkworks.result.submit.v1`, `orkworks.result.receipt.read.v1` | Own output-bearing child v3 or root bootstrap v2; a separate generation-bound result capability |
| `orkworks.evaluation.submit.v1`, `orkworks.evaluation.receipt.read.v1`, `orkworks.evaluation.artifact.read.v1` | Output-bearing child v3, non-null exact review input and matching required evaluation declaration; separate evaluation capability |

These ID selections use the existing versioned tools allowlist and participate
in the containing descriptor digest; they introduce no new configuration field
or silent version upgrade. They are logical action IDs, not a claim that any
current adapter recognizes them. Alias/transport translation must be bound by
the approved adapter/settings/capability evidence; an unverified mapping or
broader native action blocks eligibility. The adapter must not expose general
HTTP, shell, artifact listing or arbitrary session access just to report.
Verified environment/tool injection keeps credentials out of rendered/model
instructions, terminal output, retained configuration and renderer state.

The result set grants no evaluation write, and the evaluation set grants no
candidate submission or worker-input read. A reviewer needing to publish its
own result and inspect approved inputs needs the independently scoped result,
evaluation and review-read capabilities; one token is never their union. Each
action must still satisfy existing role/permission/authority rules. Parent
`coordinationActions` and workflow-report tokens cannot substitute for these
tools; reporting does not complete tasks or launch work.

The three `orkworks.user-evaluation.*.v1` actions and
`orkworks.user-report.receipt.read.v1` are Electron-authorized only: never admit
them into child/root tool allowlists or inject UI credentials into coding tools. Correct user provenance and exact subject/slot/stream CAS are
sidecar-derived under that UI path. There is no producer invalidation,
finalization, artifact-upload or user-impersonation action. The root remains a
coordination-only producer and cannot become an independent child reviewer.

This action contract has the scoped owner acceptance recorded above; consumer/
adapter qualification remains open. It supplies no adapter eligibility,
permission expansion, new UI token or runtime support.
Existing configuration/read/output/identity and #740 gates remain binding.

## Proposed reporting quota eligibility

The [#744 request/receipt quota policy](2026-10-04-assignment-evaluation-design.md#proposed-reporting-request-and-receipt-quotas)
is a proposed sidecar admission policy for the existing reporting action sets,
not an instruction-selected permission, new configuration field or credential
scope. Its reviewed numeric defaults have the scoped owner acceptance recorded
above; joint consumer/clock/worker/storage qualification remains required before
code. Adapter evidence must demonstrate bounded request delivery, denied
response handling and receipt lookup within the effective frame/rate/concurrency
limits; a broadly capable shell/HTTP client is no substitute. Existing exact
configuration/action and mandatory-rule/skill checks remain binding.

Children cannot select/reset buckets, increase credits, move receipt ownership
or request automatic purge/retry to recover capacity. UI request lanes and
accepted results' user receipt credits remain separate from producer use. Lower
verified adapter limits still apply; an assignment whose required reporting
cannot fit is ineligible rather than silently widened. Record the reviewed
policy and its version/content identity in the approved capability-evidence
sources before claiming support. A future policy change requires reviewed
compatibility with existing counters/reservations, not reset under a new name.

These defaults bound reporting attempts and receipt metadata only; output,
retained evidence, artifact production, scratch/worker and overall run/workspace
storage need their own finite contracts and qualification. All earlier role/
identity/read/output/reporting and #740 gates remain open. No eligible profile,
runtime limiter or permission expansion is delivered by this amendment.

## Root source/preparation producer follow-up — 2026-10-25

The [root producer proposal](2026-10-25-root-preparation-producer-design.md)
defines identity-first non-executable review drafts, exact approved bootstrap/run
and root subject joins, bounded source records, and atomic summary/ledger/source
preparation. Its new draft lifecycle/registry/context choices need separate owner
review. Root-only source binding does not replace child reservation/attachment,
qualify #740 or extend #744's claim-first exception. Production initial-state/
parent-attachment codecs, source-valid byte fixtures, aggregate source/custody
limits, native ordering and executable-plan approvals remain gates. Existing
technical definitions and fixture bytes are unchanged.

## Scoped root draft/source flow accepted — 2026-10-25

The owner [accepted #1066's root draft/source flow](2026-10-25-root-preparation-producer-design.md#owner-acceptance-and-handoff--2026-10-25)
for further design/qualification: one identity-first immutable draft per workspace,
burned abandoned sequences, exact source/approval/membership records and bounded
registry additions, and fresh draft/review after context invalidation. This
supersedes pending review for those choices only; technical definitions, source
schemas, record bounds and fixture bytes are unchanged. Preparation gains no
#744 claim-first authority. Source-valid byte fixtures, initial-state/attachment
codecs, aggregate/custody and native authority/resource qualification, #740 and
executable-plan approvals remain gates; no runtime work or eligibility is approved.
The earlier synthetic bootstrap binding stays UNVERIFIED. Keep component issues
open; next is the bounded root-flow source-valid byte/transition fixture task.

## Proposed root source codecs — 2026-10-26

The [root source-codec proposal](2026-10-26-root-preparation-source-codecs-design.md)
addresses the component audit’s root assignment, executable identity, snapshot
provenance and initial run/parent membership gaps. Its new nested schemas, limits
and initial-input/attachment choices are proposed for scoped owner review, not
accepted by the earlier draft/source-flow approval. Full source-valid fixtures,
complete storage/lifecycle effects, #740 capability evidence and separately
approved runtime plans remain gated. Existing source bytes and catalogs are
unchanged.

## Root source codecs accepted for component fixtures — 2026-10-27

The owner's “yes, go ahead” accepts the
[source-codec choices](2026-10-26-root-preparation-source-codecs-design.md#owner-acceptance-and-component-handoff--2026-10-27)
for documentation-only component fixtures. The earlier proposed follow-up is
superseded only within that scope. No full bootstrap/source/transition validity,
storage/native qualification, #740 eligibility or executable plan is accepted.


## Remaining root source schema proposal — 2026-10-27

After merged PR #1093, the [remaining root-bootstrap source proposal](2026-10-27-root-bootstrap-source-schemas-design.md)
closes selected root-only permission/coordination entries, requirement links,
platform/settings/model source records, capability leaves and exact rendering
choices for owner review. Its new fields/defaults/action identities remain
proposed; no dependent fixtures or checker changes are delivered. The accepted
root-assignment/provenance/executable and initial-membership codecs remain
unchanged. This is not acceptance of the broader component, a verified profile
or a runtime execution plan. #740 stays deferred/no-go until November; source
custody, native identity/authority, complete lifecycle/storage effects and
separately approved executable plans retain their independent gates.


## Root bootstrap source schemas accepted for documentation fixtures — 2026-10-28

The owner accepted the named root-only choices in the
[source-schema decision](2026-10-27-root-bootstrap-source-schemas-design.md#owner-acceptance-and-fixture-handoff--2026-10-28)
for documentation fixtures and rejection checks. The
[synthetic byte packet](../../validation/root-bootstrap-components.md) binds a
complete explicitly unverified source to its run and retained artifact bytes.
This is no adapter eligibility, runtime approval, native/custody qualification or
complete draft/receipt/storage transition proof. Broader component gates and
#740's deferred/no-go status remain unchanged.


## Proposed evaluation-artifact producer follow-up — 2026-10-30

The [producer proposal](2026-10-30-evaluation-artifact-producer-design.md) and
[gated handoff](../plans/2026-10-30-evaluation-artifact-qualification.md) address
[#1176](https://github.com/Rambolarsen/orkworks/issues/1176): immutable artifact
metadata/stream mapping, shared canonical evaluation content with reciprocal
custody, finite separate producer/read work and exact publication effect
boundaries. These are new proposals for owner review, not acceptance of codecs,
numerical defaults, read-work authority or purge policy. Existing definitions and
fixture/checker bytes remain unchanged; dependent full transactions, upstream
source/consumer, native/#740 and runtime-plan gates remain open.


## Scoped artifact producer acceptance — 2026-10-30

The [owner accepted the named artifact-producer choices](2026-10-30-evaluation-artifact-producer-design.md#owner-acceptance-and-gate-2-handoff--2026-10-30)
for further source/authority closure and qualification: shared exact content and
reciprocal no-purge custody; new-store-only format 4 and closed metadata/stream
codecs; separate producer/read-work limits, no refund/reset; and the per-sidecar
materializer/memory policy. Existing source/request/receipt/claim semantics and
broader component gates remain unchanged. The [Gate 2 audit](../../validation/evaluation-artifact-source-closure.md)
tracks missing child source/preparation/consumer records in #1183 and read-work
reservation ordering in #1184. No full source profile, native fence, dependent
transaction fixture, adapter, migration or runtime plan is approved by acceptance.


## Proposed retained child source follow-up — 2026-10-31

The [child source/preparation proposal](2026-10-31-child-review-source-preparation-design.md)
and [gated handoff](../plans/2026-10-31-child-review-source-qualification.md) address
#1183 with a bounded single-task retained-data slice, exact source/configuration/
input/approval/reservation/allocation/attachment joins, fresh preparation and source
consumer retention. Its new child/plan/leaf/source codecs, resource and profile
choices need scoped owner review before dependent fixtures. Existing technical
contracts, artifact acceptance, identity/wire domains and all catalogs/checkers are
unchanged. This does not pass artifact Gate 2, qualify underlying control/native
sources or widen claim-first; #1184/#740 and executable plans remain separate.


## Scoped child source choices accepted — 2026-11-02

The owner [accepted #1183's exact reviewed child source package](2026-10-31-child-review-source-preparation-design.md#owner-acceptance-and-bounded-component-handoff--2026-11-02):
the one-task retained-data slice, selected child leaves/framing/input and exact
source/approval/event records, single fresh format-4 catalog/provenance additions,
and 8 MiB/run / 64 MiB/workspace no-pruning source pool with explicit preparation.
This supersedes pending source-choice wording only for that package; it changes
no technical field/domain or earlier catalog and accepts no broader profile.

Gate A is complete. The [existing handoff](../plans/2026-10-31-child-review-source-qualification.md)
now proceeds to bounded component/source-owner preparation. Actual source/control/
consumer/atomic preparation and native authority remain unqualified; no complete
transaction fixture, old-store import, database, migration, adapter, launch or
runtime work is authorized by the source decision. #1183 and #1176 remain open;
#740 research stays closed, with practical native guardrails governing later
configuration qualification.

## Retained-file research source profile proposed — 2026-11-12

The [research source-codec proposal](2026-11-12-research-source-codecs-design.md)
under #1689 supplies new immutable research capture/scope/plan and original-source
types, three proposed logical research-report tool IDs and a bounded research-input
startup/settings variant. It reuses unchanged v3 configuration fields/digest and
existing permission/rule/skill/model leaves with explicit research specializations.
These choices await scoped acceptance; old direct-execution/root profiles gain no
new tool or delivery permission. No source fixture, adapter eligibility, runtime/
native execution or complete research-control/catalog/publisher is supplied.

## Proposed comparable assignment scope

[Design #3844](https://github.com/Rambolarsen/orkworks/issues/3844) for
[#738](https://github.com/Rambolarsen/orkworks/issues/738), pending owner
review. This proposes a future #741 source for the
[learning comparison](2026-10-04-configuration-learning-design.md#matching-approved-assignment-scope).
It changes no accepted record or adapter. Only the two
[retained-data child shapes](2026-10-31-child-review-source-preparation-design.md#outcome-and-selected-slice)
are candidates. Parent bootstrap, research producers, live worktree tasks
and other profiles remain outside this proposal.

The existing worker and reviewer examples both have `taskCategory` set to
`retained-data` and empty worktree path lists. A category alone would group
different operations. Paths give no useful distinction here. Matching exact
task IDs would prevent comparison across assignments.

### Source and approval

The orchestrator proposes one subject and one objective while preparing
the task, before consulting outcomes. A person reviews them with the exact
plan, alongside the assignment, inputs, criteria and generated scope.
Use the following closed choices only when the whole assignment fits.

| Dimension | Permitted meanings |
| --- | --- |
| Subject | `code` for implementation, `tests` for test cases, `config` for settings or manifests, `docs` for written guidance |
| Objective | `conformance` for checking a declared requirement, `consistency` for checking agreement between supplied claims, `coverage` for identifying omissions against a declared set |

Classify the work being assessed. For example, checking whether tests cover
a code change concerns tests even when the supplied context contains code.
For a reviewer, classify the work under review, not the evaluation artifact.
If two subjects or objectives independently need assessment, the choice is
uncertain, or the reviewer cannot confirm it, leave the task unclassified.
Never guess a default, split one assignment into multiple samples or extract
tags from paths, instructions, skill names, history or model output after
execution. No extra approval action is needed beyond exact-plan approval.

### Canonical mapping

For a future separately versioned child configuration, propose a required
top-level `learningScope`. Its value is either `null` (unclassified) or
exactly `{schemaVersion:1,tags:[...]}`. Keep the category in the existing
top-level `taskCategory`. With null scope, retain the ordinary validated
category label without using it as a learning key. A missing field is invalid
in the new format. For non-null scope the source owner validates the
complete selected profile and computes both the category and item count.

| Validated child shape | Exact category | Count for the scope |
| --- | --- | --- |
| Verification worker, null review input, inline inputs only, empty output contract | `verify-retained` | Number of inline input entries, 0 through 32 |
| Eligible reviewer, non-null [retained review input](2026-10-31-child-review-source-preparation-design.md#exact-retained-input-snapshot), one evaluation output | `review-retained` | Number of distinct validated report evidence sources, 0 through 113, excluding the single target result |

A verification-role reviewer follows the reviewer row. All lower profile
limits and identity checks still apply. Zero denotes a validated empty list.
A missing list or unresolved source never becomes zero.

Emit exactly four ASCII tokens in byte order. Each token is at most 32 bytes.

1. `items-N` with the exact count in unsigned decimal, no leading zeroes.
2. `objective-X` with the approved objective.
3. `scope-v1` to distinguish this vocabulary even in a flat finding record.
4. `subject-Y` with the approved subject.

For example, a worker checking two supplied test cases for missing coverage
would have the following fields if the cases arrive as two inline entries.

```json
{
  "taskCategory": "verify-retained",
  "learningScope": {
    "schemaVersion": 1,
    "tags": ["items-2", "objective-coverage", "scope-v1", "subject-tests"]
  }
}
```

The approved tokens are the sole stored subject and objective. Validate
their membership and recompute the structural fields before approval and
on reload. The approved assignment determines the operation, never the
reverse. A tag cannot make a worker eligible to review another result. Reject duplicate keys, extra fields, wrong order, aliases,
case variants and inconsistent counts or categories in a classified record.
Do not repair a malformed record by treating it as unclassified.

### Compatibility and authority

The [accepted child configuration](2026-10-31-child-review-source-preparation-design.md#selected-child-v3-configuration-and-nested-leaves)
has a closed field set. Never append this field to v3 or encode it in
`taskCategory`, prompt text, a manifest or a mutable history annotation.
A future source version must bind the complete field, including explicit
null, in its canonical configuration bytes under a new digest domain and
through the exact plan and approval. Charge those bytes to existing bounds.
Keep the field out of rendered instructions and permission decisions.

A changed classification requires a new configuration identity, plan
revision and approval. Never relabel an approved assignment on resume or
backfill historical records. An unclassified assignment can follow its
otherwise authorized path without learning. An unsupported configuration
version cannot be silently downgraded to obtain admission.

Adoption requires owner review, versioned producer and consumer contracts,
byte and capacity checks, and a separately approved implementation plan.
This proposal allocates no wire version, grants no authority and changes
no retention, launch or storage behavior.
