# Session Plan Review

Status: accepted
Date: 2026-08-01

## Purpose

OrkWorks should let a user read and explicitly request review of a plan or specification produced by the selected session, without becoming a repo-wide task inbox or a general terminal-input controller.

## Design

- A session may have one associated workspace-relative Markdown artifact. A harness-reported `planPath` remains authoritative; as a fallback, OrkWorks recognizes a valid path printed in terminal output below `docs/superpowers/plans/`, `docs/superpowers/specs/`, or `specs/` — covering both the `writing-plans` skill's plan output and the `brainstorming` skill's design-doc checkpoint. The fallback only matches when the printed path sits within a few tokens of a write-signal verb at the start of the line (e.g. `Wrote <path>`, `Created <path>`, `Plan written to <path>`, `Spec written and committed: <path>`) or immediately after a write-signal verb anywhere on the line (verb preceding path, e.g. `A model writes <path>`) — so an incidental mention, a reference to an existing path, a verb that *follows* the path (`<path> written`), or prose that happens to quote a write verb far from the path is not mistaken for authorship; this intentionally favors missing the card over misattributing an unrelated document (see [issue #278](https://github.com/Rambolarsen/orkworks/issues/278) for replacing the fallback with a hook-reported signal instead of a wider vocabulary list). Every path is canonicalized, contained within the workspace, Markdown-only, and rejected when it contains a control character.
- A printed eligible plan/spec path is also a clickable terminal link. Clicking is explicit user approval to associate the artifact; it takes precedence over hook and fallback associations. Relative links resolve against the session launch worktree, and when the launch root has no matching copy, they may fall back to a linked worktree or the main checkout sharing the session repository's Git common directory, with the launch-root copy keeping priority — this covers a path printed from inside a linked worktree while the session launched elsewhere in the same repository. Absolute links may resolve only in that worktree or a linked worktree with the same Git common directory. Every candidate is revalidated as an existing supported Markdown file inside that same Git worktree family, so resolution can never leave the session repository; the residual ambiguity (a same-named document in a sibling worktree is chosen only when the launch root has no copy) is accepted in exchange for opening the artifact the agent actually wrote. Every later read and review handoff revalidates the stored anchored reference.
- Claude Code's `PostToolUse` `Write|Edit` hook (ADR 0038) is now the authoritative `planPath` delivery: the owned integration installs a synchronous hook whose shared `report-harness-event.sh`/`.ps1` reporter invocation passes `--report-plan-path`, forwarding the hook payload's `tool_input.file_path` to `POST /sessions/:id/plan-path` and skipping the generic attention + harness-session POSTs. A successful hook report overwrites any prior terminal-fallback association, since `report_session_plan_path` stores the path unconditionally (the terminal fallback's `is_none()` guard stays in place as the only protection against the terminal fallback itself clobbering a path that a real hook has already established — the fallback is intentionally lower-confidence than the hook). Other harnesses without a canonical file-path hook event (Codex, Aider, ...) keep the terminal fallback.
- The selected session's Details inspector shows a card whenever the associated artifact remains readable. It says **Plan ready for review** when the session needs the user and **Plan available** otherwise.
- **Review plan** opens the single central Review surface for that exact selected session and renders the artifact. It records a bounded return destination to Terminal or the originating Workflow; it never creates a document tab per file.
- **Request independent review** is available only for a live selected session. The user click is the explicit approval: Electron main calls a sidecar endpoint authenticated with its per-sidecar secret; the sidecar revalidates the stored path and writes one fixed review prompt plus Enter to that session's PTY.
- For review requests, the renderer provides only a session ID and cannot supply a path, command, or arbitrary terminal text. The terminal-link selection IPC is the narrow exception: it may pass the exact clicked path text with its session ID, and the sidecar remains responsible for all resolution and validation. The sidecar appends an event recording each user-approved handoff.

The proposed [reading position between Review and Changes](session-git-changes.md#proposed-reading-position-between-review-and-changes)
defines direct navigation back to the selected document and its visible
paragraph, including replacement and unavailable-document behavior.

## Prompt

The sidecar constructs one fixed prompt using the validated workspace-relative path. It asks the live session's agent to delegate the review to a subagent when possible, rather than reviewing its own plan — the same author reviewing their own spec defeats the point of an independent check — but falls back to letting the agent review it directly. This stays within the existing same-session PTY handoff rather than starting a second OrkWorks session, and stops short of mandating an independent reviewer (see Non-goals):

`Please review the plan or specification at <path>. Delegate this review to a subagent if you can; otherwise review it yourself. Check for missing requirements, risky assumptions, and unclear steps, then report the findings.`

## Non-goals

- A repo-wide review queue, task list, digest Peon, or background artifact watcher.
- Arbitrary terminal text injection, keyboard automation, command approval, or sending prompts without a user click.
- Automatically starting a second session or requiring an independent reviewer.

## Acceptance criteria

- [ ] A readable session plan/spec shows a Details card regardless of session attention state.
- [ ] Review plan opens the associated artifact in the single reusable central Review surface with an explicit return destination.
- [ ] A user can explicitly send the fixed review prompt to a live session; the prompt is submitted exactly once.
- [ ] Missing, absolute, non-Markdown, and workspace-escaping paths are rejected before any PTY input.
- [ ] The renderer never receives an artifact path or sends arbitrary terminal text.
- [ ] The user-approved handoff is recorded in the session event log.

## Branch document extension

Status: accepted, 2026-11-01. The owner approved the shared branch behavior,
two-step UI, latest ordering and additive storage/protocol design in the
originating conversation under
[#1230](https://github.com/Rambolarsen/orkworks/issues/1230). This extension
supersedes the single-session, single-document association/display rules above;
the existing reporting transports and user-approved review authority remain.

### Outcome and display

Replace the single session artifact with two independently available documents:
**1. Design / specification**, then **2. Implementation plan**. The Details
inspector groups both steps under a **Design & plan** disclosure, collapsed by
default. Its icon tile, padding, typography and chevron match Changes and Activity.
Expanding it shows both ordered steps in a compact document group, readable titles,
one available/missing state per document, branch/sharing context and expandable
source information. This display refinement was owner-approved on 2026-11-08
under [#1570](https://github.com/Rambolarsen/orkworks/issues/1570). Selecting a
step reads it in the existing single central Review surface with its existing
Terminal/Workflow return destination. Document order indicates sequence, never
approval, completion or permission to proceed. The underlying coding workflow
owns all approvals and gates. Retain the explicit fixed independent-review
action for the selected document and live session.

The approved [side preview design](../docs/superpowers/specs/2026-11-30-markdown-side-preview-design.md)
adds a separate **Preview beside terminal** action for an available step. It
reads the exact validated selection in the shared right inspector while the
selected terminal stays central at wide widths; the existing step action and
**Review plan** still open central Review. An eligible clicked terminal path
uses the same narrow explicit selection and revalidation contract, but opens
the inspector's Document mode rather than central Review. The clicked path
still pins its branch slot. The preview's **Open in Review** action promotes
that exact selection to central Review. Preview reads, refreshes, and closing
never request independent review or change approval state. The document API's
supported roots, containment, 1 MiB read limit, and revalidation remain in
force; this extension adds no arbitrary workspace-file read.
If the existing link-selection endpoint returns no opaque branch selection for
a validated legacy session association, retain its central Review behavior.
Do not present it as an exact side-preview target.

Default to the latest document of each kind on the branch. A branch may be
reused for several work items; OrkWorks does not infer a work-item hierarchy or
try to pair documents semantically. A new spec can temporarily appear with the
previous plan. Older/other documents remain accessible through Changes.

### Identity and durable association

Within one workspace owner, a document pair belongs to the canonical Git common
directory and full local branch ref, not to a session, branch display name or
worktree path alone. Sessions resolving to that key share selections and source
information. Use the validated explicit worktree binding before existing
harness/process/launch directory fallbacks. An unavailable explicit binding is
unavailable; never silently inspect a different root.

Resolve the branch from the current validated worktree on every enrichment
refresh, explicit full refresh, document read and action. Negotiated status-only
updates do not refresh Git/document information or establish its validity;
retain its separate freshness state and revalidate before every read/action.
The owner-approved [status/enrichment design](../docs/superpowers/specs/2026-11-18-session-status-enrichment-design.md)
defines scheduling, stale display, compatibility and recovery. Legacy clients
retain full-projection refresh semantics until they negotiate the capability.
Switching branches uses the new branch's pair without copying the old pair.
Detached HEAD has no shared branch key: retain a revalidated session-local
explicit/reported artifact, but do not invent a branch or share by commit ID.
Unborn branches may discover uncommitted documents. Independent workspace
instances retain their existing isolation; this change creates no cross-instance
writer, registry or global ownership service.

Store a version-1 additive branch record under the owning workspace's
`branch-documents/<sha256-key>.json`. The key hashes an unambiguous encoding of
the canonical common directory and full branch ref; the record also stores and
checks those identity fields. Each optional slot retains the anchored reference,
source, observation time and whether a user explicitly pinned it. Use atomic
replacement and a retained per-key lock under the workspace's single-writer
lease. Reject malformed/unknown-version records without overwriting them.
Preserve existing `SessionMetadata.planPath`; no destructive migration.

Retain a selected automatic document's establishing HEAD/object evidence. A
commit or advancing base does not erase a valid established branch association
when there is no newer candidate. Deletion, repository mismatch or rewritten
history that no longer supports that evidence invalidates the automatic
association; rediscover without copying it to another branch. Explicit pins
remain deliberate choices and are revalidated for readability and containment.

Explicit user selection pins the corresponding branch slot and survives restart
and later automatic discoveries. Missing pinned files display unavailable;
automatic discovery must not silently substitute a different document. A narrow
**Use latest** action clears that slot's pin. A terminal link remains an explicit
selection; agent/hook reports and terminal heuristics are automatic evidence,
not implicit pins. Share them only after binding to the originating repository
and branch at acceptance time; old session metadata cannot be reattributed to
whatever branch happens to be checked out later.

### Discovery and latest ordering

Supported Markdown roots remain `docs/superpowers/specs/`,
`docs/superpowers/plans/`, and `specs/`. Classify the first and third as
design/specification, the second as implementation plan. Exclude directory
indexes (`index.md`, `README.md`) from automatic discovery. Do not classify by
prose semantics, search the entire repository or create documents.

Agent/hook paths and existing conservative terminal signals remain discovery
inputs. Git additionally discovers eligible uncommitted regular files and
committed net changes against the branch's default base. Reuse Changes' local
base preference: origin/HEAD, then local main, then local master, excluding the
current branch. No fetch. No eligible base, ambiguous/missing merge base or
shallow/incomplete history makes committed discovery unavailable; it does not
authorize scanning all inherited documents. Uncommitted discovery and validated
explicit/reported paths may still work independently.

For automatic defaults, rank current uncommitted changes before committed
documents. Rank dirty/untracked candidates by filesystem modification time,
then deterministic relative-path order for ties. Among committed net branch
candidates, walk HEAD's first-parent history back to the unique merge base;
the nearest commit changing a candidate wins. Use history order rather than
author/committer clocks. A reverted/deleted path is not an openable candidate.
Agent reports do not permanently freeze an older automatic default; when the
same chosen path has stronger reporting evidence, retain that provenance.

Inspection is read-only and bounded: at most 10,000 visited file/tree/commit
entries, 500 distinct branch-local document candidates (committed net changes
and dirty/untracked documents combined), a five-second cooperative scan
budget, 1 MiB per document read and 4 MiB aggregate document reads per scan.
Unchanged inherited paths consume inspection entries and any bytes needed to
verify their content, but not candidate slots. Report limits or
unavailable inspection explicitly; an incomplete scan cannot claim a latest
winner or overwrite an established association. Failed scans still revalidate
saved selections independently, so a readable pin remains accessible. Exclude
nested repositories and Gitlinks from discovery and access; preserve Git's
literal-symlink checkout semantics. Cache results for at most five
seconds per worktree/branch/HEAD and invalidate on accepted reports/selections,
root/branch changes and workspace adoption. Discovery runs outside the global
terminal-input fence; revalidate workspace ownership and session location before
publishing prepared scan results, then revalidate before returning the projection.
A scan captured before a newer
publication cannot overwrite it. Automatic associations retain normalized
content-hash evidence as well as ancestry, so reverting a branch change cannot
keep an inherited document attached. Never hold runtime/workspace locks
through discovery. Reuse bounded Git-object and no-follow regular-file access;
never read symlinks, FIFOs, devices, source Git control files through ordinary
libgit2 filesystem readers, or execute external filters/drivers.

### Access, compatibility and recovery

Expose sanitized ordered slot summaries and shared-branch session context in
session projection. The sharing count includes only sessions with known active
or closed organization state resolving to the same repository and branch.
Archived sessions and unavailable organization state do not contribute to the
count; their readable document associations remain accessible. Show the count
as non-archived sessions when more than one shares the branch, and refresh it
on the next document enrichment after archive or restore.
Titles come from bounded document content or a sanitized
filename fallback. Do not return trusted filesystem paths to the renderer.
Keep `hasOpenablePlan` as the aggregate of readable slots for older consumers.

Extend authenticated content/review access with an optional closed
`design | implementation` kind. Electron validates it and retains the desktop
credential and workspace-generation fence; renderer supplies session ID, kind
and an optional opaque selection ID from the projected slot. This ID identifies
the owning repository/branch, displayed document and content without exposing
paths or granting authority. Availability changes invalidate cached reader bytes
and show an unavailable state, including when the last document disappears.
Content, review and pin-reset requests reject a changed selection rather than
silently acting on a newer document. Existing bodyless requests preserve their legacy
selection, otherwise default to implementation then design. Pin reset accepts
only session ID, kind and optional selection ID through that desktop boundary.
Revalidate workspace, effective root, branch, anchored repository containment,
regular Markdown type and read bounds for each read and review handoff.
Terminal-link selection returns its validated kind, opaque selection ID and
source branch label; retain these for the subsequent content/read handoff and
reader refresh scope. Its own same-branch
publication cannot cancel the explicit open, while session, workspace and branch
switches still invalidate it. Legacy clients may ignore the additive response.
For an unbound session's permitted sibling-worktree selection, resolve the exact
validated explicit selection by its opaque ID and use the document's branch for
admission while preserving the session's own location/runtime fences. Explicit
task-worktree bindings remain authoritative and reject sibling selections.
Polling the session's branch must not replace an explicitly opened sibling
document; actual session/workspace/location changes still invalidate the reader.
Historical bodyless paths use the same repository-boundary, literal-symlink and
no-follow Markdown validation without being limited to auto-discovery roots.
Recheck the shared slot under its lock before returning bytes. Pin reset retains
the validated workspace owner through mutation; stale legacy user-selected
references cannot block fresh reports into an unpinned current-branch slot.
Capture the runtime before document inspection; at input admission revalidate
that runtime, workspace and selected document. A resumed runtime cannot receive
a click made for its predecessor. Audit only acknowledged delivery.

Keep legacy string/anchored `planPath` records readable. A legacy reference
without recorded branch identity remains session-local until fresh explicit or
agent evidence establishes that identity. It may remain the compatibility
fallback, but must not seed another branch's shared record merely because a
session is now inspecting that branch. Preserve existing explicit-clear behavior
for legacy fallback. Failed storage publication leaves the prior branch record
intact. Dedicated document-report operations report that failure. A revisioned
metadata patch already committed must still acknowledge success and update live
bookkeeping; supplementary branch-publication failure is logged, while its
session-local reference remains available. Downgrading ignores additive branch records and retains
the original session metadata; no downgrade deletes user selections.

### Acceptance additions

- [ ] Design & plan starts collapsed; expanding it shows both ordered steps, including either independently missing.
- [ ] Same repository/branch sessions share documents, while equal branch names
  in different repositories and deliberate branch switches remain isolated.
- [ ] Committed documents appear after missed reports and after restart; inherited
  base documents are excluded from automatic discovery.
- [ ] Latest rules cover dirty/untracked files, committed history, branch reuse,
  reverted/deleted files, incomplete scans and clock-skewed commit timestamps.
- [ ] Explicit pins survive commit/restart and automatic discoveries; Use latest
  restores automatic choice for that slot only.
- [ ] Legacy metadata/requests remain supported without false cross-branch
  migration; unavailable bound roots and malformed storage fail honestly.
- [ ] Authenticated reads and fixed review requests support either kind, reject
  invalid kinds/paths, and fence stale session/workspace/document responses.
- [ ] No approval/completion state, Git mutation, workflow gate or work-item
  hierarchy is introduced.


## Branch document recovery amendment

Status: accepted, 2026-11-17. The owner approved draft PR
[#1847](https://github.com/Rambolarsen/orkworks/pull/1847) and explicitly
authorized implementation under [#1782](https://github.com/Rambolarsen/orkworks/issues/1782).
This adds only the confirmed recovery action below; ordinary reads and reports
retain the accepted rejection/preservation behavior above.

### Decision and scope

Offer **Reset saved document choices** for the selected branch when its saved
record is malformed or unsupported. Do not quarantine or replace records during
reads, polling, discovery or agent reports. Automatic recovery could silently
remove explicit pins, including valid choices written by a newer app version.
An explicit reset preserves the old bytes before replacing the branch record;
it does not attempt to repair or interpret unknown record contents.

The reset affects both design/specification and implementation slots for this
workspace's canonical repository and branch key, including their saved pins.
It affects every session sharing that key, never another branch, repository or
workspace owner. It never edits Markdown files, Git state, ordinary session
metadata, terminal input, review authority or workflow approvals. Existing
session-local legacy references remain compatible and cannot repopulate shared
pins without fresh explicit selection.

### Notice and confirmation

Show a plain-language notice in **Design & plan** explaining that saved document
choices could not be read and that resetting them can restore discovery. For an
unsupported version, explain that a newer app may understand the record. Keep
both document steps unavailable while the record cannot be trusted. Expose the
reset only when the exact bounded regular record can be safely read and
preserved; unreadable, oversized, linked or non-regular records instead show a
specific failure and **Try again**, without an unsafe reset fallback.

Confirmation names the branch and explains: saved choices and pins for both
steps will be cleared for all sessions sharing this branch; the previous record
will be preserved; the actual documents will remain unchanged. Cancel has no
side effects. Disable repeated submission while pending. Show failures in the
same disclosure, with an accessible alert; do not show success merely because
the request was sent. No raw storage paths or record contents reach the
renderer.

### Admission and preservation

Use the existing authenticated Electron-main-to-sidecar document boundary. The
renderer supplies only the selected session ID and an opaque recovery ID from
the displayed error projection. Neither a path nor a branch name from the
renderer selects storage. The recovery ID binds the owner/adoption generation,
validated session location, canonical repository/branch key and exact offending
record bytes; it identifies a snapshot and grants no independent authority.

On confirmation, revalidate that context and the record under the retained
per-key lock and workspace writer lease. Reject a changed, missing or now-valid
record, changed branch/worktree/session location, or replaced workspace rather
than resetting a different snapshot. Detached HEAD and unavailable authoritative
bindings have no shared-record reset. Bound all reads and perform preservation
I/O outside the global terminal-input fence, using retained ownership and final
admission checks before publication. The owning sidecar remains the sole
cooperating writer; this creates no cross-instance writer service or authority
for uncoordinated external edits.

Preserve the exact original bytes in a uniquely named, exclusively created
recovery file under the owning branch-document storage. Never replace an older
recovery copy or follow a link. Flush the copy and its containing directory
where supported before publishing a valid, empty version-1 record for the same
key through the durable atomic metadata writer. Do not remove the active record
first: failed preservation leaves it untouched, and interruption before
replacement leaves it available for another explicit attempt. Recovery copies
are excluded from record discovery and are not automatically expired by this
amendment; no automatic restore/import action is added.

At visible replacement, invalidate cached scans and prepared publications so
older in-flight work cannot reinstate cleared selections. An error after
replacement may mean the reset is already visible: report uncertainty, refresh
from storage and never blindly roll back or replay against a new record. A
retry requires the newly projected error and a fresh confirmation. Normal
bounded discovery and fresh reports may populate the empty record afterward;
if no eligible documents exist, show the ordinary missing-document states.

### Reporting and acceptance

A dedicated document report still returns an honest storage error. A revisioned
metadata patch that already committed still acknowledges success and retains
its session-local reference. When its supplementary branch report fails on the
bad record, the next ordinary session projection exposes the actionable record
notice above; a trace warning alone is insufficient. Do not claim the shared
association was saved or reinterpret patch success as reset approval.

Before runtime work, record the approved recovery decision in the branch
association ADR and outline implementation/verification at the affected
store, application boundary and inspector. This amendment grants no native
session-storage migration or general metadata cleanup authority.

- [ ] Malformed JSON, unsupported versions and identity-invalid records retain
  their exact bytes until a confirmed, snapshot-matched reset preserves them.
- [ ] Cancel, stale recovery IDs, branch/worktree/workspace changes, unauthenticated
  requests and unsafe/unreadable records cause no reset or cross-key mutation.
- [ ] Preservation failure, pre-replacement interruption and post-replacement
  sync failure have distinct tested outcomes; an existing recovery copy is
  never overwritten and no acknowledged reset lacks a durable preserved copy.
- [ ] A confirmed reset clears both shared slots/pins, leaves Markdown and
  session metadata unchanged, invalidates stale prepared scans and survives
  restart before normal discovery restores eligible documents.
- [ ] The notice, confirmation, pending/error states and retry work for both
  document steps; raw paths and record contents never enter the renderer.
- [ ] A failed supplementary report remains visible through the branch notice
  without changing a committed metadata patch's successful acknowledgement.

## Proposed Claude saved review attribution

Status: proposed for owner review. [#2505](https://github.com/Rambolarsen/orkworks/issues/2505)
tracks the source and fixture evidence for this extension. The
[saved-read receipt](../docs/validation/claude-saved-review-evidence.md) shows
which IDs the pinned SDK returned and where attribution remained ambiguous.

The existing user-approved handoff sends a fixed prompt to the selected live
session. Both `plan_review_requested` producers record delivery. The proposal
adds evidence requirements for displaying a completed Claude subagent report
in the existing Review surface. The current review action, prompt, and
direct-review fallback retain their existing behavior.

The separate [structured Claude review direction](../docs/superpowers/specs/2026-12-01-claude-structured-review-design.md#scoped-owner-acceptance--2026-12-10)
(#2570) was accepted by the owner on 2026-12-10 for qualification: a separately
approved immutable snapshot in a fresh restricted native review session.
Native request, input, completion and saved-read evidence, qualified
permissions, retention and concrete integration remain gated; no existing
terminal handoff behavior or authority is changed. The separate #2550
legacy-handoff producer proposal retains its own review boundary.

### Required provenance

A future implementation may attribute a saved report only when trusted
evidence joins all three stages of one request.

| Stage | Required binding |
| --- | --- |
| Approved request | Identify the single user-authorized handoff, the selected OrkWorks session, the validated workspace and worktree, and the exact associated document revision. Bind the approved bytes through a content digest and keep separate request identities for repeated approvals of the same bytes. A delivery audit event alone cannot establish this binding. |
| Actual reviewer input and invocation | Verify that the review used those exact document bytes. A digest captured at dispatch without evidence of what the reviewer read leaves this unresolved. Bind the specific handoff to the exact native parent session and turn, then to the Agent tool invocation that performed this review. Require an owner-observed identity at each join. The path, prompt text, turn order, title and timestamps may aid inspection but supply no identity proof. |
| Saved completion | Require the successful result of that exact parent tool invocation and decisive evidence of one corresponding completed child output. Bind the child identity and the report's output boundary to that invocation, including across re-reads and resume. Child enumeration, nonempty assistant text or companion metadata alone do not establish completion. |

Verify the selected worktree independently. The SDK directory option can read
saved sessions from linked worktrees, so a successful lookup cannot establish
that earlier work belonged to the selected worktree. Resolve every read from the
authorized request and verified native identity. Return unavailable when a
required identity or fact is missing, contradicted, or ambiguous.

### Outcomes and review boundary

Display only the bounded report or excerpt with its approved revision and
native provenance when the complete join is proven. Do not attach an earlier
revision's report to a changed document. A failed or interrupted invocation,
an incomplete child, competing children, or a resume that obscures historical
invocation IDs leaves the completed report unavailable. Do not retry, launch
or resume a session to fill a gap. Retain only the minimum local provenance
and supported excerpt. Raw transcripts, credentials and tool payloads stay
outside the report evidence.

Approve these evidence requirements before selecting a producer, record shape
or storage and retention design. A later plan must demonstrate how it proves
actual reviewer input, handoff-to-invocation identity and completion with the
authorized saved-read path. This proposal does not qualify an installed
runtime or authorize implementation.

- [ ] A positive fixture proves the complete join from an explicit approval of
  known bytes, through the selected-worktree parent turn and tool invocation, to
  one completed child report. For two revisions at the same path and for two
  approvals of the same bytes, prove distinct handoffs and their own reports.
  Swapping the reports between those handoffs is unavailable.
- [ ] A file edited between approval and reviewer input yields no report for
  the earlier approval unless the earlier bytes are proven as the actual input.
- [ ] Wrong-worktree, unrelated-turn and ambiguous-invocation results remain
  unavailable even when their plan path or text matches.
- [ ] Missing, failed, interrupted and duplicate-child cases yield no report
  without a unique successful invocation and completed output.
- [ ] A later resume preserves historical attribution when trusted original
  invocation and output evidence still resolves the completed report. If a
  re-read collapses invocation IDs or obscures where the earlier output ended,
  attribution is unavailable unless trusted original evidence resolves it.
- [ ] A legacy delivery event alone preserves the handoff audit and yields no
  attributed saved review.


## Antigravity CLI native artifact preview

Status: read-only UX/access contract accepted by the owner on 2026-12-06
under draft PR [#3060](https://github.com/Rambolarsen/orkworks/pull/3060).
Root-source qualification, concrete producer design and runtime activation
remain gated; no runtime implementation is authorized by this acceptance.
[#3043](https://github.com/Rambolarsen/orkworks/issues/3043) tracks the
owner's missing native design document. The
[host evidence](../docs/validation/antigravity-artifact-evidence.md) records
the observed pair and an important later identity mismatch. This extension
does not supersede branch-shared documents or extend their file roots.

### User outcome and source selection

Within the selected live Antigravity CLI session's **Design & plan**
disclosure, show a separate **Antigravity artifacts · This session** group.
Load the group on demand while inspecting that session, not by enumerating
artifacts for every session or as background discovery. List eligible native
user-facing Markdown artifacts with sanitized filenames, independent of
whether Git branch documents are missing or present. Selecting an item is
the explicit request to preview that exact native artifact beside the terminal;
allow promotion to the existing central read-only Review surface. Do not
classify artifacts as design or implementation from filename, summary,
feedback flag, or prose. The observed native format does not carry a
qualified kind. The existing ordered branch slots and their pins, shared
counts, Use latest, reset, terminal link and workspace review behavior remain
unchanged. A native selection never becomes a branch slot or `planPath`.

An unavailable native source, unsupported version/platform, ambiguous root,
empty qualified list, or stale item gets an appropriate notice. Suggest the
CLI's own artifact panel when OrkWorks cannot verify an artifact; never send
the command on the user's behalf. No native independent-review request,
feedback submission, approval, execution, permission, attention, identity,
or Git/worktree mutation follows from reading. No new general-purpose file
browser, home-directory link handling, transcript reader, or artifact
write/copy/retention service. Existing terminal-link support remains scoped to
its accepted workspace paths in this increment.

### Admission: exact selected live root

Require a qualified root-confirmation source for the built-in Antigravity CLI
on a specifically qualified version/host profile. Before inspection, the
sidecar must independently establish the exact top-level conversation UUID
for the selected OrkWorks session and current runtime generation. Bind the
proof to the workspace owner/adoption and reported native artifact directory;
the directory must agree with the fixed native CLI data-root derivation.
An authenticated current-generation hook ID or `resume.harnessSessionId`
alone is insufficient: current evidence shows identity replacement with no
retained old UUID, and documented hooks name the active conversation, not a
qualified root. Do not infer ownership from cwd/workspace match, first event,
confidence, timestamps, label, terminal text, file existence, or a private
path reported by an agent. Child/peer proof must fail even with the same
workspace and inherited environment. A qualified source must prove root
membership rather than merely relabel a mutable captured value.

Use run-local, revocable proof only for this initial live preview. No
durable receipt or change to resume identity semantics is authorized by this
proposal. Exact resume is eligible only when that new runtime independently
re-establishes its root; ambiguous resumes, ended/archived sessions,
unsupported custom executable overrides, and sessions with missing root
proof are unavailable. Reset or root change revokes prior selections until
fresh qualified evidence arrives. Worktree switches within an already
verified native root do not convert its artifacts to Git-scoped documents.
Revalidate selected session, owner, generation and root proof before and after
every list/read. Never launch or resume a tool to obtain missing proof.

Source qualification and owner approval of its concrete producer/authority
contract precede implementation. Do not use broad capture, mutate existing
resume or attention data, or add a new persisted identity scheme merely to
make this feature work.

### Native namespace and read admission

Derive the only supported root from the sidecar's trusted OS user-home
resolution: `.gemini/antigravity-cli/brain/<canonical-uuid>/`. Do not accept
home/root overrides, paths from renderer requests, environment from the
selected PTY, neighboring native conversations, or compatibility roots from
the Antigravity IDE/App. The qualified native artifact-directory field is
corroboration, not a filesystem selector. UUID and filenames are validated
single components; reject path separators, dot components, control characters,
ambiguous encodings, and unsafe platform aliases. Do not recursively descend
or enumerate the parent brain directory. Exclude all hidden/system/generated,
upload, scratch, and other child directories and non-Markdown leaves.

The initial eligible format is a top-level regular `.md` file with the exact
adjacent regular `<name>.md.metadata.json` record verified as a user-facing
artifact in a qualified native version. Require a bounded valid JSON record,
boolean `userFacing: true`, and a qualified record shape; reject unexpected,
ambiguous or malformed evidence rather than guessing. Other fields,
including `requestFeedback`, are not authority and do not reach the renderer.
If a platform cannot safely qualify this format, show unavailable. Do not
use arbitrary content, titles, or other metadata to widen eligibility.

Retain the trusted home anchor and verified directory identities. Use
handle-relative, no-follow, regular-file opens and final identity checks on
each supported platform: reject symlinked or reparse descendants, nested
escapes, linked or non-regular leaves (including hard links or unverifiable
link counts), and replaced roots or files. Do not canonicalize a user path
and then open it by unchecked name. Use existing anchored-read primitives
where their platform qualification covers this boundary; extend only with
separately reviewed defensive checks. No external Git filters, process calls,
or read of native log/transcript storage.

List only bounded directory entry names and adjacent metadata, not Markdown
bodies: at most 128 immediate entries, 32 eligible pairs, 16 KiB per metadata
record, 256 KiB total metadata reads, two seconds cooperative operation budget.
Return a limit notice rather than a partial authoritative list. A selected
Markdown read is bounded to 1 MiB UTF-8 from the exact file; enforce the same
operation deadline, size and stable identity before returning. No automatic
body caching or background artifact reading; an explicit refresh may reread
the exact current selected item, not another document. Reject changed
metadata/file identity or root proof during read. The read returns an immutable
snapshot of those exact bytes, with content digest; a later explicit refresh
must obtain a fresh selection for a changed item. Close/clear a stale reader
on session, generation or owner change; never show it as another session's
document.

### Read-only application contract

Use the existing authenticated Electron-main/sidecar boundary, but keep
native list and content operations distinct from Git document selection and
review actions. Renderer list requests select only the OrkWorks session;
content requests also specify an opaque selection ID obtained from its
qualified list. No path, root UUID, branch, or native file name is accepted
from the renderer as a selector. Return sanitized display filename and
opaque ID, or bounded Markdown only after explicit selection. Bind the
selection to the owner/adoption, session and runtime generation, exact
verified conversation/root directory identity, eligible file name, metadata
digest and file identity/stamp. Treat the ID as a snapshot selector, not an
authorization grant; all read-admission checks still apply. Perform bounded
native I/O outside the global projection and terminal-input fences, with a
final owner/generation admission check before publishing results. A changed
list selection requires a new explicit selection. Keep the Markdown renderer's
existing safe rendering and external-link restrictions; relative native
links cannot authorize additional local reads. Never disclose raw native
paths, metadata text, native conversation IDs, transcripts or credentials.
No native document content enters Peon, Taskmaster, provider dispatch,
session storage or Git document records.

### Conditional delivery and verification

1. **Qualification, not activation.** Record the version-pinned owner/root
   evidence described in the validation receipt; an owner-started bounded
   native fixture must distinguish root, child, peer, reset, and resumed
   identities, and establish the artifact shape against the native panel.
   If no root-authoritative signal is qualified, stop with unavailable.
2. **Design approval.** This read-only UX/access contract is approved.
   With the owner, separately approve the concrete root proof producer,
   release/rollback and platform qualification. Record that decision in the
   applicable ADR, plan the
   exact Rust owner, typed authenticated endpoints, Electron IPC boundary and
   selected-inspector integration. No executable implementation plan is
   authorized until the root source is resolved. Risk review: known
   cross-component interfaces/dependencies (3), shared reader/inspector
   blast radius (3), no new durable state (1), disable/revert rollback (1),
   root provenance and host support unresolved (Unknown); score incomplete.
3. **Source implementation after approval.** Test first using synthetic exact
   root/child/peer fixtures, bounded no-follow local reader and selected-row
   generation/adoption gates. Use a dedicated native artifact read boundary,
   no changes to branch store or generic plan resolver. Exercise authenticated
   list/read through Electron main and the actual preview/Review surfaces;
   leave native activation disabled where source or platform evidence is
   missing.
4. **Qualification and activation.** Verify an owner-started selected live
   conversation with native design and plan, including unchanged branch and
   a missing Git spec; cross-check native panel membership, manual preview,
   stale reader clearing, and no terminal/approval/dispatch effects.
   Complete repo verification, current diff review, CI and owner-approved
   activation. Source and installed product evidence remain distinct.

Conditional plan review: **Investigate**. The observed identity mismatch and
absence of qualified root authority are material blockers. The list/read
scope, ownership, bounds, failure handling, and UI acceptance checks are
defined; root producer and platform qualification are still missing. Review
and approve those decisions before the executable implementation plan.

### Acceptance criteria

- [ ] Approved root proof distinguishes selected top-level native conversation
  from child, peer, delayed, replaced, reset, and ambiguous-resume identities;
  current hook confidence or a printed native path alone cannot open a file.
- [ ] A known eligible pair in the verified live root appears separately, and
  explicit selection opens the exact bounded Markdown without changing Git
  branch, branch slots, pins, resume, attention, or other sessions.
- [ ] Missing or unsupported/malformed metadata, links/escapes, foreign homes
  or conversations, non-regular/oversized data, exhausted bounds, stale IDs or
  owner/runtime changes reject safely. No unauthorized body reads, partial
  authoritative list, paths, transcripts or secrets are exposed.
- [ ] Native preview has no independent-review, pin, reset, execution or
  feedback authority; branch and legacy workspace document behavior is
  unchanged. Empty/unsupported/ended states are honest and never trigger a
  native process. A tested disable/rollback returns to existing behavior.
- [ ] Evidence gates [#1996](https://github.com/Rambolarsen/orkworks/issues/1996)
  and [#1347](https://github.com/Rambolarsen/orkworks/issues/1347) remain
  independent; this proposal does not change those integration or worktree
  location authorities.
