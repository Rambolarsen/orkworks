---
type: Architecture Decision
title: Allow one unsigned alpha outside the signed channels
description: Accepted one-off exception for v0.3.0-alpha.1, with a separate workflow and unchanged signed release gates.
tags: [orkworks, releases, security]
status: stable
---

# Allow one unsigned alpha outside the signed channels

- Status: accepted; workflow implemented, no draft built yet
- Deciders: repository owner, 2026-12-23
- Date: 2026-12-23
- Tracking: [#3914](https://github.com/Rambolarsen/orkworks/issues/3914)
- Exception to: [ADR 0058](0058-signed-release-artifacts-and-native-verification.md), which stays in force for every signed release

## Context

The latest published installer is v0.2.0 from 2026-09-11. Signed releases are
blocked until the owner provides signing credentials, so people outside the
project cannot try current work. ADR 0058 makes missing credentials stop a
release, and that rule protects both update channels.

## Decision

Allow one unsigned prerelease, `v0.3.0-alpha.1`, under the
[release specification](../../specs/release-pipeline.md#approved-exception-one-off-unsigned-alpha-2026-12-23).

- A separate manual workflow builds it from `main`. The workflow has no signing
  secrets and does not use the protected `release` environment.
- A separate packaging configuration turns signing off. Only the
  `unsigned-alpha` channel selects it, and that channel accepts only this version.
- The version matches neither update channel. The release has no updater files.
- The workflow creates a draft. The owner decides whether to publish it.
- The workflow stops once the alpha tag, or any published release after v0.2.0,
  exists.

Adding a signing bypass to the signed workflow was rejected, because a mistake
there could publish an unsigned stable or nightly build. Moving the existing
`v0.3.0` tag was rejected because it was already pushed.

## Consequences

- A small group can test current OrkWorks before signing is ready.
- The operating system cannot confirm the publisher, and the app cannot deliver
  a fix. Testers need direct contact and tested first-launch steps.
- The next stable release is 0.3.1 or later.
- Another unsigned build needs a new owner decision. Remove the workflow,
  configuration and channel after the exception ends.
