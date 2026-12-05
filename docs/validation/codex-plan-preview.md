---
type: Validation Evidence
title: Codex plan preview evidence
description: Pinned source and synthetic read-only history replay for a completed Codex plan.
tags: [codex, review, qualification]
status: stable
---

# Codex plan preview evidence

[#2562](https://github.com/Rambolarsen/orkworks/issues/2562) asks whether
OrkWorks can show a completed Codex Plan mode proposal when the selected
session has no Markdown plan file. The target is Windows x64 Codex
`0.172.0` at `3d86e43b075adeba2193ec5c22ac92f55afd82e6`. This receipt
covers pinned source and a synthetic App Server replay. Installed-host
readback after close remains unverified.

## Pinned behavior

- A successful turn supplies the completed plan text through
  `item/completed`. The notification carries the native thread and turn IDs,
  and the typed `plan` item carries its ID and text. The upstream test joins
  the started item, streamed deltas and completed item by ID and asserts
  that the turn completed. Checklist updates and deltas serve other purposes.
  [Plan item schema](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/app-server-protocol/schema/typescript/v2/ThreadItem.ts#L43),
  [completion notification](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/app-server-protocol/schema/typescript/v2/ItemCompletedNotification.ts),
  [upstream plan item test](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/app-server/tests/suite/v2/plan_item.rs#L33-L104).
- The rollout policy retains the completed typed Plan event in both history
  modes and treats checklist updates and plan deltas as transient. The
  history projector upserts a nonempty Plan with its native item identity
  into the associated turn. This establishes source eligibility for recovery.
  [Rollout persistence policy](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/rollout/src/policy.rs#L201-L263),
  [history projector](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/app-server-protocol/src/protocol/thread_history.rs#L743-L819).
- The thread metadata response exposes history mode, ephemeral status and
  lineage. The list schemas expose opaque continuation cursors and item
  filtering by turn ID. The synthetic replay accepts paginated history.
  [Thread metadata](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/app-server-protocol/schema/typescript/v2/Thread.ts),
  [turn list parameters](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/app-server-protocol/schema/typescript/v2/ThreadTurnsListParams.ts),
  [item list parameters](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/app-server-protocol/schema/typescript/v2/ThreadItemsListParams.ts),
  [historical item entry](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/app-server-protocol/schema/typescript/v2/ThreadItemEntry.ts).

## Synthetic replay

Run `pnpm --dir docs exec node --test validation/codex-plan-preview.test.mjs`.
The fixture uses in-memory responses with fabricated IDs and plan text.
The successful case compares the saved result with the live result,
including the leading spaces, accented character, and final newline. The
test supplies independent accepted-root and verified-worktree assertions.
It rejects an unknown root, a sibling worktree, a same-title fork, subagent
lineage and selection changes. The fixture does not verify Windows paths
or the origin of OrkWorks' trusted selection assertions.

The sanitized successful trace records only methods and relevant parameters.
Response payloads and unrelated items are omitted.

| Order | Operation | Scope |
| --- | --- | --- |
| 1–2 | `initialize`, `initialized` | One handshake with experimental API opt-in |
| 3 | `thread/read` | Selected root, `includeTurns: false` |
| 4–5 | `thread/turns/list` | Selected root, `itemsView: notLoaded`, two entries per page, then the opaque turn cursor |
| 6–7 | `thread/items/list` | Selected root and the exact completed turn, two entries per page, then the opaque item cursor |

The replay caps each list at two pages, charges 64 KiB across encoded
synthetic JSON results, and uses an injected clock to reject results after
two seconds. These are fixture bounds. A real transport would need to
enforce its own wire-byte limit and deadline. Tests show that exhausted
bounds, a missing or changed item, unknown or ambiguous identity, and
unsupported history yield an unavailable preview.

## Discovery within a verified turn

The replay also recovers a plan whose item ID was never captured when an
independent fixture assertion supplies the exact turn ID. The turn must be
completed. Pagination must reach the end of the bounded item sequence and
find exactly one typed plan with a completion timestamp. The replay
returns unavailable if the pagination budget runs out. It makes zero
requests without a turn anchor.

The paginated store's summary view selects the first user item and final
agent item. Those fields cannot establish whether a turn contains a plan.
The replay requests `notLoaded` and uses the turn-specific item list for
the exact selection. The item list filters by turn and page count, while
individual entries can still include unrelated item bodies. A future
transport needs a receive-time wire limit in addition to the fixture's
encoded synthetic JSON accounting. [Store turn views](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/thread-store/src/local/thread_history/read.rs#L102-L159)
· [Summary projection](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/thread-store/src/local/thread_history/segment_paging.rs#L147-L198)
· [Item list handler](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/app-server/src/request_processors/thread_processor.rs)

The new result is a synthetic observation for an already verified turn.
Installed readback and discovery without a turn anchor remain open.

## Review fit

The selected session's existing Review surface could show a read-only
native preview when no Markdown plan is selected. An explicitly selected
Markdown document keeps its file-backed review path. A native preview
would carry no file association, approval, attention authority, or
execution permission. Product spec and history-access design review are
needed before implementation. The current observer reads metadata with
`includeTurns: false`. A separate approved installed-host comparison must
establish whether the same text and IDs survive close and are readable
through the bounded routes. [Selected-session Review spec](../../specs/session-plan-review.md),
[current observer](https://github.com/Rambolarsen/orkworks/blob/ba6e316e/crates/orkworksd/src/runtime/codex_native/protocol.rs#L131-L156).
