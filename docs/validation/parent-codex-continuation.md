---
type: Native Canary Evidence
title: Codex local scripted parent-continuation canary
description: Version-bound native App Server transport, cursor-gap recovery and exact resume evidence with a disposable scripted Responses provider.
tags: [orchestration, codex, continuation, qualification, resume]
status: stable
workflow_status: native-canary-observed
---

# Codex local scripted parent-continuation canary

[#742](https://github.com/Rambolarsen/orkworks/issues/742) has a successful
bounded native witness for the [three continuation
oracles](../superpowers/plans/2026-11-08-parent-continuation-capability-handoff.md).
The observed route is Codex 0.172.0 App Server on macOS, using a local scripted
Responses provider and the synthetic fixture. This is not the earlier
[Copilot canary](parent-native-canary.md), a hosted-model behavior test, a
production adapter installation, or acceptance of the whole role profile.

## Bound inputs and receipt

The owner approved execution of the exact final seal on 2026-12-02 after
reviewing its scoped empty-goal snapshot change. The complete run stopped
normally with exit zero. The seal and sanitized receipt were independently
rechecked afterwards and again before this documentation handoff.

| Binding | SHA-256 |
| --- | --- |
| Final approved [53-entry seal](parent-codex-continuation-seal.json) | `6a0c0f80a6acc83febdfcc810917a281de726cc40fb24f8dd76e0e51422ee105` |
| Final [sanitized receipt](parent-codex-continuation-receipt.json) | `57f0a6709d0ca7f1f101d765475653bb9e0c4b0fbf26ba54dc831f7c21f0e99a` |
| Repository fixture manifest | `40843ebea80d9f041d94cfeee43d46b2783b289de9b5969494b445248298710b` |
| Repository fixture proposal | `39bea8c908bb15f3d53ed8a8cd6fdbc38db341f0f30b53f0617b47929fdd027b` |

The [approved proposal](parent-codex-continuation-proposal.json),
[version and source pins](parent-codex-continuation-inputs.json) and
[offline test summary](parent-codex-continuation-offline-checks.json)
are byte-identical retained inputs to that seal. The original proposal's
awaiting-approval status is historical; the matching spent marker and receipt
establish the executed packet, not a fresh authority. The full 53-file
executable scratch packet is not checked into this repository; do not treat
the copied manifest alone as a reproducible or currently approved launcher.

The [behavioral batch inventory](parent-codex-continuation-history.json)
records 14 spent local scripted batches, their exact seal and receipt hashes,
and the chain of prior-receipt hashes. All retained markers match their
receipts; all successive prior-receipt references match. The inventory is not
an independent authentication of the previous session's owner messages and
excludes startup-only attempts; prior approval records and native receipts
were left unchanged.

## Observed capabilities

| Check | Native witness |
| --- | --- |
| Child-result delivery | One persisted root and one completed phase-one turn; 21 MCP completions independently joined to helper calls. The script can issue the next call only after observing the matching native function output. Seven delivered result nonces match subsequent reads in the same turn. |
| Missed-event recovery | The synthetic helper returned refresh-required for a gap, the script read the authoritative fixture snapshot, adopted its refreshed cursor and continued in the same turn. Duplicate acknowledgement effects remained unchanged. |
| Exact-session resume | A second App Server process resumed the exact root thread/session/cwd. Bounded paginated reads recovered the completed first turn and exactly its 21 completed MCP call identities and names. Two resumed helper calls matched retained-state hashes and a fresh snapshot handle. |

The final receipt observes two native invocations, 22 + 3 local provider
requests and 21 + 2 joined tool calls in 8.315 seconds. All calls correlated,
duplicate effects were idempotent, the refreshed cursor was adopted, and
retained synthetic state matched. The fixture reconstructs its synthetic
phase-two state; the independent native persistence evidence is the same
thread/session identity and completed native history, not durable OrkWorks
state or authority.

## Why earlier attempts stopped

The first native MCP completion was rejected before the synthetic helper
recorded any call. A separately approved diagnostic confirmed the exact
approval-required/never-policy rejection with zero duration; output framing
was a downstream symptom, not the rejection's cause. The owner approved
only the three fixture-specific tool overrides; global approval policy
remained never and the sandbox read-only. Later failures identified:

- one disposable native SQLite file in the 2–4 MiB band; a separately approved
  8 MiB allowance only for exact pinned database names and journal companions
  preserved the 2 MiB other-file and 32 MiB aggregate limits;
- deprecated full-history resume; the pinned implementation recommended
  metadata-only resume plus bounded turns/items reads;
- an empty native goal snapshot during resume; the pinned release emits this
  notification when a read finds no goal. The final packet admits one such
  notification only for the exact resumed root and expected stage.

Each subsequent native batch was separately sealed and approved; failed
batches stopped rather than automatically retrying. No prior receipt or
failure disposition is rewritten.

## Boundaries and disposition

- The provider was a scripted local loopback endpoint, not ChatGPT or a
  hosted independent model. This verifies transport and native history
  behavior for the exact synthetic route, not model adherence, actual
  hosted-model continuation, selected role/graph-skill delivery, or a
  production authority mapping.
- Only the exact synthetic MCP helper and its three tools were configured.
  The native permission setting was observed in effective config and the
  exact catalog before each turn; there is no claim of host confinement.
- Both owned native processes exited zero, both helper groups disappeared,
  the listener closed, all disposable raw roots were removed, and the two
  approved invocation slots were spent. No sign-in or retry was authorized;
  no new live budget exists.
- The earlier Copilot route remains unverified. #740 stays closed. #742 stays
  open: its selected-role practical mapping and required deliveries, actual
  production capability bindings, and scoped executable implementation plan
  are still separate gates. This evidence note does not authorize a new
  probe, runtime work, or a launch plan.
