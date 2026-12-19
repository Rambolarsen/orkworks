---
type: Architecture Decision
title: Show the matched Codex permission in Settings
description: Report update coverage alongside the current permission without matching grants by folder name.
tags: [orkworks, privacy, authorization, codex]
---

# Show the matched Codex permission in Settings

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-19

## Decision

Extend the [current permission preview](0139-provider-authorization-status.md)
for [#3467](https://github.com/Rambolarsen/orkworks/issues/3467). Multiple
workspace identities can have identical display paths and models. Only the
sidecar knows which [permission](0148-verified-codex-grants.md) matches.

Desktop requests the policy with `x-orkworks-codex-policy: 1` on the private
preview GETs. For each authorized Codex purpose, return `exact` or `verified`
from the same check. Keep all four status values unchanged. Older clients
receive the original shape. An absent policy conveys no coverage information.
Keep identifiers private and preserve fresh unchecked consent and dispatch.

## Implementation and verification

Test the sidecar result and compatibility boundary first, then validate the
optional fields in Electron and render each purpose independently. Exercise
mixed policies, unavailable previews and historical grants. Refreshing the
preview recovers from a failed read without writing permissions.
