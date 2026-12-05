---
type: Implementation Plan
title: Capture the exact adopted Peon Ollama route identity
description: Bounded non-activating workspace and applied model/route binding for provider authority.
tags: [privacy, peon, providers, implementation]
status: draft
workflow_status: active
---

# Capture the exact adopted Peon Ollama route identity

Goal: derive the current workspace and selected model/qualified Ollama route
from the actual sidecar owners, not renderer input or a freshly resolved path.
This is part of the approved [provider-controls design](../../../specs/gdpr-provider-controls.md)
([#2174](https://github.com/Rambolarsen/orkworks/issues/2174)). It follows the
[direct-route qualification](2026-12-04-privacy-ollama-route-qualification.md)
and stored-authority management slices. It issues no grant or request.

- Retain the exact `WorkspaceIdentity` moved from actual workspace adoption
  alongside the existing workspace instance. Synthetic legacy fixtures without
  an adopted identity are explicitly unqualified. Take the retained handle,
  instance and metadata root under the workspace lock; resolve the bounded
  privacy scope outside it and check the same owner again. Reject missing or
  foreign origins, same-path replacement, workspace reopen/switch, and changed
  scope on revalidation. Do not alter ordinary workspace-open semantics.
- Read the current applied Peon state and saved normalized selection through
  `ProviderManager`. Require a nonzero applied connection revision, matching
  exact model/origin, enabled/non-capped builtin Ollama and no unsupported
  effort. A missing applied origin cannot fall back to a mutable setting.
  Capture the settings and connection revisions; reject a changed snapshot.
  Do not take the workspace lock while acquiring provider locks or doing route
  preparation. The source-only candidate is conservative, not an ABA-safe
  grant or dispatch lease; preference revocation ordering remains outstanding.
- Join the retained workspace scope and exact model/route snapshot with the
  existing private `QualifiedRoute`. Revalidate all components before
  returning or reusing the candidate; keep transport and identity data
  private. No IPC endpoint, stored `Binding` creation, renderer authority,
  disclosure token, consent or dispatch integration in this slice. The final
  grant must still bind actual context bounds, disclosure version and the
  current workspace/provider/input admission fences under approved locks.
- Use real synthetic Unix workspace adoption, and an explicit retained-owner
  Windows fixture (Windows known-folder home ignores HOME); held directory replacement and
  reopen/switch, changed persisted/applied selection and proxy-policy fixtures.
  No external provider calls or production profile reads. Qualify native
  Windows via the existing authority test filter; preserve frozen dependency
  inputs and run repository verification and current-diff review.

## Review and disposition

Dependencies 2: existing workspace exchange, provider settings/applied state,
qualified route and privacy scope. Blast radius 2: retained workspace handle
plus additive source-only candidate; no changed dispatch. State changes 1:
no preference/grant mutation. Reversibility 1: in-memory additive field and
fixture changes. Uncertainty 2: retained handle semantics and current route
snapshots inspected; native, consent/context and actual dispatch gates remain.
Total 8. Ready for this slice within accepted design; not ready for activation.
