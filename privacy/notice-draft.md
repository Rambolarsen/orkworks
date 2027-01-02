# OrkWorks privacy notice — working draft

**Draft 3 · 24 December 2026 · No effective date.** This text describes
[development source f5d05d90](https://github.com/Rambolarsen/orkworks/tree/f5d05d90601119779e3d0aa426dcb2a9df82f842)
with the [knowledge update control](https://github.com/Rambolarsen/orkworks/issues/3490).
It also covers the proposed [Next Prompt](https://github.com/Rambolarsen/orkworks/pull/3874)
behavior. Published installers may differ. The [release checklist](operations.md#before-publishing)
identifies decisions still required. Do not present this draft as an effective notice.

## Who handles your information?

The person or organization running your workspace chooses what to put in it
and which coding tools to use. If you use a work device, ask your organization
who is responsible for the workspace and its providers. Someone whose details
appear in a terminal, screenshot or ticket may have no OrkWorks account.

The project also provides a website, downloads, reference updates and support.
**Pending confirmation** — the responsible operator's legal name, location,
private contact and any applicable representative or data protection officer.

## What stays on your device?

OrkWorks saves session details so you can reopen work. These can include
workspace paths, titles, coding-tool identifiers, terminal output, events,
attached images, observations and reports. Terminal output and screenshots
can contain other people's information or secrets. Review them before sharing.
Local debug output can include counts of idle turns and suggested prompts
received or shown, plus flags for prompt validation and availability. These
entries omit the prompt text and session identifiers.

In **Settings → Privacy** you can remember interest in OrkLore for the
current Git workspace. The app saves a local marker derived from the path
and filesystem details. Turn the switch off to remove it. Restoring a
backup may bring the preference back. This choice never starts a study
or sends data.

Settings, temporary files, diagnostics and recovery copies can also contain
information about your workspace. The [local data guide](../docs/user/privacy-requests.md)
describes where to inspect these records.

In current source builds, Codex hooks ask the local sidecar whether a
temporary check is active using the session credential and observation time.
If you confirm a check, the sidecar compares turn and tool-use identifiers
in memory. You see numbered matches, event order, field presence and
delivery outcomes. No prompt, tool input or response content is included.
Recording stops at 16 events or 15 minutes. The preview disappears after
at most ten minutes. Older hook files can remain on the device indefinitely.

With the Claude integration installed, current source builds on Apple
silicon can check Claude’s local session list during a clear. The listing
may include other sessions’ names, paths, IDs and status. The check blocks
network access and writes, discards the listing and records only match
flags in debug logs. Updated macOS integrations also check for subagents
and background jobs. A local reporter filters the hook payload and sends
a hashed child identifier and task presence to the sidecar. Updated
POSIX reporters also hash the Claude prompt identifier with the launch
generation so the sidecar can match jobs to submissions. These hashes
stay in memory for the launch. Only comparison flags reach debug logs.
Remove the integration to stop future hook checks.

In current source builds, the OrkWorks status line for Claude Code can
report usage percentages and reset times locally during a turn, even with
Settings closed. The sidecar keeps the latest workspace-scoped reading in
memory and in private workspace metadata (`claude-quota.json`) together with
a hash of the configured Claude Code launch command (not the raw path) until
another reading replaces it, all reported windows expire and are pruned on
refresh, or the file is removed. Refresh shows unexpired windows only for the
matching workspace and configured command. Closing the panel clears the
display. Remove `~/.orkworks/workspaces/<hash>/claude-quota.json` and restart
the sidecar to clear the stored reading immediately.

In **Settings → Coding tools → Usage**, a manual refresh may retain the
last reading for Codex or modern GitHub Copilot when the tool confirms the
same account before and after an internal quota error. OrkWorks keeps the
reading, original observation time and a process-local account comparison key
in sidecar memory only, not in saved settings, files or logs. Raw account
IDs, credentials and responses are not retained. The cache is bounded to the
last checked workspace and configuration; a sidecar restart removes it.
The panel drops readings when it cannot verify scope or reach the sidecar
and does not restore a reading after the panel has been reopened.

In **Settings → Session retention**, the source defaults archive inactive
sessions after seven days and delete eligible sessions after 30 days in the
archive. Idle active sessions get a warning. You can change or disable both
timers. Favorites and dirty managed worktrees have additional protections.
Closing a session keeps its history. **Delete / Forget** removes eligible
session records, saved replay and owned attachments. Check for incomplete
cleanup. Independent reports, Git history, backups, exports and coding-tool
copies can remain. In a workspace you moved to SQLite, the older JSON session
files remain too. These timers do not describe every copy.

## What can run before you start a session?

In current source builds, opening a workspace, returning to the app or
opening Settings or New Session can check installed tools and integrations.
The app may repeat checks while a hook warning remains. It can run version
or help commands, even before you attach an image. Starting or resuming
Codex can also run compatibility checks, including app-server help.
For these checks the app passes a limited set of environment settings such as
your home folder, executable search path, temporary folders and language.
Tools still run as you and can access your files and account services.
A custom tool that relies on other variables may fail a check.

When you resume a specific OpenCode conversation, OrkWorks asks OpenCode
for its local database path. This check also passes selected OpenCode and
XDG path settings. OrkWorks looks up the saved conversation ID locally before
starting the session.

The version cache keeps the tool profile, command, executable path and a
version number if found.
It discards the original output after parsing. Entries can stay in memory
after their reuse period ends. Restarting the sidecar clears this cache.

Opening Skills settings scans personal and workspace folders for skill
descriptions, paths and installation records. It can also run APM version
and help commands. For those checks, OrkWorks passes only launch, profile,
temporary folder and language settings. APM runs with your user permissions
and can read profile files. Check the selected executable before use.
A preview can pass a local folder path and a copy of a manifest to APM
before you confirm installation. Both the preview dry run and installation
can receive Git credentials, including tokens, and selected APM, proxy and
certificate settings. Cancelling stops installation after the dry run.
Installed files can be shared with other tools and remain until removed.

## What can leave your device?

| When | What happens and what you can control |
| --- | --- |
| You select Refresh in Settings → Usage | Current source builds ask enabled Codex, Copilot and Antigravity commands for usage limits. These tools can use your signed-in account and contact their services. OrkWorks checks account identifiers where supported and shows usage and reset times. Close the panel to clear the display. Check each service separately for retained data. |
| The app restores or verifies a Peon provider | Restoring a saved selection can contact the provider automatically. A command-line provider can receive a synthetic test prompt with no terminal excerpt. For Ollama, the app requests a model list from your configured server, which can see connection details. Turning off background analysis alone does not clear a saved provider. |
| You open New Session or change the tool | A tool may fetch available models using its own account. Check the tool’s services for any retained records. |
| You check tools or open Skills settings | Tool checks and APM commands can use inherited settings and contact their own services. Check the tool and account before use. |
| You launch a coding tool | Your tool can process instructions, files, images and account information using its own services and settings. Review the tool and account before use. |
| You enable Peon or use Taskmaster Brain | Peon can send recent terminal and title context for status, summaries and optional follow-up suggestions. Brain can send repository information for analysis through Codex or Claude Code. Check **Settings → Model providers → Workspace permissions** to review or revoke each use. Turning off background analysis still permits manual requests. Revocation cannot recall data already sent. |
| The app checks for signed reference updates | Even with model analysis off, source builds enable reference updates by default. When due, the app checks GitHub Pages at startup and every six hours while running. It can fetch a manifest and signed bundle. The request has no workspace-content body. [GitHub Pages logs visitor IPs](https://docs.github.com/en/pages/getting-started-with-github-pages/what-is-github-pages#data-collection) for security. In [source builds with the update control](../docs/user/taskmaster-knowledge.md), clear **Update shared knowledge automatically** in **Settings → Recommendations** and choose **Save recommendation settings**. This stops future feed checks for all workspaces. Verify availability for the installed version. |
| You review or enable verified Codex or Claude Code updates | OrkWorks can fetch the provider’s signed release list from GitHub. GitHub receives connection and request details including your IP address. The request omits your installed version, workspace and permissions. Review the current path only to stop future checks for that use. |
| You visit the site, download a release or manually check for app updates | GitHub hosts the site and releases. It receives connection and request information such as your IP address and the requested resource. Application update checks are separate from reference updates. |
| You ask for help | A public GitHub issue exposes your account and submitted details to readers. Use fictional examples. Never post private reports, logs, credentials or identity documents there. A private request may require contact details and enough information to identify the relevant records and respond. |

When Peon is enabled and permitted, it may suggest a follow-up using the
same terminal and title context. OrkWorks keeps the suggestion in live session
memory until it is invalidated or the session ends. If you choose **Copy prompt**,
your edited text goes to the system clipboard. Your device or clipboard manager
may keep a copy in clipboard history or sync it across devices. OrkWorks does not
automatically enter or submit the suggestion to the coding tool.

The [recipient assessment](recipient-assessment.md) explains how account
type, model and hosting choices affect handling. Providers can process data
outside the EEA. [GitHub describes international processing](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement#international-data-transfers),
including in the US. A locally launched tool can still use an external service.

**Pending confirmation** — for each project-controlled purpose, the legal
basis and any legitimate interests, recipients, actual transfer destinations
and safeguards, how to obtain a copy, and retention periods or criteria.
Confirm these separately for support records, logs and recovery copies.

## Your choices and rights

You can request access, correction, deletion or restriction of your personal
data. You may also have rights to object or receive a portable copy. Where
processing relies on consent, you can withdraw it without affecting earlier
lawful processing. You can complain to a supervisory authority, including
where you live, work or believe an infringement happened.

For workspace data, contact the responsible workspace operator. For project
services, **there is currently no designated private request channel**.
Do not send personal details through a public issue. Once a private contact
is available, describe the service, approximate date and help you need. You
do not need to send a whole workspace. The responsible controller may need to verify your identity
and protect other people's information. For provider copies, the provider or
its customer may need to act separately.
