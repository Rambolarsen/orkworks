---
type: "User Guide"
title: "Follow your sessions"
description: "User guide to follow your sessions in OrkWorks."
tags: ["orkworks", "user-guide"]
---

# Follow your sessions

Start with one session, then add another when you have independent work to do.
The sessions list keeps their coding tools and attention states visible while
you work in one terminal at a time.

## Create a session

In current source builds, **New session** opens a composer in the main pane.
Choose a coding tool and optional model in the introduction, with reasoning
effort when supported. The location and workspace path appear beneath the
tool choices. Enter an optional initial prompt, then choose **Start session**
or press **Enter** in the prompt to open the terminal. Press **Shift+Enter**
to add a line to the prompt. When the
launch button is disabled, **Enter** adds a line if the prompt is editable.
Empty workspaces show the composer automatically. **Cancel** returns to the previous
view. Existing sessions keep running while you compose.
Published installers may still show the earlier creation popup.

In current Windows source builds, Command Prompt and batch-based tools require
a workspace on a local drive.

In current source builds, Git workspaces with at least one commit show a
**Location** picker in the introductory sentence. It starts at
**the current workspace** every time you open the composer. The full display
path is visible below the location choice. Choose **a new worktree** to reveal
the **Base branch** picker after “from” in the same sentence and identify the
selected workspace as the base workspace. The picker starts at the repository’s
default branch when available,
falling back to the current branch. Hover over **Base branch** to reveal the full
name when the selection is shortened to fit. OrkWorks uses locally available refs and
leaves your primary checkout on its current branch. Non-Git and bare
workspaces omit the location picker. The sentence says “working in the current
workspace” as plain text whenever the picker is unavailable. Repositories with
no commits show a hint to create the first commit. While the initial branch
lookup runs, the composer shows a status and you can still start in the current
workspace. If the branch lookup fails, the composer explains why the picker is
unavailable. Choose
**Retry branch lookup** to reload the
branches without clearing your draft. You can still start in the current
workspace while the retry runs.

With **a new worktree** selected, choose **Start in new worktree**. This creates
an isolated Git worktree under
`~/.orkworks/worktrees/<workspace-hash>/<worktree-id>/` on a new
`orkworks/<slug>-<short-id>` branch, launches the coding tool inside that
worktree, and reconciles gitignored workspace hook files when safe (degrading
with a non-fatal notice rather than editing tracked hook files or creating
unignored files). Published installers may not include opt-in worktree launch
yet.

In current source builds, Claude Code's model dropdown shows the main model
aliases first. Choose **More options…** to reveal explicit versions, long-context
variants and special modes, or **Custom model…** to enter a model ID. A saved
catalog selection remains visible and keeps its exact model ID. Hover over
**Model** or the custom model field to see the full ID when it is shortened to fit.

Current source builds recheck the chosen coding tool when you launch a session.
If the check fails or the tool cannot be found, the composer explains the
problem and keeps your tool, model, prompt and attachments. Check the tool
settings or installation, then use the launch button to retry. If a launch
request fails, the composer keeps your draft and shows the error above the
launch button. If the failure leaves keyboard focus on the page, the composer
returns it to the control you launched from, or to the prompt if that control
is no longer available.

Current source builds can include images on macOS arm64 when starting Codex
0.163.0 or later, Antigravity CLI (`agy`) 1.5.25 or later, Claude Code
(`claude`) 2.1.332 or later, or OpenCode 2 (`opencode`) 2.4.5 or later. On
Windows x64, image attachments require a workspace metadata directory on fixed
local NTFS and stable native Codex 0.172.0 or later, stable native
Antigravity CLI (`agy.exe`) 1.5.20 or later, or stable native Claude Code
(`claude.exe`) 2.1.332 or later. The installed CLI must pass its
startup capability checks. macOS delivery was verified with Antigravity `agy`
1.5.25, Claude Code `claude` 2.1.332, and OpenCode `opencode` 2.4.5, and
Windows delivery was verified with Codex 0.174.0, Antigravity 1.5.25, and
Claude Code 2.1.358; newer
stable versions are admitted by compatibility evidence, not by a claim about
every model or release. Antigravity, Claude Code, and OpenCode image
attachments require the standard launch arguments, which allow an optional
model selection.
On Windows, shorten the prompt or remove attachments if Antigravity image
delivery exceeds the operating system's command-line limit.
Paste a screenshot, drop image files onto the highlighted composer, or choose
**Attach images**. Review the thumbnails and use
**Remove** before starting. PNG, JPEG, and WebP are supported, up to eight images,
5 MiB each and 20 MiB total. The composer shows the attached count and total
size. An image-only start asks the agent to describe them.
Unsupported coding tools retain the draft and explain why Start is disabled.
In current source builds, already-running terminal sessions across all coding
tools and shells also accept dragged local files, the **Attach image** button
in the terminal header, and pasted clipboard images (`Cmd+V`, `Ctrl+Shift+V`,
or Paste, saved privately per session up to 64 images / 100 MiB and cleaned up
on Forget; Windows clipboard image persistence requires fixed local NTFS).
Normal text paste and macOS `Ctrl+V` passthrough stay unchanged.
Published installers may not include image attachments yet.


With an explicit Codex model selected, **Reasoning effort** offers the values
reported by that installed coding tool. Hover over **Reasoning effort** to see
the selected effort's description when available. **Tool default effort** keeps
Codex's configured default. Changing the tool or model clears the effort selection.
This applies to the new interactive session, including image attachments, and
is separate from background analysis settings. Other coding tools keep their
own effort defaults. This describes current source builds; an older published
installer may not include the control.

## If a session cannot start

Current source builds show **Session could not start** in the selected session's
Terminal view, with a short explanation and a suggested check. The explanation
remains with saved history after a reload. An older published installer may show
only a generic failure toast.

For a Codex isolation-check failure, check the configured executable; for a
timeout, check that it responds to `--help`. Excessive help output also blocks
startup. For a process-start failure, check the coding tool's executable and
working directory. For terminal resource errors, check available system
resources. Integration errors point to Settings; instruction errors point to
workspace access. An unexpected failure asks you to check sidecar diagnostics.

Current source builds also stop the native process group or Job owned by a short
coding-tool check, including wrappers, after success or failure. If ownership or
cleanup cannot be established, the check fails rather than accepting uncertain
capability evidence. Too many active or finishing checks can temporarily report
unavailable; retry explicitly after they finish. This does not stop your existing
shared coding-tool daemon or guarantee cleanup of deliberately escaped processes.
Older installers may predate this behavior.

After fixing the cause, use the existing explicit start or resume controls.
OrkWorks does not retry automatically. A new admitted attempt clears the previous
explanation. The message does not include coding-tool output, tokens or paths.
If saving session state fails, a visible explanation may not survive a restart.

In current source builds, choose **Prepare bug report** in the **Session could
not start** notice to draft an editable report before copying it locally. The
draft includes only allowlisted fields: desktop build and packaging mode,
platform, built-in coding tool (or `Custom coding tool`), coding-tool version
when known, startup failure category, operation, timestamp, and fixed summary,
plus spaces for reproduction steps and expected behavior. Local paths, prompts,
session titles, raw command output, and credentials are excluded automatically.
If version metadata is missing — including in a packaged build without version
metadata — unavailable fields are marked explicitly as `Unavailable`, and you
can still review, edit, and copy the exact report text locally. Published
installers may not include this bug-report draft yet.

## Switch without stopping the work

In current source builds, the header shows the selected session title,
current central view and coding tool (using its registered name when available).
Hover over a truncated title or coding-tool name to see it in full. Session
controls are grouped separately from workspace Actions and contextual Details.

Select a session to return to its terminal. Switching away does not stop its
process: other sessions keep running while the backend remains alive. Recent
terminal history is replayed when you return. Closing the application is
different; live processes do not survive a backend restart.

## Select, copy, and paste in the terminal

In current source builds:

- **Mouse-tracked TUIs:** hold **Shift** and drag on Windows or Linux (or hold
  **Option** and drag on macOS) to select terminal text even when a CLI enables
  mouse tracking. Holding **Shift** and dragging with no existing selection also
  starts a fresh selection on Windows and Linux when mouse tracking is off.
- **Keyboard copy and paste:** on Windows and Linux, **Ctrl+Shift+C** copies
  selected text without interrupting the session, **Ctrl+C** copies and clears
  active selection or sends `SIGINT` when nothing is selected, and
  **Ctrl+Shift+V** pastes into a live interactive terminal. On macOS, **Cmd+C**
  copies selection and **Ctrl+C** always sends `SIGINT`.
- **Context menu:** right-click inside a terminal to **Copy**, **Paste** (live
  interactive terminals only), or **Select All** without forwarding spurious
  mouse bytes to mouse-tracked TUIs.

Older published installers may not include these terminal copy and context-menu
improvements yet.

## Jump between sessions

In current source builds, choose **Jump to Session** in the Sessions header or
**View** menu. In a narrow sidebar, use the magnifying glass in the header.
The picker searches **All loaded sessions** in the current workspace across
Active, Closed, and Archived states, regardless of the sidebar **State** filter.
A new installation also assigns **Ctrl+P** on Windows/Linux or **Cmd+P** on
macOS; change it under **Settings > Hotkeys**. An upgrade leaves that shortcut
unset if another saved action already uses it. The picker shows the saved
shortcut (or that none is set) and searches only loaded sessions in the active
workspace, not unloaded history. Search by title, branch, worktree folder name,
coding tool, lifecycle or attention status, or dirty worktree status. You can
combine words from different fields. Each word must match the same session.
Results show the coding tool, status (including Closed or Archived, known
terminal outcomes, and dirty worktree status when applicable), and available
branch and worktree names; recently selected sessions are marked **Recent** and
appear first. Branch and worktree names each use one preview line. If a name is
clipped, use **Full names** beside **All loaded sessions** to expand the names
in place or collapse them. Search matches the full names either way. While the
picker is open, Tab moves between **Close**, **Full names** when available, and
the search field. Press Space or Enter on **Full names** to toggle it. In the
search field, arrow keys move the highlight and Enter opens the highlighted
session. Escape returns to where you were. Opening a Closed or Archived session
shows its saved terminal history without resuming it. Older published installers
may not include these picker improvements yet.

## Name a session

In current source builds, open **Details**, expand **Session info**, and choose the pencil beside **Title**
to rename a session. **Save** keeps your title until you choose **Use automatic
title**; **Cancel** leaves it unchanged. Titles can contain up to 100 characters.
A manual title stays through later observations and conversation resets.

Automatic titles describe the task. Codex sessions can follow the saved native
thread name when an authenticated integration report arrives. An idle rename
may appear after the next report. In current source builds, a title update
during a short turn can appear after the refresh cooldown without another turn.
Other tools use Peon's naming fallback, which can refine its initial guess once
useful task context arrives. Activity summaries remain separate. Published
installers may lag these source changes.

## Close, archive, favorite, or delete a session

Current source builds have three session states—**Active**, **Closed**, and
**Archived**—plus an explicit **Favorite** toggle. Use the Sessions **State**
filter to show All unarchived (the default), Active, Closed, Archived,
**Favorites** (which shows all favorited sessions across Active, Closed, and
Archived), or **Needs attention** (loaded live sessions needing your input,
blocked, or failed). This attention view excludes history and usage-limit-only
states; it follows the same live session attention categories as Actions.
Filtering preserves your selected terminal or saved history, even
when its row is hidden.

The alert button beside **State** shows how many loaded live sessions need
attention. Select it to toggle the **Needs attention** filter. When space is
tight, choose **Live session counts** (the three dots) for the full breakdown
of Working, Needs attention, Idle, Capped, and Other (including unknown
statuses). Press **Escape** to close the breakdown. Wider layouts show the
counts inline.

A plus after the attention count means the list is partial. The breakdown
then shows counts for loaded sessions only. A loading list shows three dots
and an unavailable list shows a question mark. Neither shows a numeric
total. Recommendations stay separate from live session counts. On the
compact Sessions page, the alert and lightbulb above the navigation show
session attention and workspace recommendations, respectively.

Group headers show how many rows are shown in the current loaded State filter,
not an independent total of all saved history. Hover over a session title to
see its recorded branch and short worktree folder names when available; the
same context is available in the row description and in Jump to Session. These
are recorded location hints, not proof of current worktree availability or
session authorship.

Right-click a row or choose its **More actions** button. With the Sessions list
focused, use the context-menu key or **Shift+F10** for the selected row. Arrow
keys move through the menu; Escape returns focus. You can also toggle
**Favorite** from the session's Details panel.

In source builds with a SQLite workspace, **All sessions** lets you act on
another row while keeping your current session open. Right-click the row,
or move focus with the arrow keys and press **Shift+F10** or the context-menu
key. If the row changes, reopen the menu to see its current actions. To
resume a session, select it and use **Resume** in its details.

**Close** stops an Active session. **Archive (close first)** stops it and waits
for saved ending/history to finish before archiving. **Delete… (close first)**
asks for confirmation before stopping anything (and explicitly calls out when
you are deleting a Favorited session), then permanently deletes the record,
events, and saved terminal scrollback only after Close finishes. If Close fails
or is still finishing, OrkWorks skips the second step.

In current source builds, if closing takes longer than expected, the Sessions
list names the session and updates automatically. **Dismiss** hides the warning
without stopping the close. The warning clears when the session closes.
If you chose Archive or Delete, find the session under **Closed** and choose
that action again.

In current source builds, **Settings → Session retention** replaces legacy
count/age deletion with a staged, enabled-by-default lifecycle:

- **Auto-archive inactive sessions after (days)** (default **7**, `0` turns
  auto-archive off) moves inactive Closed sessions to **Archived**.
- **Include idle active sessions** (default **on**) also archives genuinely
  idle Active sessions, after showing an advance warning in the Sessions list,
  Details panel, and Terminal header (plus a single desktop alert when desktop
  session alerts are enabled) with one-click **Favorite (keep)** and **Archive
  now** actions. Any terminal typing, working activity, or favoriting clears
  the warning immediately, and waking from sleep preserves a full grace window.
- **Delete archived sessions after (days)** (default **30**, `0` turns
  auto-delete off) removes eligible, non-favorited Archived sessions from
  local storage at the first cleanup check when their archived age reaches
  or exceeds the threshold. [Keep older backups isolated](./privacy-requests.md)
  because they can still contain deleted sessions.

In current source builds, the separate **Brain report retention preview** in
this Settings section estimates which current-format Brain reports in the selected
workspace are old enough and unprotected. The transient threshold defaults to
30 days (`0` is off); choose **Preview** to read the inventory. The latest and
previous reports, scored comparison baseline, current-run report, and reports
linked to recommendations remain protected. An unavailable preview is not an
empty inventory. Legacy reports, routine diagnostics and unqualified storage
profiles (including Windows pending native qualification) are unavailable.
The preview does not save settings, run analysis or delete anything. Encoded
logical bytes are an estimate, not reclaimed disk space; recoverability is
unverified. Existing session and report count retention is unchanged.

**Favorited** sessions (including sessions archived under an older build, which
are automatically marked as Favorites on upgrade) and archived sessions with
dirty managed worktrees are protected from automatic warnings, auto-archive,
and auto-delete. Unfavoriting an already-Archived session resets its archive
timestamp so it receives a fresh full deletion grace window.

In current source builds, archiving or deleting a session created with **New
worktree** removes its managed worktree only when the worktree is clean and no
other live session is using it; its Git branch is always preserved in the
repository. If the managed worktree has uncommitted changes (including untracked
files, `.env` files, or edited hook files) or removal fails, OrkWorks keeps the
worktree on disk, flags the session row as **Dirty worktree** or **Worktree
cleanup failed**, and offers **Open in VS Code**, **Changes**, **Restore to
Closed**, and **Remove worktree** retry actions in Details (for Delete, a toast
reports the preserved worktree path). Once a managed worktree is removed on
archive, Resume, Changes, and Review fail closed while noting the preserved Git
branch. Published installers may not include managed-worktree cleanup yet.

Choose **Restore to Closed** before resuming an Archived session. Restoring
does not start a process; it moves the session back to Closed with a fresh
auto-archive window and preserves its activity timestamps and Favorite flag.
Only deleting the selected session record clears the selection. If later
evidence cleanup fails after record removal, the missing row is reconciled
while the cleanup error remains visible.

Archive and Favorites are organization in OrkWorks; they do not archive the
conversation in the coding tool or accept its work. Older published installers
may still use manual-only archive and legacy `maxSessions` / `maxAgeDays`
retention settings. Downgrading to an older binary leaves v2 session-state
files unreadable so they fail closed against automatic deletion.

## Start another task in the same session

Enter your next task directly in the live session's terminal. The coding
tool manages conversation context. To change the session's display title,
open Details → Session info and choose **Rename session**; the title stays
until you rename it again or choose **Use automatic title**. To start with
a fresh conversation, use **New session**.

Current source builds no longer include the redundant title-only
**Start new task** button. Published installers may still show it.

## Continue an idle session

In current source builds, the Terminal header for a live session shown as
Idle offers **Copy continuation** (Copy continuation prompt). It copies
“Keep going with the current task.” and focuses the selected terminal after a successful copy.
Paste the prompt and submit when ready. Published installers may lag this
source behavior.

With Peon enabled and authorized, a source build can also show one suggested
follow-up below the focused terminal after the coding tool confirms a turn
has finished. Click the sentence to read the full prompt and edit it. Choose
**Copy prompt** to copy the draft, then paste and submit it yourself. Use
**×** to dismiss the suggestion for this turn. You may see no suggestion
if the tool is waiting for input or Peon finds no specific next step.

## Resume an ended session

In current source builds, select an ended session and use the Resume split
button beside its title or in Details. The main button resumes the preferred
available option. Press **Enter** in the Sessions list to run the same action
for the selected ended session. When Resume is unavailable, **Enter** opens the
terminal or saved output. The arrow opens other choices and explains
unavailable ones.
Exact resume starts directly. A folder or repository fallback may open a
different conversation, so it first shows a warning with **Cancel** and a
confirmation naming the chosen scope. Cancel leaves the session unchanged.
Resume support varies by coding tool. An option that becomes unavailable fails
with an explanation rather than switching to another scope. Published installers
may still use the earlier resume controls.

For an exact OpenCode resume, current source builds ask OpenCode where its
database is and check that the saved conversation exists there. The check
keeps `OPENCODE_DB` and selected configuration and data paths. If a wrapper
uses other variables to choose a database, make sure the check and the
interactive tool use the same store. If verification fails, check the
executable and database settings before trying again.

## Open a session in its desktop app

In current source builds, OrkWorks checks which desktop apps are installed
when it starts. Restart OrkWorks after installing an app to refresh **Open in…**.
The menu uses the selected session’s details. OrkWorks verifies the destination
when you choose it.

Built-in Codex sessions can open the same conversation in **ChatGPT**.
Built-in Claude Code sessions can open in **Claude** after you explicitly
**Close** the session in OrkWorks. Opening never closes a running session for you.

The exact native conversation ID must have been captured. The menu explains
missing IDs, unsupported tools or custom configurations, and missing desktop
apps. Claude also requires a supported CLI version, platform and subscription
login. If opening fails, the error stays in the menu. OrkWorks never substitutes
the most recent conversation or starts a new one. Published installers may not
yet include this action.

When Visual Studio Code has a registered desktop application link handler, the
menu also offers **Visual Studio Code → Open project folder**. It opens the
session's reported task worktree, or its working directory when no task worktree
is reported. This works for any coding tool and does not require a captured
conversation ID or a closed session. An unavailable project directory disables
the option with an explanation. This opens the folder in the editor; it does
not transfer the coding conversation. Published installers may not yet include
this option.

## Find the next thing to inspect

In current source builds, **Actions** shows session attention followed by
workspace recommendations. It opens in the right inspector in a wide window and
as a temporary page in a narrower window. Session attention and recommendation
counts stay separate; loading, partial and unavailable information is labeled.
The toolbar's **Actions** control includes both counts. Choose it to open the
overview. The arrow beside it is **Show next action**. In a narrow toolbar,
the alert icon shows attention and the lightbulb shows recommendations. A
plus marks a partial count, three dots mean loading, and a question mark means
unavailable. Hover over **Actions** for the full labels.

The content toolbar stays on one row across views. When session controls
no longer fit, choose **More commands** (the three dots) to reach them.
Press Tab to move through the commands and Escape to close the menu.
Session usage-limit status remains in the session list and Details. The
unfinished standalone Capacity destination has been removed from current source
builds; its dashboard is deferred.

**Show next action** reveals and focuses the first current item. Inspecting it
keeps your selected session and unread attention unchanged. Choose **Open live
terminal** (or **Open terminal/history** for historical rows) to switch sessions
or **Open recommendation** to use the existing recommendation controls. Close
Actions to return to the previous central view. Changed or missing items require
a new inspection before their details become current.

In current source builds, **Settings → Hotkeys** and the **View** menu also let
you assign optional shortcuts for **Review**, **Changes**, **Actions**, **Next
Action** (the same non-selecting two-step inspection), and **Jump to Next
Attention Session** (an explicit session-switching shortcut that cycles live
sessions in Needs You, Blocked, Failed order with wrap-around, acknowledges only
the selected session, and shows a brief notice if none needs attention). All
five start unset so existing saved shortcuts remain intact; saving validates
against duplicates, reserved OS or application menu chords, and native terminal
control chords. Older published installers may not include these shortcuts yet.

When a live session enters **Needs You** and the coding tool supplies a verified
wait reason (Codex or qualified Antigravity OSC 7501 status, Claude Code or
GitHub Copilot CLI notification hooks, or OpenCode V2 permission/question
events), current source builds show **Needs approval** or **Question** in the
sessions list and **Actions** overview (and **Needs you · Approval** or **Needs
you · Question** in **Details**). When only the wait state is known — including
auth prompts, mixed waits, legacy Codex hooks, Peon inference, or
remembered sessions — OrkWorks keeps the generic **Needs you** label. Switching
to the live terminal focuses it without sending any input or answering the
prompt. Published installers may not include this overview or wait-reason
display yet.

In current source builds, if Peon mistakenly flags **Needs you**, choose
**Dismiss Peon alert** (the check mark in the Sessions row). This clears
only that alert. It leaves the terminal alone and keeps automatic observation
on. If the alert changes while you click, review the refreshed row. Coding
tool prompts have no dismiss button. Older installers may lack this control.

In current source builds, you can also override a live session's status from
**Details → Session info → Status override** (choosing **Working**, **Idle**,
**Needs you**, **Blocked**, or **Failed**). Your manual status takes priority
over automatic Peon and coding-tool status updates until you choose **Restore
automatic** (or **Automatic (observed)**) or the session ends. Published
installers may not include manual status overrides yet.

## Get alerted when a session needs you

In current source builds, a new **Needs You** wait shows an **Open session**
toast when you are elsewhere in OrkWorks. In **Settings → Notifications**, turn
on **Desktop session alerts** to get an operating-system notification while
OrkWorks is in the background. Select the notification to return to the session.
Desktop alerts use a generic message.

Alerts wait until an open dialog closes. Check **Actions** for waits that were
already present when you opened the workspace or that are still pending after
an alert disappears.

## Saved shell layout

Current source builds use a fixed arrangement of Sessions, Terminal and an
optional inspector. An upgrade notice explains that the earlier saved panel
arrangement is retained. Dismiss the notice to acknowledge it; the legacy
arrangement is not deleted.

In current source builds, choose **Collapse sidebar** at the top of the
sidebar, beside the workspace controls, to leave a narrow icon rail. Hover an icon
for its label; New session, Recommendations and Settings remain
available. **Expand sidebar** restores the session list at its saved width.
The header's **Workspace** menu keeps workspace switching available. Narrow
windows use the temporary Sessions page instead of the rail.

The right inspector overlays the main view with a subtly translucent background
by default. Choose **Pin inspector** to make it opaque and reserve space beside
the main view; **Unpin inspector** restores the overlay. The pin preference is
saved across restarts, and Reset Layout returns it to unpinned. With keyboard
focus inside the inspector, **Escape** closes it and restores focus to the
control that opened it. Clicking outside an unpinned Details
or Actions overlay hides it without interrupting the clicked control.
Pinned inspectors stay open. Narrow windows keep the temporary inspector page.
When a document is open and the header is too narrow for both view buttons,
choose **More panel views** (the three dots) to switch between **Details** and
**Document**. Press **Escape** to close the menu and return to its button.
This describes current source builds; published installers may differ.

Details starts with a session menu: **Changes** and any legacy **Plan** open in the main
view, while **Activity** shows recent checkpoints inside the panel. The Activity
entry and session list use the last recorded activity for live sessions. A
terminal redraw alone leaves that time and the row’s sort order unchanged.
When activity time is missing, the desktop can show terminal output or a
Peon observation instead. **Session info** shows **Last terminal output**
separately for live sessions, including redraws.
Choose **Session menu** to return from Activity. Expand **Design & plan** to find
branch documents, or **Session info** to see attention and its source, the
recorded task summary with its own provenance, and the recorded Git location
before session metadata, title editing, and diagnostics. Worktree change totals
describe the worktree shared by sessions, not edits attributable to this session;
unavailable totals are omitted and older Git facts are labeled as recorded.
Changing the inspected session returns to the menu with Session info collapsed.

If saved layout preferences cannot be read, the shell uses defaults and offers
**Reset Layout…**. Its native confirmation dialog asks before rebuilding those
preferences. Cancel keeps the current view and leaves the saved data untouched.
Published installers may still use the earlier panel layout.

## Read the signals

Peon is OrkWorks’ AI observer. With a provider configured, it reads recent
terminal output and produces summaries and attention signals. Some coding
tools can also report events through an explicitly installed integration.
In current source builds, the OpenCode integration follows the main conversation.
It reports **Working** during model steps and **Needs You** for an explicit
question or permission request. Once the integration reports attention, Peon
continues to update summaries while OpenCode controls the status. Update the
OpenCode integration through Settings and start a fresh session for this behavior.
Current source builds also read Codex's own terminal status: manual prompts
show **Needs You**, while automatic approval review stays **Working**.
This works without reinstalling hooks. Codex versions that do not emit this
status retain the earlier hook behavior, which can show a false wait during
automatic review. Published installers may have earlier behavior.

Codex terminal detection is best effort and can miss an uncommon prompt.
A status you set yourself, or one explicitly reported by an agent, remains
protected. Peon still supplies summaries but does not infer **Needs You** from
chat text for Codex and OpenCode.

In current source builds, fresh built-in Antigravity CLI **1.5.16 or newer** (stable releases) sessions and built-in exact or `--continue` resumes on
**macOS arm64** use the tool’s native terminal status for **Needs You**. Native
question and permission waits clear when the tool reports working or idle;
typing alone does not clear them. This has limited coverage: native question
answering/cancellation, permission dismissal and explicit rejection were captured.
One automatically executed command completed without a permission wait. These
were agent-operated trials. Separate source-build checks exercised 1.5.17 startup
attention, 1.5.17/1.5.18 question attention and clearing, plus 1.5.18 question
cancellation and explicit command permission rejection with attention clearing
for each in the desktop UI. One 1.5.18 exact-resume desktop check also exercised
question cancellation and attention clearing, one 1.5.25 sidecar check
exercised `--continue` resume question cancellation and attention clearing, and
isolated 1.5.25 desktop checks confirmed `--continue` (**Resume latest in
folder**) startup-approval `Needs approval` / `Attention 1` and in-conversation
`Question` / `Attention 1` → Escape → `Attention 0` clearing, all with Peon
disabled.
Published installers and human-operated confirmation remain unverified. Status is
best effort and can miss or misread a wait. Explicit user/agent status stays protected.

Versions below 1.5.16, prereleases, other platforms and custom commands retain hook **Working**/**Idle**.
Peon continues summaries while preserving Antigravity attention, including during
silence, and does not infer waits from chat text. Start a fresh session after
updating a source build; existing sessions are not changed and no hook reinstall
is needed. Published installers may retain earlier behavior.

In current source builds, the GitHub Copilot CLI integration recognizes
permission and clarification prompts. Once it has reported a prompt, submitting
your next prompt clears **Needs You** and shows working. Background-agent
completion does not clear a prompt or establish that the main session is idle.
Update an existing Copilot integration through Settings to add the submission
hook; published installers may have earlier behavior.

Current source builds also map Claude Code prompt submissions and clarification
completion notifications. Once the integration has reported a prompt, submitting
another prompt clears the prior wait. A completion report for one unambiguous
clarification returns the session to working; overlapping prompts may remain
**Needs You** until you submit a response. A delayed idle notification does not
dismiss a pending clarification. Update an existing Claude integration through
Settings to add submission reporting. Notification coverage remains limited;
published installers may have earlier behavior.

In current source builds, installing or updating the Claude integration also
adds a local check for `/clear`. OrkWorks compares Claude’s session end and
start reports for up to ten seconds. On Apple silicon with a verified
Homebrew Claude Code 2.1.352 build, OrkWorks may run `claude agents --json`
locally with network and writes blocked. The listing can briefly include
names and paths from other sessions. OrkWorks discards it and logs only
whether the checks matched at debug level. This check leaves the session status and
resume target unchanged. An older integration may show that it needs an
update while its existing notification hook continues to work.

In current macOS source builds, installing or updating the Claude
integration adds a local check for delegated work. OrkWorks compares
subagent events and background task activity with the displayed status.
Only the comparison flags go to debug logs. The check leaves status and
automatic cleanup unchanged. Published installers may have earlier behavior.

When a coding tool hits its provider's usage limit, its session row shows
**Capped**, and the detail panel adds any reset hint the tool printed. In current
source builds, the **New session** coding-tool selector also shows that hint
beside capped tools, or **reset time unknown** when no hint is available. Hover
over **Coding tool** to see the full label when it is shortened to fit. These
are reported hints, not a guarantee that capacity has recovered. The
badge is framed by when the limit was detected — **Capped · detected \<time\>
ago** — so an old latch is never presented as a current fact, even after the
printed reset time has passed. Expanding **Session info** on the detecting
session also shows **Capped evidence** (the bounded terminal row, matched
pattern, scan source, and output timestamp); this clears when the latch clears
and is omitted on inherited peer displays. Sessions
sharing one coding tool show a tool-wide limit as Capped with an "inherited"
mark that clears when the detecting session recovers. In current source builds,
an OpenCode free-message limit or Antigravity's **Individual quota reached**
warning marks only the session that saw the banner. Its reset text appears
in that session's Details when available. While Antigravity is capped, the
session list uses the detection time when available. Switching to the session
and redrawing the warning leaves that time unchanged. Once a clean recheck
clears the cap, blank or wrapped terminal rows cannot bring back the old
warning from scrollback. A new warning still counts.

When Antigravity reports **Working** through its native terminal integration
or emits a fresh post-cap hook invocation, OrkWorks rechecks past pre-work
redraws and ignores older individual quota warnings once it sees a completed
command or tool row (such as **Ran**, **Edited**, or **Read**). Unsubmitted
draft typing does not clear **Capped** until a line is submitted or
Antigravity reports new work. A newer quota warning still shows **Capped**.
This applies to the session only. It doesn’t tell you how much account quota
remains.

In current source builds, open **Details** on a Capped session to find
**Continue in fresh session** first in the session menu when available.
Review the handover and choose a different coding tool if you want to switch.
For a capped Codex session, review or edit the note and click **Start with
Claude Code** to send it once in the same directory using Claude's defaults.
This leaves your saved tool choice alone. The shortcut appears while Codex is
selected, Claude is detected without a known cap, and the draft has no images.
To choose a model first, use **Switch to Claude Code** and then **Start session**.

When OrkWorks detects another coding tool without a known cap, select
**Switch to** to use its model defaults and keep your edited handover.
Remaining quota is unknown. The dialog shows when the cap was detected and
the checkpoint age when available. If the cap clears, the suggestion goes
away and your selection stays put. If there is no suggestion, check tool
usage or enable another coding tool in Settings.
The new session starts only when you select **Start with Claude Code**,
**Start session** or **Start in
new worktree**. The original session stays open. This option is unavailable
for plain shells and sessions with a managed or bound worktree.

### Transfer a linked worktree from Codex to Claude Code

For a live capped Codex session with a recorded worktree and branch, open
**Details** and select **Transfer worktree to Claude Code**. Check the path,
branch and handover note. **Stop Codex** closes the session and waits for
OrkWorks to confirm exit. Cancelling after this step leaves Codex stopped.

Check for background jobs such as builds or file watchers. Stop any that could
write to this directory. Only then tick the confirmation and choose **Transfer
and start Claude Code**. Claude uses the same linked checkout, including staged,
unstaged and untracked files. No commit, stash, checkout or cleanup is required.

Once reserved, the old Codex session cannot resume or remove the worktree.
Claude inherits cleanup duties only for an OrkWorks-managed checkout. If the
launch fails or OrkWorks restarts during transfer, inspect the session list and
the directory before recovery. OrkWorks keeps the files and blocks automatic
retries and cleanup. Keep a copy of your edits and note. Do not remove
ownership records to force a retry.

Agents that receive session instructions can report successful tests or commits
with a fresh summary. These reports refresh automatic checkpoints while preserving
explicit notes. The draft highlights issue and PR numbers from the note. Test
success is agent-reported. OrkWorks does not monitor every shell command.

When the agent reports a failed command or test, OrkWorks keeps up to three
distinct failure reports. A debugging report with a blocker and a fresh summary
can also record an unsuccessful approach. Only supported test commands and
filtered file paths are copied from the failure fields. Reports survive later
successes and explicit notes. Clearing the agent summary clears this history.
For repeated attempts with unchanged failure fields, start the summary with
`Tried/failed: ` to distinguish a new attempt from routine progress.
The capped draft includes recent reports when space permits. Review them before
Start because an earlier failure may already be fixed.

For these reports and explicit notes at an ordinary Git workspace root,
OrkWorks records the commit ID and up to three filtered source or Markdown paths.
Commit reports sample HEAD against its first parent. Other notes sample tracked
edits. Missing paths do not imply a clean workspace. A capped handover warns if HEAD changed,
even on the same branch. A match only covers the last check. Review
uncommitted edits separately. **HEAD unverified** means the comparison
was unavailable, including for older checkpoints.

A resumed session whose limit status is not yet known shows a muted **Checking
capacity** note instead of presenting its prior attention as verified; the
note disappears when the state settles. Published installers may summarize or
omit these marks.

Use a signal such as waiting for input as a reason to inspect the session.
An inferred summary can be wrong; it is not proof that tests passed or work
is complete. Integration coverage varies by coding tool.

The session details keep its working directory and Git context near the
conversation. OrkWorks shows context; your existing tools still create
branches, manage worktrees, and merge changes.

In current source builds, expand **Session info** in Details to see the Git row
with live uncommitted changes,
for example **3 files · +124 −37**: changed files, added lines, and removed
lines. It includes staged edits, unstaged edits, and non-ignored new files.
Pure renames contribute no line changes. Binary files count toward files but
contribute no lines. Sessions sharing a
worktree show the same totals; the counter does not identify which agent made
each edit. Git results are reused for five seconds; committing or undoing
changes updates the counter on the next Git refresh after that window.
Current source builds update activity separately from Git and document summaries.
Details shows when those summaries are being checked, may be out of date, or
are unavailable. Git/document checks normally start every five seconds during
output activity and every 30 seconds when quiet; slow checks can take longer.
Information is marked out of date after five seconds, including between idle
checks. Explicit refresh requests a new check immediately. Opening a document or performing an action
still validates its current location. Older app/sidecar combinations retain the
previous full-refresh behavior. This does not establish installer availability.
Line totals are omitted when they cannot be read. A stalled Git scan is stopped after
five seconds, leaving Git facts unavailable instead of displaying clean or zero
counts. Session refreshes can recover after the filesystem problem is fixed.
Git status errors also leave these facts unavailable. When only line totals
cannot be read, the dirty state and file count remain visible.

Shared dirty-worktree warnings count active sessions across subdirectories of
the same checkout. Separate worktrees, clones, nested repositories and submodules
remain distinct. Archived, inactive and unavailable sessions do not increase the
count. Sharing a dirty linked worktree receives the shared-worktree advice too.

## Inspect Git changes

In current source builds, select a session and choose **Changes** in the main
toolbar, or open **Details** and choose **Changes**. Changes opens in the
main window with a filterable file list beside a read-only diff. Choose a file
to inspect it, and switch between **Unified** and **Split** layouts. Line numbers,
addition/deletion markers and basic syntax coloring help you read the patch.
Large diffs initially show 1,000 rows; **Show next** reveals more. The entry is
available even for clean worktrees, which may still contain branch commits.

Use **Comparison** to distinguish two views:

- **Uncommitted changes** compares HEAD with the working tree, combining staged,
  unstaged, and non-ignored new files into one net diff.
- **Branch changes** shows committed changes from the merge base with the
  selected **Base branch** to the current HEAD. It excludes uncommitted edits.

Current source builds support an explicit task-worktree report from the agent.
When a coding agent starts in one checkout but works in another, its reported
task worktree takes precedence over the harness, process and launch directories.
Details and Changes label the directory source. Without a report, the fallback
is labeled; a missing reported worktree shows unavailable rather than silently
switching back to the launch checkout. Temporary commands elsewhere do not
change the binding. This requires the matching source build and updated Codex
integration; it does not establish availability in older installers.

File/symlink conversions appear as one changed file with removed and replacement
content. Their line totals describe net content changes across the conversion.
Symlinks display their target text.

Expand **Comparison details** to see the full worktree, directory source,
baseline and commit IDs. Branch and capture time stay visible. Base choices use
local refs; the viewer never fetches. Choose **Refresh** to capture newer changes.
Sessions sharing a worktree show the same changes; this does not identify which
session made an edit. Limits and unavailable/binary content are labeled, and an
incomplete comparison is not reported as clean. Reading changes never stages,
discards, edits, commits, approves or submits work to a coding tool.

Refreshing the same file preserves your scroll position and any extra diff rows
you have revealed. Switching files or comparisons starts at the beginning. In
current source builds, switching directly between **Review** and **Changes**
through the toolbar buttons keeps your document paragraph, comparison, base
branch, selected file, diff layout, revealed rows, and hunk position in memory
while the content, branch, and worktree stay unchanged, and announces any reset
when they change; leaving via **Terminal**, Escape, another view, or selecting
a session starts fresh on the next open.

The terminal session keeps running while you review. **Terminal** in the main
header or Escape within Changes returns to it without sending input. Selecting a session
leaves Changes for that session's terminal. The existing Sessions sidebar remains
available at wide widths; narrow windows keep the normal Sessions page. When
space is limited, the file list stacks above the diff. These instructions
describe source behavior; an older published installer may not include the viewer.

## Scroll a terminal

Use the mouse wheel or scrollbar to look back through terminal history. Some
coding tools run a full-screen interface that captures mouse input, so the
wheel scrolls that tool's view instead. Current source builds keep small
trackpad gestures responsive and combine continued movement into controlled
scrolling in these full-screen views. OpenCode is one: if the wheel does
nothing there, scroll with OpenCode's own keys — `PageUp` / `PageDown` by
page, `Ctrl+Alt+Y` / `Ctrl+Alt+E` line by line, and `Ctrl+Alt+U` /
`Ctrl+Alt+D` by half page.

In current source builds, a lagging live terminal catches up from recent
output. If some output has already left the replay window, the terminal shows
**Some terminal output could not be recovered.** The live screen and
scrollback are cleared before the remaining output is replayed. Saved output
is still available through historical replay.

## Read a plan

In current source builds, expand **Design & plan** in Details to see two ordered steps:
**Design / specification**, then **Implementation plan**. Select either available
document to read it in the main work area. The section starts collapsed and
matches the Changes and Activity rows. Sessions using the same repository
and branch share the pair. The sharing count includes active and closed
sessions, not archived sessions. Archived documents remain readable when
available. OrkWorks can recover documents from local branch history and
uncommitted changes when an agent report was missed; unchanged
documents inherited from the base branch are not automatically attached.

Each step defaults to its latest document. Selecting a terminal document link
pins that step; **Use latest** restores automatic discovery. A missing step or
unavailable pinned file remains visible when the section is expanded. The source disclosure explains how the
document was found. These steps display documents only: the coding workflow
owns approval, completion and execution gates. Older documents remain accessible
through Changes. Published installers may predate this source behavior.

In current source builds, malformed or unsupported saved branch choices offer
**Reset saved document choices**. Confirmation clears both steps' choices and
pins for all sessions sharing that branch, after preserving the old record.
Markdown documents remain unchanged, then normal discovery resumes. A newer app
may understand an unsupported record, so reset is always explicit. If storage
cannot be preserved safely, check storage access and try again; nothing is reset.

In current source builds, select a session with an associated readable plan or
specification, then choose **Review** in the content header or View menu, or
the matching document step in Details (**Plan** for a legacy association). The document replaces the terminal in the main work
area. **Back to Terminal** returns to the same session's terminal or saved
history, including in narrow windows. In short or enlarged windows, the Review
heading and controls can scroll out of the way while the document retains its
own scroll position. Escape also returns when focus is in the Review document
or its navigation controls. Focus returns to the opening
control when it is still available, or to the terminal when Review was restored
or opened from terminal input through the View menu. Cancelling workspace
selection or failing to open a remembered path preserves the current plan;
Review actions pause while a workspace selection is pending.

Use **Refresh plan** to read the current document again. If it has moved or is
unreadable, Review clears the old content and offers Retry, including when the
first read fails. If a saved Review cannot be revalidated when opening a
workspace, OrkWorks stays on Terminal and explains why. Opening, refreshing,
closing or restoring Review sends no prompt. For a live session, the separate
**Request independent review** button explicitly asks its coding tool to review
the plan, delegating when supported.

If saved navigation cannot be read, the shell explains the problem and offers
**Rebuild navigation…** for a corrupt or unsupported record. Rebuilding requires
native confirmation; cancelling keeps the saved record intact.

Published installers may still use the earlier Review tab; these instructions
describe current source behavior.

## When a signal looks wrong

Check the terminal first, then the selected provider and coding-tool
integration in Settings. A quiet terminal, an unavailable provider, and an
agent waiting for input are different situations. Report reproducible
problems through [GitHub issues](https://github.com/Rambolarsen/orkworks/issues).
