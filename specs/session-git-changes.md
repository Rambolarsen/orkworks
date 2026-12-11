# Selected-session Git changes

Status: accepted by the owner on 2026-10-24; implementation in progress.
Tracking: [#96](https://github.com/Rambolarsen/orkworks/issues/96).

## Outcome and authority

Inspect the selected session's current worktree and committed branch changes
in the main window while its terminal keeps running. The owner requested both comparisons and an
obvious distinction between them on 2026-10-24. The owner approved the concrete design and linked scoped implementation plan
in the PR #1003 conversation.

This is read-only observation. It never stages, discards, edits, commits, fetches,
merges, approves work, acknowledges attention, or requests independent review.
Changes belong to a worktree/branch; they are not attributed to a session or
assignment. Sessions sharing a worktree see the same source changes. This
increment does not consume Taskmaster result/evaluation records.

## Entry and shared panel

Add a reachable **Review changes** button beside the Git facts in Details,
independent of attention tone, dirty state and changed-file count. It works for
live or historical sessions when their current registered directory is available.
Missing Git context shows a disabled button and an explanatory reason. Revalidate
on open: old metadata is not evidence that a directory still exists.

The owner approved the main-window redesign on 2026-10-31 and authorized
implementation under [#1207](https://github.com/Rambolarsen/orkworks/issues/1207).
[ADR 0101](../docs/adr/0101-main-window-git-changes.md) supersedes the original
inspector-only presentation. Changes uses the central utility host, retaining
the existing Sessions sidebar. No new terminal, shell tabs, movable panels or
persisted navigation fields. Selecting a session explicitly leaves Changes for
that session's Terminal. Opening Changes leaves document Review; Review remains
independently reachable through its existing entry.

The shared content header identifies the selected session and provides **Terminal**
to return from Changes; Changes has no separate terminal-return button.
Keep **Review changes** in Details and add a central toolbar Changes entry.
Closing or focus-scoped Escape returns focus to the selected Terminal without
changing attention or sending input. Opening focuses the Changes heading. A
later explicit open starts in Uncommitted. A compact comparison toolbar sits
above a filterable file list beside the diff; both reading regions scroll
independently. At narrow content widths the bounded file list stacks above the
diff. Controls wrap at zoom. Long paths wrap in file rows and remain available
in the selected-file header. Comparison details disclose full paths, source,
baseline and abbreviated OIDs; capture time, branch and partial/error status
remain visible without expanding details.

Unified and split diffs show line numbers, addition/deletion signs and colors,
and basic syntax coloring for common code tokens. Split mode aligns replacement
blocks and leaves empty cells for unmatched lines; hunk headers, patch metadata
and no-newline markers retain their meaning. Render code as escaped React text,
never HTML. Render an initial batch of 1,000 display rows for large patches,
disclose the displayed/total row count and let the user reveal the next 1,000.
This display batching does not alter captured file or comparison totals.
Unsupported/binary/conflict notices remain explicit.

Illustrative wide-window content (the terminal runtime remains alive):

```text
Shared header · selected session            Terminal
Changes
feature

Comparison: [Uncommitted changes v]
HEAD → working tree · staged, unstaged, new files
Updated 14:32:08                           Refresh
Comparison details (collapsed)
2 files · +12 −3              src/App.tsx          Unified / Split
Filter files                 @@ ... @@
  Modified  src/App.tsx       - old line
  New       src/changes.ts   + new line
```

Selecting Branch changes replaces the baseline line with, for example,
`merge-base(main, feature) → feature HEAD · committed only`, plus a Base branch
selector and abbreviated commit IDs. The comparison selector is a labeled native
select, not shell navigation. Use words, status names and +/- prefixes alongside
color. File buttons expose selection, full accessible names and rename paths;
retain visible focus, keyboard access, selectable code and screen-reader labels.
At 200% zoom and narrow widths, controls wrap and the shell provides its normal
explicit return path. No navigation keystroke reaches the PTY.

## Proposed reading position between Review and Changes

Proposal for [#1897](https://github.com/Rambolarsen/orkworks/issues/1897).

A reviewer can follow a paragraph in the pinned implementation plan to a file
in the branch patch, read a hunk, then switch back to check the wording. The
existing **Review** and **Changes** toolbar buttons carry the reading position
only on direct switches between these two central views. Both controls remain
reachable by keyboard at narrow widths. Opening either destination for the
first time uses its ordinary default. In particular, Changes opens in
Uncommitted until the reviewer chooses Branch changes and a base.

Keep at most one pair of reading positions in renderer memory for the current
workspace generation, selected session, effective worktree and branch. Leaving
the pair for Terminal or another destination, selecting a session (including
the same one), or replacing the workspace ends the round trip. A subsequent
open follows the ordinary fresh-open rules. Escape and explicit return controls
keep their existing destinations. Navigation uses the existing read operations.

| Returning to | What to restore after a fresh read |
| --- | --- |
| Review | Reopen the same document kind. Match its current selection and content identity before returning to the visible Markdown block. When only the legacy session document exists, use its validated session association and content identity. |
| Changes | Restore the comparison and exact base if still available. Match the current worktree, branch, comparison endpoints, selected file (including rename identity) and displayed patch content before restoring the hunk. Restore the file filter, diff layout and revealed rows needed to reach it. A fresh capture supplies its own snapshot and file IDs. |

Keep the heading keyboard-focused and the reading region positioned at the
saved block or diff row. Tab navigation must reach the reading region. Use a
content-relative location so wrapping after resize or zoom still reveals the
same passage. Revalidate on every return, including uncommitted patches that
can change while HEAD stays fixed. Give precedence to a newer navigation
request when reads finish out of order.

If the selected document was replaced, show the current document of that kind
from the start. If missing, show its unavailable state. If the comparison
still exists but the patch changed, keep the file selected when possible and
start at its first hunk. A missing file returns to the file list. A missing
base requires a new base selection. Announce the reason for each reset through
a visible status message. A branch or effective worktree change discards both
positions and explains the reset when the reviewer next switches within the
pair. A read failure exposes the ordinary error and retry path.

### Keyboard acceptance scenario

1. With a pinned multi-paragraph plan and two committed changed files, open
   Review and scroll to a requirement several paragraphs down.
2. Tab to Changes and press Enter. Choose Branch changes and a base, open the
   second file and scroll to a later hunk. Switch to Review, then back to
   Changes. Check the same requirement, comparison, file and hunk are visible.
3. Repeat in a narrow window. Exercise a hunk beyond the first 1,000 displayed
   rows and a resize between visits. Verify focus and that navigation sends
   zero input to the running terminal.
4. Replace the plan, modify an uncommitted patch without moving HEAD, and
   switch branches in separate runs. Verify fresh content and the reason for
   each reset. End the round trip via Terminal and verify a fresh Changes open
   starts in Uncommitted.

## Two distinct comparisons

| Choice | Baseline and target | Included |
| --- | --- | --- |
| Uncommitted changes (default) | HEAD tree → worktree with index | Combined net staged/unstaged changes, plus non-ignored untracked files |
| Branch changes | merge-base(selected base, HEAD) tree → HEAD tree | Committed net branch changes only; excludes index/worktree/untracked changes |

Uncommitted uses an empty tree before the first commit, matching the existing
[MVP Git totals](orkworks-mvp.md). Reverted staged changes can therefore produce
no net patch even when status reports a dirty index. Explain this empty state
as **No net uncommitted changes against HEAD**; do not force status counts to
match the net comparison. Branch changes says **No committed branch changes
since the merge base** for a genuinely empty result. No branch history exists
before the first commit; Branch changes is unavailable with that explanation.

Default the base to the locally recorded remote default branch (origin/HEAD),
then local main, then local master, choosing only an existing commit ref different
from HEAD's branch. Never default to the feature branch's tracking upstream.
With no eligible default, require selection rather than guessing. The selector
lists existing local and remote-tracking commit refs (bounded to 500, with an
explicit limit notice); no free-form revision expressions or network access.
An explicit choice may be the current branch, resulting in an honestly empty
comparison. Base selection is in-memory for the open panel only. Missing refs,
missing objects/shallow history, no common ancestor and multiple best merge
bases show an unavailable comparison with a reason, never an empty diff or a
fallback to two-tip comparison. Detached HEAD is labeled with its commit ID and
can still compare against a selected base. Local remote-tracking refs may be
old; say **Local refs; no fetch performed** beside the base selector.

### Single-commit inspection inside Branch changes

Tracking: [#1900](https://github.com/Rambolarsen/orkworks/issues/1900).

While **Branch changes** is selected with an eligible `baseRef`, Changes also
offers a labeled **Commit** selector beside **Base branch** defaulting to
**All branch changes** (`merge-base(selected base, HEAD) → HEAD`). The sidecar
enumerates local commits reachable from `HEAD` and excluded by the unique
`merge-base(selected base, HEAD)` in topological reverse-chronological order,
capped at **100 commits** within the existing 5-second cooperative budget. Each
entry exposes its full OID, 8-character abbreviated OID, sanitized single-line
subject (at most 200 Unicode scalar values), commit kind (`ordinary`, `merge`,
or `root`), parent count, and baseline OID. When the list reaches 100 commits
with additional commits remaining, the UI discloses that the commit list is
limited to 100 commits.

Selecting a commit inspects only that commit's committed tree — uncommitted
staged, unstaged, and untracked edits are never included:

| Commit kind | Parent count | Baseline → target | Disclosed baseline |
| --- | --- | --- | --- |
| Ordinary | `1` | `parent[0]` tree → commit tree | `<short(parent)> → <short(commit)> · single commit · committed only` |
| Merge | `≥ 2` | `parent[0]` tree → commit tree (first-parent diff) | `first parent <short(parent0)> → <short(commit)> · merge commit (<N> parents, first-parent diff) · committed only` |
| Root | `0` | empty tree → commit tree | `empty tree → <short(commit)> · root commit · committed only` |

The renderer passes the chosen commit via the existing authenticated capture
route (`GET /sessions/:id/git-changes?comparison=branch&baseRef=...&commitOid=<40-hex-oid>`).
Both Electron main and the sidecar reject non-40-hex commit IDs and requests
supplying `commitOid` outside Branch changes. The sidecar verifies that the
requested `commitOid` belongs to the current bounded `merge-base..HEAD` commit
list before computing the diff; commits outside the current comparison (including
after a branch switch or rebase) return an unavailable/refresh error rather than
exposing an arbitrary revision API.

Single-commit inspection reuses the existing filterable file list and
Unified/Split diff viewer. The renderer keys capture and patch state by
`comparison:baseRef:commitOid`, clearing prior results synchronously on every
commit, base, comparison, or branch change and ignoring stale out-of-order
responses so a previous commit's patch is never displayed under a new commit's
heading. Switching branches or base refs resets the commit selector to
**All branch changes**. An empty commit comparison (for example an empty commit
or zero-delta merge) reports **No committed file changes in this commit**.

Uncommitted comparisons honor stage-zero index modes when filesystem executable
bits or native symlinks are disabled. Intentionally unmaterialized skip-worktree
entries use index content, preserving staged differences. Built-in CRLF cleaning
honors text/eol attributes and core.autocrlf, including bounded large-file equality;
external filters remain disabled. Attribute and ignore evaluation uses private
bounded copies, never ordinary opens of source control files. Each source control
file is capped at 1 MiB and each control traversal/index copy set at 4 MiB.

Both views support additions, deletions, modifications, type/mode changes,
renames (old → new), binary notices and submodule commit-ID changes. Detect
renames before line totals; pure renames show zero added/deleted lines. Binary
files contribute file counts, no text line totals. Unmerged entries are labeled
**Conflict; patch unavailable** and are not silently presented as resolved.
Do not recurse into submodules; their own registered sessions can inspect them.
Symlinks show the link target text as Git content without following the link.
Non-UTF-8 path/content, unreadable files and oversized files have explicit
unsupported/unavailable notices rather than misleading text. Ignored untracked
files are excluded; tracked files remain eligible regardless of ignore rules.

## Retrieval and bounded authority

Keep privileged retrieval in Rust using the existing git2 dependency, with
thin handlers and the existing Electron-main → authenticated sidecar transport
pattern used for plan content. Credentials stay in Electron main, never in the
renderer. Extend the narrow preload API with Changes-specific methods and keep
independent corresponding Electron/renderer types. No arbitrary command,
filesystem path, blob-ID or arbitrary revision API is exposed.

Additive read API:

- `GET /sessions/:id/git-changes?comparison=uncommitted|branch&baseRef=...`
  resolves the registered session through the sidecar's current effective-CWD
  precedence, validates it in the current workspace, and creates a bounded
  immutable in-memory inspection snapshot. baseRef is an exact enumerated ref.
- `GET /sessions/:id/git-changes/:snapshotId/files/:fileId` returns only the
  already captured patch/notice for an opaque file ID in that snapshot.
- `GET /sessions/:id/git-change-bases` returns bounded eligible refs and the
  proposed default for the same resolved subject.

All routes require the same Electron-owned desktop credential as plan-content;
missing credentials fail closed. Bind every snapshot to workspace generation,
exact session ID, canonical worktree root, comparison, base ref/OID, HEAD OID,
capture time and a random opaque snapshot ID. The renderer sends session IDs,
comparison and eligible ref names, never a trusted filesystem root. Revalidate
current workspace/session/effective root on every request, including patch reads;
a removed session or changed root invalidates the snapshot. An expired/mismatched
snapshot returns a typed refresh-required error, never another file's contents.

Only include Git delta paths. Validate both rename sides; reject absolute,
traversing, administrative .git paths and filesystem escapes. Read worktree
regular files through a no-follow, containment-checked path walk so ancestor or
leaf symlink replacement cannot escape the root. Read committed blobs through
Git objects and symlinks as link text; never follow them. Do not read untracked
directories through symlinks, device files, FIFOs or sockets. Disable external
Git drivers, textconv and filters; no shell commands or external processes.
Revalidate root and HEAD/base IDs after capture; if they changed, discard the
capture and ask for Refresh. Worktree reads are best-effort over a capture
interval, not an atomic filesystem snapshot; make that limitation visible.

Capture limits: 500 displayed file entries, 10,000 visited candidates, 1 MiB
per text input, 256 KiB rendered patch per file, 4 MiB aggregate captured text,
64 KiB displayed line length, and 5 seconds cooperative capture budget. Unchanged large tracked files may
be checked by streaming Git-blob hashing in 64 KiB chunks, capped at 64 MiB
aggregate I/O within that same time budget; their text is never buffered for
display. Identical committed tree entries are skipped without reading blobs. Abort
traversal/output on limits and return an explicit partial/limit notice; report
unknown totals when the whole comparison was not inspected. Never say clean
for a partial result. Keep at most two snapshots and 8 MiB text per sidecar,
expire after five minutes and clear on workspace shutdown. A single blocking
worker admits one capture at a time; further requests get a retryable busy
state, with cooperative checks during enumeration/diff callbacks. The time
budget is not a claim of hard preemption inside a library call. Failure to
implement bounded, no-follow access is a blocker, not permission to weaken it.

## Explicit extended Uncommitted inspection

Owner approval on 2026-12-11 covers [#2989](https://github.com/Rambolarsen/orkworks/issues/2989)
and the [reviewed design and native Phase A evidence](../docs/superpowers/specs/2026-12-11-explicit-extended-git-inspection-design.md).
The owner accepted the measured directory-custody and single-worker
occupancy cost for this explicit action. [ADR 0135](../docs/adr/0135-explicit-extended-git-inspection.md)
adds the operation-scoped protocol to ADR 0091 without changing the
existing read authority. Implementation is authorized; activation
requires a separate owner decision after actual desktop/sidecar native
qualification.

Ordinary open, comparison/base selection and Refresh retain the
five-second cooperative capture, as do Branch changes and selected
commit inspection. Only a current eligible typed **Uncommitted** time
stop with established exact subject and baseline identity offers
**Inspect longer (60-second budget)**. An unrelated input, output,
candidate or other non-time limit is not eligibility; a missing identity
requires ordinary Refresh. Sidecar-advertised capability is required
(initially qualified Windows only); absence or an older backend hides
the action. No automatic retry, periodic capture or background warming.

The action starts a fresh capture of the exact validated subject, not
a continuation or union of earlier partial results. Disclose the longer
slot occupancy and possible directory-rename delay. Show elapsed time
without a percentage, **Cancel inspection**, and a distinct cancelling
state until native work and cleanup actually finish. Show start and
finish times. Completion/partial describes its own interval, not an
atomic snapshot. Failure or cancellation may keep an older matching
result labelled with its capture time; invalidation clears it. Partial
or unavailable is never clean. Preserve terminal continuity and existing
focus/reading-position rules.

The narrow additive authenticated API is:

- `POST /sessions/:id/git-changes/extended`: one opaque eligibility
  receipt in the body; reserve the shared slot, consume the receipt,
  record one admission clock and register the operation atomically,
  then return 202 with a server-generated opaque operation ID. Busy
  consumes nothing. No duration, path, revision or object-ID parameter.
- `GET /sessions/:id/git-changes/extended/:operationId`: bounded
  operation status and elapsed time; successful terminal status
  references the published ordinary snapshot and returns its bounded
  captured list. Observation initiates no new content scan.
- `DELETE /sessions/:id/git-changes/extended/:operationId`: idempotently
  request cooperative cancellation of the matching operation, returning
  actual state; no repository or snapshot deletion.

One receipt at most, expiring within five minutes, replaced by the next
admitted ordinary capture and cleared on known owner invalidation. It
binds workspace generation, registered session incarnation, effective
worktree authority/source, canonical root and exact symbolic branch/ref or
detached/unborn and HEAD identity. Matching only a display label or OID
is insufficient. Reserve using bounded current in-memory identity
checks; the admitted worker performs the sole native preflight after
admission. It cannot retarget on change. IDs and receipts convey no
independent filesystem authority. Missing/foreign/stale operations are
explicitly unavailable. Exact ordinary patch-read revalidation remains.

Extended inspection shares the single stable process-wide slot; no
queue. Its one 60-second monotonic cooperative budget starts before
blocking dispatch and includes subject resolution, setup, reads, render,
final identity validation and publication disposition. Preserve all
existing non-time limits and source authority. Cancellation, time or
invalidation stops further source traversal at cooperative boundaries;
blocked native calls are not preempted. Time can finalize already
captured material with bounded final identity checks as explicit partial
or unavailable, never complete after expiry. Cancellation/invalidation
winning before publication inserts no new snapshot; cancellation after
valid publication reports the actual terminal outcome. The slot remains
occupied until native and scratch cleanup, including across workspace
adoption/cache invalidation. Final native identity checks run outside
the owner fence; publication atomically verifies the matching operation,
owner generation/binding witness and cancellation under the shared
invalidation fence. Known A-to-B-to-A binding changes invalidate even
when paths match again; unrelated attention and ordinary worktree edits
do not. Externally changed-and-restored refs between checks are not
promised detectable. Managed-worktree removal is a known owner
transition: retain its invalidation guard through actual off-lock
mutations and supervised process cleanup, including caller cancellation.
New inspection admission can report busy during that transition. An
unconfirmed cleanup makes the matching root unavailable; fail closed
if multiple unresolved roots exceed the bounded witness state. No
native cleanup, removal authority or cancellation policy is changed.

The current panel observes around once per second with at most one
request in flight. Ten-second monotonic observation lease from admission
or last valid observation bounds abandonment, including lost start
response. Renew only an exact still-active unexpired operation; no
revival or absolute deadline extension. Leaving Changes, selecting
another comparison/session/workspace or losing transport requests
cancel if the operation ID is known and fences late responses; lease
expiry is the fallback. Owner invalidation also requests stop. One
active operation and at most one terminal record, expiring within
five minutes or replacement/invalidation. The terminal record references
the ordinary two-snapshot/8 MiB store rather than copying patches;
eviction requires Refresh. Keep normal Taskmaster analysis trigger
unchanged; extended inspection never triggers another analysis.

Before activation, qualify exact authenticated sidecar and desktop
lifecycle, including old-backend compatibility, busy and cancellation
races, lease expiry, scope/identity/receipt invalidation, truthful
outcomes and focus/terminal continuity. Repeat the native known-result
and editing-interference checks in both build profiles and both
representative fixture sizes/layouts. Source support does not establish
published-install availability.

## Identity, freshness and lifecycle

Use request generations in the renderer. Clear old results synchronously when
session/workspace/comparison/base changes, and ignore stale list, base or patch
responses including stale errors. A later explicit open resets
comparison/base/file state and loads fresh for the selected session.
Workspace switches close Changes and clear its data. Explicit session selection
closes Changes and returns to Terminal. Switching comparison/base
keeps focus on its selector; successful Refresh retains selected file and scroll
only if the file identity remains, otherwise focuses the file-list heading.

Load explicitly on open, comparison/base change and Refresh; do not continuously
replace a patch while someone reads it. Display capture time, worktree, exact
comparison and abbreviated OIDs. A successful capture describes that capture
interval; subsequent session-list Git updates may mark it **Refresh to update**
but cannot silently relabel/replace its baseline. Keep an old snapshot on failed
manual refresh only for the same exact subject/comparison/base and label it
**Refresh failed; showing capture from …**. Source invalidation clears it.
Loading, empty, partial, binary, unavailable, busy and retry states are distinct.

Opening/closing/replacing Changes or the inspector neither selects another session nor
changes attention, lifecycle, approval, unread state or terminal input. Preserve
PTY output draining, attachment/refit and replay through wide overlay, pin and
responsive page transitions. Retain no durable Changes navigation or snapshots;
existing layout preference schema and central Review restoration stay unchanged.

## Acceptance and implementation gate

The linked [implementation plan](../docs/superpowers/plans/2026-10-24-session-git-changes.md)
covers Git fixtures, authenticated bounded access, real entry/panel interactions,
stale-response fencing, accessibility and terminal continuity. The source viewer
implements the read-only comparisons and main-window presentation described here;
this does not establish availability in older published installers. Owner approval
of the concrete design and scoped plan was given on 2026-10-24, satisfying the #96
implementation gate. [ADR 0091](../docs/adr/0091-read-only-session-git-changes.md)
records the accepted read boundary.
The 2026-10-31 owner-approved redesign under #1207 changes presentation and
navigation only; it preserves those retrieval and security acceptance criteria.
Current source builds preserve both scroll axes and revealed diff rows when
Refresh retains the selected file, as tracked in
[#1143](https://github.com/Rambolarsen/orkworks/issues/1143).

## Explicit task-worktree binding

The owner approved [explicit session worktree reporting](../docs/superpowers/specs/2026-10-25-session-worktree-location-design.md)
on 2026-10-25. A revisioned authenticated agent report binds the task worktree
without changing launch/resume CWD. Details and Changes prefer that durable
binding over hook/process/launch fallback, revalidate its repository membership,
and report unavailable if it disappears. Source labels disclose fallback use.
See [ADR 0094](../docs/adr/0094-explicit-session-worktree-binding.md).


The shared worktree helper's source startup instructions cover Codex, Claude
Code and GitHub Copilot through their native hook output formats. This extends
cooperative delivery, not automatic worktree discovery or general metadata
authority. Other harnesses retain explicit invocation and labeled fallback until
their instruction channels qualify. See the [cross-harness evidence](../docs/validation/harness-workspace-signals.md).
Installed reporters require normal integration reconciliation; source support
does not update older running or published installations by itself.

### Launch-scoped instruction delivery (qualified source)

Owner approval on 2026-11-05 covers the [concrete design](../docs/superpowers/specs/2026-11-04-launch-scoped-worktree-instructions-design.md).
A private launch selector admits only source-owned OpenCode commands with current
owned assets and qualified 2.2.5/macOS arm64 evidence. Its context hook checks the
selected ID and absent parent through exact native read-back, then renders the
shared narrow helper with fixed argv and bounded time/output. New-launch argv
and env select the same OS-random ID; exact resume preserves its requested argv;
latest/custom/unqualified launches remain unscoped. Inherited selector names
are stripped case-insensitively. Legacy identity/attention capture, public APIs,
durable metadata and Git fallback contracts remain unchanged. The separately
owner-authorized actual-source fixture passed on 2026-11-05;
source preparation is enabled for this qualified profile. See the
[qualification record](../docs/validation/harness-workspace-signals.md#actual-source-native-qualification-2026-11-05).
Source changes alone do not update installed assets or existing session environments.
