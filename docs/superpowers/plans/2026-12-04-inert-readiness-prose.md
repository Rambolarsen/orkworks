---
type: Implementation Plan
title: Deliver inert readiness prose
description: Version the scoring text contract and isolate recommendation focus.
tags: [orkworks, taskmaster, readiness, plan]
status: stable
workflow_status: active
---

# Deliver inert readiness prose

Outcome: a valid fourteen-row response with bounded otherwise rejected descriptive
text survives scoring and history reload without granting action authority.
[ADR 0129](../../adr/0129-inert-readiness-prose.md), [#2905](https://github.com/Rambolarsen/orkworks/issues/2905),
[readiness spec](../../../specs/repository-agent-readiness.md).

- [x] Test the current production readiness route with synthetic descriptive prose,
  exact new/legacy identity mismatch and rejection of completed checks, control/bidi,
  overlong prose and invalid ratings/citations. Pin round-trip and focus isolation.
- [x] Version the prompt and manifest allowlist, then use existing `decode_with_policy`
  and `InertAdvice` at the scoring boundary. Preserve the legacy decoder for retained
  fixtures. Select history policy from matching collector and versions provenance.
- [x] Omit generated transition in new readiness focus; retain signed criteria and
  existing fresh-citation gate. Keep legacy focus behavior, strict workflow proposal
  policy, plain renderer text, and qualification labels unchanged.
- [ ] Run focused Rust and renderer contracts, format, full verifier and docs checks;
  review the current diff and required CI. Do not run live inference or claim qualification.

## Review

Ready for implementation within the approved scope. Dependencies 2 (existing policy
and history), blast radius 3 (readiness and linked focus), state 2 (additive version),
reversibility 3 (older sidecar refuses new identity; preserve history), uncertainty 3
(exact live failure unknown; deterministic coverage only). Total 13/25. The critical
consumer is `readiness_focus::capture`, which forwards `nextTransition`; omit only
for v6. React renders readiness prose as plain text, with no action interpolation.
Historical manifest allowlist and native fixture protocol must recognize the new
identity without changing retained fixture inputs. Source qualification is separate
from semantic usefulness and activation; do not credit the latter.
