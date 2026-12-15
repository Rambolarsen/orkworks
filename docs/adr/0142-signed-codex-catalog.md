---
type: Architecture Decision
title: Authenticate the complete Codex package with an independent signed list
description: Publish Apple silicon package measurements without querying by installation or workspace.
tags: [orkworks, privacy, macos, updates]
---

# Authenticate the complete Codex package with an independent signed list

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-14

## Context

[ADR 0141](0141-verified-codex-qualification.md) qualified two known
archives. A signed helper can be taken from the wrong release. The code-mode
host does not provide a version command. Its signature by itself cannot bind
it to the main executable.

## Decision

For [#3467](https://github.com/Rambolarsen/orkworks/issues/3467) use a
dedicated Ed25519 key and a single public, signed, expiring list for the
Apple silicon Homebrew layout. The publisher measures stable upstream
archives on macOS without executing their contents. A separate signing job
on main receives bounded public measurements only. Its environment owns the
private key. Pin the public key in source. Never reuse knowledge, app
release or developer identity keys. Rotate through a reviewed app update.

Keep the five-file measurement order in ADR 0141. Publish only a release
tuple and combined SHA-256. Bind format, target, issuance time and entries
in the signed bytes. Require strictly increasing versions and immutable
measurements. Retain the latest 128 entries. Reject rollback, ambiguous
reuse of an issuance time, expired or malformed lists. A signed list cannot
grant a permission, start Codex or weaken native signature checks.

## Consequences

Download one fixed GitHub URL without redirects, cookies, authorization,
workspace data or version parameters. GitHub sees normal request metadata.
Refresh only for an explicit verified-update use. Coalesce refreshes and
keep a still-valid copy on failure. An unavailable list cannot authorize
an upgrade. A supported exact-path review remains independent.

Keep the signing workflow inert until the dedicated key is provisioned.
A missing or compromised key requires operator intervention. Remove signing
access and rotate the pin for compromise. Never regenerate on a failed read.
Existing clients fail closed when signed data expires. Keep a separate
cache for each pinned public key. Rotation requires a separately reviewed
replacement publication signed with the new key over independently
reverified packages. The routine publisher rejects the old key's history
under the new pin. Per-grant rollback floors remain independent.

## Delivery and review

1. Test measurements against the reviewed archives and reject malformed
   metadata, altered archives and wrong signed products.
2. Test the publisher and client together using an ephemeral key, including
   tampering, cross-purpose substitution, expiry and rollback.
3. Verify the scheduled publisher, public pin and fixed-url consumer.
   Keep the dispatch gates of [the provider controls spec](../../specs/gdpr-provider-controls.md#verified-codex-updates-on-macos)
   independent of publication.

Review disposition — ready for isolated implementation. Dependencies 4/5
(GitHub, Apple signatures and two runtimes), blast radius 5/5 (trust for
three uses), state changes 3/5 (new feed and key), reversibility 3/5
(disable publishing and retire the pin), uncertainty 4/5 (hosted execution).
Total 19/25. Native launch, sandbox and consent qualification remain
separate activation gates.

## Operator setup

The workflow is disabled by default. Restrict the `codex-catalog` GitHub
environment to the main branch. Generate a dedicated Ed25519 pair and
store the base64 DER PKCS#8 private key only in that environment as
`CODEX_CATALOG_SIGNING_KEY`. Review the corresponding base64 DER SPKI
public key in `crates/orkworksd/resources/codex-catalog.pub` on main.
A missing or invalid pin disables downloads and prevents signing.

Set the repository variable `CODEX_CATALOG_ENABLED` to `true` only after
that review. Run Signed Codex catalog on main with `bootstrap` for the
first publication. Verify the signature and latest package measurement
independently before use. Scheduled runs check the latest stable release
every six hours and renew unchanged evidence daily. A release superseded
between checks may be absent. Use exact-path review for unlisted packages.

On failure, inspect the measurement and publication jobs. Restore missing
history from a verified copy. Never bootstrap over lost history. Disable
the variable to stop new publications. Clients reject data seven days
after issuance, including when offline. Publication alone does not enable
automatic permission reuse.
