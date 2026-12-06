---
type: Validation Evidence
title: Antigravity CLI artifact source and identity evidence
description: Bounded observation of a native design and plan pair, and the unresolved root-conversation identity join.
tags: [orkworks, antigravity, artifacts, validation]
status: draft
---

# Antigravity CLI artifact source and identity evidence

Supports [#3043](https://github.com/Rambolarsen/orkworks/issues/3043) and the
[accepted, gated native artifact preview](../../specs/session-plan-review.md#antigravity-cli-native-artifact-preview).
This is a read-only host observation on 2026-12-06, not a version-pinned
native qualification or a retained copy of the user's design.

## Bounded observation

The owner reported a live Antigravity CLI design which the Details inspector
could not open. The CLI printed an absolute native artifact path and suggested
its own artifact panel. Inspection of that exact selected session's OrkWorks
metadata at the time matched the captured native conversation UUID to the
artifact directory component (source `antigravity_hook`, confidence 0.98).
The session had launched in the primary checkout and reported no task
worktree at that time. It had no workspace-relative plan association.

A later read-only check of the same selected session found:

| Fact | Derived result |
| --- | --- |
| Original CLI directory | Under the user home, `.gemini/antigravity-cli/brain/<conversation-uuid>/`; directory still present |
| Top-level document pair | Two regular Markdown files, one design and one plan; 28,573 and 31,114 bytes |
| Adjacent metadata | One `<filename>.metadata.json` per file, 318 and 444 bytes; observed keys `summary`, `updatedAt`, `requestFeedback`, `userFacing` |
| Metadata scalar types | Summary and timestamp strings; both feedback and user-facing flags were true |
| Current selected-session identity | Still Antigravity hook-derived at 0.98; no longer matches the original artifact directory UUID |
| Current reported artifact directory | Exists under the same CLI root, but had no immediate regular Markdown files |
| Worktree | A task worktree binding is now present; this does not establish native artifact identity |

The original observation and later mismatch are derived checks from live
state, not a frozen native fixture. No document bodies, metadata summary
text, actual UUIDs, private filenames, arbitrary native directories, raw
transcripts, prompts, credentials, or tool payloads are retained here. No
native CLI was launched or resumed, no hook or session metadata was edited,
and no claim is made about the original or current exact installed CLI version.
The cause of the identity change (new conversation, child hook, or another
event) was not observed. The mismatch itself is verified.

## Source contract and limits

[Google's hook reference](https://antigravity.google/docs/hooks) documents
a UUID for the active conversation, the containing artifact directory, and
a separate transcript location under the CLI's application-data root.
[The CLI command reference](https://antigravity.google/docs/cli-reference)
lists the native artifact panel and conversation reset commands. These sources
support the directory/field candidates, not proof that a particular event
belongs to the selected top-level conversation. The prior
[1.5.18 resume evidence](antigravity-resume-identity.md) retained
`artifactDirectoryPath` among observed hook keys and same-conversation
headless fresh/resume IDs; it did not exercise child/peer identity ordering,
artifact creation, or native artifact read-back. The later
[1.5.25 live hook E2E receipt](antigravity-live-hook-e2e.md), merged in
[#3062](https://github.com/Rambolarsen/orkworks/pull/3062), confirms actual
installed-hook delivery and basic fresh/exact-resume identity retention on
macOS arm64 in a single-conversation, no-subagent fixture. It explicitly
leaves root/child/peer/reset attribution open. Reuse that verified transport
and isolation evidence; do not repeat those basic delivery trials or treat
them as root ownership proof.

The current POSIX reporter
(`crates/orkworksd/scripts/report-harness-event.sh`) forwards the active
conversation UUID at SessionStart or first PreInvocation, but not the
artifact directory or a root/child discriminator. The native identity merge
in `crates/orkworksd/src/metadata/internal_mutations.rs` rejects lower
confidence reports and specially gates Codex identity replacement; it
permits an equal-confidence different Antigravity ID. The
`session.harness_session_captured` event does not retain the replaced
conversation UUID. The live mismatch is consistent with that source
behavior, but does not prove that a specific child overwrote identity.
Confidence and per-session transport authentication alone do not qualify a
root-conversation artifact read. A later scan of all native conversations,
a filename match, or terminal output matching a prior path cannot recover the
missing ownership proof.

The two observed adjacent metadata files are evidence of a possible
user-facing artifact format, not a documented type or completion schema.
Neither feedback flags nor the filename proves a design/plan kind, approval,
or completion. The supported format, artifact directory, exact selected-root
join, native panel membership, and format/version coverage must be qualified
before activation.

## Required next evidence

Separate owner-started, disposable qualification is needed; this record
authorizes no new native launch. Pin a CLI version and capture only bounded
derived scalars and identity-equality results. Compare one known top-level
conversation to its real artifact panel after producing harmless fixture
Markdown, and distinguish it from a native child and a peer conversation.
Exercise delayed/reordered events, reset and exact resume; establish a
root-authoritative signal or an independent exact native root read. Reject
the ordinary hook ID alone if child/peer reporting or replacement remains
possible. Qualify the documented artifact directory against the fixed CLI
root, paired metadata and panel membership, including malformed/missing
metadata, creation/replacement and removal. Test supported host platforms
independently before enabling them. Never collect raw transcripts or model
content beyond synthetic fixture artifacts.

## Owner-started qualification handoff

Use a fresh private disposable Git workspace and the built-in CLI; never
inspect or resume the production session from the screenshot. The owner
starts the native runs separately. Before the first run, agree to a bounded
budget and capture plan (suggested: macOS first, four starts at most,
one child, up to five harmless fixture prompts, 90 seconds per observation).
This suggestion is not authorization to start a tool or consume model calls.

- Pin the actual executable/version and exact fixture-only diagnostics.
  Collect only event names, known field presence and equality comparisons
  against a privately identified root/child/peer, and exact native panel
  membership. Do not retain raw hook payloads, native IDs, file paths, prompts,
  transcripts, or credentials. Keep all diagnostics silent and scoped to the
  disposable environment; do not edit production hooks or inject decisions.
- Establish an independent ground truth for the selected root: have the
  top-level conversation create one harmless fixture Markdown artifact and
  verify membership in its native artifact panel. Identify the matching
  conversation directory privately.
  Compare the root lifecycle events and the reported artifact directory with
  that exact root. If panel-to-conversation identity cannot be established,
  stop rather than substituting a workspace or first-event guess.
- In that root context, use one native child with a distinguishable synthetic
  artifact, then a separately owner-started peer context in the same
  disposable workspace. Derive whether root and child/peer reports can share
  the parent runtime's authority and which exact native fields independently
  distinguish them. Replay delayed/reordered derived fixture events against
  the candidate rule; a child-first or equal-confidence replacement must
  never change the verified root. A missing discriminator is a negative
  result, not an invitation to infer a root from timing.
- Exercise a deliberate native reset in the fixture and an exact resume of
  its privately retained root. Confirm old selection revocation, generation
  fencing and independent root proof, or leave the unqualified mode
  unavailable. Verify artifact creation, replacement, removal and native
  panel membership for the paired sidecars without opening unrelated files.
- Record the version/host, bounded results and unsupported cases in a
  validation receipt. Propose the concrete root producer only from confirmed
  evidence. Any new start, extra prompt, additional version/host or production
  observation needs its own authorized scope.

### Prepared diagnostic-only collector

The POSIX fixture helper
`scripts/qualification/antigravity_artifact_scope.py`
does not launch Antigravity, start a sidecar, modify installed hooks, submit
prompts, or make network requests. Prepare the private fixture with:

```sh
python3 -I -S -B scripts/qualification/antigravity_artifact_scope.py prepare
```

The command creates a new owner-only temporary directory containing a
`workspace/` with a standalone diagnostic hooks definition, a private
`state/`, and a copied `collector.py`. It prints the four unique expected
artifact names and literal harmless fixture bodies. Initialize only that
new workspace as an empty Git repository, with inherited Git directory
overrides removed. Do not add the collector to the production integration or
reconcile it in a real workspace. The operator must independently pin the
native version/host and agree to the native budget before starting any
tool. Use the built-in Antigravity CLI in the disposable OrkWorks
workspace if testing shared reporting environment; the fixture's independent
hook name must remain present. Do not grant permissions automatically.

For each approved observation, from a separate operator terminal:

1. Set the phase with `python3 -I -S -B "$FIXTURE/collector.py" phase root`
   (or `child`, `peer`, `reset`, `resume`). Phase is an operator annotation,
   not root proof or event ordering authority. In the native panel, verify
   that the exact synthetic marker for the intended role is present, including
   the literal expected body. No generated real-user document is eligible for
   this fixture.
2. On the operator terminal, run
   `python3 -I -S -B "$FIXTURE/collector.py" mark root` (or the corresponding
   child/peer/reset role). Enter only the UUID of that known artifact's
   conversation directory in the non-echoing interactive prompt, then
   explicitly confirm native panel membership. Do not place native IDs or
   paths in command arguments or reports. The checker derives the fixed OS-home
   CLI namespace and opens only the nonce-named synthetic Markdown and
   adjacent sidecar with bounded no-follow, owner and link checks. It requires
   the exact marker body and reports only metadata-shape and user-facing
   booleans; unsupported or missing pairs are unavailable. If the panel
   cannot independently identify a child or peer, do not guess a role.
3. In the resume phase, reuse the privately established root mark; no new
   identity mark is inferred from the resume request. After all approved
   observations are idle, run
   `python3 -I -S -B "$FIXTURE/collector.py" report`. It reports bounded
   event/role comparisons, artifact-directory and workspace agreement,
   known hook field presence, and optional candidate root/parent/child
   fields. Where a unique root-phase reporting session was observed, it
   compares the child and peer reporting-session ID to that root; token
   presence is a boolean only, not proof of authenticated delivery. A
   missing/ambiguous anchor, unmarked identity, invalid event or exhausted
   record limit is not affirmative evidence. The report always identifies
   itself as diagnostic-only with root scope unverified.

The private helper retains at most 128 receipts (2 KiB each; bounded 64 KiB
input) and uses a random per-fixture key and domain-separated PBKDF2-derived
equality tags. Only a sanitized
report is suitable for review. Keep the key, local tags, control records and
native UUIDs out of repository evidence; discard the private fixture
directory after its owned sessions have stopped. Native artifact files remain
under native ownership; do not delete unrelated native data. The helper
checks a candidate source, not its authority: even a positive equality
observation needs independent native panel/lineage and event-context
evidence before adopting a root rule.

Run the offline controls with:

```sh
python3 -I -S -B scripts/qualification/antigravity_artifact_scope.test.py
```

They check child-first/reordered and peer labels, same-report-session
observations with ambiguity rejection, private output and silent hook CLI,
malformed/duplicate/oversized input, exact marker checks, links, and receipt
bounds. These are synthetic and do not establish any native tool behavior.

## Authorized native attempt: startup trust gate

On 2026-12-06 the owner explicitly authorized a separate disposable native
qualification exception: at most four starts, five harmless fixture prompts,
one child, and 90 seconds per observation. The prepared diagnostic-only
collector was byte-matched to the current fixture implementation. The
disposable Git workspace was newly initialized and contained only the
independent diagnostic hook configuration. No existing global hook
configuration was present. The installed macOS arm64 CLI returned 1.5.25;
its SHA-256 matched the earlier [live hook E2E receipt](antigravity-live-hook-e2e.md)
exactly, before and after this start. The observer removed inherited
OrkWorks/Codex variables and common provider, credential and proxy
environment variables and used only synthetic fixture reporting identities;
process-only auto-update disable was scoped to this trial.

| Observation | Result |
| --- | --- |
| Native start budget used | One start with one initial harmless root-marker prompt requested; model admission not established |
| Startup UI | Disposable workspace-trust signal observed before any fixture artifact or diagnostic receipt; not approved |
| Fixture report | Zero retained events and zero role marks; no body or metadata read; root scope remains unverified |
| Cleanup | Observer attempted SIGTERM to its owned process group; wait expired and subsequent group SIGKILL was denied by the execution context. No root exit status retained |
| Follow-up cleanup evidence | Exact unique fixture-marker process inventory found no matching process; bounded open-file inventory found no PID holding the disposable workspace. Complete descendant cleanup is not proven |

The observer recorded only the derived startup signal and did not retain
raw PTY output or native conversation identities. The one requested initial
prompt is conservatively charged against the budget even though no
successful turn was observed. No trust or other permission was granted,
no production session, global hook or existing permission rule was
changed, and no further native start was attempted under this observation.

**Disposition: blocked at disposable trust admission.** The remaining
three starts and four prompt requests are not a new budget. Continuing
requires the owner's explicit decision on trusting this exact new disposable
workspace once, or an owner-started already trusted *disposable* context.
Do not broaden trust, substitute a production checkout, retry an
unbounded prompt, or infer root attribution from absence of receipts.
A subsequent observer must retain its owned process identity and cleanup
outcome without raw output, and stop on any additional permission gate.
This attempt supplies no native artifact format, panel membership,
root/child/peer/reset/resume or runtime activation evidence.

## Continued bounded native trial: candidate root field and peer artifact

The owner separately approved the one-time trust decision for the exact
previously created disposable workspace. The remaining native allowance was
three starts and four requested prompts; no new child allowance or budget
was issued. The CLI still matched the pinned 1.5.25 macOS arm64 fingerprint.
The [derived record](antigravity-artifact-root-field-1525-2026-12-06.json)
contains only counts, event names, equality/shape booleans and outcomes,
not raw identifiers, paths, tags, marker bodies, prompts or terminal output.

| Start | Observation | Result and limit |
| --- | --- | --- |
| 2 | Interactive initial combined root/one-child fixture prompt; one explicitly approved disposable workspace trust action | Native output mentioned one path for each synthetic marker. After opening the native picker, marker text was observed, but the independent panel-to-directory join was not established. Zero diagnostic receipts and zero role marks; child execution/lineage is not proven. Root exited 0; exact owned group and workspace open-file checks were empty. |
| 3 | Fresh blank interactive launch, read-only hooks panel, then one explicit root-only marker prompt | Native hooks panel showed one PreInvocation and one Stop handler. Four receipts: SessionStart, initial PreInvocation, later PreInvocation, fully idle Stop. The native picker displayed the unique root marker as a new reviewable item. Exact native directory identity was not independently joined; no root mark. Root exited 0 after the 90-second observation deadline plus bounded cleanup. |
| 4 | Fresh peer in the same disposable workspace, new synthetic reporting identity, one explicit peer-only marker prompt | Four receipts with the same lifecycle shape. Native picker independently displayed the unique peer marker. A separate fixture-only silent Stop diagnostic verified that precise nonce-named Markdown body and adjacent metadata at the event's validated CLI directory, and its private equality tag matched the peer Stop receipt. The explicit operator panel mark matched that same tag. Root exited 0; last owned group and final workspace open-file inventory were empty. |

The start 2 initial-prompt path yielded no receipts despite the later blank
interactive, explicit-prompt starts producing receipts. The reason was not
established; do not generalize hook coverage to initial-prompt mode from this
trial. The requested child is conservatively charged against the one-child
allowance even without retained child execution proof.

### Candidate native field and exact marker evidence

All eight retained lifecycle events, across the two fresh conversations,
carried `rootConversationId` as well as `conversationId`. For every event,
the private equality tag derived from the active conversation equals the tag
derived from the native root field. Within each fresh conversation there was
one stable active and root identity; across the fresh root and peer those
identities differed. The synthetic reporting session identities also differed.
Both sets had exact artifact-directory, fixture cwd/workspace and hook-event
agreement. Neither set contained `parentConversationId` or `isSubagent`.
These are observed fields and equality comparisons for 1.5.25, not a published
root/child protocol guarantee. Reporting token presence was synthetic only;
this does not repeat or replace actual authenticated live-sidecar delivery
qualification.

The companion Stop-only verifier was local to the disposable fixture, not
the production reporter or repository runtime. After the fully idle event,
it required the fixed expected CLI directory and matching fixture workspace,
then opened only the known nonce-named synthetic marker and adjacent record
using the prepared bounded verifier. It returned body match = true,
`userFacing` = true, and exact previously observed metadata shape = false.
The native picker independently displayed that same synthetic marker row
with open/approve/reject controls; no approval or feedback was submitted.
This establishes a positive exact fixture artifact/body/panel join for the
peer observation, not a universal metadata schema or a trusted selected
OrkWorks root. The exact four-key/types check from the earlier host pair
did not match; the differing key/type details were not retained. A future
format qualification must record bounded known-field presence/types, and
must not rely on the exact old shape or treat user-facing status as approval.

### Disposition and remaining qualification

**Investigate, with a concrete candidate.** Use `rootConversationId` as the
next source candidate, not as a production identity claim. The next bounded
qualification must establish its semantics when a genuine child emits events:
active child differs from root while the root field stays tied to the exact
verified parent, and child-first/delayed reports cannot displace the selected
root. Verify reset and exact resume with independently established root identity
and the changed metadata format. Existing fresh/peer evidence should be reused;
the native root field, source admission, format/version and host proof still
require the separately approved concrete producer design before implementation.

All four starts are consumed (four requested prompts, one child requested).
No reset or exact-resume run occurred in this trial, and remaining one prompt
does not authorize another start. The later three roots exited with code 0;
only the start 2 and final start process groups were independently checked.
Complete descendant cleanup is not claimed. The fixture trust decision was
limited to the new disposable workspace; no production permission rules,
sessions or global hooks were changed. Native-owned synthetic artifact and
trust state must not be modified by cleanup. The local private collector
directory is disposable; retain only the derived receipt and remove its
private key, tags and temporary observers after verification.

## Focused follow-up: distinct child identity and exact resume

The owner separately authorized a fresh disposable fixture with at most three
native starts, four harmless prompt requests, one child request, 90 seconds
per observation, and one trust action for that workspace if required. The
native version and executable fingerprint matched the preceding trial both
before and after. The [derived receipt](antigravity-artifact-child-resume-1525-2026-12-06.json)
retains only equality and context booleans, field types and event counts.

| Start | Observation | Result and limit |
| --- | --- | --- |
| 1 | Blank interactive launch | The observer received stdin EOF before sending a prompt. No hook receipts or trust action; root exited with signal status -2, owned group absent. Conservatively charge the start. |
| 2 | Blank interactive launch in the same new fixture; approved trust once; explicit root-only marker prompt followed by one native child request | Root marker appeared in the native artifact picker and its exact body and adjacent metadata independently matched the event's verified artifact directory. Twelve hook receipts, including three events from one distinct active conversation after the child request; no exact child marker/body/panel proof by the deadline. |
| 3 | Exact native resume of the privately established root identity, no-tool prompt, then native `/new` | Two resume receipts; both active and root identities matched the previously verified root. The `/new` request was charged as the fourth prompt by the approval check; the subsequent reset-marker prompt was denied and not sent. No reset-phase receipt or independent identity proof. |

The temporary silent Stop verifier used the prepared marker and directory
checks and retained the exact synthetic root UUID only in owner-private
fixture state for the native exact-resume operation. It did not scan other
native conversations or disclose the UUID. The operator matched the unique
root marker in newly opened native picker output (with open/approve/reject
controls) to the body proof at the validated event directory; no artifact
approval was submitted. The verifier observed exactly three metadata keys:
`summary` and `updatedAt` as strings, `userFacing` as a boolean with value
true, and no `requestFeedback` field or additional keys. Thus absence of
`requestFeedback` must not by itself imply absence of a valid user-facing
marker in this pinned native build. This is still a fixture observation, not
a general schema guarantee.

### Root-field and resume observations

Of the twelve fresh-session events, nine carried the verified root as the
active conversation. Three carried a single distinct active identity:
SessionStart, first PreInvocation, and later PreInvocation. All twelve
carried `rootConversationId` equal to the independently marked root and
shared the synthetic reporting session identity. A not-fully-idle root
Stop was interleaved between the distinct identity's first and later
PreInvocation. This is concrete evidence for the candidate's ability to
distinguish the active descendant from its root, including an interleaved
root/child lifecycle. The collector phase was still the operator's root
phase, not a child identity authority. The distinct identity appeared
after the single requested native child; its own exact artifact and
independent child-panel membership were not established, and no child Stop
was observed. Do not infer that an arbitrary event possessing the candidate
field is an authorized root report.

The two exact-resume events (first PreInvocation and fully idle Stop)
carried the prior marked root as both active and root. The resumed reporting
session tag differed from the fresh launch's synthetic reporting tag. All
fourteen events had exact fixture workspace, cwd, event name and active
artifact-directory agreement. Neither `parentConversationId` nor
`isSubagent` was present. The fixture did not exercise actual authenticated
sidecar transport, child-first delivery, stale delivery after reset, or
production root replacement.

### Disposition

**Investigate, with stronger candidate evidence.** The independent exact
root artifact join, distinct active-versus-root observations, exact resume
identity, and bounded metadata field types narrow the remaining
qualification. The reset identity transition and exact child artifact/panel
membership remain unverified; do not promote the candidate field to
production authority or activate the read route. Any subsequent native
test needs a new explicitly bounded allowance; all three starts and four
counted requests are consumed, and no further child request is authorized.

Both later observations ended at the 90-second deadline plus bounded
cleanup. Their root exit status and owned group status could not be
independently retained (do not claim successful group termination). After
each, a bounded open-file inventory found no PID holding the fixture
workspace; the executable inventory found no matching recent native
processes. These checks do not prove complete descendant cleanup. Native
artifacts and trust state remain native-owned; the local private collector
directory, key, tags, and synthetic resume identity are disposable.

## Focused child-body and reset follow-up

The owner authorized a separate two-start trial in a fresh disposable
workspace: eight total prompt or slash-command submissions, one child,
180 seconds per start, and one workspace trust action if required. The
[derived receipt](antigravity-artifact-child-body-1525-2026-12-06.json)
records the outcomes on the same pinned 1.5.25 macOS arm64 executable;
the process-only effort setting was low. No production hooks or reporting
credentials were used.

| Start | Observation | Result and limit |
| --- | --- | --- |
| 1 | Blank interactive; one approved trust action; root marker, native picker, one child request, then another picker request | Exact root body and native picker result verified. Sixteen receipts; a single distinct active child with five receipts, including a fully idle child Stop. Exact child marker and metadata verified in that child's own validated conversation directory. The later picker request yielded no review controls; no root fully idle Stop after the child completed. Child panel membership remains unverified. |
| 2 | Exact resume of the privately verified fixture root to inspect the picker, then `/new` and the reset marker request | No new hook receipts, no reviewable picker controls or reset confirmation observed, no reset identity candidate. Native admission/execution of the requests could not be established. Stop early rather than spend the remaining submission on an unverified context. |

### Exact distinct child artifact

The fixture-only context verifier retained a candidate child UUID privately
only when a hook event's active identity differed from its root field,
the latter matched the independently verified root, and event name,
artifact directory, cwd and workspace matched the fixture. It rejected
ambiguous identities. After the child fully idle Stop, the bounded
no-follow verifier opened only the exact known child marker and adjacent
metadata at that identity; the body matched, and `userFacing` was true.
The root marker had the same metadata shape as the child: `summary` and
`updatedAt` strings, `userFacing` boolean, no `requestFeedback` field and
no extra keys. This is positive exact child-directory evidence, not a
claim about which child artifacts the root native picker would display.

All sixteen events had the same root field and synthetic reporting session,
and exact context agreement. Eleven carried the independently marked root
as active; five carried the independently body-verified distinct child:
SessionStart, three PreInvocation events and one fully idle Stop. A
not-fully-idle root Stop was interleaved during child work and another
followed the child Stop. This provides stronger distinct-child evidence
than the preceding trial without requiring a label inferred solely from
event ordering. It does not qualify a child artifact as readable by the
selected root, or establish actual authenticated source admission.

The native picker for the root initially showed its exact marker with
review controls. After child completion, no reviewable picker result was
observed on either the first or resumed root; absence of a child marker
from those observations is not evidence that it was excluded by the
native picker. No artifact approval or additional permission was granted.

### Disposition

**Investigate.** The exact child artifact and lifecycle evidence is now
available, but native child panel membership and the reset transition
remain unqualified. The reset attempt was coupled to a root whose
post-child fully idle state was never observed. The next reset-only
qualification should begin in a fresh, independently marked idle root,
without a child or interrupted resume dependency; it should verify the
new root identity on the same native process and the handling of any
old-root reports. Consider whether the remaining native child-panel
condition is essential to a fail-closed selected-root-only design during
the concrete producer design review; do not silently relax the accepted
gate. No runtime access or authority change is authorized here.

Both authorized starts and the one child request were consumed; seven of
eight total submissions were sent, including the three picker requests
and `/new`. One unused submission does not authorize another native
start. Both native roots exited 0, their owned groups were absent, and
workspace open-file inventories were empty. No complete descendant
cleanup claim is made. Discard the private collector directory and
temporary synthetic identities; leave native-owned state untouched.

The owner approved the read-only UX/access design on 2026-12-06 in connection
with [PR #3060](https://github.com/Rambolarsen/orkworks/pull/3060).
**Disposition: Investigate.** Root attribution and version/platform gates
remain open. Existing artifact files must not become readable by a new
OrkWorks route until the independent root join and concrete producer design
are qualified and approved.
