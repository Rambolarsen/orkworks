---
type: Implementation Plan
title: Expose desktop-only provider authority management
description: Bounded inspection, revocation and recovery prerequisite for the provider-controls design.
tags: [privacy, providers, implementation]
status: draft
workflow_status: active
---

# Desktop-only provider authority management

Goal: allow the trusted desktop main process to inspect and remove existing
provider grants, including stale entries, without enabling a provider. This
implements a bounded slice of the owner-approved [provider controls spec](../../../specs/gdpr-provider-controls.md)
and [#2174](https://github.com/Rambolarsen/orkworks/issues/2174).

- Retain one shared authority store per provider-manager lifetime using the
  existing global data root. Tests inject an isolated store; clones share the
  failure fence. No new provider transport caller, approval route or UI.
- Add a desktop-credential-only read/mutation route under `/settings/privacy/authority`.
  Keep the existing local-origin middleware. Return stored disclosure fields,
  opaque revisions and an explicit not-integrated state; omit identity
  fingerprints and raw file content. No caller-supplied scope or destination.
- Revoke a grant by its exact opaque revision under the existing exclusive
  store owner, with the observed document revision; allow global revoke and
  explicit empty recovery only against the observed pending/corrupt token.
  Keep existing deny fencing and durable publication; reject stale requests.
- Test the actual router with desktop versus renderer/no credentials, malformed
  requests, exact scoped/global revocation, stale revisions, recovery and
  shared fences. Run repository verification and required native CI before
  merging. No external inference or real profile data in tests.

## Review and disposition

Dependencies 2: existing provider owner, API credential and store. Blast radius
2: additive route, no admission hook. State changes 3: explicit revocation and
empty recovery use existing durable protocol. Reversibility 2: additive code
can be reverted; revoked grants intentionally cannot be restored from backup.
Uncertainty 2: verified existing storage and token boundaries; effective route
binding and desktop UI are deferred, as are all live dispatch claims. Total 11.
Ready for this slice only; current-head review and native qualification remain
required. The approved design is unchanged. Activation requires the remaining
#2174 gates; this work does not claim that provider transmission is blocked.
