---
type: Implementation Plan
title: Bridge stored provider authority through desktop main
description: Narrow IPC for inspection, revocation and recovery using the existing desktop-private sidecar route.
tags: [privacy, providers, implementation]
status: draft
workflow_status: active
---

# Bridge stored provider authority through desktop main

Scope: [#2174](https://github.com/Rambolarsen/orkworks/issues/2174) and
[provider controls](../../../specs/gdpr-provider-controls.md). Reuse the merged
stored-authority sidecar management route. No grant creation, route mapping,
preference mutation, UI activation or live inference admission in this slice.

- Electron main owns a fixed loopback path and existing private credential,
  bounded response reads, generation/abort checks and no redirects or caching.
  Expose only inspect and the four exact revision-bound removal/recovery actions;
  validate request shapes and return a projected typed view, never raw files,
  secrets or extra response fields. Use the existing ready-runtime owner and
  serialize mutations on the settings queue. Global actions are not scoped to
  the selected workspace's grants.
- Register narrow preload methods and independent renderer declarations; do not
  expose tokens, arbitrary URLs, approval capabilities or generic transport.
- Test fixed endpoint and credentials, all request shapes, unknown fields,
  malformed/oversized/stale responses, lifecycle cancellation and no optimistic
  success. Use synthetic fetch fixtures and normal desktop verification/CI.

Review: additive desktop-only IPC under approved authority design. No new
architecture or data format; no live provider call or automatic mutation.
The existing sidecar remains sole owner of durable revisions and recovery.
