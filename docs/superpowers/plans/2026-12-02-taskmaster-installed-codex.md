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

**Checked-in dormant fixture slice (2026-12-02):** `providers/native_inference/installed_codex_qualification.rs` exercises native current-user package enumeration, bounded returned strings, regular-member file identity/digest, complete existing ancestor pinning, reparse rejection, and a harmless exact-child-image-before-input fixture. No production consumer or provider request. The actual opt-in registered Store package gate selected the expected package but failed complete ancestor custody with Windows error 5. A controlled metadata-only handle probe opened the drive, Program Files, package root, app and resources, but not the OS-managed WindowsApps ancestor. Zero-desired-access also failed there; in the temporary synthetic directory, such a handle did not prevent rename. The current gate therefore remains unavailable, not relaxed.

A possible separate design amendment would rely on a verified OS-managed immutable Store package-volume boundary, retaining package-root/descendant and executable pins and checking current registration/actual child image before input. The documented [Windows package-volume protection](https://learn.microsoft.com/en-us/windows/msix/package/package-volumes) and [native package-origin API](https://learn.microsoft.com/en-us/windows/win32/api/appmodel/nf-appmodel-getstagedpackageorigin) are evidence to investigate, not automatic approval. The local origin API reported Store (3), and the OS default package-volume query reported the registered package parent is its online system package store (`C:\Program Files\WindowsApps`), alongside existing valid Authenticode and exact digest. It does not by itself prove race-free launch custody, protection against an update, or functional compatibility. Review and approve the revised trust scope and prove the boundary before abandoning complete ancestor pinning or starting a model-call trial. No install, PATH edit, permission change or production admission.

**Protected-store amendment progress (2026-12-02):** owner approved the revised boundary after the complete ancestor-pin failure. Align the [design](../specs/2026-12-02-taskmaster-installed-codex-design.md#protected-windows-package-store-amendment-owner-approved-2026-12-02), knowledge spec and ADR before dependent runtime code. The actual version-only proof succeeded with verified system Store metadata, expected Authenticode signer/digest while pinned, exact owned child image and unchanged registration. This is non-inference feasibility evidence. The opt-in dormant test binds explicitly reviewed fixture inputs, not a production trust grant. Production must independently verify OS volume/origin/signer, test changed registration and reparse/replacement, and preserve all existing admission gates. No context/input/model calls until a separate qualified trial is authorized.

## 2. Bounded functional compatibility trial

Owner separately approved the bounded synthetic trial after the real version-only proof by replying "keep going". Scope: selected `gpt-6.2-sol` with provider-default effort, exact reviewed Store candidate, at most eight synthetic requests, no retries, no workspace/session data or tool requests. Start with DiscoveryV1 only; reserve one attempt before spawn, stop at failure and retain only sanitized fixed outcome. Existing managed policy still applies. No production activation.

- [x] Obtain owner authorization for a separate disposable synthetic trial of the exact verified installed CLI, selected model and frozen recommendation-only profile. The trial runner must not use repository/session data or live app state; it runs under the existing policy, no tool requests, no credential copy or policy bypass. Define exact candidate identity, model, effort (or explicit provider default), allowed login/routing preference identity, profile, fixture digests and expected outputs before dispatch. Treat untested model/effort/preference combinations as unavailable. The qualification trial has its own explicit authorization and bounded accounting, not a production manual-readiness allowance, background daily-budget exemption or automatic retry; keep synthetic results outside ordinary workspace history and recommendation stores.
- [ ] Use the existing response-constraint/probe and inference fixtures where safe, with one controlled request per currently reachable `NativeResponseShape` (seven) and one ordinary no-schema request: at most eight calls, no retries. If fewer surfaces are qualified, explicitly restrict the admitted profile to those surfaces in the approved contract. Record sanitized pass/failure, exit status, complete structured response validation and absence of unexpected tool events; capture no private provider text. Use synthetic process/response fixtures for malformed, truncated, timeout, unsupported options, policy conflict and replacement during launch; no additional live calls. Abort on unexpected authority, wrong executable or failure of identity/currentness.
- [ ] Qualify the exact prerelease/package/file/profile/model/effort/permitted-preference combination only after evidence review; no wildcard prerelease acceptance. If the model fails or a CLI/option behavior is unsupported, keep the candidate unavailable and display the fixed reason. Cache qualification by reviewed identity, not merely human-visible version; update invalidates it.

**Check:** explicit evidence ledger, bounded request count, exact response shape outcomes and retained owner approval. This is compatibility, not proof of assessment quality or successful real workspace inference. Initial help and point-in-time Authenticode inspection are not a qualifying trial.


**Synthetic trial evidence (2026-12-02, live portion complete):** exact Store package `OpenAI.Codex_26.1117.4957.0_x64__2p2nqsd0c76g0`, CLI `0.171.0-alpha.13`, reviewed executable digest `4069acdd8d101830f63ea5e2775883bfecf8a152ae87ee1b0ef9f14204f850f9`, selected model `gpt-6.2-sol`, provider-default effort, permitted login preference digest `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`. The dormant test fixture uses the existing recommendation-only profile, pinned package members and independently checked Store/signer identity, bounded owned process, strict event decoder and production response validators. Each attempt has a separate create-new receipt and there are no retries. The seven later synthetic fixtures were previewed offline before dispatch and the binary digest verified unchanged; the initial DiscoveryV1 fixture was independently reviewed and previewed before its one request. No tool actions or real workspace/session evidence.

| Shape | Observed outcome |
| --- | --- |
| DiscoveryV1 | Exit 0; strict no-candidate outcome accepted. |
| ReadinessDiscoveryV2 | Exit 0; empty catalog selection accepted. |
| ReadinessV1 | Exit 0; complete synthetic rubric accepted, sidecar totals 14/14, 28/56, 50/100. |
| AssessmentV1 | Exit 0; synthetic cited proposal accepted. |
| ReadinessInvestigationV1 | Exit 0; supplied synthetic concept ID and empty file selection accepted. |
| ImprovementEvidenceV1 | Exit 0; finish with no evidence reads accepted. |
| ImprovementFinalV1 | Exit 0; complete synthetic score and cited preferred opportunity accepted. |
| Ordinary no-schema | Test exit 101; strict native transport decoded but exact synthetic text assertion failed. Provider text discarded; no retry. |

Preview prompt SHA-256 values for the seven later calls (initial DiscoveryV1 did not log a prompt digest):

- ReadinessDiscoveryV2: `a422c846edb0c6988ba31c82db39eaf63da01592635338989313630bbbe8252a`
- ReadinessV1: `b7c9a3b83df413825307b5c34ed8dbb62bb99b44bdb384c3552c4a514723f5f8`
- AssessmentV1: `7513252166bcbecc3999283f266b908a0ed4b41853f9f5a262f04deda79a60ed`
- ReadinessInvestigationV1: `d1c780229064a1b4cbd73de0e0c09e8c90464fba8e23dc48c8465a7b1683bea2`
- ImprovementEvidenceV1: `49ee4f5c00ea04b63bdc3f4f156ae30e2321c413ded2c65ed0da30b5d9938f95`
- ImprovementFinalV1: `a0cb9c73644dc3de8435ecfc9bf1a3d5a4a2342dc4e42daf17fef0f6bb708525`
- Ordinary no-schema: `32fb4d44efe7665b1ebc8ca970b2b763a9e9dd4f92c7152c6371b0715cf26928`

Eight receipts consumed, seven structured shapes passed and one ordinary no-schema check failed. No further model requests are authorized by this trial. The result supports review of a **structured-shape-only** qualification for the exact identity; the ordinary no-schema surface remains unavailable. This narrower admission contract requires owner review before production implementation/activation. These are model transport/response compatibility checks, not a real repository assessment or quality benchmark. No production selection, admission, launch authority, or stored readiness history was changed.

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
