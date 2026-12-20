---
type: Architecture Decision
title: Qualify Claude Code releases independently of Codex
description: Bind Homebrew Claude Code to a signed release and Apple product before admitting an update.
tags: [orkworks, privacy, authorization, macos]
---

# Qualify Claude Code releases independently of Codex

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-20

## Context

[Issue #3717](https://github.com/Rambolarsen/orkworks/issues/3717) extends
[provider controls](../../specs/gdpr-provider-controls.md#verified-claude-code-updates-on-macos).
Homebrew changes the executable path on upgrade. An Apple signature identifies
a product but does not establish which release it belongs to. Anthropic
[publishes signed manifests](https://code.claude.com/docs/en/setup#verify-the-manifest-signature)
with a byte count and SHA-256 for the standalone Apple silicon binary.

## Decision

Require both the signed release measurement and a strict Apple Developer ID
check. Pin Anthropic PBC team `Q6L2SF6YDW` and identifier
`com.anthropic.claude-code`. Use a separate Claude policy and version floor.
Never interpret a Codex package, catalog entry or review as Claude evidence.
Recheck the precise launcher, source and private image at admission and before
publishing a result. Reject a changed target even when the new release would
qualify on a fresh attempt.

## Consequences

Existing exact approvals remain available. Fixture checks are offline and
test-only. They prove neither future provenance nor live dispatch safety.
A production evidence source must authenticate original manifest bytes against
the pinned key without revealing installed versions or workspace data through
per-installation queries. An unavailable proof blocks inherited access.

## Implementation plan and review

1. Qualify two native images under disposable Homebrew roots in
   `privacy_authority`. Exercise a direct upgrade, rollback, a changed
   same-version image, indirect links and replacement during an attempt.
2. Authenticate future releases, test wrong keys, malformed or stale evidence
   and verify private launch equivalence for both provider routes before
   enabling review. Keep unrelated harness launches unchanged.
3. Extend the store, review, dispatch and publication checks together. Test
   mixed policies, restart, revocation, interrupted writes and downgrade
   recovery against [ADR 0148](0148-verified-codex-grants.md).
4. Wire Settings and notices. Test independent policy display, unchanged
   exact grants and recovery in the running app.

Review identified two independent risks. A signed older executable can be
relabelled, so check both the digest and the numeric release floor. A valid
launcher can change after review, so keep the private image and invalidate
stale results. Neither fixture pins nor a UI preview may authorize a launch.

## Reproduction

Use Anthropic's instructions above to verify each detached signature against
primary fingerprint `31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE`.
Check the signed version and the `darwin-arm64` entry for `claude`.
Place the corresponding unmodified files at `$fixtures/<version>/claude`.

| Release | Bytes | SHA-256 |
| --- | ---: | --- |
| 2.1.351 | 329482240 | `0f19a841eeb28706d4264421655fdf2a456d256ec2f3a154ee7f0bce0171634c` |
| 2.1.352 | 332306800 | `366bea1a9845844a54b928f99fb746a1c1924c3eaceac684b9f601e7a65d5148` |

On Apple silicon run the following from the repository root.

```sh
ORKWORKS_CLAUDE_RELEASE_FIXTURES="$fixtures" cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd privacy_authority::verified_claude -- --include-ignored
```
