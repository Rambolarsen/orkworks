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

The owner approved the read-only UX/access design on 2026-12-06 in connection
with [PR #3060](https://github.com/Rambolarsen/orkworks/pull/3060).
**Disposition: Investigate.** Root attribution and version/platform gates
remain open. Existing artifact files must not become readable by a new
OrkWorks route until the independent root join and concrete producer design
are qualified and approved.
