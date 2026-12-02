---
type: Implementation Plan
title: Qualify and deliver verified installed Codex reuse
description: Proposed phased design amendment, Windows package identity and custody proof, bounded compatibility qualification, Taskmaster integration, and separate interactive reuse.
tags: [orkworks, taskmaster, codex, qualification, windows]
status: draft
workflow_status: owner-approved-for-non-inference-qualification
---

# Qualify and deliver verified installed Codex reuse

**Outcome:** an eligible owner-installed Codex CLI can support Taskmaster readiness and grounded recommendations without another install or global PATH change. The [design](../specs/2026-12-02-taskmaster-installed-codex-design.md) and [#2769](https://github.com/Rambolarsen/orkworks/issues/2769) govern scope. Owner replied "keep going" after the concrete reviewed proposal was presented on 2026-12-02; the design and phase 1 non-inference qualification are approved. This is not authorization for a model-call trial or production runtime admission. Keep #2757 open until the owner's real assessment is verified. The diagnostic PR #2768 is independent.

## 1. Contract and native candidate qualification (before runtime admission)

- [x] Review the concrete discovery and admission contract in the design. Amend [Taskmaster knowledge](../../../specs/taskmaster-knowledge.md), [readiness](../../../specs/repository-agent-readiness.md), [ADR 0054](../../adr/0054-taskmaster-honors-managed-cli-policy.md) or a successor ADR as required, and the [architecture reference](../../agents/architecture.md). Owner approval of the concrete security/compatibility design and non-inference qualification is recorded; production admission is still gated. Contract amendment is in this docs-only PR.
- [ ] Inventory existing `harness/detect.rs`, `providers/native_inference.rs`, `providers/inference.rs`, `taskmaster/provider_catalog.rs`, `taskmaster/runtime/inference.rs`, and ordinary Codex launch paths. Use native Windows package APIs, not shell or process enumeration. Define native selection as an intentional changed dispatch path rather than assuming `probe_installed_tool` is equivalent to bare process spawning; verify complete/indeterminate lookup and opaque shim/app-alias behavior. Verify the official current-user app's package/publisher provenance, canonical install root, executable member and substantive file identity. Demonstrate missing, wrong package, ambiguous, inaccessible, reparse/outside-root and replacement cases with synthetic fixtures. Finding a package is not proof of admission.
- [ ] Prepare a read-only identity/custody proof and bounded launch fixture; prove the exact selected executable cannot be substituted between validation/version check and dispatch/input, including registration/version update, file replacement and failed/unknown custody. Demonstrate no production context is supplied before this proof. Stop if the supported native platform cannot establish custody; do not borrow authority from dormant #2353 or custom inference grants.

**Check:** native fixture assertions for candidate provenance, identity and replacement/revalidation; non-inference version/help evidence is already recorded in the design. No admission or provider call from this slice.

**Progress evidence (2026-12-02):** registered package identity, valid Authenticode signer and exact binary digest recorded in the design. A disposable Windows fixture blocked write/file rename/parent rename and returned a marker only after the native child image query matched the pinned path; actual package root/descendant handles and retained executable digest also matched. The first image query failed closed before input. These are preliminary manual observations, not the checked-in native fixture matrix or package-update proof. Phase 1 is still incomplete.

## 2. Bounded functional compatibility trial

- [ ] Obtain owner authorization for a separate disposable synthetic trial of the exact verified installed CLI, selected model and frozen recommendation-only profile. The trial runner must not use repository/session data or live app state; it runs under the existing policy, no tool requests, no credential copy or policy bypass. Define exact candidate identity, model, effort (or explicit provider default), allowed login/routing preference identity, profile, fixture digests and expected outputs before dispatch. Treat untested model/effort/preference combinations as unavailable. The qualification trial has its own explicit authorization and bounded accounting, not a production manual-readiness allowance, background daily-budget exemption or automatic retry; keep synthetic results outside ordinary workspace history and recommendation stores.
- [ ] Use the existing response-constraint/probe and inference fixtures where safe, with one controlled request per currently reachable `NativeResponseShape` (seven) and one ordinary no-schema request: at most eight calls, no retries. If fewer surfaces are qualified, explicitly restrict the admitted profile to those surfaces in the approved contract. Record sanitized pass/failure, exit status, complete structured response validation and absence of unexpected tool events; capture no private provider text. Use synthetic process/response fixtures for malformed, truncated, timeout, unsupported options, policy conflict and replacement during launch; no additional live calls. Abort on unexpected authority, wrong executable or failure of identity/currentness.
- [ ] Qualify the exact prerelease/package/file/profile/model/effort/permitted-preference combination only after evidence review; no wildcard prerelease acceptance. If the model fails or a CLI/option behavior is unsupported, keep the candidate unavailable and display the fixed reason. Cache qualification by reviewed identity, not merely human-visible version; update invalidates it.

**Check:** explicit evidence ledger, bounded request count, exact response shape outcomes and retained owner approval. This is compatibility, not proof of assessment quality or successful real workspace inference. Initial help and point-in-time Authenticode inspection are not a qualifying trial.

## 3. Taskmaster selection and dispatch

- [ ] Add a code-owned installed-Codex resolver for eligible built-in native use only. Use an explicit outcome from inherited/registered PATH discovery first; only a complete confirmed miss can use the qualified official package source. Indeterminate lookup or found unsupported candidate (including opaque shims and app aliases) does not fall back. Keep explicit override/custom trust boundaries and existing provider IDs. No fallback on an incompatible found candidate. Tests cover precedence, ambiguity, unknown provenance, unsupported prerelease, stale qualified identity, explicit override and custom transport.
- [ ] Extend the existing `NativeRevision`/evaluation identity to bind the resolved executable and qualification; route version probe, model discovery where applicable and inference preparation to the same identity. Preserve existing dispatch gates and leases; revalidate/custody at spawn, before input and before publishing, including replacement between multi-stage calls. Old cache entries must not be reused for a newly resolved identity; saved readiness/history remains historical. Update stable readiness comparison conditions without transient run generations. Test legacy display/no packaged delta, exact compatible legacy-to-legacy conditions, executable/qualification changes and rollback; never show a score delta across incompatible identities.
- [ ] Project truthful availability and fixed failure/refresh reasons in Recommendations settings, including package source/CLI version and pending qualification, without showing raw provider text or opening code authority. Make refresh detection read-only. No global PATH mutation, installation, hidden configuration writes, automatic provider substitution or new approval path.

**Check:** red/green resolver and dispatch tests, including installed source, PATH unchanged, unavailable/custom override, changed identity and canceled workspace; renderer checks for availability and exact user-selected provider; Rust formatting and applicable full repo verification. Required code review before merge. After the approved route is available, ask the owner to explicitly start a real assessment in their selected workspace; record valid readiness and grounded recommendation when eligible, or honest partial/no-proposal reason. Do not restart shared OrkWorks without coordinating active sessions.

## 4. Ordinary built-in interactive reuse (separate follow-up)

- [ ] Once the installed identity source is verified, determine how ordinary detection and PTY launch/resume can consume it without changing session authority, isolation, executable override semantics or existing provider behaviour. Keep interactive launch authorization separate from Taskmaster eligibility and avoid changing all generic `probe_installed_tool` consumers.
- [ ] Add scoped ordinary launch, resume, model discovery and multiple-installation tests before adopting the shared resolver in that consumer. This is separable from the Brain fix; do not block a qualified Taskmaster-only slice on a wider launch refactor.

**Check:** controlled native fixtures with exact executable identity through ordinary launch/resume and no change to existing sessions. Any further security/launch contract decision needs approval.

## Risk and review

| Dimension | Rating | Reason or mitigation |
| --- | ---: | --- |
| Dependencies | 4 | Windows package provenance/custody and independent Codex compatibility; phase separately. |
| Blast radius | 4 | Native provider admission and cache identity are shared; scope to built-in Codex only. |
| State changes | 3 | Additive identity and qualification semantics; no stored score migration or global path change. |
| Reversibility | 2 | Disable packaged source/rollback; keep prior PATH behavior and history. Verify this recovery. |
| Uncertainty | 5 | Exact app package signer/file custody and functional prerelease compatibility are unproven. |

Review disposition: owner design approval recorded after the independent adversarial pass; Investigate before admission. The review identified (1) differing existing lookup/dispatch semantics and indeterminate/opaque outcomes, (2) untested reasoning-effort/login-preference combinations and separate trial accounting, and (3) readiness comparison identity and legacy history. The design and deliverables now explicitly cover each; the targeted independent recheck confirmed all three material findings are resolved for the owner-review gate. The remaining outcome-changing unknowns are the platform's actual identity/custody guarantees, exact version/config/schema support and selected-model completeness; the first two deliverables resolve them before admission. Rating sum 18 is a judgment aid, not an approval threshold. No runtime admission or model-call trial is authorized by help/registration evidence. Phase 1 qualification work follows the owner-approved design. No automated or launch authority is inherited from adjacent qualification work.
