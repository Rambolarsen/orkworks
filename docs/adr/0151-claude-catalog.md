---
type: Architecture Decision
title: Publish an independent Claude Code release catalog
description: Authenticate Anthropic manifests in CI and sign bounded Apple silicon measurements for offline comparison.
tags: [orkworks, privacy, authorization, macos]
---

# Publish an independent Claude Code release catalog

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-20

## Context

[Issue #3717](https://github.com/Rambolarsen/orkworks/issues/3717) needs
release evidence beyond the two [native fixtures](0150-verified-claude-code.md).
Looking up the installed version directly would disclose it. The
[Claude approval contract](../../specs/gdpr-provider-controls.md#verified-claude-code-updates-on-macos)
requires a distinct provider identity.

## Decision

Every six hours a read-only job discovers numeric releases using the public
npm version index and Anthropic stable and latest channels. Only Anthropic's
original manifest and detached signature, verified with the reviewed key in
ADR 0150, establish a release. Require exact version, platform, binary name,
bounded size and SHA-256. Never download or execute package code.
Reject ambiguous JSON, bad signatures and conflicting measurements.

Use a separate main-only job with a dedicated Ed25519 key to sign the newest
128 verified releases. Bind the scope `orkworks.claude-code.darwin-arm64.v1`,
issuance time in Unix seconds and sorted rows of numeric version triple,
SHA-256 and byte count. Sign the compact UTF-8 JSON bytes. Wrap those bytes
and signature as base64 in `payload` and `signature`. Verify history against
the public pin before extending it. Reject regressions and never overwrite a
known version. Renew unchanged evidence daily.

## Consequences

Clients can fetch one public file at
`https://raw.githubusercontent.com/Rambolarsen/orkworks/claude-release-list/catalog.json`
without a version, workspace identifier or credentials. They must reject
redirects, invalid or ambiguous data, stale evidence after seven days and
rollback. The catalog cannot grant access. Apple identity, exact image
custody and per-purpose approval remain separate runtime gates.
A release omitted by discovery cannot inherit authority.

## Delivery and review

1. Test authentic and altered manifests, strict fields, size limits, release
   ordering, immutable history, unrelated keys, expiry renewal and retention.
2. Run the independent publisher against public evidence and check the first
   publication against the reviewed pin and fixture digests.
3. Keep runtime activation separate. Verify rejection of stale or changed
   catalogs before consuming the list in OrkWorks.

The main risks are trusting version discovery as evidence and exposing a key
to untrusted input. Isolate discovery from signing, pass only bounded validated
measurements and use a dependency-free signer. Restrict repository writes to
the publishing job on main. No Codex signing material or workflow is shared.

## Operation and recovery

Restrict GitHub environment `claude-catalog` to branch `main`. Store only
the base64 PKCS#8 private key in `CLAUDE_CATALOG_SIGNING_KEY`. Review the
base64 SPKI pin in `scripts/claude-catalog/catalog.pub`. Enable repository
variable `CLAUDE_CATALOG_ENABLED=true` after review and dispatch Signed Claude
catalog on main with `bootstrap` for the first publication only.

Disable the variable to halt publishing. Restore missing history from a
verified copy. Never bootstrap over lost history. A compromised key requires
retiring its pin and a separately reviewed replacement with reverified
measurements. A changed Anthropic key requires independent fingerprint
review. Keep exact-path review available during outages.
