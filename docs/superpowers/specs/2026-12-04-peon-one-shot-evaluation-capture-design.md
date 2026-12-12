---
type: Accepted Design
title: One-shot Peon evaluation capture
description: Accepted owner-selected, ephemeral capture of one existing Peon output inference for independent workflow-evidence evaluation.
tags: [peon, taskmaster, evaluation, privacy, diagnostics]
status: draft
workflow_status: accepted
---

# One-shot Peon evaluation capture

**Approval state:** the owner explicitly approved this concrete design on
2026-12-04 ("go ahead" in response to the implementation approval question).
Implementation may proceed within scope; activation remains gated by #2174
and privacy/platform qualification. See [ADR 0135](../../adr/0135-defer-peon-capture-writes-until-commit.md).
[#1077](https://github.com/Rambolarsen/orkworks/issues/1077)
tracks the evidence-quality investigation. The
[observed-control qualification](../../validation/pr-approval-evidence-qualification.md)
explains why retained observations, bounded terminal replay and synthetic
prompt trials cannot establish an exact deployed capture window or an
independently useful recommendation. The rejected prompt stays unchanged.

## Outcome and alternatives

Give the owner one deliberate way to collect the actual input and accepted
parser output of one ordinary Peon output observation, suitable for an
owner-local evaluation packet. A qualified capture must be demonstrably tied
to the already-existing inference attempt, not a reconstructed terminal tail.

- **Chosen:** ephemeral one-shot capture in the selected-session debug
  inspector, followed by explicit local preview and optional export.
- **Rejected:** continuously log prompts/responses or extend normal retention.
  This collects unrelated sessions, expands the data inventory and does not
  supply independent adjudication.
- **Rejected:** reconstruct a capture from terminal replay or trigger a new
  inference. Replay lacks the original range and preparation identity; an
  extra dispatch changes the observation and needs a separate grant.

This first slice is evaluation support only. It does not modify Peon prompts,
recommendation eligibility, normal scanning, dispatch grants, retention,
provider settings, source sessions, or create a model trial. No cloud,
automation, diagnostic upload, background collector or historical access.

## Owner control and lifetime

Show **Capture next Peon observation** only with the existing debug inspector
enabled for an explicitly selected, currently live session. The owner must
confirm a native desktop dialog identifying the selected session and explaining
that exact terminal rows may contain sensitive text, the capture is local
only, and a saved file is outside OrkWorks history deletion. Do not persist an
enable setting, consent or packet across app restarts. The session/harness
cannot arm capture, choose the target, inspect the preview or export it.

One slot per running application/workspace instance, no queue or concurrent
capture. Owner-approved cancellation amendment (2026-12-11): after native
confirmation the sidecar creates an inert reservation and opaque capture ID,
bound to the exact current workspace, session creation/runtime identity and
Peon grant. Only an exact-ID arm of that still-live reservation can enable
capture; the arm rechecks scope and records the actual arm-time attempt fence.
An unrecognized, revoked, duplicate or expired ID cannot arm a replacement.
Reservation and arm request loss never trigger an automatic retry. Only the next newly
prepared, eligible **output** attempt for that identity can claim the slot;
never an already in-flight attempt, input-label or final scan. Arm waits at
most **five minutes** on a monotonic clock, including the claimed attempt.
Do not schedule or force inference. A blocked dispatch, failed/unparseable
attempt, sensitivity rejection, oversize or deadline consumes the one shot
and shows a content-free unavailable reason. No automatic retry, replacement
or fallback. The owner can explicitly arm a fresh shot.

A valid success becomes a preview for at most **ten minutes** after
completion, with a maximum total lifetime of fifteen minutes from arm.
Expiry is enforced on every claim/read/export and by an expiry task, not
just a UI timer. Independently, reservation and active capture require an
eight-second monotonic sidecar owner lease. Arm does not extend the lease.
Electron main sends at most one sequence-bound renewal in flight, waiting two
seconds between renewals, only for acknowledged armed/current ownership;
each successful renewal advances the lease to eight seconds from acceptance.
Duplicate, skipped, stale, terminal or expired renewals are refused; no
automatic retry or rearm. Absolute arm/preview deadlines are unchanged.
Cancel or discard immediately removes local eligibility and preview, stops
renewals, and requests exact-ID revocation. When acknowledgement is lost or
revocation cannot reach the sidecar, no subsequent renewal is issued. The
initial lease or at most one already-in-flight renewal bounds remaining
remote eligibility to sixteen seconds from stopping renewal; every
claim/complete/read/consume checks expiry, and the running expiry task releases
content on its next tick. This is not a guarantee of instantaneous remote
deletion across a transport failure or scheduler suspension. Selection change
(including deselection),
workspace switch, session Archive/Delete/Forget/end, runtime replacement,
generation change, relevant provider/grant change, app shutdown or renderer
window loss revoke the slot. Never reattach, restore or resume a capture.
Late results after cancellation or expiry must not restore it.

## Exact scope and packet

The capture owner is the existing output-attempt boundary in
`crates/orkworksd/src/runtime/peon_runtime.rs`: prepared identity from
`prepare_peon_attempts`, exact wrap-reassembled `output_snapshot` used
for provider inference, and the successful parsed
`ProviderRunResult.inference.workflow_observations` before ordinary
grounding/recording. Use the existing attempt currentness/settlement fences
and workspace/creation authority; recheck them at claim, successful publish,
preview and export. If the provider path cannot prove one matching authorized
dispatch and successful parse, report unavailable. No capture retry or
new state on the ordinary inference path.

Record a versioned packet of at most **64 KiB encoded UTF-8 JSON** including:

- Exact prepared rows in their original order, no normalization/redaction or
  truncation; the SHA-256 of the exact Peon prompt string produced by the
  actual `peon::build_prompt` call before provider transport. The prompt
  itself is reproducible from the source builder and rows; it is not retained
  as an additional raw copy. This digest is not a claim about provider wire
  bytes or remote processing.
- Explicit application build identity where available, capture time, relative
  attempt/revision range, run/input generations, selected/resolved provider
  kind/model/effort and applied revision when safely available. Unknowns
  remain unknown; no inference of provider identity from model text. Keep
  actual workspace/session/runtime/native IDs in the transient binding only;
  export uses a fresh capture alias, not linkable native IDs.
- The exact *parsed* candidate array including an explicit empty array.
  No provider stdout/stderr, rejected-before-parse candidates, transport
  request, headers, endpoint/credential, session input event log, file paths,
  or other provider response fields are separately collected. Candidate
  evidence may itself contain paths or private material; preview disclosure
  must not claim otherwise. Include a packet payload digest; it is integrity
  evidence, not authentication or an independent label.

No partial packets. If there are no parsed results or a required identity is
unavailable, do not fabricate an empty successful capture. The exact prompt
digest must be obtained from the same builder invocation used by dispatch,
not a reconstructed prompt guessed later. Extend the provider result
boundary only with optional capture metadata on the armed path, without
returning raw stdout or changing title/final/ordinary callers. Existing
provider approval and [GDPR dispatch controls](../../../specs/gdpr-provider-controls.md)
remain authoritative. The capture cannot authorize or widen dispatch, including
after a provider/model/endpoint/grant change.

The existing password-prompt/64 KiB sensitivity heuristic is a useful
conservative rejection, not a secret scanner. Apply it to the exact selected
rows without broadening ordinary inference policy; reject suspicious
credential/private-key markers and disallowed control/escape sequences in
rows or candidate strings. No such test proves the remaining content is safe.
If the packet fails the bound or sensitive-window check, refuse it intact
rather than redact evidence while claiming exactness.

## Access, preview and deletion

Reuse [ADR 0117](../../adr/0117-authenticated-sidecar-listener.md). The
desktop main process owns the privileged capture lifecycle via narrow
desktop-token-checked handlers; the renderer gets only current selected-slot
status and a preview via a top-level-window IPC path after explicit owner
confirmation. No renderer-token direct capture routes, session-reporter
access, broad diagnostic endpoint, ambient filesystem path, or token
exposure. The existing renderer/sidecar separation is preserved. A renderer
request must not bypass the native confirmation; the main process validates
the selected live session and revokes on selection/window invalidation.
Sidecar binding checks remain mandatory even after main confirmation.

Preview is inert plain text/escaped JSON, not HTML/Markdown, with controls
visibly escaped and no link activation. Show the exact rows and candidate
fields that would be exported, limits, provenance and a warning that automatic
screening is incomplete. No automatic copying, logging, clipboard, support
bundle inclusion or model sharing. Use **Export exact capture** only after
a second explicit action and a native save dialog. Reject an existing file
instead of overwriting; main owns the chosen path and publishes a complete
bounded JSON file using the repository's private same-directory atomic
no-clobber primitives or a qualified equivalent. Fail before publication if
the target cannot be made private to the current account on the supported
platform (including inherited shared ACLs); show a content-free error.
After the save dialog chooses an eligible destination, main revalidates the
selection and calls a sidecar **consume-for-export** operation. Under the
capture owner's synchronization, this is the linearization point: recheck
slot identity, currentness and expiry, then atomically consume the exact
packet. Revocation/expiry that wins first releases it without export bytes.
If consumption wins, the packet is irreversibly consumed, not yet published.
Under [ADR 0135](../../adr/0135-defer-peon-capture-writes-until-commit.md),
the one-shot native helper receives its private path and packet over
main-owned pipes with a cleared environment. Its authority is limited to
that single local export. The worker preflights an empty stage and returns the exact
new preflight acknowledgement before main consumes. It retains validated
packet bytes in memory and acknowledges readiness while the stage is still
empty. Main then revalidates local selection/window ownership and
synchronously dispatches the final one-shot commit. The worker accepts a
single `C` followed by EOF within its input deadline before any packet-byte
write. Cancellation or invalidation before dispatch closes the pipe.
After acceptance, the helper rechecks the private empty stage and destination,
writes and syncs the exact bytes, checks custody and publishes by atomic
no-clobber rename. The dispatch remains the local point of no return.

A cancelled dialog or refused preflight leaves the unexpired preview
available. Failure after consume does not restore the capture. A confirmed
native success requires a complete receipt. An ambiguous postcommit result
is content-free and unknown, without automatic retry. Save warns that an
interruption can leave private temporary bytes in the chosen directory.
Unknown outcomes direct the owner to that folder. The owner manages
abandoned stages and exported files outside OrkWorks history deletion.
The owner chooses the private destination and should keep raw captures private.

Armed/preview storage is in-memory only. No session SQLite/JSON metadata,
replay, recommendations, telemetry, regular logging, crash-report payload or
backup entries. Discard, expiry and lifecycle cancellation release the slot
and renderer/main preview copies; do not promise secure erasure of OS swap,
crash state or a user-exported file. An exported file is a deliberate
owner-controlled external copy, not automatically managed, deleted, synced
or reimported by OrkWorks. Document this data class in the
[GDPR readiness inventory](../../../specs/gdpr-readiness.md) before activation.
An owner may separately create a reviewed, sanitized derived packet for
research; changed bytes are not exact observed replay evidence.

## Qualification and acceptance

- No behavior change while off, no new dispatch or altered provider grant,
  and no packet if ordinary inference is disabled, denied, stale or failed.
- Fake-provider test proves exact raw prepared rows, prompt digest and parsed
  candidates (including empty) from one matching attempt; verify title,
  final, prior in-flight and other-session attempts cannot claim it.
- Race tests for expiry, selection/workspace/session/runtime/grant changes,
  deletion, cancel and late completion; authorization tests deny session
  and renderer HTTP tokens, untrusted origins/frames, and wrong identity.
- Size, sensitivity/control characters, wrong/missing identity,
  success/failure/export cancellation, collision, permissions, atomic
  publication and cleanup tests on macOS and Windows. Privacy review must
  qualify the export mechanism on each enabled platform; unavailable otherwise.
- No raw content in ordinary diagnostics, logs or persistent stores
  (synthetic unique-marker tests); document owner copy/deletion and preview
  disclosure. Test both normal and scoped provider-control flow; activation
  blocked until #2174 integration and privacy/retention review are verified.

Capturing a window is not an independent adjudication. The owner may collect
several explicitly armed fresh windows, but this design grants no batch,
ongoing collection or model trial. Independent support/currentness/usefulness
assessment, source-group partition and separately authorized held-out
comparison remain #1077 research gates. Do not retune against the previously
rejected synthetic test set.

**Implementation gate:** accepted design and ADR; implement in bounded slices.
Live integration and activation require qualified #2174 dispatch authority,
privacy inventory and platform export evidence. See the
[implementation plan](../plans/2026-12-04-peon-one-shot-evaluation-capture.md).
