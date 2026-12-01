---
type: Validation Evidence
title: Claude saved review evidence
description: Synthetic saved-session observations for Claude Agent SDK subagent attribution and completion.
tags: [claude, review, qualification]
status: stable
---

# Claude saved review evidence

[#2505](https://github.com/Rambolarsen/orkworks/issues/2505) asks which saved
Claude Code records can identify the completed subagent report for an approved
OrkWorks plan revision. The fixture exercises Claude Agent SDK 0.3.332 against
a disposable profile with synthetic parent and child transcripts, a linked
Git worktree and an unrelated workspace. It uses only `getSessionMessages`,
`listSubagents` and `getSubagentMessages`. The fixture uses no Claude Code
process, resume call or model request.

The pinned run passed on Windows Server 2022 x64 with Node 22.23.5. The
prior macOS arm64 rehearsal produced the same observations.
[Windows fixture run](https://github.com/Rambolarsen/orkworks/actions/runs/46509134915)

| Case | Observed saved-read result |
| --- | --- |
| Explicit project directory and exact native session ID | The unrelated workspace and missing IDs returned empty results. The linked worktree was readable through all three methods when the primary directory was passed. Confirm selected worktree identity independently. |
| Parent and child identifiers | The parent exposed the Agent tool-use ID and tool-result association. The child list supplied the agent ID. Child messages projected the companion metadata's tool-use ID, or null when the metadata was absent. |
| Two reviews of different content at the same path | The synthetic parent kept distinct tool calls and results but carried no approval or revision digest. A tool-call join alone could identify a child transcript for a known invocation, while the approved revision remained unresolved. |
| Resume or duplicate children | Both the earlier and resumed messages of the same child projected the newer tool-call ID. Two completed-looking children could project the same ID. Either ambiguity requires an unavailable result. |
| Missing, incomplete or interrupted child | A missing child yielded an empty result. A partial child remained enumerable. An interrupted child could contain assistant text as well as the shutdown marker, with a failed parent tool result. Presence of text supplies no completion evidence on its own. |

The legacy session and branch-document producers of `plan_review_requested`
store a delivery audit event. They lack an approval- and revision-bound native
turn or tool-call reference. The [requested spec update](https://github.com/Rambolarsen/orkworks/issues/2505#issuecomment-7291284209)
calls for trusted evidence tying the approved revision, selected workspace and
native invocation to a unique completed child output. The
[proposed attribution extension](../../specs/session-plan-review.md#proposed-claude-saved-review-attribution) records these evidence requirements. The
[selected-session review spec](../../specs/session-plan-review.md) continues
to govern product behavior.

## Project directory collision, 2026-12-01

The fixture also checks two distinct real directories named `collision-a`
and `collision_a`. The pinned SDK maps them to the same project directory
key. The fixture saves one synthetic session only for the first directory.
With the exact native session ID and the second directory selected, the
SDK returned three parent messages, the one child ID, and two child
messages. The existing unrelated-project control still returned empty
results. This matched on Windows Server 2022 x64 and macOS arm64 with Node
22.23.5. [Windows collision fixture run](https://github.com/Rambolarsen/orkworks/actions/runs/46591708639)

Independent proof of the selected worktree remains necessary even when
the native session ID is exact and the directories share no Git worktree
relationship.

## Reproduce the saved reads

Use Node 22, Git and pnpm. In a disposable directory, download the
[SDK archive](https://registry.npmjs.org/@anthropic-ai/claude-agent-sdk/-/claude-agent-sdk-0.3.332.tgz)
and check its SHA-512 base64 digest against
`N0ejnrTLMNJYXkvhdmLEy8QSfjym2ljJCkUBCrLKesYNGgqooi8zHDHawNsi+An6zav/ImPnpi27sbRsRjfcOw==`.
Save it as `claude-sdk.tgz` and copy in
`scripts/qualification/claude-saved-review-probe.mjs`. From that directory run
`pnpm add --ignore-scripts --no-optional ./claude-sdk.tgz`, then run
`node claude-saved-review-probe.mjs > receipt.json`. The fixture redirects
the SDK to its own temporary profile and removes that profile on exit.
Keep the receipt local. It contains the synthetic evidence identifiers,
project-scope results and a short fixture report excerpt.
