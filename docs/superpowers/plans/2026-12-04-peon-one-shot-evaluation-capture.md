---
type: Implementation Plan
title: Deliver one-shot Peon evaluation capture
description: Approved delivery gates for ephemeral selected-session capture, desktop consent/export, and privacy qualification.
tags: [peon, evaluation, privacy, implementation]
status: draft
workflow_status: active
---

# One-shot Peon evaluation capture implementation plan

**Goal:** allow the owner to deliberately capture one existing Peon output
inference for local review without extending normal retention or dispatch.

**Design:** [accepted capture contract](../specs/2026-12-04-peon-one-shot-evaluation-capture-design.md),
[#1077](https://github.com/Rambolarsen/orkworks/issues/1077). The owner approved
this concrete privacy/security design on 2026-12-04.
[ADR 0131](../../adr/0131-ephemeral-peon-evaluation-capture.md) and the
authoritative MVP link record acceptance before dependent code. Current
provider-control integration [#2174](https://github.com/Rambolarsen/orkworks/issues/2174)
must be checked rather than assumed; activation requires its dispatch gates.

## Deliverables

### 1. Transient capture owner and exact-attempt join

- [ ] Implement one in-memory, expiry-aware slot in the sidecar with narrow
  claim, complete, revoke, preview and consume operations. Reuse the existing
  workspace/session creation and output-attempt identity fences; enforce
  the five-/ten-minute deadlines, no queue, and content-free states. No
  schema/store mutation. Connect lifecycle cancellation at the actual owners.
- [ ] In `runtime/peon_runtime.rs` claim only a newly prepared matching
  normal output attempt; feed optional capture identity/digest through the
  actual `providers.rs` builder and successful parsed result, preserving
  ordinary recording and dispatch authority. Retain exact rows and parsed
  candidates, not raw stdout. Fail closed on size, sensitive strings,
  missing identity, blocked dispatch and stale completion.
- [ ] Focused Rust TDD: fake provider proves one matching real prompt hash
  and candidate array, empty success vs unavailable, off/no-copy/no-extra-call,
  wrong/session/title/final/prior attempts, all revocation/schema/64 KiB/
  sensitive-data races. Assert no durable observation or metadata alteration
  from capture itself; synthetic marker absent from diagnostics and files.

### 2. Trusted selected-session desktop control and local export

- [ ] Narrow sidecar desktop-token checked handlers and Electron main
  IPC; no direct renderer/session-token capture authority. Debug inspector
  arm action only for selected live session. Native confirmation, selected
  identity recheck, status/expiry/cancel, plain exact preview, explicit
  second export action. Main owns path selection and revocation on
  selection/window invalidation.
- [ ] Use qualified private atomic no-clobber export. After the native
  dialog, main rechecks selection; sidecar atomically rechecks and consumes
  the packet as the export linearization point. Revocation-before-consume
  returns no bytes; revocation-after-consume cannot retract the deliberate
  owner copy. Main aborts if locally invalidated before publication. Cancelled
  dialog retains an unexpired preview; a failed post-consume save publishes
  nothing and never restores it. Clear preview on discard/expiry; no auto-copy,
  retry or hidden capture. If private ACL/atomic behavior is unqualified on a
  platform, disable export there rather than weaken it.
- [ ] Auth/IPC tests deny reporter/renderer-direct/wrong-frame/origin and
  cross-session requests; Electron tests exercise selection, confirm/decline,
  preview escaping, timer/discard, race with lifecycle, save cancel/collision/
  permissions/atomic failure and explicit export. Prove no content in logs,
  regular stores or automatic support bundles.

### 3. Privacy and platform qualification, then independent evidence

- [ ] Update the accepted processing inventory and user/debug documentation:
  capture purpose, one-shot default, sensitive-data limitations, volatile
  expiry, output scope, user-selected private file, external copy/deletion
  responsibility. No promise of memory secure erase or historical recovery.
- [ ] Verify the current GDPR dispatch-control integration and normal provider
  paths with synthetic markers. Qualify macOS and Windows private save/revoke/
  deletion behavior and check packaged build identity before claiming
  activation. Run focused tests, `bash scripts/verify-repo.sh`, docs and
  worktree checks, current-diff repository code review, required CI.
- [ ] Only after qualification, owner can explicitly select individual fresh
  captures; run the independent labels/partition pilot in #1077 separately,
  with its own finite trial authorization. No implicit production rollout
  of a candidate prompt.

## Planning review — one pass

**Investigated uncertainties and mitigations (surfacing-blind-spots):**

- The live owner freezes an in-memory snapshot by runtime/input/revision
  identity, then reassembles before dispatch and records parsed candidates
  using that range. Retained replay lacks that join. Capture at the owner;
  no reconstruction or access expansion.
- `ProviderRunResult` currently returns parsed inference, not raw stdout.
  The existing builder is inside the provider output inference path. Return
  only an armed-path digest from the same invocation; collecting stdout
  would expand content unnecessarily. No new dispatch authority.
- Existing sensitivity code checks password prompts and size, not arbitrary
  secrets. Conservative reject, exact inert preview, explicit export,
  no claims of complete secret screening. Do not conflate redaction with
  exact provenance.
- Current listener separates renderer, desktop main and reporting tokens.
  Native confirm/main-only handlers preserve existing authority; binding
  and revoke fences are needed independently of UI selection. No session
  reporter capability expansion.
- Cross-process recheck is not an atomic publication fence. Sidecar atomic
  consume-for-export decides a revoke/expiry race; export after that decision
  is an already authorized external copy, and failed saves never restore it.
- Export creates a deliberately separate owner copy; automatic history
  deletion cannot claim to remove it. Private publication/ACL behavior is
  unverified across both platforms; gate export and activation on evidence.
  The accepted GDPR design requires distinct dispatch permission; do not
  race or bypass #2174. Capture grants no new outbound request.

| Risk dimension | Rating and basis |
| --- | --- |
| Dependencies | 4/5: provider grant integration, sidecar, main IPC and platform save owners |
| Blast radius | 4/5: touches the shared inference path and new content disclosure; minimize with single armed path and no raw logging |
| State changes | 2/5: one ephemeral slot, no persistent schema; optional explicit external file |
| Reversibility | 2/5: remove the opt-in code without migration; saved owner files remain outside rollback and are disclosed |
| Uncertainty | 4/5: identity/selection racing, dispatch-grant integration and private cross-platform publication not yet qualified |

Scope, module boundaries, privacy/recovery gates and matching tests cover the
design. **Proposal-time disposition: ready for owner decision, not implementation.** Block
dependent work until design is approved, ADR/spec state accepted, and provider
integration/private publication questions resolved at the corresponding
delivery gates. Do not broaden into general capture or independently score
the old synthetic test set. No provider dispatch, code or product changes
were made in this planning increment.

## Execution ruling — 2026-12-04

At source `cec6487a8956`, `privacy_authority.rs` is explicitly source-only
and the normal Peon provider invocation does not yet consult its grants.
#2174 remains open. Do not compete with its independent implementation or
invent a dispatch-proof adapter. Deliver the bounded capture owner and
packet-validation mechanics independently, with no production wiring or
routes; the actual runtime claim, provider digest/proof join, lifecycle
hooks, desktop control/export and activation remain gated. This is a
source-only prerequisite, not a usable capture feature or capture evidence.


### Source-only prerequisite verification

- [x] Implemented the private `peon_evaluation_capture` owner (one synchronized
  volatile slot, exact scope/attempt/range checks, expiry and atomic consume,
  fail-closed sensitivity/encoding cap, exact rows/parsed candidate packet,
  digest and known provider/model consistency). No live caller instantiates
  the owner. The test adapter's builder digest does not prove a real dispatch.
- [x] Eleven synthetic owner tests passed, including RED/GREEN proof mismatch
  and credential-marker regressions, 64 KiB encoded bound, expiry and
  consume/revoke race. Medium-effort fresh-context code review required
  additional renderer/desktop environment-token and quoted credential-key
  screening; regression reproduced, fixed and re-reviewed without actionable
  findings.
- [ ] Implement the actual authorized runtime/attempt and provider digest
  join, real lifecycle expiry/revocation, main-only authorization, desktop
  preview/save and privacy/platform qualification when #2174 is ready.

Final local full verifier was attempted twice. Final Rust unit run had
4,042 passed, three unrelated workspace-publisher failures, 27 ignored and
one separately passed publisher test. All eleven capture tests passed.
[Issue #2950](https://github.com/Rambolarsen/orkworks/issues/2950) records
the same three failure assertions reproduced on the clean archived base
`cec6487a8956` binary (zero capture tests); no publisher fix or full verifier
pass claimed. Remaining integration binaries, reporter, desktop typecheck,
native ABI repair, desktop tests/build, documentation validation/build and
close-out checks were individually run and passed. Live capture remains
unavailable; this is not an activated feature, a captured window or a model
quality result.


### Admitted dispatch proof prerequisite (2026-12-10)

#2174 is closed and the production Peon dispatch owner now guards direct HTTP
and CLI transports. The optional capture-specific output path hashes the exact
`peon::build_prompt` result before transport and binds the digest to the existing
successful admission receipt. It borrows the parsed candidates and provider
observation only after receipt and caller-currentness revalidation. Ordinary
output, title and final-scan callers obtain no digest; failed, blocked, cancelled
and unguarded outcomes cannot supply proof. No additional inference is requested
or raw stdout retained. No production caller selects the capture path. The
remaining runtime claim/scope join, lifecycle, main-only controls, private export
and activation qualification are not delivered by this prerequisite.


### Prepared runtime attempt binding (2026-12-10)

One volatile slot now belongs to the application Peon state. Preparation
claims an armed slot only for its selected session, generation fence,
workspace instance, session creation identity and exact current output range.
The existing scheduled output attempt alone selects the capture-specific
dispatch; its claim is consumed on blocked, failed, cancelled or dropped work.
Publication compares the actual admission receipt's grant revision, workspace,
connection, provider, selected model and effort to the armed scope and runs the
bounded packet completion under the existing provider/grant admission callback
and nonblocking session/attempt currentness fences. Contention or identity
mismatch fails closed. The ordinary result path remains unchanged.

Terminal cutoff and runtime/session invalidation revoke the matching slot; workspace replacement
and shutdown revoke all; the existing Peon tick enforces volatile expiry.
The owner snapshot/claim pair binds the capture ID to prevent replacement-slot
claiming. The synthetic actual runtime test proves one scheduled dispatch,
exact rows/digest and parsed candidates, ready-byte revocation on entering ending, stale same-route
regrant refusal and blocked-dispatch consumption.

No production arm, preview, consume/export route or desktop control is
introduced. Trusted arm-time scope and attempt-fence derivation, provider/grant
change revocation after readiness and preview/export authority rechecks remain
required at the main-only control/access delivery gate, along with privacy and
platform qualification. No real capture or semantic-quality evaluation is
claimed.


### Trusted sidecar capture controls (2026-12-10)

The narrow desktop-token-only `POST /sessions/:id/peon-evaluation-capture`
control accepts `arm`, `status`, `preview`, `consumeForExport`, and `revoke`.
Only the session and opaque capture ID (where applicable) are supplied. Strict
bounded action JSON refuses caller-supplied scope, provider, grant, runtime or
path; renderer and session-report tokens cannot arm or read. The server derives
current workspace, live session creation/runtime identity, exact provider/grant
and the attempt-start fence inside the existing provider/grant admission.
Arming does not dispatch; an already prepared attempt is not eligible.

Status/preview/consume re-admit the original grant and compare the full live
scope; a stale/invalid scope or unavailable proof clears the matching slot.
Consume is the existing atomic owner take under grant and runtime fences, not
a filesystem operation. Packet responses are exact bounded JSON with no-store
cache control. Local authority mutation removes registration-bound ready bytes
when their exact grant disappears or publication enters global denial;
unrelated successful mutations preserving the grant do not invalidate it.
The existing Peon tick runs at most one capture-only blocking currentness check
while a slot is active, so external store/route changes are also observed
without pausing ordinary Peon work or calling a provider. Read/consume always
revalidate independently of this maintenance.

The sidecar endpoint is available to the trusted main credential; there is no
production desktop caller, renderer IPC, native confirmation, selection/window
revocation wiring, private file save or activated user feature yet. These and
privacy/platform qualification remain required before owner captures. No real
provider trial, actual user capture or semantic-quality claim.

## Desktop-main owner prerequisite — 2026-12-11

With trusted sidecar access merged in #3227, implement the native-confirmed
main-only controller as a bounded prerequisite. Its assembly in Electron main
keeps the qualification gate closed (no environment toggle or renderer
preload exposure). Validate the active workspace generation, exact selected
session creation identity, trusted top-level document and existing debug
setting before native confirmation and revalidate after it. Keep the opaque
capture ID main-owned, with content-free failures and bounded exact JSON reads.
Selection/discard/window/navigation/debug/workspace/quit invalidation detaches
local access immediately; a known or late acknowledged slot is revoked using
its original ID/scope, never reattached. An ambiguous/lost acknowledgement or
failed revoke cannot prove immediate remote cancellation; the expiry and
sidecar lifecycle gates still apply, and this transport case must be qualified
before activation. No export or actual capture is authorized in this slice.

Next gates are renderer selection and inert preview/status lifetime, private
no-clobber publication and save/consume races, transport cancellation
qualification, processing inventory and supported-platform qualification.

## Approved cancellation transport amendment — 2026-12-11

The owner approved this concrete change after #3232: an eight-second
monotonic lease renewed every two seconds, with inert reservation then arm.
The previous lost-ACK gap is structural: the sidecar generated the ID only
on arm; Electron could not name it when the response disappeared. Failed
revoke also left the absolute five-/ten-minute expiry as the only backstop.

- Sidecar: extend the synchronized single slot with Reserved, an independent
  lease deadline and strict increasing renewal sequence. Reserve derives
  the existing exact live/grant scope and allocates the ID; arm must match
  that reserved ID/scope, be unexpired, and record the current attempt fence.
  No old ID recreation or unbound arm. Renew only a matching active phase
  under current grant/scope, once per sequence; never extends absolute TTL.
  Existing owner expiry/claim/complete/read/consume and runtime maintenance
  enforce both deadlines. All cancellation remains ID-specific.
- Desktop main: after native confirmation reserve, retain ID before dispatching
  arm, and keep the pending ID cancellable even while arm is in flight.
  On lost reservation ACK no eligible capture exists. On failed/late arm,
  invalidate locally and best-effort revoke the known ID. Only successful
  acknowledged arm starts a single chained renewal timer, no overlapping
  requests or retries; on failure, cancellation, debug/window/generation/
  selection loss stop renewal and clear access. A late response cannot renew
  again or restore access. A single already-sent renew accepted just before
  the old deadline can extend by at most eight more seconds; target bound is
  sixteen seconds after stopping issuance, conditional on monotonic time,
  with physical release on the next running expiry tick.
- TDD: paused-clock owner tests (reservation inert, cancel-before-arm,
  reservation expiry, late arm ACK, stale/duplicate/skip renewal, lease
  bound and no resurrection, absolute TTL); trusted route synthetic fixture
  reserving then arming, same scope/auth and no added provider calls;
  main controller fixture lost arm ACK, late reserve/arm, renewal failure,
  failed revoke, one pending renew and late renewal success, selection loss.
  Exercise real loopback control request/response-loss where possible using
  synthetic data only. Keep source/IPC production qualification false.
- Verification: focused owner/dispatch and desktop tests; full verifier,
  exact current-diff independent review and hosted checks. No new provider
  dispatch, real capture, user-facing UI, export, storage or prompt edits.

Plan review: **Ready**. Cross-component wire format is coordinated in one
unactivated change; no legacy production caller (old arm is rejected).
Scope/lease admission uses existing owner fences, not a second capture or
new grant path. Expiry is enforced independently of HTTP response handling;
lost acknowledgement is not evidence of cancellation. Bounded extra
control traffic only while a confirmed slot is retained. Dependence 3/5,
blast radius 3/5, state 2/5 (volatile only), reversibility 2/5, uncertainty
3/5 (scheduler/transport timing tested, platform qualification still gated).

## Gated debug inspector increment — 2026-12-11

- Wire the narrow preload group to main-only selection/arm/status/preview/
  discard; no capture ID, grant, token, arbitrary path or export. The
  qualification gate remains closed in the real main assembly.
- Mount only in expanded Session info, debug enabled, exact selected active
  session/creation and ready workspace. Register selection on mount and
  deselect on cleanup. Explicit owner arm and preview actions; render exact
  JSON as inert text with visibly escaped controls. No automatic raw read.
- Clear view and fence late async results on discard, selection, collapse,
  Activity navigation, scope/lifecycle loss or status failure/expiry.
  Content-free notification to original frame on main invalidation/lease
  loss, serial status polling with three-second local deadline, exact main
  currentness recheck before send and after receipt.
- Synthetic controller/main IPC and Electron-rendered shell qualification
  only. Private atomic save/consume and processing inventory/platform
  qualification remain gates; no activation or actual capture.

## Dormant macOS private publication substrate — 2026-12-11

- Limit the first native filesystem mechanism to local APFS with ownership
  enforcement, an already existing effective-user-owned mode-0700 destination
  directory, and no extended ACL. Refuse links at the destination directory
  or basename, existing files, unavailable ACL evidence and unsupported
  mounts. Do not alter owner ACLs or choose/create a destination for them.
- Preflight creates only an empty exclusive mode-0600 same-directory stage,
  pins the directory and file identities, and verifies actual owner, mode,
  link count and absence of extended ACL before accepting bytes. Revalidate
  the pinned destination, stage identity and length before write and before
  the publication boundary. Bound exact packet bytes to 64 KiB; sync the
  complete stage; require caller-local authorization; recheck privacy,
  destination and staging identity/length again after that decision; atomically
  rename with Darwin RENAME_EXCL. No overwrite, cross-volume copy or weaker
  fallback.
- On an abandoned or failed stage, attempt truncation of the original open
  inode and identity-checked unlink; never remove a substituted entry.
  Cleanup is not secure erasure or a guarantee against sudden process/power
  loss. Filesystem permissions do not isolate the file from processes running
  with the owner's own account or elevated privileges. Explicit owner-save
  staging and possible crash residue must be included in platform/privacy
  qualification before activation.
- The existing macOS native-proof CI job must list the eleven named private
  publication tests and run their filter; an empty or missing test selection
  fails the job. This adds native runtime evidence without a new runner.
- This is a dormant native primitive, not a desktop export route or overall
  macOS feature qualification. Windows and other filesystems/platforms are
  unqualified. Native-to-main preflight/consume/publication handoff, local
  invalidation at the actual publication boundary, native Save dialog,
  processing inventory and activation remain explicit gates. Synthetic
  file fixtures only; no actual capture, provider dispatch or prompt change.

## Owner-approved native export handoff — 2026-12-11

[ADR 0135](../../adr/0135-defer-peon-capture-writes-until-commit.md) now governs
the first-write boundary and preflight acknowledgement. This section records
the original delivery contract.

Bound the next slice to a one-shot native helper and desktop-main-only pipe
client. Do not wire the inspector Save dialog or sidecar consume call until
this transport is proven. The owner approved final main commit dispatch as
the local publication cutoff; no later invalidation can retract that copy.

- Existing packaged sidecar binary has a distinct exact
  `--peon-capture-export-v1` worker branch before ordinary daemon/runtime
  initialization; unsupported platforms and extra arguments fail closed.
  No new network listener, provider, storage or token path. Desktop client
  launches the resolved binary with empty environment, no shell, stdout
  as control-only pipe, stdin as private input pipe, stderr discarded.
- Fixed versioned stdio sequence: big-endian u32 path length (1–4096) +
  exact UTF-8 destination; native preflight privately creates empty stage and
  sends one byte P. Big-endian u32 length (1–65536) + exact UTF-8 JSON object;
  native stages, syncs and sends R only when eligible to authorize. Main
  synchronously rechecks local currentness, dispatches exactly one byte C
  and closes input in the same turn.
  EOF without C, extra commit bytes, malformed/oversized input or helper
  input deadline denies publication; no retry. Native rechecks after C/EOF
  before atomic no-replace rename. S is sent only after successful publish
  (zero exit); F means a pre-publication failure. Main reports confirmed
  saved only on the complete P/R/S sequence and clean exit with drained
  streams; any other post-dispatch outcome unknown.
  Raw path and bytes are never in argv/env/stdout/stderr, logs or errors.
- Native input is an inherited pipe or connected local stream socket
  (Node/libuv stdio), not a file or TTY, with a single 30-second monotonic
  read deadline from worker start, independent of parent timer and partial
  input. Desktop waits at most 35 seconds for the one shot. Pre-commit abort
  closes its input rather than killing the helper, allowing normal cleanup;
  after commit, later abort does not retract. An OS-level block or abrupt
  process/power loss may outlive these input/wait deadlines or leave private
  stage residue; activation review must account for this, not promise
  physical erasure or deadline-bounded filesystem operations.
- TDD: native protocol failure/commit/EOF/bounds/timeout (including C without
  EOF, partial frames and one deadline across phases) and real helper
  subprocess synthetic fixture; main client state machine tests including
  silent/invalid output, cancellation during handshake and after readiness,
  duplicate commit, lost post-commit ACK and exact bytes; real pipe
  interoperability with the native helper on macOS. Exercise native proof
  in existing macOS job with exact test inventory. No actual session data,
  path from renderer, new dispatch, prompt tuning or activation.
- Once transport is verified, separate selected-session Save/consume IPC and
  renderer wiring reuses this client, not a new general export API. Before
  activation, qualify the actual native Save/consume/currentness/races,
  processing inventory, crash-residue and packaged platform behavior.

Plan review: scope bounded to inert local writer transport; one-shot receipt
sequence without capture/renderer/provider authority, independently bounded
input and explicit local commit cutoff. Failure cases distinguish no-commit
from unknown post-commit. Compatibility: daemon invocation unchanged,
unsupported helper mode refuses before startup; no active legacy caller.
Risk is filesystem privacy and publication ownership, not capture activation.
Independent plan review Ready after local-stream/EOF clarification:
dependencies 3/5, blast radius 2/5, state 3/5, reversibility 2/5,
uncertainty 3/5 (native transport evidence required).

## Selected-session Save wiring — 2026-12-12

- The qualified inspector offers **Export exact capture** after an explicit
  preview. Its zero-argument preload call opens a parented native Save dialog
  with a privacy disclosure. Main obtains the destination and runs the private
  helper preflight before sending the exact slot's \`consumeForExport\` request.
- Stop local preview reads and lease renewal at consume dispatch. Selection,
  document, generation and slot checks guard the send, staging and synchronous
  commit. Invalidation closes the helper input before commit. An ambiguous
  consume retires the slot with best-effort revocation. A confirmed consume
  retires it locally. Main-owned changes to Peon authority invalidate capture
  before dispatch and suspend new admission during the mutation. Both
  automatic provider replay and explicit recovery use this boundary.
- The renderer releases its displayed packet and stops polling while Save is
  pending. It can request a fresh preview after dialog cancellation or refused
  preflight while the existing capture is current. Terminal feedback carries
  only the result. An unconfirmed save asks the owner to check the chosen
  location. A previous export awaiting its receipt leaves a newly selected
  capture available for preview when Save is busy. Discard during export keeps
  the result visible in the current inspector. A replaced inspector drops
  results from its previous epoch.
- Exercise order, exact packet bytes, duplicate requests, cancellation and
  ambiguous outcomes with synthetic IPC and rendered inspector tests. The
  production gate remains closed pending the platform, crash and privacy
  qualification described above.
