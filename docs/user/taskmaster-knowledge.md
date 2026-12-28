---
type: "User Guide"
title: "Recommendation knowledge and background analysis"
description: "User guide to recommendation knowledge and background analysis in OrkWorks."
tags: ["orkworks", "user-guide"]
---

# Recommendation knowledge and background analysis

In current source builds, enable Codex or Claude Code in **Settings → Coding
tools**, then choose a provider and model in **Settings → Recommendations**.
If neither tool is enabled and you have no saved selection, the only option is
**Not configured**. If you disable a previously selected tool, its saved
selection stays visible. To clear it, choose **Not configured** and click
**Save recommendation settings**.

This selection is independent of Peon. Without a configured supported model,
deterministic recommendations remain available.

Current source builds include a reviewed, signed starter that enables Brain
analysis offline when a supported Taskmaster provider/model is configured.
Background discovery, **Analyze now**, and **Assess workflow** require
independently verified privacy and manifest proof. Assess workflow additionally
requires signed assessment guidance. Missing or invalid proof keeps analysis unavailable while
observation recommendations and **Fix with AI** remain available. Older installed
versions may still have Brain analysis disabled; rebuilding or installing a version
with the signed starter and matching key is required.

The configured inference transports support Ollama, Codex, and Claude Code. CLI profiles require
Codex 0.153.4 or later in the 0.x series, or Claude Code 2.1.236 or later in the
2.x series. Each call checks the installed version before sending context;
unrecognized versions and failed checks do not run inference. Brain analysis
never falls back to Peon's selection.
CLI providers reuse existing logins; no separate API credentials are required.
Native and custom inference use a preparation-time copy of the login/configuration
environment with OrkWorks capability variables and shell startup variables
removed. Native version checks use that same filtered copy.
Custom executable wrappers and custom Codex user-configured backends are not
supported by these profiles.

Administrator-managed CLI policies remain active. They may run required hooks,
add instructions/context, or control request routing. Taskmaster requests only
recommendations and disables optional tools/integrations where supported; it does
not bypass administrator controls. The context settings below limit OrkWorks'
own collection, not additional effects of the CLI's managed policy. A policy
conflict fails the request without retrying with weaker permissions.
Taskmaster has its own capability list, independent of Peon. Providers need a
verified inference-only transport before they
can be used for unattended analysis; ordinary coding-tool launch commands do
not satisfy that requirement.

When you select an enabled Codex provider, Recommendations loads model
suggestions automatically. Use **Refresh model suggestions** to retry.
Claude Code uses static suggestions. You can also enter a custom model ID.
An empty model defaults to the first suggestion without saving. Existing IDs
and edits made during loading are kept. Older installers may
require manual refresh. Model IDs must be nonempty, at most
256 UTF-8 bytes, and contain no control characters. Built-in Codex and Claude
profiles additionally require ASCII letters, digits, or `-._/:@+`; unsupported
model values are rejected when saving. Reasoning effort must be
supported by the selected adapter; choose **Provider default** to remove an
unsupported setting. Ollama currently does not support this effort setting.

In current Windows x64 source builds, Taskmaster can reuse an eligible stable
Codex CLI from the registered system or user PATH when the app's inherited
PATH is stale. This route verifies the exact executable for model suggestions
and background analysis using the existing stable compatibility gate. An opaque
or unverifiable registered candidate does not enable a different installation
or a Store prerelease fallback. No additional install or global PATH change is
required for an eligible registered CLI. If a PATH entry cannot be verified by
bounded local lookup (for example, an inaccessible, network, or redirected
location), Taskmaster refuses that analysis or model refresh rather than
retrying an uncertain bare command. Older installers may need to be
reopened after a CLI installation or update; wait for active coding sessions to
finish before restarting OrkWorks.

Background discovery is read-only. Choose **Session observations**, **Workflow
context**, or **Relevant source code** to control what may be sent to the model
provider. Workflow context includes selected instructions, documentation,
manifests, and CI configuration. Add relative paths to exclude files or folders.
Ignored files, credential files, and files outside the workspace are excluded;
additional terminal replay is not collected.

Use **All workspaces** for defaults or **This workspace** for overrides. The
default limit is eight background AI evaluations per UTC day across the app and at least
one hour between automatic evaluations of a workspace. Once eligible reference knowledge is available, a manual **Analyze now**
request and **Assess workflow** can run when automatic Background discovery is off. It bypasses
the hourly interval and the daily limit, which governs automatic Background
discovery only. Failed automatic calls count. This
limits usage, not the amount a provider may bill. Saving a narrower context
invalidates pending results that used the previous context. It also redacts
saved assessment evidence and generated text across affected workspaces,
including unopened workspaces and dismissed or completed recommendations.
Failed or discarded evaluations can retry after the minimum interval, within
the remaining budget. Only successfully accepted results suppress identical
future evaluations.

Taskmaster will not start another manual analysis while a Brain improvement is
proposed, accepted, or executing. The Recommendations panel shows the active
improvement and asks you to implement it through **Fix with AI** first. After
you complete or dismiss it, you can request another analysis. Unchanged evidence
still does not create a duplicate recommendation.

Shared reference knowledge ships with the application and updates automatically
every six hours while the app is running, with a startup check when due. Both
Electron and the sidecar verify signatures, privacy policy, content hashes and
matching manifest proof. Offline operation or a failed update retains eligible
cached knowledge or the signed starter; verified guidance has no age expiry.
Legacy unsigned snapshots cannot enable analysis.

In current source builds, open **Settings → Recommendations**, clear
**Update shared knowledge automatically**, then choose **Save recommendation
settings**. Wait for the saved confirmation. This stops future GitHub Pages
feed requests across all workspaces. Verified cached or bundled guidance
remains available. Select the same checkbox and save to resume checks.

If saving fails, the previous update setting still applies. If the selected
provider no longer supports the saved reasoning effort, choose **Provider
default** under **Reasoning effort**, then save again.

The feed is enabled by default. GitHub receives your IP address when the app
checks for guidance, even if no AI provider is configured. This setting is
independent of Brain analysis and application updates. Older installers may
lack the checkbox.
Knowledge page IDs use bounded ASCII relative Markdown paths ending in lowercase
`.md`. Spaces, Unicode, absolute paths, traversal components and control
characters are rejected.

Recommendation evidence distinguishes session observations, repository snapshots,
and the knowledge pages that informed a suggestion. Experimental guidance remains
labeled. Knowledge does not override repository instructions or your decisions.
An updated knowledge page alone does not revive a dismissed recommendation.

**Fix with AI** still requires your click and sends a scoped prompt into your
active session. Discovery never edits files or starts sessions. Decisions and
verified completion remain local; the app does not upload lessons to the brain.

See [the design contract](../../specs/taskmaster-knowledge.md) for limits and
distribution details.

## Assessment reports and recovery

Current source builds retain one latest assessment report per workspace until
replacement or workspace metadata deletion. Reports and their cited snapshots
stay local; permitted context goes only to the selected inference provider.
Unchanged inputs can reuse a report. Changed repository facts, settings,
provider configuration, or verified knowledge invalidate it before display or use.

Readiness failure details in current source builds distinguish unavailable
instruction coverage, inaccessible or excluded evidence, sensitive-content
rejection, and invalid text prefixes during evidence admission. The failed run
retains no new score; the reason contains no rejected file contents or paths.

Current source readiness v6 accepts bounded explanations as plain reference text,
including references to documented checks, without treating them as instructions.
Evidence, score and verification-claim validation still apply. Suggested improvements
use fresh evidence and signed rubric criteria rather than generated transitions.
Prior readiness scores remain readable but are not directly comparable to v6;
no live model qualification or guarantee of a score follows from this change.

Interrupted publication is recovered before a pending recommendation becomes
visible or actionable. After an assessment report exists, recovery uses a fixed
newer build while keeping privacy and freshness checks enabled. Binary downgrade
cannot enforce those checks and is unsupported. Repository-led assessments write
format-2 records with bounded file and selection identities. Older builds cannot
interpret that format: recovery requires a forward fix with new assessments
disabled while existing privacy and freshness fences remain active. Do not
downgrade or hand-edit assessment metadata. Queued/running attempts interrupted
by restart are marked interrupted; provider calls are never replayed.
These source behaviors do not
establish availability in an older installed release.

## Custom inference executable approvals

Custom inference definitions appear in the Taskmaster provider picker without
requiring Peon support. An approved executable can run in the background when
Taskmaster analysis is enabled and that provider is selected. Calls remain
subject to context settings, exclusions, intervals, and usage budgets. Selecting
a provider does not grant approval; temporarily unavailable saved selections
are retained.

Add an optional `inference` capability in a coding tool's JSON editor. It does
not require Peon support. For example:

```json
{
  "inference": {
    "kind": "command",
    "command": "/absolute/path/to/your-wrapper",
    "args": ["--model", "{model}"],
    "input": "stdin",
    "output": "result-json-v1",
    "timeoutSecs": 60
  }
}
```

This is a capability fragment, not a complete coding-tool definition. The
wrapper must implement the [custom adapter protocol](../superpowers/specs/2026-09-10-custom-inference-adapters-design.md).
Windows requires a native executable or an explicitly configured native
interpreter/wrapper; scripts do not get an implicit shell invocation.

Under **Settings → Recommendations → Custom inference executables**, inspect
the command, resolved path, arguments, input mode, and timeout. **Review and
approve executable** opens a native warning dialog, with Cancel selected by
default. Importing JSON or saving recommendation settings never grants trust.
Definitions or executable resolution changed since inspection require a refresh
and a new review. **Revoke approval** works even if the executable is unavailable.

Approval is global across workspaces and includes updates to that installed
executable, its dependencies, and configuration. It is not a sandbox or a safety
certification. When invoked, the executable receives
permitted context and existing CLI credential access and may run configured hooks
or plugins. Administrator policy still applies; no separate API credentials are
required. Revocation prevents new calls and discards pending output, but a
running process may continue until exit or timeout, and side effects cannot be
undone.
