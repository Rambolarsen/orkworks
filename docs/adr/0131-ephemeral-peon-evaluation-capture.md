---
type: Architecture Decision
title: Keep Peon evaluation capture ephemeral and attempt-bound
description: Accept one selected-session local capture of an existing authorized output attempt, with no background retention, extra dispatch, or broad authority.
tags: [orkworks, architecture, peon, privacy, evaluation]
status: deprecated
superseded_by: 0135-defer-peon-capture-writes-until-commit.md
---

# Keep Peon evaluation capture ephemeral and attempt-bound

- Status: superseded by [ADR 0135](0135-defer-peon-capture-writes-until-commit.md)
- Deciders: repository owner
- Date: 2026-12-04

## Context

[#1077](https://github.com/Rambolarsen/orkworks/issues/1077) lacks exact
original Peon capture windows and independent usefulness labels. The
[qualification report](../validation/pr-approval-evidence-qualification.md)
establishes that retained snippets and bounded replay do not reconstruct
attempt identity; the tested synthetic prompt candidate regressed. A general
prompt/terminal logging feature would collect unrelated private material and
would still not establish semantic quality.

## Decision

Accept the [one-shot capture design](../superpowers/specs/2026-12-04-peon-one-shot-evaluation-capture-design.md):
one volatile, owner-confirmed selected-session slot, tied to the next already
authorized output attempt, exact prepared rows, actual prompt digest and
parsed candidates, 64 KiB maximum, five-minute arm and ten-minute preview.
Do not capture raw provider stdout or change normal model dispatch, session
retention or workflow observation eligibility. Preserve ADR 0117 authority;
native confirmation and main-owned local preview/export, atomic
consume-for-export relative to revocation. The owner approved the
2026-12-11 transport amendment: inert server-ID reservation, exact-ID arm,
eight-second sidecar continuation lease renewed serially every two seconds;
local cancellation is immediate and remote eligibility is bounded to sixteen
seconds after renewals stop if cancellation acknowledgement is lost. Save only explicitly to a qualified
private owner-selected file, no automatic upload or shared-store writes.

## Consequences

Future owner-local captures are attributable to an exact prepared attempt
without ambient history collection. Independent label and held-out trial
requirements remain separate. Volatile capture/export cancellation, authority
and platform privacy must be verified before activation; owner-exported
copies are outside automatic history deletion. #2174 dispatch integration is
a prerequisite for live binding. Source-only mechanics may be built with
synthetic tests while that integration remains unavailable.

## Amendment — 2026-12-11: local export commit boundary

The owner approved explicit final main-to-native commit authorization as the
local point of no return. The helper uses private stdio pipes and the existing
qualified native writer, with no inherited credentials, session lookup,
provider dispatch, HTTP route or renderer filesystem authority. A private
empty-stage preflight precedes sidecar consumption. The consumed packet is
staged and synced; only a fresh synchronous main currentness check followed
by the one-shot commit signal authorizes publication. Earlier invalidation
closes the pipe without commit; subsequent invalidation does not retract the
already-authorized copy. Native revalidation and atomic no-clobber still
decide whether a file can be published. Lost post-commit acknowledgement is
an unknown outcome, not proof of failure or permission to retry. This
operationalizes the existing explicit owner-copy decision; production
activation still requires end-to-end privacy and supported-platform proof.
