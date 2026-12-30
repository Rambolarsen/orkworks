---
type: Architecture Decision
title: Remember the OrkLore choice locally for each workspace
description: Propose a local sharing preference and spell out what restoring an older profile can undo.
tags: [orkworks, orklore, privacy]
status: draft
---

# Remember the OrkLore choice locally for each workspace

- Status: proposed for review
- Deciders: repository owner and privacy reviewer
- Date: 2026-12-30
- Tracking: [#4274](https://github.com/Rambolarsen/orkworks/issues/4274)
- Replaces the proposal in [ADR 0169](0169-orklore-workspace-consent.md)

## Context

People should answer the sharing question once in the workspace they have
open. Closing the app or installing a routine update should leave that
choice alone. The [restart demo](../../specs/orklore-research.md) already
exercises this with fictional workspaces.

The [earlier experiment](https://github.com/Rambolarsen/orkworks/blob/8f4a55f5acee589343180abb4e6e594be685fd42/scripts/orklore/README.md#one-confirmation-across-clean-restarts)
used a separate record to detect old profiles. Restoring both files together
on the same Mac brought back an earlier opt-in after withdrawal. This was a
file copy test with synthetic data. It did not exercise a system restore.

## Decision

Propose a local preference for the current user, installation, verified
checkout and study. Keep it outside the repository. Use the existing
[invitation and decision fields](../../specs/orklore-research.md#what-the-participant-chooses).
Use a scope revision independent of the app version. Do not add a Keychain
dependency, separate recovery service or remote lookup.

- Start off. Ask once in the current workspace. Dismissal, refusal and
  withdrawal leave sharing off and suppress repeat prompts. Offer a way
  to change the choice in **Settings → Privacy**.
- Keep the choice through ordinary restarts for the same workspace and
  unchanged study. Never copy it to another checkout, user or study.
  A name, path or remote URL alone cannot establish a match.
- Respect explicit repository exclusions and pilot eligibility on every
  use. An opt-in cannot override them. Uncertain identity, eligibility or
  unreadable settings leave sharing off.
- Require fresh agreement for changes to purpose, fields, recipients or
  retention. Never infer consent to upload from a local-only choice.
- Stop immediately on withdrawal. Clear pending work and follow the
  applicable deletion rules. If saving fails, keep sharing off, explain
  that the change could not be saved and offer retry.

## Consequences

An older backup can replace a newer choice, including a withdrawal.
The preference alone cannot detect that. Keep known restores and imports
off. Before real use, the owner and privacy reviewer must decide how to
handle undetectable restores and failed writes, what to tell participants,
and how long to retain each decision. Keep collection disabled if those
risks remain unresolved.

[ADR 0167](0167-orklore-local-authority.md) still governs any real study.
Remembering the choice cannot resume a comparison, fill a gap in the
measurements, extend a deadline or authorize collection. Changing the live
restart rule requires explicit approval and matching changes to the
notice and retention rules. No demo preference migrates into live settings.
