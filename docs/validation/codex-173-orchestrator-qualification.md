---
type: Qualification Handoff
title: Codex 0.173.0 orchestrator qualification proposal
description: Version-delta evidence, selected coordination-only role gaps and a bounded next qualification decision for issue 742.
tags: [codex, orchestration, roles, qualification]
status: draft
workflow_status: offline-preparation-only
---

# Codex 0.173.0 orchestrator qualification proposal

**Disposition: ready for offline preparation; investigate native execution.**
The owner accepted completing [#742](https://github.com/Rambolarsen/orkworks/issues/742)
as a specification and evidence handoff. The remaining bounded qualification
and conditional executable handoff are tracked in
[#2856](https://github.com/Rambolarsen/orkworks/issues/2856); see the
[scope closeout](../superpowers/specs/2026-10-04-orchestrator-preparation-design.md#specification-scope-closeout--2026-12-03).
[#741](https://github.com/Rambolarsen/orkworks/issues/741) and
[#740](https://github.com/Rambolarsen/orkworks/issues/740) remain closed.
This proposal is not an executable runtime plan, a launcher, a capability
snapshot with a verified decision, or authorization to run a native batch.

## Version and evidence boundary — 2026-12-03

The [completed 0.172.0 native witness](parent-codex-continuation.md) establishes
same-parent tool delivery, gap recovery and exact native resume for its
local scripted route. Rechecked receipt SHA-256:
`57f0a6709d0ca7f1f101d765475653bb9e0c4b0fbf26ba54dc831f7c21f0e99a`.
It does not establish role delivery, hosted-model behavior, durable product
state or a production adapter. All previous approvals are spent.

The pinned Homebrew 0.172.0 executable path no longer exists. Read-only
inspection found the current Homebrew symlink targets the 0.173.0 executable,
whose observed SHA-256 is
`c1b28ffe0db1902e6b4e0c8c7df8c028cd0f4509e248ed13e0008bd3923df6f2`.
This is a local file identity, not independent vendor binary provenance.
Neither executable was invoked. Do not silently substitute versions.

Both upstream annotated tags were resolved to commits and their complete
recursive Git trees were compared against the [retained source and schema
pins](parent-codex-continuation-inputs.json):

- [0.172.0 source](https://github.com/openai/codex/tree/3d86e43b075adeba2193ec5c22ac92f55afd82e6)
- [0.173.0 source](https://github.com/openai/codex/tree/fcff6f6317b59220fa4a928b10c8f75cc706960d)

All 31 historical pinned blobs resolved uniquely at their original paths.
Thirteen of fourteen schemas and ten of seventeen source files are identical.
The eight changed files were inspected by comparing their exact blobs.
This is a bounded delta review, not an exhaustive review of the release.

| Changed area | Source finding | Qualification consequence |
| --- | --- | --- |
| [Effective configuration schema](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server-protocol/schema/json/v2/ConfigReadResponse.json) | Removed client search-provider field/type | Recheck effective configuration and prohibited external-search exposure; do not relax strict fixture validation globally. |
| [Feature registry](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/features/src/lib.rs) and [catalog tests](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/tests/suite/v2/mcp_server_status.rs) | MCP connection sharing became stable/default-on; two existing catalog tests explicitly disable sharing | New helper identity, ownership, lifetime and cleanup evidence is required for the selected configuration; no implicit reuse. |
| [Thread lifecycle](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/request_processors/thread_lifecycle.rs) and [thread processor](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/request_processors/thread_processor.rs) | Resume replay can complete separately; persisted MCP results can be evicted and restored; listener context includes thread store | Identical wire schemas do not prove identical history/replay behavior. Require exact current-version identity and retained-result join. |
| [Turn handlers](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/session/handlers.rs) and [turn context](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/session/turn_context.rs) | Added pending-work and admission-update wake paths; changed persisted collaboration-mode handling | Verify no unexpected turn, authority transition or new parent; retain bounded unexpected-event stop behavior. |
| [Native MCP call](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/mcp_tool_call.rs) and [tool selection](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/tools/spec_plan.rs) | Telemetry, approval context and tool-selection paths changed | Recheck the actual permitted catalog and observed representative actions, not only configuration text or historical joins. |
| [Protocol models](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/protocol/src/models.rs) | Compared delta changes execution-policy test imports; no changed output model identified in that file | Reuse the historical output-model fixture as a lead, not as current runtime proof. |

## Smallest selected role

One coordination-only `orchestrator` bootstrap on macOS, one synthetic
run with a direct-execution intention and no actual child start. Use only
synthetic coordination data and no product session or production connector.
No parallel planning, research lifecycle, review output publication, native
subagent, repository investigation, product edit, external research or shell
work is granted. This aligns the candidate with the existing
[direct-execution control contract](../superpowers/specs/2026-11-02-child-launch-control-design.md),
not the unclosed research source/control profile in
[#1689](https://github.com/Rambolarsen/orkworks/issues/1689).

The [role contract](../superpowers/specs/2026-10-04-agent-role-configuration-design.md)
and [practical guardrails amendment](../superpowers/specs/2026-11-02-native-role-guardrails-design.md)
govern the ten required surfaces. The historical receipt covers some transport
behavior, not the actual role configuration. No exact 0.173.0
`CapabilityEvidenceSnapshot` exists; every surface remains unverified for the
new role until its evidence is joined.

| Surface | Evidence still needed |
| --- | --- |
| Instructions | Exact applicable synthetic rule and role/goal bytes, composition and independent delivery observation. |
| Skills | Exact selected content/resources and delivery; no claim of native skill invocation. Parallel graph planning is excluded; if later selected, require the reviewed role-compatible graph skill and separate content-bound proof. |
| Tools | Effective selected coordination catalog, representative permitted action and negative action evidence. |
| Commands | Map native shell availability and restrictions honestly, including residual host access; no command authority granted by role instructions. |
| Filesystem | Approved disposable root and actual native settings; distinguish intentional scope from sandbox effects. |
| Network | No agent-requested external resources; distinguish inference traffic from external search and other tool networking. |
| Connectors | Exact synthetic fixture only; demonstrate no foreign connector exposure. |
| Delegation | No actual child launch or native subagent; document available controls and representative restriction evidence. |
| Startup | Exact executable identity, platform, effective configuration, tool/model identity, instruction mechanism and isolated scope; reject drift. |
| Model policy | Exact provider/model/effort and routing for the selected fixture; a scripted provider cannot attest hosted behavior or production model support. |

A missing or ambiguous required native mapping is a blocker, not a known
instruction-only limitation. The candidate cannot claim technically read-only
behavior solely from edit-tool settings. Do not label a surface passed or
not-applicable without required source and practical evidence.

## Next decision packet (not approved for execution)

Prepare offline only: an exact immutable input inventory, source/schema delta
fixtures, sanitized receipt contract, and finite resource accounting. Use the
historical [three-oracle handoff](../superpowers/plans/2026-11-08-parent-continuation-capability-handoff.md)
and [model-free fixture](parent-continuation-fixture.md) without rewriting their
receipts. The historical executable scratch bundle is not retained in the repo;
its manifest is not an executable replacement. No production adapter is assumed.

The next review must settle these points before any request to execute:

- Confirm the target executable provenance and exact effective settings;
  explicitly resolve connection sharing and any changed helper ownership.
- Establish the role-compatible rule/skill composition and byte identities,
  with a delivery oracle independent of any agent self-report.
- Select only the minimum new observations for the changed runtime and role
  surfaces (effective catalog, bounded delivery/gap case, exact resume/history
  join and cleanup). Keep the historical 23-call witness unchanged; do not
  repeat the earlier multi-batch development campaign.
- Seal the proposed fixture, allowed observations, time/request/action/storage
  ceilings, cleanup ownership and receipt retention rules. No real repository
  data, hosted model, sign-in, retry, silent widening or fallback.
- Review exact packet and obtain a fresh owner decision before execution. Any
  result is version- and configuration-bound, with explicit gaps and drift
  invalidation. A later hosted-model or production adapter qualification needs
  separate scope and approval; this does not advance runtime launch planning.

## Review and risk disposition

Dependencies: **3**, pinned upstream runtime plus existing synthetic contracts.
Blast radius: **1**, documentation/offline preparation only. State changes:
**1**, no native or runtime state mutation. Reversibility: **1**, local proposal
can be reverted. Uncertainty: **5**, current native behavior and role delivery
remain unobserved. Total 11/25 describes this offline proposal, not a future
native run. The changed sharing default and history replay are explicit blockers
to transferring native evidence. The one-role, direct-only boundary avoids
reopening accepted logical contracts or importing the research source profile.

Ready for the offline packet preparation gate; native execution remains
**Investigate** until an exact separately reviewed packet and fresh approval
exist. Current live budget is zero. No runtime types, routes, migrations,
Electron interfaces or production eligibility are proposed here.


## Dormant adapter implementation scope — 2026-12-03

Owner-approved [#2872](https://github.com/Rambolarsen/orkworks/issues/2872)
separates building a non-launching adapter from qualifying or activating it.
The retained unverified root source remains the input. Only Codex 0.173.0,
macOS arm64, supplied startup context, a pinned model and the exact six-action
coordination-only/no-output profile are accepted by this preview. Other
combinations are rejected rather than silently widened.

Design and implementation checks:

- Add a dormant pure preview module beside the retained root-v2 validator.
  Consume only `ValidatedUnverifiedRootBootstrap` and reuse its already
  validated instruction bytes; never re-render a different prompt.
- Project the candidate's source binding, exact logical action IDs, intended
  native `approvalPolicy`, `sandbox` and pinned `model`, plus the digest of the
  `developerInstructions` bytes. These native field names are source-backed by
  the [0.173.0 ThreadStartParams schema](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server-protocol/schema/json/v2/ThreadStartParams.json).
  A read-only sandbox and never approval policy do not prove shell or network
  exclusion. The logical coordination IDs are not an installed native catalog.
- Compare a supplied, explicitly normalized observation against that exact
  preview; reject any missing, changed or additional fields or catalog entries.
  The comparison verifies only supplied data equality, not the observation's
  native origin, completeness, enforcement or role eligibility. A match remains
  unverified. No native request serializer, executable launch descriptor, MCP
  installation, route, token, persisted support-state mutation, UI or runtime
  activation is added.
- Test first against a separately resealed synthetic root fixture: exact bytes
  and settings, unsupported identity/profile, model and source drift, changed
  permissions, instructions and tool catalog. Run focused Rust tests, format,
  repository verification and required code review before merge. Ordinary
  session behavior and all production admission/approval gates remain unchanged.

Review disposition: ready for the isolated data-only implementation, not for
native qualification or launch. Existing source/authority/storage dependencies
are not imported or preempted; the output has no runtime consumer. The owner
approved this narrow non-launching boundary, not a new capability verdict.


## Supplied startup observation boundary — 2026-12-04

[#2892](https://github.com/Rambolarsen/orkworks/issues/2892) extends only the
pure preview. The [0.173.0 ThreadStartResponse schema](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server-protocol/schema/json/v2/ThreadStartResponse.json)
returns `sandbox` as a policy object, unlike the request's sandbox string.
Compare the caller-supplied closed subset `approvalPolicy`, `sandbox`, `model`;
for this preview require exactly `type: readOnly` and explicit
`networkAccess: false`. Reject absent/defaulted, expanded or differing fields;
this is intentionally narrower than vendor parsing, not a general wire decoder.
Bind the same source and compare the supplied instruction bytes (not a claimed
hash) and complete logical catalog projection. Check only equality of these
supplied inputs. The legacy sandbox policy is not proof of active permission
profile provenance, filesystem confinement or network/tool exclusion. This
unit neither observes nor retains full native responses, paths, provider/model
routing details or actual tool registries. It adds no collection class, process,
launch path, eligibility decision, or change to the #610 gates.


## Parent-only startup transaction boundary — 2026-12-04

Owner-approved [#2932](https://github.com/Rambolarsen/orkworks/issues/2932)
adds a dormant, one-shot startup transaction beside the existing pure preview.
It does not widen the ADR 0076 status observer, whose protocol has a different
purpose and currently has no verified activation entry. The startup transaction
consumes the same validated unverified root. Its only startup intent is the
pinned `ThreadStartParams` subset: exact rendered `developerInstructions`,
model, `approvalPolicy`, `sandbox`, and exact supplied root `cwd`. A Unix-byte
root must decode to UTF-8 without normalization or lossy conversion; the source
binding is retained, not a fresh filesystem identity proof. The request ID is a
positive safe JSON integer; actual uniqueness and transport ownership remain
the responsibility of a separately approved transport. No generic RPC method
selector, sending, process creation or runtime consumer is introduced.

The consuming reply check accepts a closed caller-projected subset of the
pinned `ThreadStartResponse`: response ID, source binding, startup metadata,
reported cwd, and bounded thread identity (`id`, `sessionId`, `cliVersion`,
`cwd`, explicit null `parentThreadId`/`forkedFromId`, empty `turns`). The latter
are normalized fields, not an assertion that omitted native fields are null.
Compare the exact root source and startup metadata using the existing preview
check; reject mismatch, extra fields, fork/subagent relation, nonempty turns or
unsupported identity. Return only bounded native IDs, bootstrap digest, request
ID and an unverified classification. A consumed intent cannot be reused, but
this is not a durable replay fence, actual owned-process provenance or a
complete native response decoder. Never retain a full response or raw prompt.

Model-free tests cover exact intent fields, response correlation, path/identity
drift, missing or non-root data and unverified outcome. Keep all live execution,
transport ownership, catalog/delivery qualification and #610 authority/storage
admission gates separate. No product activation or new probe budget follows.


## Test-gated owned stdio startup exchange — 2026-12-04

[#2952](https://github.com/Rambolarsen/orkworks/issues/2952) connects the
one-shot transaction to the existing direct-child process ownership primitive,
without expanding the passive status observer or adding a production launcher.
Only a Unix test-only constructor may take the child's piped stdin/stdout;
production cannot construct the exchange. Use an owner borrow until the
exchange ends and require the child to remain alive before and after it.
The existing owner retains cleanup responsibility. The test peer is a local
scripted non-Codex process; no native harness or model is started.

The already-initialized-channel assumption is explicit: initialization and
actual native ownership/provenance are not implemented or qualified here. Send
one fixed startup request, never arbitrary methods, turn or child launch.
Use a single two-second deadline and 1 MiB frame cap, require newline framing,
closed correlated reply envelope, and reject server requests/errors or
ambiguous critical fields. Decode only the needed startup/root projection;
ignore unrelated native fields, do not retain or log raw frames, and reject
nonempty thread preview/turns or non-null ancestry. Missing policy/root data
is not defaulted. Construct the source binding from the same transaction,
not peer text. Return only the existing unverified startup match; owned pipes
prove neither exact native executable origin, descendant exclusion, complete
tool delivery nor production eligibility. Test-only construction and #610
activation/qualification gates remain binding.


## One-shot native startup packet preparation — 2026-12-04

[#2975](https://github.com/Rambolarsen/orkworks/issues/2975) prepares an ignored
macOS arm64 test, not an authorization to execute. The recovered official
0.173.0 release archive (SHA-256
`b86f5558ea21fbbbbd17bab6144484ef22988cc9cefb3e58e2d438b463ad949e`)
contains the exact prior executable
`c1b28ffe0db1902e6b4e0c8c7df8c028cd0f4509e248ed13e0008bd3923df6f2`.
Use this side-by-side artifact, never ambient Homebrew. The packet generator
is model-free: it seals the exact fixed scope, compiled test executable and
fixture/source bytes against the private packet directory. Live preparation
requires the exact packet and separate approval bytes plus a create-new spent
marker before any listener or native process. Default tests cannot run the opt-in
native case; no fallback, retries, sign-in or executable substitution.

The single live candidate is one owned App Server stdio process, isolated
HOME/CODEX_HOME/TMPDIR/cwd and no inherited credentials. Initialize with the
source-defined non-originating `codex_app_server_daemon` client and then the
existing consuming parent-startup transaction; no turn/start or child launch.
Use one local loopback sentinel provider, rejecting any observed connection
rather than serving inference. Require returned model provider and startup
metadata to match; no evidence of hosted behavior, actual skill/tool delivery,
complete network confinement, native eligibility or runtime activation follows.
The pinned [initialization source](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/request_processors/initialize_processor.rs)
identifies non-originating clients; the v1 InitializeResponse and v2
ThreadStartResponse schemas supply response fields. Unknown traffic and
shape mismatches stop, not broaden the parser.

Reuse the existing owned-child shutdown, check the process group is gone,
observe zero sentinel connections, discard bounded raw temporary contents, and
retain only the sanitized receipt described below. File-size checks inspect
metadata without imposing a hard OS resource quota. Allow ten seconds for
initialization and two seconds for thread start. Keep cleanup bounded and
discard raw lines and prompts.
Explicitly review the final generated packet and get fresh exact owner approval
before invoking the ignored test. Preparation and model-free tests spend zero
native budget; even failure of the separately authorized batch ends it.

## Initialization timing diagnostic — 2026-12-14

The December 13 run stopped with `native-initialize-timeout`. Its receipt
confirms process cleanup and zero provider connections. It cannot distinguish
a slow response from a stalled handshake. The owner-approved offline change
for [#610](https://github.com/Rambolarsen/orkworks/issues/610) uses the
[pinned upstream initialization test budget](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/tests/suite/v2/initialize.rs#L27-L52)
of ten seconds for the entire initialize exchange. The separate thread start
still has two seconds.

For each returned initialization result, `initializeElapsedMs` measures
monotonic time from entering the handshake to its return, excluding process
spawn, thread start and cleanup. `lastInitializeStep` records `started`,
`request-sent`, `reply-validated` or `initialized-sent`. A sent request
only confirms a local write and flush. Both fields are null if initialization
never runs or the provider sentinel interrupts it before it returns.
No raw frames or stderr are retained. Any native attempt requires a new
exact packet and separate approval. The previous packet remains spent.

## Thread startup diagnostics — 2026-12-14

The next spent run completed initialization in 3,305 ms and stopped with
`native-startup`. Cleanup succeeded with zero provider connections. That
receipt cannot distinguish a timeout from an unexpected first frame or a
failed metadata check. The pinned server can send
[initialization notifications](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/message_processor.rs#L871-L896).
No retained evidence identifies which case occurred.

For [#610](https://github.com/Rambolarsen/orkworks/issues/610), the offline
runner now records a fixed failure reason such as `native-startup-timeout`
or `native-startup-shape`. The separate two-second deadline still covers
the entire `thread/start` exchange. `startupElapsedMs` measures monotonic
time from exchange entry to return. Both it and `lastStartupStep` are null
when startup never begins or the sentinel interrupts it before return.

| Last startup step | Evidence |
| --- | --- |
| `started` | The exchange began. |
| `request-sent` | The local request write and flush completed. |
| `frame-received` | A bounded, newline-terminated frame failed strict reply decoding. |
| `error-envelope` or `notification-envelope` | The rejected frame had the corresponding outer shape. This does not establish correlation or validate its contents. |
| `reply-decoded` | The expected reply structure decoded. |
| `provider-verified` | Both provider fields matched the local sentinel. |
| `root-projected` | The root structure passed projection checks. Request identity and metadata still require validation. |
| `reply-validated` | The one-shot transaction accepted the projected reply. This remains an unverified observation. |

The runner rejects the first unexpected frame even if a valid response
follows. No message, method name, peer error text or raw frame enters the
receipt. The earlier packet remains spent. No new native run is authorized.

## Startup notification opt-out — 2026-12-14

The next spent run finished initialization in 2,337 ms. The first startup
frame failed decoding in under a millisecond (`native-startup-shape`,
`frame-received`). No raw frame survives, so its identity remains unknown.
A synthetic status notification with the pinned server's
[`emittedAtMs` field](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server-protocol/src/protocol/common.rs#L2217-L2233)
reproduced that classification in the previous decoder.

The pinned server [queues a remote-control status notification after initialization](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/lib.rs#L1292-L1306).
For [#610](https://github.com/Rambolarsen/orkworks/issues/610), only the
qualification connection requests the
[exact method opt-out](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server-protocol/src/protocol/v1.rs#L66-L69)
for `remoteControl/status/changed`. Experimental features stay disabled.

The scripted peer checks the exact capability set. If a status notification
still arrives, the runner stops on that first frame. Only the diagnostic
classifier recognizes the optional timestamp on a rejected notification.
Neither the timestamp nor the payload enters the receipt. The ten-second
initialization and two-second startup limits remain unchanged. Native
verification requires a fresh packet and separate approval.

## Separate one-turn fixture — 2026-12-15

[#610](https://github.com/Rambolarsen/orkworks/issues/610) permits offline
preparation of a second ignored macOS arm64 test. The startup-only case still
rejects every provider connection and has no turn budget. Never reuse its
packet, decision or spent marker. Neither test runs in production.

The new fixture uses the same pinned archive, binary, private roots, strict
initialization and thread checks. It retains the same pipes for one fixed
`turn/start`. The [pinned client](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/codex-api/src/endpoint/responses.rs)
supplies the thread header. The loopback provider checks that header against
the startup result and requires the model label, exact rendered developer
instructions, final synthetic user text and empty tool catalog. The fixture
disables shell, multi-agent and utility features. It also disables optional
context blocks and requires exactly those two input messages. Assistant
output before the provider writes its response stops the test. Unexpected exposure stops
the batch. The empty catalog is a requirement for this test and remains
unverified for the native binary.

Allow one IPv4 loopback connection and one HTTP/1.1 POST to `/v1/responses`
within the 15-second turn budget. Reject early or additional connections,
unknown headers, ambiguous framing and malformed or duplicate JSON keys.
Cap headers at 16 KiB, the request body at 1 MiB and the scripted response at
8 KiB. The three fixed stream events supply the answer that Task A awaits
plan approval. They cannot call tools or authorize work.

The [pinned event mapping](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/bespoke_event_handling.rs)
allows the start reply and start notification to correlate by turn ID.
Check the thread for notifications, the fixed assistant item and text, and
successful completion with no error. Bound the stream to 64 frames of at most
1 MiB each and 4 MiB total. Only matching thread startup, status, token usage,
user and assistant items and assistant text deltas may accompany that sequence.
Unknown events, requests, extra output, incomplete evidence and uncertain
cleanup preclude success. The receipt retains fixed outcomes, counts, timings
and cleanup facts. A match only demonstrates scripted transport and delivery.
It cannot establish model judgment, confinement or child eligibility.

For offline preparation, use a new private directory directly under
`/private/tmp` with prefix `ork610-codex173-turn.` and set
`ORKWORKS_PARENT_TURN_PACKET_DIR` to its canonical path. Place the pinned
archive and non-executable `codex.bin` alongside the compiled
`qualification-runner`. Select only the exact ignored
`synthetic_turn::generate_parent_turn_packet` test by its full name.
Review the resulting packet, source hashes, runner and artifact identities.
The separate native test requires fresh owner approval of the exact packet
digest with decision `approve-one-parent-synthetic-turn`. It consumes that
decision before binding or launching. Stop after any outcome. No execution
permission follows from building, reviewing or merging this fixture.

### Synthetic-turn startup diagnostics — 2026-12-19

The first approved one-turn batch initialized in 2,103 ms and stopped with
`native-startup-shape` before requesting a turn. The receipt recorded zero
provider connections and child launch requests and confirmed cleanup. It
omitted the last startup step, so it cannot identify the rejected frame or
validation stage. The approval is spent.

New synthetic-turn receipts include the same fixed `lastInitializeStep` and
`lastStartupStep` values as the startup-only fixture. Each is null when its
corresponding elapsed time is null. See [thread startup diagnostics](#thread-startup-diagnostics-—-2026-12-14)
for the evidence each step provides. The receipt excludes raw frames and
peer text. This change grants no new execution and leaves both deadlines
and first-frame validation unchanged.

### Rejected startup notification categories — 2026-12-19

The next spent batch initialized in 2,597 ms and stopped on a
`notification-envelope` before requesting a turn. No provider connected.
The receipt confirmed cleanup but cannot identify the notification. The
[pinned initialization path](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/lib.rs#L1292-L1306)
can send [configuration warnings](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/startup_warnings.rs#L16-L27)
before the remote-control status update.

New synthetic-turn receipts keep `lastStartupStep` unchanged and add
`startupNotificationKind`. For a rejected notification the runner maps
[known methods](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server-protocol/schema/typescript/ServerNotification.ts)
to fixed labels for configuration, general and deprecation warnings,
remote-control status, thread startup, thread status and errors. Other
method strings yield `unknown`. The field is null for every other step,
including malformed envelopes and requests carrying an ID.

A category describes only the rejected envelope. It neither validates the
payload nor identifies the cause of a warning. No raw method, parameters
or timestamp are retained. The first unexpected frame still ends startup.
No new opt-out, retry or native execution is authorized.

### Synthetic turn subagent settings — 2026-12-20

The next spent batch initialized in 2,083 ms and stopped on a
`config-warning` before any provider connection, turn or child launch
request. Cleanup succeeded. The receipt identifies the category only.

The [pinned loader](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/config/src/loader/mod.rs#L538-L553)
warns whenever the user config supplies a boolean `features.multi_agent`,
including `false`. The synthetic turn now omits that key and sets
`agents.enabled = false` while retaining `features.multi_agent_v2 = false`.
The [pinned selector](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/config/mod.rs#L1826-L1852)
checks V2 first, then lets the agent opt-out override the model preference.
Startup still stops on the first unexpected frame. Whether other warnings
remain requires a separately approved packet.

### Synthetic turn model metadata — 2026-12-20

The next spent batch validated the startup reply and requested one turn.
It stopped at `turn-correlation` after 4 ms with zero provider connections
and zero child launch requests. Cleanup succeeded. The receipt does not
identify the rejected notification.

The [pinned catalog](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/models-manager/models.json)
has no matching prefix for `gpt-5.4-mini`. Codex [checks for model warnings before starting work](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/session/turn_input.rs#L734-L786).
With [synthetic metadata](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/session/turn_context.rs#L1519-L1532)
it can send a [thread warning without a turn ID](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/bespoke_event_handling.rs#L297-L305).
That would explain the rejection, but the cause remains unconfirmed.

That batch used the bundled `gpt-5.5` label for configuration,
thread startup, packet review and the scripted loopback provider. The
startup-only fixture retains `gpt-5.4-mini`. Neither fixture uses a hosted
model. Correlation checks and the empty tool catalog requirement still
apply. Native execution requires fresh approval of the exact packet.

### Scripted model catalog and provider checks — 2026-12-20

The batch with the bundled label validated startup and reached the scripted
provider once. It stopped at `provider-settings` without a reply or child
launch request. Cleanup succeeded. The receipt cannot distinguish which
setting failed. The [bundled catalog](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/models-manager/models.json)
advertises patch support for that label. The [tool registry](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/tools/spec_plan.rs#L1388-L1391)
can add a patch handler even though the [removed feature flag](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/features/src/lib.rs#L1544-L1549)
was set to false.

For synthetic turns only, the fixture supplies one `ork610-scripted` entry
through the [static catalog](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/model-provider/src/provider.rs#L725-L736).
Its [empty instruction template](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/prompts/src/model_instructions.rs#L1-L16)
avoids adding a model prompt. The packet binds the exact catalog bytes
and the configuration template. The runner creates the catalog in the
private Codex home before launch and removes it with the disposable root.

The original checks reported `provider-model`, `provider-stream`,
`provider-tools` or `provider-previous-response`, in that order. The
provider still requires an explicit empty tool list, no previous response
state and the exact two input messages. Receipts omit request values.
Only a separately approved native run can establish what Codex sends.

### Synthetic turn goal tools — 2026-12-20

The combined catalog and message-ID trial stopped at `provider-tools`.
The provider accepted the model and streaming settings, then rejected the
tools field before checking previous response state or message inputs.
The receipt cannot establish the field shape or identify any tool.

Codex 0.173 [enables goals by default](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/features/src/lib.rs#L2321-L2324).
The [app server registers the goal extension](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/extensions.rs#L87-L100)
independently of the model catalog. [Ephemeral threads retain the tool definitions](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/ext/goal/tests/goal_extension_backend.rs#L152-L183)
even when execution is unavailable. The synthetic turn now sets
`features.goals = false`. Startup-only configuration stays unchanged.

Only an explicit empty array passes. Missing and non-array values yield
`provider-tools-missing` and `provider-tools-invalid`. For nonempty arrays,
the provider counts entries labeled as functions named `get_goal`,
`create_goal` or `update_goal`. All, some or no matching entries yield
`provider-tools-goals`, `provider-tools-mixed-goals` or
`provider-tools-nonempty`, respectively. These labels describe the request
shape only. Receipts retain no tool definitions or peer-provided names.
A new native trial requires separate approval of a fresh packet.

### Synthetic turn input diagnostics — 2026-12-20

The [goal-disabled trial](https://github.com/Rambolarsen/orkworks/issues/610#issuecomment-7887391604)
passed the empty tool list and previous-response checks. It stopped at
`provider-input` before a reply. The receipt cannot identify the mismatch.

Codex 0.173 [enables skill instructions by default](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/core/src/config/mod.rs#L4477-L4481).
It can [install bundled skills in a fresh home](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/ext/skills/src/host_service.rs#L292-L309)
and [add a developer fragment](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/ext/skills/src/world_state.rs#L180-L199).
The synthetic turn sets both `skills.include_instructions` and
`skills.bundled.enabled` to false. Startup-only settings stay unchanged.

The provider requires exactly one developer message followed by one user
message. It checks optional IDs before comparing each complete message.
The first failed check yields a fixed reason.

| Reason | Failed check |
| --- | --- |
| `provider-instructions-empty` | The fixture supplied no expected instructions. |
| `provider-input-invalid` | Input is missing or is not an array. |
| `provider-input-count` | The array does not contain exactly two messages. |
| `provider-input-id` | An ID is invalid for its role or repeated. |
| `provider-input-developer` | The first message differs from the expected developer message. |
| `provider-input-user` | The second message differs from the expected user message. |

No message text or IDs enter the receipt. Confirming the cause requires
a separately approved trial with a fresh packet.

### Synthetic turn thread correlation — 2026-12-20

The [skill-disabled trial](https://github.com/Rambolarsen/orkworks/issues/610#issuecomment-7888868137)
passed provider validation and wrote one scripted reply. The trace stopped at
`turn-thread`. The receipt identifies neither the notification nor its thread
ID, so delivery remains unverified.

Codex 0.173 [creates a default rate-limit snapshot even without rate-limit headers](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/codex-api/src/rate_limits.rs#L371-L381).
The [app server emits account limits separately from thread token usage](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/bespoke_event_handling.rs#L1666-L1692).
The account notification has no thread ID. Adding it to an otherwise valid
offline trace reproduced the rejection.

Only the synthetic turn adds `account/rateLimits/updated` to the
[connection’s notification opt-outs](https://github.com/openai/codex/blob/fcff6f6317b59220fa4a928b10c8f75cc706960d/codex-rs/app-server/src/transport.rs#L106-L128).
Both fixtures still opt out of `remoteControl/status/changed`. Thread token
usage remains subject to thread and turn checks. An account update that
still arrives stops the trace.

Thread ID failures use `turn-missing-thread`, `turn-invalid-thread` or
`turn-wrong-thread` followed by a fixed event category, with `unknown` for
unrecognized methods. For example, an account update without a thread ID
yields `turn-missing-thread:account-limits`. Receipts retain no peer method
strings, IDs or payloads. A fresh packet requires separate native approval.

### Scripted parent turn completed — 2026-12-21

The [single-use trial record](https://github.com/Rambolarsen/orkworks/issues/610#issuecomment-7903571316)
at `c51121718bf2b76f6d9c94e580912023fa729675` reports
`observed-unverified-synthetic-turn` with no stop reason. Initialization took
2,101 ms, startup 18 ms and the turn 30 ms. One loopback provider connection
delivered the fixed reply. The thread and turn matched through completion.
The tool list was empty. The fixture used no hosted model and requested zero
children. The process group was gone and the temporary raw data was removed.

- Packet SHA-256 `e896c3b75fa221a29b0b00d40299c9b1a1df3603b4570f7aeb34a1584c742e36`
- Receipt SHA-256 `0799104937ec9701f948ef43a8dc39ee3ebb74212ff8a15684adaadf1fa9e703`

This clears the scripted parent prerequisite only. It leaves tool confinement,
child launch, report delivery and same-parent continuation unverified. The
approval is spent. The [research trial proposal](../superpowers/plans/2026-12-21-codex-research-round-trip.md)
describes how to distinguish a real file read from repeating a scripted answer.
