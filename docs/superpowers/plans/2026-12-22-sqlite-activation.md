---
type: Implementation Plan
title: Switch ordinary sessions to SQLite
description: Remaining delivery order, owner decisions and gates for selecting format-2 session storage in the running app.
tags: [orkworks, sessions, sqlite, migration, planning]
status: stable
workflow_status: accepted
---

# Switch ordinary sessions to SQLite

Outcome: a workspace the owner chooses runs on SQLite, its history stays
complete, and a growing history no longer slows typing. Pass condition: every
gate in step 9 has recorded evidence on the qualified platform, and the owner
approves the first live workspace.

Status: accepted. The owner approved the four decisions below on 2026-12-22;
[ADR 0103](../../adr/0103-sqlite-session-storage.md#amendment--2026-12-22-first-activation-scope)
records them. Switching any live workspace still needs separate approval.

Tracking: [#1244](https://github.com/Rambolarsen/orkworks/issues/1244), parent
[#1240](https://github.com/Rambolarsen/orkworks/issues/1240).
Contract: [accepted design](../specs/2026-11-01-sqlite-session-storage-design.md),
[ADR 0103](../../adr/0103-sqlite-session-storage.md),
[product spec](https://github.com/Rambolarsen/orkworks/blob/main/specs/session-storage.md).
This refines tasks 1 and 4–8 of the [delivery plan](2026-11-01-sqlite-session-storage.md)
against `226d144`. It changes no accepted limit, schema or recovery rule.

## Where the code stands

Inspected at `226d144`. Production is entirely format-1 JSON.

| Area | Built and tested, not used by the app | Still missing |
| --- | --- | --- |
| Store | Schema 3, bounded worker, history, search, organization, deletion jobs | Nothing known at the store level |
| Import, activation, recovery | Staged import, atomic publish, interruption recovery, restore-fence discard | Any way to run them outside tests |
| Backup and restore | Capture, validation, isolated restore, replacement, for both formats | Any way to run them outside tests |
| Session writers | Peon inference, harness identity, native approval and label, lifecycle, ending history, organization, delete | The writers listed in step 3 |
| Session readers | Live, history and detail queries; inventory and membership batches | Production callers; about 58 single-record reads still use JSON |
| HTTP | Protocol-2 router and the `426` rejection of old clients | Mounting in the production router |
| Desktop | Paged Sessions surface, controller, view model, Electron tests | Mounting in the app |
| Agent reporting | `sidecar-v1` helper mode | No launch sets the marker; installed helpers are unqualified |

Counts are textual call sites outside test modules, not a proof of coverage.
Step 1 replaces them with an enforced check.

Three findings shape this plan:

1. **Published v0.2.0 has no storage guard.** It predates #3870. Opened on a
   switched workspace, it would read and write the old JSON without warning.
2. **Windows cannot run the SQL path.** Settings cleanup and workspace-root
   validation return `Unsupported` off Unix, and observation persistence does so
   off macOS and Linux. Windows x64 is a published platform.
3. **The unbuilt maintenance registry is needed only to pause a running app.**
   A process that has not yet started any runtime, router or background task has
   no in-process writers to drain.

## Decisions

| # | Question | Accepted decision | Cost |
| --- | --- | --- | --- |
| 1 | Which platforms first? | macOS arm64 only. Windows stays on JSON, with the switch refused there, until its stores are qualified separately. That happened on 2026-12-27, see step 9. | Both storage paths stay maintained until Windows follows. |
| 2 | How does the switch run? | A separate maintenance command, one workspace at a time, with the app closed. Never automatic at startup. | The owner must close OrkWorks and run it. Backing up from the running app stays unavailable. |
| 3 | What about older session files in `<workspace>/.orkworks/`? | Do not build adoption. The command lists sessions found only there and stops unless the owner confirms leaving them behind. The files are never deleted. | After the switch, the accepted policy gives no supported way to add those sessions. |
| 4 | How do we go back? | First rollout supports restoring a same-version backup only. | Restoring the pre-switch backup loses everything written after it. No lossless return to JSON exists. |

Decision 2 narrows the [maintenance admission design](../specs/2026-11-08-backup-maintenance-admission-design.md):
its registry stays required for in-app backup or restore, but not for a command
that never admits ordinary work.

## Rules for every step

- One authority per workspace, selected once at open from
  `inspect_workspace_storage_format`. No dual writes and no JSON fallback.
- Until step 10, format-2 opening exists only behind a Cargo feature that is off
  in every packaged build. `main` keeps refusing format-2 evidence.
- Do not await the store while holding projection, workspace, session or input
  locks. Capture, release, write, then revalidate, as the existing SQL owners do.
- External files (events, replay, images, settings, recommendations,
  observations) keep their owners and locations.
- One PR per numbered step or lettered part, with TDD, the scoped checks and the
  [review gate](../../agents/development-workflow.md#review-gate). JSON behavior
  must stay unchanged in steps 1–7.

## Delivery

### 1. One storage selection, closed by default

Owners: `WorkspaceState`, `session_application.rs` open path, `metadata.rs`,
`session_archive.rs`.

- Give the workspace one selection: legacy JSON or an activated SQL owner.
- In a SQL workspace, every session-record and organization method of the JSON
  stores fails with a typed error and touches no file. External-file methods
  keep working.
- Check: a table-driven test calls each such method in a SQL workspace and
  proves the legacy tree is byte-identical afterwards. A new JSON session method
  that skips the gate must fail a test.

This makes a writer missed in step 3 a visible error instead of silent split data.

Implementation notes:

- The selection lives in the metadata store the workspace already owns, so there
  is no second copy to disagree with. Step 2 adds the SQL owner beside it.
- Record directories are reachable only through the check. A source test lists
  the reviewed files that name one directly.
- `MetadataStore::read_session` and `SessionReader::read` still return `Option`:
  a refusal is logged and yields no record. Callers that act on absence (orphan
  scrub, retention, image recovery, deletion, clearing live attention) get the
  typed error or preserve state. The final Peon scan still finalizes a session
  whose record it could not read, because holding back would leave an exited
  session shown as running. Steps 3 and 4 must check what every remaining
  `Option` caller does without a record, and move them all before step 8.

### 2. Open an activated workspace

Owners: open path, `SessionStore::open_activated_workspace`, `SessionWrites`,
the existing SQL recommendation and observation openers.

- Under the feature, open format 2 with the lease held, validating marker, epoch
  and workspace. Do the async open before taking the projection fence, then
  revalidate the captured context before adoption.
- Replace JSON startup work with SQL equivalents: orphaned lifecycle candidates,
  recommendation scrub by exact membership, image recovery, workspace GC.
  An unavailable read blocks cleanup and is never treated as "no sessions".
- Resume pending deletion jobs through `resume_pending_deletions` after adoption.
- Surface unexpected legacy writes from `detect_unexpected_legacy_writes`.
- Check: open, reopen, failed switch keeping the current workspace, interrupted
  delete completing on restart, and refusal of each blocked state.

Implementation notes:

- The Cargo feature is `sqlite-activation`. No packaging script enables it. PR CI
  compiles it so that it cannot rot unnoticed.
- One opener prepares one store and one lease, then takes the recommendation and
  observation files over from their legacy owners. The store sits beside the
  storage selection in the metadata store. Reopening the current workspace keeps
  all of them; leaving it closes the store so its lease is released.
- Orphaned sessions are ended before adoption, through one typed intent that
  shares the JSON rule. That part of step 3c is therefore done.
  A session that exits between that pass and adoption is ended just after it.
- Deletions resume and recommendations are recovered after adoption, in the
  background. Failures there keep the workspace open and wait for the next open.
- One such recovery runs at a time per workspace. Reopening that workspace waits
  up to 10 seconds for it, so a quick switch back does not meet its own lease or
  file claims. Preparing a workspace gives up as busy after 60 seconds, because
  other opens queue behind it.
- Reopening the current workspace ends sessions that exited since. A store whose
  worker has stopped is refused there: only leaving the workspace releases the
  lease, and only a fresh lease proves that the old worker is gone.
- Finding archived sessions still recorded as running reads every archived row
  once per open, in bounded pages. Step 9 must include that in the open budget.
- Workspace GC needed no change: it already keeps every directory with cutover
  evidence.
- An open is refused as a conflict while a recommendation handoff for that
  workspace is being delivered, as the accepted reopen design requires. The HTTP
  message still names another sidecar; step 6 should word it better.
- Changed legacy files and worktrees kept by a resumed delete are only logged.
  Step 6 must show both in the desktop.
- Legacy Taskmaster and workflow-observation calls stayed refused in a SQL
  workspace until steps 3 and 4 routed them. Step 4 also redacts assessment evidence
  in switched workspaces, so Taskmaster settings can be saved while one exists.

### 3. Route the remaining writers

Add typed store intents that share the existing JSON reducers. Do not pass
closures to the worker.

- **a. Attention and input:** agent attention with plan effect, queued/prompt
  wait-idle-work records, committed-input working state, input-derived labels,
  topic reset and summary clear, idle timeout, attention override, Claude clear.
- **b. Descriptive writes:** plan report, selection and printed fallback, titles,
  provider context, and the authenticated agent metadata PATCH.
- **c. Lifecycle:** create before spawn, resume and its rollback, terminal status,
  process transition, orphan reconciliation; connect the existing native,
  completion and ending owners.
- Check for each: the same input gives the same record in both stores; stale
  revision, replaced runtime, cancellation and store failure publish nothing; a
  stalled store does not delay bytes reaching a real PTY.

Implementation notes:

- 3a is delivered in two parts. The first moves the attention and input rules
  into typed intents (`metadata/attention_mutations.rs`) that the JSON writers
  already use and the SQL worker accepts. A test runs every rule over the same
  records in both stores. Nothing sends these intents to SQL yet.
- The second part routes the callers. A SQL write joins its session's lane when
  it is submitted, then captures, saves and publishes without holding a lock
  while it waits (`sql_writes/live_write.rs`). Input therefore keeps its order,
  and the next keystroke never waits for the store. The routes are in
  `session_application/sql_attention.rs`.
- The prompt-identity retirement and prompt-tuple clear belong to 3a too: they
  are part of the same prompt flow.
- These differences from JSON are intended:
  - The screen shows a change only after it is saved. A failed write is logged
    and changes nothing visible.
  - Disabling a coding tool withdraws its prompt authority at once. Clearing the
    saved prompt follows and is retried, so a slow store no longer fails the
    Settings change.
  - A topic reset the store could not take is retried. A line saved before that
    retry does not name the new conversation; the next descriptive line does.
  - Peon's privacy check runs again when a label's turn comes, just before it
    enters the store. The save itself can then take up to its two-second limit.
  - An attention report for a session that is no longer live is refused. JSON
    still saves some of these.
- A conversation reset saves its new native identity as one of its own steps, so
  the queued prompt never appears before that identity is saved.
- A write is refused unless the session is alive when its turn comes. 3c owns
  starting and ending, so it must save a line accepted while the session starts,
  and must let lines accepted before the end be saved before it marks the end.
- A prompt queued during a reset is shown only once the new identity is saved. A
  single key pressed before then does not count as its answer, in either store.
  3c keeps that rule.
- An input retires only the summary shown when it arrived, matched by text and
  provenance. 3c must give a resumed live session its saved summary provenance,
  which `build_resumed_session_info` leaves empty today. Without it, new input
  would not retire the resumed summary.
- Claude clear stays offline qualification only and has no production caller.
- 3b resolves reported and chosen plans and worktrees in the session's lane, from
  the saved record. The store then gets a finished change
  (`metadata/internal_mutations.rs`) and refuses it if the record's revision has
  moved. No file or Git work runs on the store thread or under a guard. The routes
  are in `session_application/sql_descriptive.rs`; the plan rules both stores use
  are in `session_application/plan_paths.rs`.
- A title, a chosen plan and a printed plan belong to the session, not to its
  runtime. They are saved for an ended session too, and a resume meanwhile does
  not discard them. A report, provider or agent patch needs its own live runtime.
- These 3b differences from JSON are intended:
  - Terminal output waits while a printed path is resolved, as in JSON, but not
    while the plan is saved. Each runtime saves its printed plans one at a time, in
    order, and tries again after a store failure. At most 32 wait; a further one is
    ignored with a warning. If its branch is no longer checked out by then, the plan
    is saved for the session but not listed for the branch.
  - The provider that answered is saved after its Peon attempt ends, unless newer
    input arrived first.
  - A title chosen while a conversation reset is being retried stays. The reset
    still clears the old summary.
  - A rename that fails to save can end naming that Peon has already started. The
    next line the user types starts it again.
  - Files and Git that stall for three seconds fail the write that needed them, so
    the session's other reports still get through. Until the stalled read returns,
    that session's other plan and patch writes fail at once.
  - Branch documents are written after the session's lane is free again, in the
    order their records were saved. A report's or selection's event is written
    first, in the lane.
  - A saved agent patch is acknowledged even if its session ends before it is
    shown.
- 3c is delivered in two parts. The first covers a session while it runs:
  terminal status, output and its time, Peon's findings and the title that
  follows, native identities, Codex titles, the Codex mailbox and the native
  observer. The routes are in `session_application/sql_runtime.rs`. The second
  covers creation, resume and rollback, status transitions and endings.
- The PTY driver leaves its writes in the session's lane and never waits for the
  store. A Codex mailbox pass runs beside the driver, one at a time, and stops
  early when the store cannot answer; the reports stay in the mailbox.
- A Codex session without a native plan has no approval tracker. Its identity
  uses the same route as every other coding tool.
- The time of the latest output had no step. 3c saves it.
- 3c left Peon's workflow evidence from a running session unsaved, because the
  existing SQL owner served only the final scan. Step 4 saves it.
- `SessionWrites::peon`, `::native` and `::lifecycle` have no production caller.
  Their tests also set up other SQL tests, so remove them in a change of their own.
- The second part's routes are in `session_application/sql_lifecycle.rs`. Both
  stores use the same start, resume and end rules
  (`metadata/lifecycle_mutations.rs`).
- A new session is saved, in one transaction with its managed worktree, before its
  tool starts. If that fails, nothing starts and no session is left.
- A resume reads the store before it takes any guard. It then reserves the session,
  as archive and delete do, installs the new run, and saves it before its tool
  starts. A failed save takes the new run back out; the saved record was never
  touched, so SQL needs no rollback of it.
- A resumed live session keeps the source of its saved summary, in SQL only. JSON
  still starts without it.
- A live session knows which store it is saved in. The start and exit paths ask it,
  not the workspace, so they never wait for the workspace lock on a Tokio thread.
- An evaluation is not scheduled after a SQL session's final scan, and the response
  to a create or resume does not yet show the session's worktree or organization.
  Step 4 owns those readers.
- These 3c differences from JSON are intended:
  - A terminal status or a working state waits its turn. Newer attention saved
    meanwhile wins over a working state inferred from output.
  - A native identity Peon reads from the output is saved after its findings. It
    is dropped while a conversation reset waits for the new identity.
  - A Codex report the store could not take is tried again. JSON drops it.
  - A terminal status the store could not take is saved later, unless a newer
    status or newer attention replaced it. The tool sends each status only once.
  - An identity report is saved even if its hook stops waiting. A temporary store
    failure answers 503, which the hook retries.
  - The screen shows that a tool runs or has exited at once, even if the store
    cannot save it. The save follows and is tried again. JSON tries only once.
  - An end waits up to 2.5 seconds for lines accepted before it. A line the store
    has not taken by then is lost.
  - The final scan starts once the session's earlier saves are done, or after three
    seconds. If the scan cannot finish, the session still ends without it. While the
    store cannot answer, the session stays shown as ending.
  - Creating or resuming a session goes on if the request is cancelled, so a saved
    session is never left without its tool.

### 4. Route the remaining readers

Owners: `session_projection.rs`, HTTP handlers, branch documents, Peon,
Taskmaster and conflict consumers.

- Replace single-record reads with exact reads, and whole-list reads with live
  rows, membership batches or bounded inventory iteration.
- Check: relevant sessions beyond the first history page still reach Taskmaster,
  conflict and cleanup consumers; an incomplete read is an error.

Implementation notes:

- Step 4 is delivered in four parts. The first covers readers of one session: plan
  content and review, branch documents, Git inspection, summary log, usage reports,
  image targets, startup diagnostics, and the worktree and organization in the
  response to a create or resume. They share
  `session_application/saved_record.rs`.
- The second part covers workflow evidence: what Peon sees in a running session,
  what an agent reports, and reading one session's evidence. The routes are in
  `session_application/sql_evidence.rs`.
- The third part covers Taskmaster: its recommendation files, the evaluation that
  follows new evidence or a final scan, accepting and completing a recommendation,
  and redaction for every known workspace. The handle that a workspace is opened with
  may use the recommendation files while that workspace holds its lease. Every other
  handle stays refused.
- The fourth part covers the session list, conflict warnings and the number of a
  session's accepted observations. The reads are in `session_projection/saved.rs`.
- A reader asks the store before it takes any guard, then checks that the same
  workspace is still open. A reader that acts on the answer holds the session's lane
  from the read until it has acted, so no write can change the record in between.
- The action token in a create or resume response uses the JSON formula with the
  SQL revision. Step 5 must accept that token.
- These differences from JSON are intended:
  - A store that does not answer is an error of its own, never an unknown session
    or an empty log. The HTTP routes that can say so answer 503. A running session
    still answers startup diagnostics itself.
  - One operation at a time uses a workspace's evidence files. Others wait for it, up
    to two seconds. Peon then offers the same output again, and an agent's report is
    refused with 503. JSON keeps the evidence in memory.
  - Evidence files that are damaged, or too large to read in time, refuse new
    evidence, and Peon goes on to newer output. A session whose own file is intact can still be read.
  - A report that reuses a key from before the switch is refused as a conflict.
  - Saving evidence reads the evidence of the whole workspace. Step 9 must measure it
    on a large history. The background trim of repeated evidence belongs to step 5.
  - An evaluation reads the evidence before it locks the workspace. If a deletion
    removed evidence in between, it reads again. Evidence of a session that is gone
    is never cited.
  - Narrowing Taskmaster's access is refused while another process has a switched
    workspace open, or while a switched workspace that is not open has an unfinished
    deletion in its recommendation files. Opening that workspace finishes it.
  - Brain analysis is refused if the evidence cannot be read, not run without it.
  - The session list and the update stream hold live sessions only, so a refresh does
    not grow with the history. A session leaves the list when it ends. Step 6 adds the
    ended ones as pages. Until then the number of sessions that share branch documents
    counts live sessions only.
  - The list is an error while the store does not answer, never an empty list.
  - The number of accepted observations is read when evidence changed, for sessions
    that Peon observes. If the file is damaged or too large, it stays empty until the
    next change. While another operation uses the files, it stays as it was and the
    next refresh tries again.
  - A review request whose terminal takes no input for three seconds is refused, so
    it does not hold up the session's other writes. JSON waits.

### 5. Archive, delete and retention

Owners: `session_actions.rs`, `runtime/retention.rs`, existing organization and
deletion owners.

- Route manual actions and both retention stages, reusing the schema-3
  protection classifiers. Keep applied settings, Favorites, worktree custody and
  close-first ordering.
- Return the actual refusal reason and any kept worktree to the desktop.
- Check: parity with JSON over the same fixture set; unknown state never permits
  automatic archive or delete.
- First part, manual actions: close, archive, restore, delete, forget, Favorites and
  removing a managed worktree. Decisions made while building it:
  - The rules and messages are those of JSON. When the store does not answer, the
    action is refused with a message that says so.
  - Forget also removes a clean managed worktree, as Delete does. JSON leaves it on
    disk without a record of it.
  - A delete whose files cannot all be removed reports that the session is deleted,
    that some files remain, and any kept worktree. The rest is retried at the next
    delete that is held up and when the workspace is next opened.
- Second part: automatic archive and cleanup, and trimming repeated evidence. Decisions
  made while building it:
  - The store only pages the sessions that look expired. Each is then decided from its
    own record by the age rules of the schema-3 classifiers, and archived or deleted
    in the same steps as a manual action. Anything unreadable, busy or changed in
    between is left for the next pass, and does not hold up the others.
  - The settings are read again for every session. A deletion holds them until the
    session is gone, so a change is never overtaken by one.
  - An idle session is stopped only if its warning still stands at the moment of the
    stop. If the record cannot be read for now, the warning stays and nothing is
    stopped.
  - Trimming keeps cited evidence as JSON does, but does not hold the workspace while
    it rewrites a file. A recommendation accepted in that moment may lose a repeated
    hit that it cites. It keeps its own copy of the evidence.
  - One damaged evidence file stops the trim of the whole workspace. The file is not
    changed.
  - Step 9 must measure a pass and a trim on a large history.

### 6. Serve and show it

Owners: `main.rs` router, `App.tsx`, paged Sessions modules.

- Mount protocol 2 for SQL workspaces and the current routes for JSON ones.
  Switching between the two in one app run must rebind the desktop cleanly.
- Mount the paged surface when protocol 2 is negotiated.
- Show evidence that cannot be read as unavailable. The details panel now clears its
  list on any failed read, which looks like a session without evidence.
- Check: real Electron tests for browsing, search, off-page selection, archive,
  restore, delete, resume, reconnect, storage errors and mixed-format switching.
- First part, the sidecar: every read is routed by the storage of the open workspace.
  Decisions made while building it:
  - A SQL workspace serves `/sessions/live`, `/sessions/history`, `/sessions/:id` and
    the protocol 2 stream to a client that declares protocol 2. Any other client gets
    426. A JSON workspace answers page requests with 409 and is otherwise unchanged.
  - The live summaries carry no attention, usage or Git facts, which the app shows for
    running sessions. A client that declares protocol 2 can therefore still read the
    complete rows of running sessions from `GET /sessions`, and from the update stream
    when it also sends `capability=status-enrichment-v1`. That stream also reports
    changed recommendations. The accepted design refuses only undeclared old requests.
  - `POST /workspace` answers with `sessionReadProtocol`, 1 or 2. It refuses a SQL
    workspace to a client that does not declare protocol 2, with the message for an
    incompatible version. The desktop declares it since the second part.
  - A session's detail has an `actions` part with the token that session actions ask
    for. The token that the desktop now builds from a page row is not accepted, because
    it does not cover the runtime or worktree cleanup.
  - `GET /workspace/storage` lists old files changed after the switch, worktrees kept by
    resumed deletions, and deletions still pending. It lasts as long as the workspace
    stays open; the log keeps the same facts.
  - An open refused because a recommendation is being delivered says so, with the reason
    code `workspace_busy`.
- Second part, the desktop: declare protocol 2, mount the paged surface, take action
  tokens from the detail, show unreadable evidence and the storage notices, and read
  `workspace_busy` instead of reporting another sidecar. The count of sessions that
  share branch documents covers running sessions only, so its label must say that.
  Decisions made while building it:
  - The desktop declares protocols 1 and 2 on every request and follows the
    `sessionReadProtocol` that opening a workspace returns. A SQLite workspace shows a
    switch between running sessions, with the existing list, and all sessions, with the
    paged surface. A JSON workspace looks as before, except that the count of sessions
    sharing branch documents now reads "at least", which is true for both formats.
  - Opening a past session needs its complete row for the terminal, details and resume.
    `GET /sessions?selected=<id>` lists that one session next to the running ones, so
    reads still do not grow with the history.
  - The history has no Favorites or uncommitted-changes filter, because the summaries
    do not carry those facts. The list of running sessions keeps both filters.

### 7. Qualify agent reporting

Owner: [#1242](https://github.com/Rambolarsen/orkworks/issues/1242) and the
[compatibility record](../../validation/session-storage-producers.md).

- Set the `sidecar-v1` marker only for SQL workspaces and only for a tool whose
  installed helper matches. Elsewhere, show explicit reporting as unavailable;
  launch and hookless observation continue.
- Remove direct-file instructions from the canonical guidance through its owner.
- Check: matching, old and missing helpers per tool on macOS, in the real tool
  sandbox. This needs the owner's machine or an equivalent macOS profile.

Decisions made while building it:

- Only Codex gets the marker, because it is the only tool whose hook delivers the
  general reporting instructions. For every other tool nothing changes: it reports
  attention and its native ID over HTTP, and never wrote session files.
- An installed helper matches when its bytes equal those of the running build. A
  mismatch lets the launch go on without explicit reports. The workspace hook notice
  that already exists shows it, with a way to Settings.
- The check in the real Codex sandbox on macOS moves to step 9. A blocked helper stops
  reporting and loses no data, so it does not hold back the steps before that.

### 8. The maintenance command

Owner: new thin entry point in `orkworksd` over existing activation and backup
modules. It exits before any router, runtime or background task starts.

- `inspect`: report format, counts, blocked state and recovery options. Read-only.
- `switch`: take the lease; confirm that no agents from an earlier run survive;
  report `.orkworks/` leftovers; check free space; capture and validate a full
  backup outside the workspace; import; publish; reopen and verify.
- `recover`: finish or discard an interrupted switch, or discard an unpublished
  restore fence, only where the existing assessment allows it.
- `backup` and `restore`: expose the existing complete-set operations.
- Every changing command prints its plan and needs confirmation. Automation
  cannot infer consent from an agent token or existing metadata.
- Check: kill the process at every publish boundary and rerun; full disk, changed
  sources, bad records and a held lease each leave the original usable or report
  the exact recovery state.

The live sample in #1240 had about 1 GiB of replay files, so the backup needs at
least the workspace's own size in free space.

Decisions made while building it:

- The command is `orkworksd workspace-storage <command> <workspace folder>`. It exists
  only in builds with the `sqlite-activation` feature. Any other build says that it
  cannot manage workspace storage and exits without starting a sidecar.
- Confirmation is words typed at a terminal. No option, variable or file can replace
  it, and it is refused inside a terminal that belongs to an OrkWorks session. A
  program that drives a terminal can still type the words.
- Before `switch`, `backup`, `restore` or `recover --finish`, the owner must type
  `agents stopped` and then the requested action. Check all agents, shells and
  background jobs started by OrkWorks sessions, even when every session is
  recorded as ended. A child process can outlive its session and hide its
  environment. OrkWorks lists unfinished sessions and refuses the operation if
  either scan detects `ORKWORKS_SESSION_ID`. Inspection and discarding an
  interrupted switch or restore do not require `agents stopped`.
- `switch` compares the imported records with the backup before it publishes. A record
  that changed between the two stops the switch.
- When OrkWorks would still import the old `.orkworks/` folder by itself, `switch` asks
  the owner to open the workspace once first.
- Backups go to `~/.orkworks/backups/<workspace id>/` unless `--backup-dir` names a
  place outside the workspace folder. Nothing deletes them.
- Importing needs up to 6 times the size of the session records while it runs, measured
  with 1,000 and 3,000 records. The space check asks for 8 times, plus the backup.
- The backup refused a workspace with a saved Brain analysis, because it did not know
  `brain-analysis.json`. It now includes that file.
- A full disk during the import was reported as damaged records. It is now reported as a
  database that could not be written.
- Import, backup and restore read the whole store without the 100 ms limit of
  interactive reads. With that limit a workspace of 100,000 sessions could not be
  switched. Its JSON files stayed intact.
- A search opens only the rows it shows. It used to read the stored text of every match,
  which passed the 100 ms limit at 10,000 sessions on a busy macOS runner. The history
  indexes now hold the search key. No workspace had been switched yet, so the schema
  version did not change.
- Deleting a session left its title, summary and search words readable in the database
  file, because SQLite does not clear freed space by itself. The store now does. The
  JSON files from before the switch and the backups still hold sessions deleted later;
  the owner removes those copies.
- After opening, the sidecar compares the old JSON files with the import manifest. It held
  the whole manifest in memory, which missed the memory budget at 100,000 sessions: 111
  and 121 MiB of growth on macOS arm64, where 32 is allowed. It now reads the manifest
  entry by entry.
- A backup that stops halfway leaves an incomplete copy. The command names it and leaves
  deleting it to the owner, as the backup contract requires.
- When a switch fails without being killed, the command removes its own unfinished
  database, and the workspace goes on with its JSON files.
- A kill while the import is still writing, before its record list is saved, leaves
  files that only a restore of the backup clears. The JSON files are unchanged then.

### 8a. Upgrade the bundled SQLite

Contract: [ADR 0158](../../adr/0158-bundled-sqlite-upgrade.md), accepted on
2026-12-23. Step 9 then qualifies the version that will ship.

- Move `rusqlite` and `libsqlite3-sys` to versions that bundle SQLite 3.54.0 or
  later, which fixes RUSTSEC-2026-0459. Update the version checks in the Windows
  pair probe and its workflow. Do not run that probe.
- This also covers the Codex and OpenCode databases the app already reads, so it
  may go ahead of the other steps.
- Check: the full suite and both feature builds on Linux, macOS and Windows; a
  database written by 3.46.0, with and without a leftover `-wal`, opens and keeps
  its data; Codex and OpenCode lookups still work; the advisory scan is clean.
- Not met on Windows at first, where the full suite did not pass. Its first hosted run, on 2026-12-26,
  had 73 failures, mostly files still in use and backslashes in paths. At least 10 are in
  SQLite session code outside the store. The store's own tests passed. The owner accepted that for a macOS-only
  rollout on 2026-12-26. [#3951](https://github.com/Rambolarsen/orkworks/pull/3951) then
  fixed the failures, and the workflow runs the full suite there.

### 9. Prove it

Owner: [#1247](https://github.com/Rambolarsen/orkworks/issues/1247). Use a macOS
arm64 feature build and synthetic or copied data only.

| Gate | Must show |
| --- | --- |
| Responsiveness | The accepted budgets at 724, 10,000 and 100,000 records with five active sessions, against the recorded JSON baseline |
| Data | Every imported record, organization choice and payload matches its source |
| Recovery | Switch, new writes, backup, damage, restore, reopen |
| Failure | Busy, full disk, corruption and stalled storage are visible; typing continues |
| Coverage | A full session life for each supported tool leaves the legacy tree unchanged |

A missed budget stops the rollout. It is not waived by passing unit tests.

Done on 2026-12-26: every budget was met in three macOS arm64 runs. See the
[evidence and its limits](../../validation/session-storage-qualification.md).

Windows x64 was measured on 2026-12-27. It met the budgets up to 10,000 records. At 100,000
one page failed in one of five runs, and the switch takes hours. The owner accepted these
speeds that day. A workspace of 100,000 records is not supported on Windows.

### 10. Roll out

There are no signing credentials for macOS or Windows. On 2026-12-28 the owner therefore
decided that SQLite is in production when their own workspaces run on it in the
[personal builds](../../adr/0159-unsigned-alpha.md#amendment--2026-12-27-unsigned-builds-for-the-owner),
on macOS arm64 and on Windows x64. Signed releases are separate work, later.

**The owner's own builds, on each computer:**

1. Install the personal build and switch an empty test project. Run, resume and end
   sessions in real coding tools.
2. With separate approval, switch one low-value workspace. Use it normally, take a
   post-switch backup and restore that into an isolated copy.
3. With separate approval, switch the main workspace.

v0.2.0 and older do not recognize a switched workspace and must not open it. The
personal builds never update themselves.

**Signed releases, once there are credentials:**

1. Publish a release containing the format guard, with SQL still off.
2. Enable the feature for macOS arm64 in a later release. This changes nothing
   until the owner of a workspace runs `switch`. A signed Windows release with the feature
   needs its own decision.
3. Update canonical guides and public claims to the behavior actually verified,
   then disposition the #1240 child issues.

JSON code is removed only after no supported platform needs it.

## Order

Steps 1 and 2 come first. After them, 3, 4 and 5 can proceed one PR at a time in
any order; 6 needs 4 and 5. Steps 7 and 8 depend only on 1 and 2. Step 8a
depends on none of them. Step 9 needs all of 1–8a. The release with the format guard in step 10 is independent.

## Risks

| Dimension | Rating and reason |
| --- | --- |
| Dependencies | 4 — sidecar, desktop, installed helpers and a release must line up |
| Blast radius | 5 — every session read and write |
| State changes | 5 — the authority moves; originals and a verified backup are kept |
| Reversibility | 5 — restoring an old backup loses later writes |
| Uncertainty | 4 — installed helpers and real-app latency are unmeasured |

Total 23 of 25. The main treatments are the closed-by-default gate in step 1, the
feature gate, one workspace at a time, and step 9 before any live data.

Not covered: lossless return to JSON, in-app backup, replay pruning
([#1249](https://github.com/Rambolarsen/orkworks/issues/1249)), linked hierarchy
storage and native approval gates.

## Plan review

Inline `reviewing-plans` pass, 2026-12-22: **Ready for step 1.** Steps
map to the open acceptance items of #1242 and #1244–#1247 and #1250. Findings
fixed during review: automatic switching at open was replaced by a separate
command, because an accidental switch cannot be undone losslessly; the guard
release was made a prerequisite. The owner then approved decisions 1–4 unchanged.
