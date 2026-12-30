---
type: "User Guide"
title: "Try OrkWorks"
description: "User guide to try OrkWorks in OrkWorks."
tags: ["orkworks", "user-guide"]
---

# Try OrkWorks

Bring one project and one coding tool. OrkWorks gives you a place to run the
session, follow its progress, and see when it needs you.

OrkWorks is in early alpha. These guides follow current source; an older
installer may not include every feature described here.

The source desktop app starts in the workspace picker. If you need a coding
tool, select **Install a coding tool** in **Getting Started** to open the
[setup guide](./coding-tools.md#before-your-first-session) in your browser.
Sign in to the tool and check that it starts in your terminal.

To open your first project, choose
**Open workspace…** under **Getting Started** and select your project folder.
If you cancel or the folder fails to open, you can try again. Once a workspace
opens, clearing workspace history won’t bring the guide back.

If **New session** only offers Shell, select **Open Coding tools** to check
which tools are enabled in this workspace. After installing an enabled tool,
or if a check fails, select **Retry detection**. A message lists the tools
OrkWorks found. Select a name in the message to return to your draft with
that tool selected. The session only starts when you launch it. You can
also choose a tool from the menu or keep using Shell.
If no tools are enabled, enable one in Settings first.

To read the steps again, choose **Help → Getting Started**. On Windows, press
**Alt** to reveal the menu. Select **Close** or press **Escape** to return
to your work.

On later visits, select a pinned or recent workspace to reopen it, or choose
**Open other folder…** to browse. Pinned and Recent show full paths for
workspaces with the same folder name. You can browse while history loads or
choose **Retry history** if the list fails to load. If history is corrupt,
OrkWorks reports the problem and preserves the original file.

## Get the app

<DownloadLinks />

The release pipeline targets Apple Silicon macOS and Windows x64. Historical
alpha installers were unsigned and may require the platform-specific bypasses
described in their release notes. A credential-backed release is a separate
artifact: its macOS DMG/ZIP and Windows NSIS installer are uploaded to a draft
GitHub Release only after the protected workflow passes signing, metadata,
checksum, and native verification gates. Check the [releases page](https://github.com/Rambolarsen/orkworks/releases)
for the notes attached to the specific artifact you downloaded. Linux and
Intel macOS remain source/local-build paths.

## Run from source

Install Git, Node.js 26, pnpm, and stable Rust with Cargo. Native build tools
are also needed: Xcode Command Line Tools on macOS, the C++ build tools on
Windows, or your Linux distribution’s compiler toolchain.

Install and authenticate at least one [coding tool](/docs/user/coding-tools)
and confirm it works in your normal terminal first.

```bash
git clone https://github.com/Rambolarsen/orkworks.git
cd orkworks/apps/desktop
pnpm install --frozen-lockfile
pnpm dev
```

Use the pnpm version declared by the desktop package. See the
[pnpm installation guide](https://pnpm.io/installation) for setup.

The first start builds the Rust backend before opening the desktop app, so
it can take longer than subsequent starts. Keep the development terminal open
while using the app.

## Windows window controls

In current source builds, the OrkWorks icon and workspace name share one top
bar with the native minimize, maximize, and close buttons. Drag an empty part
of that bar to move the window, including while a dialog is open. Press **Alt** to reveal the application menu;
menu keyboard shortcuts remain available while it is hidden.

## Start your first session

1. Open or add a workspace: a Git repository you want to work in.
2. Open **Settings** and review **Coding tools**. Enable the tool you installed
   and check its detection status.
3. Choose **New session**, enter a small task you can verify, select the coding
   tool and optional model, then choose **Start session**. The session uses the active
   workspace.
4. Work in the embedded terminal as usual. The sessions list and Details panel
   keep the session’s context nearby.
5. To enable AI observation, configure a model provider and Peon selection in
   Settings. Check that the provider works before relying on its summaries.

In current source builds, open **Settings → Model providers → Workspace
permissions**. Check the workspace and Peon model. Choose **Review Peon
disclosure for approval**, read what Peon can send, then choose **Confirm
Peon approval** if you agree. **Authorized** means the permission matches
the current setup. It does not confirm that a model request succeeded.

In current source builds, **Restoring Peon configuration…** means OrkWorks
is checking the saved selection. If **No provider applied** appears, choose
a Peon provider and model below and click **Apply**. Checks with no applied
provider do not count toward failed sessions or the repeated failure notice.

If Peon is already authorized, choose **Review disclosure** to revisit the
details. Expand the active session count to see the exact time of the latest
successful inference across active sessions in this workspace. That result
can predate a provider change. The counts show sessions whose latest attempt
is in progress, failed or blocked. Failed or blocked attempts automatically
expand the summary. Open
the session’s details for Peon diagnostics. An idle session may have no
recorded success yet. Opening Settings does not trigger an inference.

In current source builds, **in progress** includes sessions waiting for a
turn. Peon runs up to two automatic observations at a time across sessions.
The provider timeout and two-minute health timer start when Peon dispatches
the request. You can leave the sessions open without resending work.

In current source builds, **Check Peon health** appears in the workspace
when OrkWorks sees two failed attempts for the same live session within
ten minutes without an intervening success, or an attempt still running
after two minutes. The notice clears on recovery. Idle time alone never
triggers it. This notice stays in the app.

Taskmaster checks its two permissions in sequence. If the preview fails,
choose **Retry Taskmaster check** to read them again without approving
or revoking either permission.

On Apple silicon, current source builds offer **Trust verified Codex updates**
or **Trust verified Claude Code updates** during review for eligible built-in
Homebrew installations. For Claude Code use the standard `claude-code` cask
at `/opt/homebrew/bin/claude`. Wrappers, overrides and alternate channels
require a separate exact-path review. An authorized row shows the saved choice,
such as **Verified Claude Code updates enabled** or **Current Codex path only**.
The checkbox starts unchecked on every new review, even
when updates are enabled. Cancel to keep your saved choice. Confirming
with the box unchecked replaces it with approval for the current path.
Select it to check the release against a signed list from GitHub. Confirm the
new review separately for Peon, Taskmaster on request and automatic Taskmaster
as needed. Existing approvals remain tied to the exact path. A changed model,
a downgrade or an unverified build still needs review. Before downgrading
OrkWorks, revoke each update permission or review it with the box unchecked.
Older builds cannot read a permission file containing update grants.

If a notice says Claude Code could not be verified, check the installation
and connectivity, then refresh permissions. A new release may take time to
appear in the signed list. You can wait or review the current path only.
An unavailable proof never grants permission.

If a coding tool update changes an exact-approved executable path, choose **Review
permissions** in the workspace notice and review the affected uses again.
You can approve Peon independently of Taskmaster. There is no need to revoke
all grants first. If a selection change is blocked by a failed revocation,
resolve the reported issue and retry the change. Published installers may
show different controls.

Current source builds also leave missing, invalid, backup or migrated settings
pending until Peon authority is durably revoked. Open a workspace to finish
recovery; desktop preference writes and Peon approval are paused while it is
pending. If it fails, inspect **Model providers → Workspace permissions**, resolve
the authority issue, and choose **Retry settings recovery**. If the settings
file is recovered but syncing the provider fails, retry remains available and
only Peon provider changes and approval remain paused. Recovered settings do
not reauthorize Peon dispatch; ordinary current-primary restoration does not
discard existing grants.

Current source builds show session creation in the main content pane, including
when the workspace has no sessions. Published installers may still use a popup.
**Cancel** returns to the previous view.

Add another session when you have separate work. Select a session to focus
its terminal; switching does not stop the others while the backend is alive.

## How Settings changes are saved

In current source builds, Settings distinguishes changes that need **Save**
from immediate actions and displays pending, saved, or failed outcomes:

- **Coding tools**: enabling an integration-capable tool immediately saves
  the merged selection and checks that tool's integration. Install or repair
  requires native confirmation when a mutation is planned. Turning a tool off
  or enabling a tool without an integration remains a draft until Save (or
  another immediate enable saves the merged selection). Integration cleanup
  waits for Save; declining confirmation can leave a saved selection with an
  integration still needing attention. Expand individual tools for diagnostics,
  executable paths and configuration.
- **Model providers**: verification discovers available Peon models; **Apply**
  tests and applies the selection, and **Save** persists that matching applied
  selection. Changing the selection or refreshing models requires a fresh
  Apply. Workspace permissions actions have their own controls.
- **Recommendations** and **Hotkeys**: use their own Save buttons.
- **Appearance**, **Notifications**, and **Debug & diagnostics**: changes save
  immediately; Session retention day values save when you leave their fields,
  and its active-session toggle saves immediately.

Closing Settings does not undo operations that already applied or saved.
Updates and retention previews use their own explicit actions.

## Your data and model providers

OrkWorks stores session metadata and recent terminal history locally under
`~/.orkworks/`. App settings are stored in the operating system’s application
data directory.

Local storage does not mean all inference stays local. Your coding tools
communicate with their configured services. When enabled, Peon sends recent
terminal context to its configured model provider, which may be remote or
local. Choose providers appropriate for the data in your workspace.

## If you get stuck

- **Coding tool not detected:** confirm the command works in your terminal,
  then check its command path in Settings.
  In current source builds, automatic version and image checks and Codex
  launch compatibility checks pass only launch, profile, temporary directory
  and locale settings. If a wrapper
  needs other environment variables, try the tool’s executable directly.
- **No useful summaries:** check the configured model provider and Peon
  selection. Optional coding-tool integrations can improve direct signals.
- **Source build fails:** check Node, pnpm, Rust, and native build tools first.

For a reproducible problem, [open an issue](https://github.com/Rambolarsen/orkworks/issues)
with your OS, version or commit, and the error. Remove credentials and private
terminal content before sharing logs.

Next: [Follow your sessions](/docs/user/sessions) or
[meet Taskmaster](/docs/user/taskmaster).
