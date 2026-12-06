---
type: Validation Evidence
title: Antigravity CLI artifact source and identity evidence
description: Bounded observation of a native design and plan pair, and the unresolved root-conversation identity join.
tags: [orkworks, antigravity, artifacts, validation]
status: draft
---

# Antigravity CLI artifact source and identity evidence

Supports [#3043](https://github.com/Rambolarsen/orkworks/issues/3043) and the
[proposed native artifact preview](../../specs/session-plan-review.md#proposed-antigravity-cli-native-artifact-preview).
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
artifact creation, or native artifact read-back.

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

**Disposition:** evidence supports a narrowly scoped proposal, but root
attribution and version/platform gates remain open. Existing artifact files
must not become readable by a new OrkWorks route until the owner approves the
read contract and the independent root join is proven.
