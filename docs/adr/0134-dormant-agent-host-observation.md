---
type: Architecture Decision
title: Keep Agent Host observation synthetic until native qualification
description: Accept a pinned test-only AHP observer without network, credential, session metadata, or UI authority.
tags: [orkworks, architecture, copilot, agent-host-protocol]
status: stable
---

# Keep Agent Host observation synthetic until native qualification

- Status: accepted (owner approved the dormant contract on 2026-12-10)
- Deciders: repository owner
- Date: 2026-12-10

## Context

[#2495](https://github.com/Rambolarsen/orkworks/issues/2495) asks for
workspace-bound awareness of external VS Code Copilot sessions. Source
predicts a usable root catalogue, but actual negotiation, isolation,
credential scope, directory attribution and attention transitions remain
unqualified. The generic 0.3.0 pagination fixture and pinned 1.1.0 single
catalogue profile are distinct.

## Decision

Accept the [dormant observer design](../superpowers/specs/2026-12-10-dormant-ahp-observation-design.md)
for a test-only Rust state machine modeling the pinned VS Code 1.145.2
source profile, bounded synthetic messages, exact root-only request
allowlist, trusted synthetic directory mapping, and conservative refreshing.
The [owner acceptance receipt](https://github.com/Rambolarsen/orkworks/issues/2495#issuecomment-7588289320)
covers these implementation choices only.

No transport, credentials, filesystem discovery from host data, product
routes, external-session projection, alerts, or managed session mutation.
Native qualification and concrete production integration design remain
separate gates. Keep generic protocol evidence unchanged.

## Consequences

We can independently test candidate protocol and projection logic before
obtaining a disposable live environment. Production compilation excludes
the module. The tested source profile is not proof of compatibility with
an installed host; changed or unsupported versions remain unavailable.
No capability, setting, or user-visible behavior is enabled by this ADR.
