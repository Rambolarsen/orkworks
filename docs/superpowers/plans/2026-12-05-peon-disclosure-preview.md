---
type: Implementation Plan
title: Bound and preview Peon consent disclosure
description: Exact context bounds and read-only desktop disclosure prerequisite for provider authority.
tags: [privacy, peon, providers, implementation]
status: draft
workflow_status: active
---

# Bound and preview Peon consent disclosure

Goal: give desktop main a truthful, exact current Peon disclosure before any
consent can be recorded. This is a bounded slice of the owner-approved
[provider-controls design](../../../specs/gdpr-provider-controls.md) and
[#2174](https://github.com/Rambolarsen/orkworks/issues/2174), with
[advisory ownership claim](https://github.com/Rambolarsen/orkworks/issues/2174#issuecomment-7436968530).
The stored-grant settings UI and guarded-send transport are independently
owned; neither is in this slice.

- Evidence: `peon.rs::build_prompt` and `build_title_prompt` cap raw text at
  4,096 Unicode scalar values per excerpt, but `explicit_pr_numbers` scans
  full available source and returns an unbounded vector of derived digits.
  Keep PR references beyond truncated text, bound to the first 32 distinct
  positive integer PR numbers representable as `u64`, at most 20 digits each.
  Never truncate an overlong number to a different ID. Use the same bounded
  extraction for prompt and local label validation; preserve ordinary PRs.
  This narrows metadata transmission without enabling any new dispatch.
- Share named code-owned excerpt/reference limits with disclosure version 1.
  Distinguish output/status/final scan prefix, title instruction prefix and
  recent-output suffix and title context-presence flag. Counts describe source
  Unicode scalars, not encoded request bytes. Derived references can come from
  full available terminal output (output/final) or user instruction (title).
  Do not claim secret detection, local execution, or a specific total HTTP
  payload size; terminal text and typed/pasted input may be private.
- Add fixed `GET /settings/privacy/peon-disclosure`, requiring the existing
  desktop credential and local origin policy; derive workspace/model/origin,
  execution and context from current `PreparedPeonRoute`. Return a bounded
  allowlisted, no-store preview with explicit not-integrated/preview-only
  state. No caller scope, path or model, no fingerprint, prompt excerpt,
  grant, approval token or mutation. Revalidate the candidate before return.
  Context limits and version are code-owned and must change together if
  broadened; actual consent, revocation ordering and atomic admission remain
  gates. Do not change `ollama_route.rs` or desktop code.
- Tests exercise actual output/title builders with multi-byte input, derived
  references past truncation, count/digit caps, malformed IDs and duplicates;
  actual in-memory router with current retained workspace and synthetic route,
  credential and foreign-origin rejection, preview-only shape and no data
  disclosure. No live provider calls or actual profile reads. Run full repo
  verification and native Windows checks without touching frozen inputs.

## Review and disposition

Dependencies 2: existing prompt builders, route candidate and API authority.
Blast radius 2: bounded narrowing of derived prompt metadata and additive
read-only route. State changes 1: no preference/grant mutation. Reversibility
1: local code/route change. Uncertainty 2: actual prompt builders and route
owner inspected; consent/admission and receiver qualification remain gates.
Total 8. Ready for this slice only, not grant or dispatch activation.
