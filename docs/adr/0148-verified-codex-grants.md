---
type: Architecture Decision
title: Retain a release floor per verified Codex permission
description: Keep exact permissions intact while fencing upgrades, revocation and rollback.
tags: [orkworks, privacy, authorization, codex]
---

# Retain a release floor per verified Codex permission

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-19

## Context

The [approved provider controls design](../../specs/gdpr-provider-controls.md#verified-codex-updates-on-macos)
requires independent consent for Peon, manual Brain analysis and automatic
Brain analysis. [ADR 0141](0141-verified-codex-qualification.md) covers
native image qualification and [ADR 0142](0142-signed-codex-catalog.md)
covers release provenance. Neither confers a workspace permission.

## Decision

Use the existing exclusive authority owner, revision checks, bounds,
denial fence and pending publication marker. Preserve the exact grant
encoding. A grant with an explicit update policy also stores its Homebrew
prefix, highest admitted numeric version and package SHA-256. Its binding
must identify the Codex CLI and the new disclosure for that purpose.
The stable transport fingerprint must bind the launcher and all other
route inputs in a distinct domain. Existing exact callers cannot capture,
preview as authorized or admit an update grant.

Write document version 2 exactly when at least one update grant remains.
Reject unknown policies, explicit null evidence, malformed digests and
inconsistent document versions. A fresh review may replace one grant.
A preview never writes. A stored measurement cannot
substitute for an exact match in a current authenticated catalog. Recheck
catalog freshness before admission. Compare both revisions before advancing, rotate
both on an upgrade and recheck under the authority lock before starting.
Refuse lower versions and same-version replacements. A later launch
failure cannot undo a committed upgrade.

## Consequences

Old readers reject mixed documents. Convert or revoke only the update
grants before downgrading OrkWorks. A failed write blocks the attempt and
uses existing recovery. Restoring an entire earlier snapshot remains out
of scope. A live route must separately establish package evidence,
workspace ownership, current settings, consent and image custody.
Keep creation internal until the review and dispatch paths can enforce
all those constraints together.

## Implementation and verification

1. Exercise strict mixed documents and exact-only rollback across restart.
2. Test read-only eligibility, competing writers, interrupted publication,
   stale captures and per-purpose downgrade rejection.
3. Implement the store operations, run the authority tests, then verify
   existing callers and recovery with the repository suite.

Review disposition — the storage step reuses the approved format and
publication protocol. Keep runtime activation separate because a parser
or version comparison cannot prove that a caller launched a verified image.
