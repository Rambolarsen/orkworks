---
type: "User Guide"
title: "Bring your coding tools"
description: "User guide to bring your coding tools in OrkWorks."
tags: ["orkworks", "user-guide"]
---

<script setup>
import { data } from '../.vitepress/site.data.mts'
</script>

# Bring your coding tools

OrkWorks runs the command-line coding tools you install and authenticate on
your machine. Your existing tool accounts and model-provider terms still apply.

## Built-in tools

These launch definitions are generated from the current source registry:

<ul><li v-for="tool in data.tools" :key="tool.id">{{ tool.name }}</li></ul>

An older installer may contain a different set. Built-in launch support does
not imply identical support for resume, model selection, capacity signals,
native voice, or integrations.

Current source builds have retired Aider. You can still read saved sessions,
but you cannot launch or resume them with Aider. If you used Aider for Peon,
choose another provider and model in **Settings**. OrkWorks leaves your
Aider installation and configuration alone.

If your saved provider list includes Aider, even as an unused default,
[settings recovery](./getting-started.md) removes it when you open a
workspace. Review Peon permissions again before using Peon.

## Before your first session

1. Install and sign in to your chosen coding tool using its own instructions.
2. Confirm it starts from your normal terminal.
3. Open OrkWorks Settings and review the available coding tools.
4. Select the tool when creating a session in your workspace.

Official installation and sign-in guides:

- [Claude Code](https://code.claude.com/docs/en/quickstart)
- [Codex](https://github.com/openai/codex#installation-and-setup)
- [OpenCode](https://opencode.ai/docs/)
- [GitHub Copilot CLI](https://docs.github.com/en/copilot/how-tos/copilot-cli/set-up-copilot-cli/install-copilot-cli)
- [Antigravity CLI](https://www.antigravity.google/docs/cli/install/)

Integrations are optional and installed explicitly from Settings where
supported. They can give OrkWorks more direct session signals. Check the
reported detection, registration, and activation state; an installed
integration is not necessarily active in an already-running session.

Current source builds show a workspace notice when an enabled coding tool
needs an OrkWorks hook installed, updated, or trusted. An outdated hook can
cause OrkWorks to miss session attention updates. Select **Review hook** to
open **Coding tools**. For Codex trust, run `/hooks` inside Codex and approve
the current OrkWorks hooks.

Codex resume uses the exact conversation ID captured by its hook. If the
session-start hook report is missed, a later owned Codex hook can supply the
initial ID. OrkWorks checks that Codex still has the thread and its local
rollout saved before resuming; it will not switch to Codex's latest
conversation. A newly started Codex thread may not be resumable until Codex
has saved its rollout.
Codex CLI subagents remain part of their parent OrkWorks session and do not
appear as separate OrkWorks sessions.

### Codex session isolation

OrkWorks checks whether the installed Codex supports `--no-daemon` and uses it
for new sessions and exact resume. Each session then has its own reporting
environment. Codex 0.159.2's default shared background server can retain the
first session's environment, leaving later OrkWorks sessions without a native
ID. After updating OrkWorks, end and relaunch affected sessions. Older Codex
versions without the option keep their existing launch arguments. If the
compatibility check fails, the app shows its generic session startup error.
Check the configured executable and retry; the detailed compatibility
diagnostic is recorded in sidecar logs.

### Codex hook reports

Current source builds use Codex's terminal status for attention when the
running version emits it. This does not require hook network access or a new
hook approval. The networking guidance below remains relevant to other hook
reports and attention fallback on older, non-emitting versions.

Codex hook trust and command network access are separate. Approving OrkWorks'
hooks with `/hooks` allows them to run; it does not let their commands reach
OrkWorks' local sidecar. If Codex's `workspace-write` network access is off,
the hook cannot post attention state to `127.0.0.1`. Native session IDs use a
private local mailbox when OrkWorks supplies one, so their delivery does not
require network access.

For a loopback-only network proxy, add these settings to `~/.codex/config.toml`
and preserve any other existing settings in the same tables:

```toml
[sandbox_workspace_write]
network_access = true

[features.network_proxy]
enabled = true
domains = { "127.0.0.1" = "allow" }
```

The allow rule is for the loopback host on any port; OrkWorks chooses its local
sidecar port at runtime. Restart Codex after changing its configuration. See
the [Codex configuration reference](https://developers.openai.com/codex/config-reference/)
for the network proxy settings.

The Codex reporters in current source builds leave routine diagnostics off on
macOS, Linux and Windows. `PreToolUse` and `PostToolUse` do not change **Needs You**.
To compare events, enable **Show debug metadata** in Settings and open
**Session info** for a running Codex session. Use a new session with the updated hooks
and Python 3 available. Choose **Start diagnostics** and confirm the session.
Run a tool, then choose **Finish and review**. Matching numbers identify the
same turn or tool use within this run. Delivery refers to the attention
report. A skipped report is normal for pre and post events. An absent event
cannot tell you whether a hook ran.

Recording ends after 15 minutes or 16 events. The preview is limited to
16 KiB and lasts up to ten minutes. **Cancel** or **Dismiss** clears it.
Keep the details open. Changing sessions, hiding the app page or losing the
connection can discard the run. There is no save or export option.

Older installations can still write `~/.orkworks/hook-scripts/report-harness-event-diagnostic.json`.
That account file may contain turn and tool identifiers from several workspaces.
Updating the reporter leaves it untouched. Deleting a session does not remove it.
If Codex requests approval after an integration update, review the bundle in `/hooks`.

Use the arrow beside a tool to show or hide its details; collapsing keeps
unsaved custom-path edits. If an enabled tool needs installation or repair,
toggle it off and on, then confirm the integration update. Installation
failures appear in that tool's status, so check the message before retrying.

## Workspace and personal skills

In current source builds, open **Skills** in the left sidebar, below
Recommendations. **Plugins** groups skills beneath their recorded plugin names.
Plugins, Local skills, individual plugin groups and skill rows start collapsed.
Select a section or plugin heading to expand it; names and matching counts stay
visible while collapsed. Each toggles independently with a click or Space while
its heading has keyboard focus. Search and filters remain visible above the groups.
**Local skills** lists sources without recorded plugin ownership, including local
files and APM records. Expand a skill name within either group to inspect its
sources. Sources keep their **Workspace** or **Personal** scope, plugin name,
version, description, paths and coding-tool coverage. The workspace caption names
the exact open directory or worktree. Personal sources may be available across
projects, and remain browsable without an open workspace.

A **Local + plugin** badge marks a skill name with separate local and plugin
sources. It remains visible when filters hide the other source. Local means
ownership is unrecorded; it does not prove a manual install or identical
instructions. Aliases of one source and APM-only ownership do not trigger it.
APM-owned sources show **APM** and their recorded package. Sources without an
ownership record say **Local file · ownership unknown**. An APM record does not
verify that the file is unchanged since installation.

For APM sources, the page separately compares **SKILL.md** with its recorded
SHA-256 hash. **File differs** marks a collapsed row containing a changed source;
expand it for the source result: matches, differs, or comparison unavailable.
Unavailable includes missing/unsupported hashes, conflicting records, read
failures, and comparison limits (1 MiB per file, 16 MiB per inventory).
Turn on **Changed only** to show sources confirmed to differ. It combines with
search, scope and coding-tool filters; matching, unavailable and unowned sources
are excluded. Clear it to restore the otherwise matching sources.
**Refresh** repeats the check. Results describe the instruction file at check
time; companion resources and package authenticity are outside this comparison.

Counts show distinct names and a separate source total, even when one source
belongs to multiple plugins. Search and the coding-tool
and scope filters narrow the sources before names are grouped. Search also
matches plugin names, recorded APM packages, descriptions and paths. Same-named sources can contain
different instructions; **Read skill** opens the text for the source you choose.
Found does not establish loaded or enabled. Codex includes cached plugin and
system skills; multiple cached versions remain separate source entries.

Rows start collapsed to keep the inventory compact. Source instructions open
as text inside the selected source entry. **Discovery coverage and source
roots** lists inspected locations and gaps. Found on disk does not prove
that a coding tool loaded or used the skill, and native precedence remains
unknown. Skills installed outside APM are visible without being modified.
A long instruction body does not hide a skill with valid bounded metadata;
reading its full text still has a separate size limit.

Expand **APM configuration** below the skill inventory to see the executable path,
version and whether the CLI provides the options needed for reviewed installation.
It starts collapsed. Use **Check again** after installing or updating
APM separately. If desktop PATH does not find it, enter an absolute **APM executable
path** and choose **Save path and check**. Saving runs the selected executable as
your user to check its version and install capabilities. Clear and save the field to restore automatic
PATH detection. An unavailable explicit path shows an error without falling
back to a different executable. Skill browsing works without APM.

In current source builds, APM version and help checks receive only launch,
profile, temporary folder and language settings from OrkWorks. If a wrapper
needs other variables, try the APM executable directly.

**Before you preview**, check that you trust the selected executable.
The preview dry run can receive Git tokens and selected Git, SSH, APM,
proxy and certificate settings before you confirm installation. Cancelling
stops the install. Both operations use the same list of allowed settings.
If your setup needs other variables, review the command in a terminal.

To add a skill, install APM separately, choose **Add skill**, select Workspace or
Personal, choose a local standalone skill folder, and review the addition. The
supported install profile targets Codex and requires compatible APM install options; the native
confirmation names the destination and affected paths. Existing broader package
configuration, remote sources and missing install capabilities show an explanation
and a terminal command instead. A failed installation can leave partial changes;
inspect the destination before retrying. Refresh or start a new coding-tool
session if needed. OrkWorks never restarts a running session for a skill install.

This describes current source, not availability in every published installer.

## Check remaining allowance

In current source builds, open **Settings → Coding tools → Usage** and select
**Refresh** to check your enabled coding tools. When a tool exposes quota
data, OrkWorks shows the remaining allowance, the reported reset time, and
when it last checked. Tools without a verified reading show **Usage unavailable**.

From **New session**, select **Check tool usage** while choosing a coding tool.
Close Settings to return to your draft with your choices and prompt intact.

In current source builds, usage reads support enabled Codex (`codex` on
macOS/Linux/Windows), Antigravity CLI (`agy`), GitHub Copilot CLI
(`copilot` on macOS/Linux/Windows), and Claude Code (`claude` or a custom
absolute executable path override). Codex confirms that
the usage belongs to the signed-in ChatGPT billing workspace, Antigravity reads its
account quota through `agy usage --json`, Copilot reads its account quota
through headless `copilot` JSON-RPC, and Claude Code passively captures rate
limits from active turns when its OrkWorks `statusLine` integration is active
(custom `statusLine` commands in project `.claude/settings.json` or user
`~/.claude/settings.json` are chained so their output still renders; a custom
`statusLine` in `.claude/settings.local.json` itself is preserved untouched).
OrkWorks remembers the last unexpired Claude Code reading per workspace across
restarts for the same configured command until a newer turn updates it or its
reported windows expire.
Signed-in accounts stay managed by each tool. A reset time describes the reported window.
Select **Refresh** again to check the allowance after reset.

## Coding tools and model providers

A **coding tool** runs your interactive coding session. A **model provider**
supplies inference, including the observer you configure for Peon. These are
different settings. You can also configure custom coding tools; advanced
capabilities depend on the tool and its integration.

In current source builds, Antigravity CLI loads available session models from
`agy models` (falling back to the built-in catalog if the CLI is unavailable),
shows human-readable names such as **Orchestrator (Neon)** and **Orchestrator
(Carbon)** first in **New session**, and leaves Orchestrator planner/executor
pairing configured natively in `agy` via `/model`. Antigravity is a coding tool
only and is not used as a Peon inference provider.

Try the experimental Freehand fixture as a custom coding tool on Apple Silicon. [Offline Freehand setup](freehand-offline.md)

Native voice, where supported, belongs to the coding tool. OrkWorks does not
record or route its microphone audio.
