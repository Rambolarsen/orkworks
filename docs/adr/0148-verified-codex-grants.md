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

## Native evidence for the grant owner

Reuse the isolated verifier from ADR 0141 on Apple silicon. Keep fixture
pins, sandbox exercises and synthetic turns test-only. Only the two literal
Homebrew launchers and their direct, same-prefix stable release links can
enter the catalog path. Capture the link before copying. Authenticate the
private five-file measurement before running even a version probe. Require
the same launcher, original files and private image after probing and when
passing evidence to the authority. Keep the snapshot alive with the evidence.
Drop the copy on failure. Expose no new protocol or automatic network access.

1. Exercise strict link parsing, invalid package evidence and link replacement.
2. Join the native checks to the signed catalog and the per-purpose candidate.
3. Verify an installed release with a disposable cache and no model request.
   Test stale copies and clean teardown. Preserve the two-release fixture.

Review disposition — this uses the approved product, prefix, catalog and
grant rules. The verifier alone gives no authority to launch. Keep live use
disabled pending orphan recovery, review and both dispatch gates, including
post-launch checks and packaged qualification.

## Integration plan

Use the approved per-purpose review and launch design in the provider
controls spec. Keep exact records and confirmation requests unchanged.

1. Give each private snapshot a locked, owner-only directory. Reclaim only
   abandoned snapshots from the dedicated directory. Exercise overlapping
   owners and links to unrelated files.
2. Hash the existing Peon and Brain records in separate verified domains.
   Bind the literal launcher and command, require a stock harness and
   retain the original target for per-attempt checks.
3. Discard the review copy and keep its identity. Reverify a fresh copy on
   confirmation. Keep the launch copy alive through publication. Compare the captured
   revisions at spawn, commit the floor before the child starts and check
   it again at publication. Inspection and capture reservation cannot
   upgrade the grant.
4. Offer the choice during review only. Bind it to a new token and display
   the checked release, downgrade implications and saved policy. Verify
   disabled and changed routes, revocation and exact-only behavior.

Review disposition — keep the exact path independent. Activation requires
the native, storage and route evidence in the spec. A partial implementation
must not issue update grants. Packaged evidence remains a release gate.

## Source integration and qualification

The integration step adds the optional `trustVerifiedCodexUpdates` boolean
only on private review preparation. Exact reviews may return
`canTrustCodexUpdates`. Checked reviews and stored grants return
`verifiedCodexVersion`. Approval accepts the original revision and opaque
token only. A pending challenge retains no executable. The sidecar repeats
the check against the original source identity before approval.

A positive display result can be reused for up to one minute while the
grant revision, full exact binding, launcher, installed files and signed
window remain current. This result cannot authorize a launch. Both dispatch
paths prepare their own private package. A failed update or lost permission
blocks that attempt. Explicit review can replace one grant with an exact
one. The release catalog refresh timer belongs to its local store.

With an eligible Apple silicon Homebrew installation first on PATH, run
the opt-in source checks from the root. They use a disposable authority
and the public catalog, without a model account or a live inference turn.

```sh
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd verified_homebrew_review -- --ignored --test-threads=1
```

For packaged qualification use an isolated home and workspace. Check the
bundled sidecar's review, confirmation, read-only status and replacement
with an exact grant. Record the build and signing state separately. An
unsigned local bundle cannot qualify a published installer.
