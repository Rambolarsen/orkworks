---
type: Implementation Plan
title: Qualify the fixed direct Ollama authorization route
description: Owner-approved non-activating HTTP destination policy prerequisite for provider controls.
tags: [privacy, providers, implementation]
status: draft
workflow_status: active
---

# Qualify the fixed direct Ollama authorization route

Goal: establish a sidecar-owned, exact HTTP route identity before any new
provider authorization can be issued or used. This implements a bounded slice
of the approved [provider-controls design](../../../specs/gdpr-provider-controls.md)
([#2174](https://github.com/Rambolarsen/orkworks/issues/2174)). The owner
approved rejecting redirects and unqualified proxy routes without bypassing
configured proxies on 2026-12-04.

## Evidence and decisions

- `providers.rs::HttpRunner` currently builds a reqwest client with default
  redirect behavior and ambient proxy matching. The locked reqwest 0.12.28
  build has system-proxy OS integration disabled, but uses hyper-util 0.1.20
  environment matching. No change to current live dispatch or setup probes.
- For an initial qualified route, require the exact canonical configured origin
  and fixed POST `/api/generate` URL. Reject any nonempty conventional proxy
  setting, including a NO_PROXY-exempt route, because the reviewed locked reqwest/hyper-util graph has ambient-env
  matching only. Reject an unreviewed graph with OS-level proxy discovery. This conservative subset never
  silently chooses direct instead of a configured proxy. More nuanced proxy
  support requires independently qualified transport identity and disclosure.
- Only after that check build a private client pinned to direct/no redirects/no reqwest request-policy retries;
  expose the fixed endpoint and versioned transport fingerprint, not proxy
  settings, credentials, arbitrary URLs, or any grant. Execution remains
  unknown, even on loopback. Recheck current qualification before request
  construction. Keep detached requests private; verify lower-level connection
  recovery as part of the admission gate. Future dispatch gates must recheck at each start/poll along
  with the existing live provider/workspace fences. This slice does not send.
- Hosted CI confirmed the manifest and lockfile are frozen Windows
  qualification inputs. Preserve them byte-for-byte, rather than adding a
  direct dependency or changing frozen evidence. A local/CI graph guard
  verifies the reviewed versions and lack of OS-level proxy discovery.
  Test only synthetic non-network route
  construction and environment inputs, canonical origin rejection, fingerprint
  sensitivity, configured proxy denial and unknown execution.
- Preserve all current provider calls, preference/authority mutations, setup
  probes and IPC. The full effective route, workspace binding, approval flow
  and all actual dispatch gates remain outstanding. Run focused tests,
  repository checks, fresh code review and required native CI before merge.

## Review and disposition

Dependencies 2: existing locked HTTP implementation and origin validator.
Blast radius 1: isolated source-only code until a separate activation gate.
State changes 1: no authority/prefs writes. Reversibility 1: additive code.
Uncertainty 2: locked matcher behavior inspected and graph guarded; direct-route classification
is intentionally conservative; actual receiver/poll and platform qualification
are still required before live use. Total 7. Ready for this slice only; no
new network route, existing provider calls or privacy grants are authorized.
