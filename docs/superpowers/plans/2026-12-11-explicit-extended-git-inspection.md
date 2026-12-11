---
type: Design and Implementation Plan
title: Implement explicit extended Uncommitted inspection
description: Owner-approved dormant Phase B delivery of bounded capture, operation ownership and desktop lifecycle for Windows Git changes.
tags: [orkworks, git, windows, qualification, implementation]
status: draft
workflow_status: accepted
---

# Implement explicit extended Uncommitted inspection

[#2989](https://github.com/Rambolarsen/orkworks/issues/2989),
[draft #3243](https://github.com/Rambolarsen/orkworks/pull/3243),
[authoritative spec](../../../specs/session-git-changes.md#explicit-extended-uncommitted-inspection),
[ADR 0135](../../adr/0135-explicit-extended-git-inspection.md),
[reviewed design/native evidence](../specs/2026-12-11-explicit-extended-git-inspection-design.md).
Phase B approval includes the measured interference cost; activation is
separate. Keep all new capability unadvertised/unavailable by default
outside explicit qualification fixtures until that gate is met.

**Outcome:** An eligible normal Uncommitted time stop can offer one explicit,
fresh, cancellable extended capture; every other ordinary comparison and
existing display/read contract survives unchanged.

**Pass condition:** The actual authenticated desktop/sidecar flow passes
the existing representative native known-result gate, including ownership,
cleanup, cancellation, editing-interference and compatibility evidence.
Do not merge or activate on direct-capture evidence alone.

## Preparation and blind spots

Phase A exact tested head `0d4b688365703a22e3e3492ceaac727d0b1dd9df` is
preserved by a local qualification tag. Rebased onto main
`bab9688c0d7c6c9d7d6d927fa35e54e73b26a1a1`: both Rust capture files and
the full measured design record were identical after resolving only the
design-index conflict. The new work must be tested against its own head.

- Capture diagnostics and longer control are currently test-only:
  `git_changes.rs` and `git_changes_fs.rs`. Promote only the selected
  stop reason, exact established head identity and one shared cooperative
  clock/cancel mechanism required by the contract. Retain test-only
  timing, scratch, rename and fixture probes; no production telemetry.
- `http/git_changes_handlers.rs` currently snapshots a store Arc and a
  busy Arc from `session_projection::GitContextCache`. Cache clear replaces
  both; workspace adoption in `session_application.rs` clears while
  holding workspace ownership. Move admission into the same stable
  cache-owned operation fence, never replace occupied ownership on clear.
  No separate queue or generic job service.
- `session_location.rs` resolves live or persisted session incarnation,
  explicit binding/harness/process/launch location and canonical root. It
  performs native I/O and sometimes durable reads outside source locks.
  Final root/ref comparison alone cannot certify a known A-to-B-to-A
  authority transition. Source owner mutations must fence publication.
  `session_application/metadata_access.rs` already holds workspace then
  sessions for revisioned patches and `AgentPatch::touches_worktree_binding`;
  accepted reported-CWD changes use `update_reported_attention_cwd`,
  and lifecycle cleanup removes PID/CWD inputs in session application
  and runtime paths. Managed-worktree organization actions and session
  forget/resume/delete are separate ownership paths. Audit their exact
  commit points and lock ordering before wiring the owner; no reliance
  on broad attention/update revisions, which would cancel unrelated
  work. A known change must invalidate its matching receipt/job/snapshot
  before publication, including change-back. External ref change-back
  between validations is explicitly best effort.
- Do not nest native repository or metadata reads under the new owner
  mutex. Follow the existing source-lock ordering (workspace before
  sessions where both are required; preserve existing CWD/PID/lifecycle
  ordering), then the short owner fence; never acquire a source lock
  while holding the owner fence. For durable source transitions,
  serialize the publication cutoff with the existing source owner
  locks, or mark the matching transition under the owner fence *before*
  mutation and settle after it. Prove a publication cannot slip between
  mutation and invalidation; compare actual effective authority inputs
  so attention-only or lower-priority changes do not spuriously revoke.
  No new unbounded session-generation map: track only the admitted
  normal/extended operation, bounded receipt/terminal and the existing
  at-most-two retained snapshots, each with its exact owner witness.
  Fence ordinary capture publication and simultaneous status/file
  lookup response against the same known authority transitions; invalidate
  matching retained results on change-back, not unrelated subjects. A native check occurs outside locks; an owner
  witness taken before it must still match at commit. Audit all relevant
  transitions; if coverage cannot be established, stop at the owner
  gate rather than ship a weakened identity promise.
- Electron's existing `read-git-changes` IPC uses `runtime.runReady`;
  the renderer panel is keyed by workspace/session generation and fences
  existing capture fetches. An extended operation is longer than a
  single request; add an exact generation witness for later observations,
  including a lost start, and stop active effects on transport change.
  Receipt and operation IDs cannot be interpreted as paths or generalized
  request URLs. Old backend lacks eligibility; old desktop must keep
  receiving the ordinary HTTP success/error shape, ignoring additive
  fields. On authenticated 422 with valid typed eligibility, new Electron
  may return a discriminated unavailable result instead of serializing
  custom error fields across IPC; all other errors stay unchanged.
- Verification environment: Phase A native Rust and docs checks worked;
  full verifier stopped at missing desktop dependencies; installed Node
  24.22.3 is not the repository pin. Locate an authorized existing pinned
  runtime or provision scoped frozen dependencies before claiming desktop/
  full-suite verification, never change global runtime or other checkout.
  Use official CI for missing hosted-platform evidence; don't bypass gates.

Risk assessment (local reviewing-plans rubric): dependencies **3** (known
Rust owner/Electron renderer interfaces), blast radius **3** (shared capture
admission and lifecycle boundaries), state changes **3** (additive ephemeral
API, no durable state), reversibility **1** (dormant capability, additive
routes, no schema), uncertainty **3** (native extended direct path passed;
production owner/transport race and pinned-runtime evidence pending).
Total **13/25**. Main mitigations are bounded state, exact owner transition
audit, single slot, test-first races, no default activation, and inability
to publish after invalidation/cancel.

## Delivery slices

### 1. Capture execution and typed cause

Files: `crates/orkworksd/src/git_changes.rs`, `git_changes_fs.rs`;
keep or adapt the Phase A ignored native fixture. Preserve normal public
entry points for branch documents, Branch and commit comparisons. Keep
normal time-start semantics; extended admission clock begins outside
the native capture. Reuse the proven Phase A control path with the
minimum production shape (no global configurable timeout), distinguish
source-selected candidate/non-time stop from a time stop, and retain exact
branch/HEAD identity when actually established. A time observation alone
is not eligibility. Never publish complete on elapsed/cancel stop; valid
bounded partial or unavailable only, no additional source traversal.
Test-first: aged normal vs extended clock, expiry before scanning,
actual typed time stop with/without identity, candidate/oversized input
and cancellation, scratch and native custody, same-OID ref change.
Run focused `cargo test ... git_changes` in both native profiles;
branch-document regressions and non-test check. No background trigger.

Source-owner cutoff investigation (before slice 2): existing committed
workspace exchange/cache clear runs under workspace ownership; revisioned
metadata patch holds workspace then sessions through durable commit and
live mirror, so invalidate actual changed effective binding under that
ownership, not validation or unrelated metadata. Accepted reported CWD
updates use the dedicated reported map; same value is no-op and a
higher-priority agent binding is unaffected. PID admission and ended runtime
cleanup change effective fallback inputs only when relevant; compare
registered incarnation and selected authority tier. Forget/deletion must
fence the durable record removal, including partial removal failures.
Manual and automatic managed-worktree removal reserve organization
authority under existing projection/workspace/session/PID/reported locks,
then perform native removal off-lock: mark matching root/session witness
transition before off-lock mutation and settle final organization state
without holding capture fence during I/O. A removed managed root can be
shared by more than one retained subject. Plain archive/favorite/restore
without effective authority change is not a location transition.
The managed-removal guard is also retained by actual mutating blocking
stages and the existing supervised Git process owner, not just the
awaiting caller, so cancellation does not release custody early or change
the existing process cancellation policy. New capture admission is busy
while any removal is pending before its root can be resolved; existing
matching witnesses are invalidated. A genuinely unconfirmed mutation
cleanup quarantines the matching root for this sidecar lifetime; a second
distinct unresolved root uses the bounded global unavailable fallback.
No automatic recovery claim or persisted authority is introduced.
Registered startup rollback is covered; internal pre-record provisioning
failure concerns a new, not-yet-registered worktree.
Dormant SQL organization adapters are not the live production owner;
do not extend the scope to them. Revalidate exact current source in the
existing resolver on every status/file result and bind the owner
invalidation witness before native work. Externally observed process
directory/ref changes are best-effort native witnesses, not known
sidecar-owner transitions.
### 2. Stable scoped operation owner and source invalidation

Files: focused new `crates/orkworksd/src/git_changes_owner.rs`,
module declaration in `main.rs`, cache in `session_projection.rs`,
`session_location.rs` and the actual audited source commit points
(primarily `session_application/metadata_access.rs`,
`session_application.rs`, relevant runtime/organization lifecycle).
Adapt normal handler capture reservation/publication without changing
its comparison behavior. State is one owned admission, one receipt,
one active extended operation, one terminal record, and the existing
bounded CaptureStore. Normalize exact subject at native validation;
owner fence is responsible for atomic reserve/consume, lease and
deadline, cancellation request, terminal insertion/permit release and
invalidation. Permit lives through cleanup; normal and extended share
it even after cache clear; failure/panic paths must release only their
own permit. Terminal stores snapshot ID, not patches or duplicate list.
Start does no native preflight before reservation. Lease/deadline expiry
progresses independently of HTTP traffic via the worker/control checks
(and bounded active-operation expiry supervision if native calls block);
check before source work and publication. A lost start with zero further
requests must request cancellation without renewal. Use injected monotonic
instants in deterministic tests, controlled blocking barriers for race
tests, no sleeps for ordering. Tests: one slot across cache adoption,
receipt replacement/expiry/consumption/busy race, stale workspace and
session/source witness (including change-back), no invalidation on
unrelated metadata/edits, retained snapshot plus new operation after
change-back, file/status lookup versus source invalidation, expired/lost
observation lease with no further HTTP request, repeated late
poll/cancel, cancellation/publication race both orders, worker cleanup
and terminal eviction. Compare source identity before/after blocking
work outside locks and commit only under fence. Complete audit of
source invalidation hooks and lock order before dependent transport.

### 3. Authenticated additive transport

Files: `http/git_changes_handlers.rs`, router `main.rs`, HTTP tests;
Electron `gitChanges.ts`, `gitChangesTypes.ts`, `main.ts`,
`preload.ts`; separate renderer `gitChangesTypes.ts`,
`orkworksWindow.d.ts`; `tests/gitChangesTransport.test.ts`.
Preserve GET capture/patch/base result and error shape. Add optional
typed eligibility only for eligible normal timeout (partial success
or unavailable error), and start/observe/cancel discriminated request
and response shapes. Start accepts only opaque receipt, returns 202
and server-generated operation ID; observe/cancel exact ID, no caller
scope path or timeout. Keep desktop credential in main, ready backend
generation fence and narrow validated request kinds. Feature unavailable
outside controlled Windows end-to-end fixture until later activation;
sidecar must reject start itself when dormant, not merely hide the UI.
Test-first: auth on all routes, typed eligibility vs non-time stop,
strict request shape/opaque ID bounds, foreign/stale scope, same-OID
branch switch before start/during capture, lost start and cleanup,
no new scan/analysis on observation/cancel/terminal result, unchanged
normal behavior and compatibility with missing capability or old backend;
verify old desktop's ordinary success/error behavior with both the new
dormant sidecar and the explicitly enabled test fixture.
Verify capture list and opaque patch read match published snapshot.

### 4. Desktop Changes lifecycle

Files: `src/components/GitChangesPanel.tsx` and local focused
`src/gitChangesExtended.ts` only if needed, relevant styles,
`tests/applicationShell.test.mjs`, existing transport/unit tests.
Reuse normal capture selection/scroll path and same-subject old-result
label. Action only after current eligible typed stop; no auto capture.
Display disclosure, elapsed and start/finish, cancelling until actual
terminal; at most one observation per second and one in flight. Scope
generation fences start/status/terminal results; cancel known operation
on unmount/selection/comparison/workspace/backend loss, late start
response must not retarget, lease bounds abandonment. Explicit refresh
is ordinary; disable/clarify conflicting controls during active inspection.
Test eligibility and missing capability, existing file presentation,
old result on failure/cancel, stale responses and source invalidation,
exact cancel on scope change, focus/read position and terminal continuity
with the real shell fixture. Type-check both TS boundaries and run focused
transport and UI tests on pinned Node.

### 5. Native and release qualification

Run actual authenticated request and desktop sequence on disposable,
independent verified loose/packed Windows fixtures (2,995 and 4,403,
debug/release, three repeats plus clean/dirty). Preserve Phase A gate
and limitations; verify full admission through terminal cleanup,
normal typed time stops, known exact files/totals/patch, bounds and
editing interference. Demonstrate cancellation and lease/slot release
during actual native work, no retargeting/false clean, old-backend
compatibility. Stop on a failed longer result/deadline; no cap increase.
Run scoped Rust debug/release, full Rust and desktop suite as available,
`cargo fmt --check`, `bash scripts/verify-repo.sh`, docs build,
doc-check and worktree check. Record actual output/limitations, independent
review and exact head, formal `/code-review low` gate and required CI.
No merge/activation without explicit separate owner acceptance of the
end-to-end evidence. If qualification fails, preserve truthful ordinary
partial/unknown behavior; discard or keep dormant candidate, leave issue
open.

## Review disposition

Independent plan review: **Ready after targeted revisions**. Reviewer
requested exact retained snapshot/lookup witness, independently driven
lease expiration with lost start/no subsequent HTTP, server-side dormant
start refusal and old-client success/error compatibility. Incorporated
all three. No remaining material plan-level findings; source-owner
transition audit is an explicit pre-transport implementation checkpoint.