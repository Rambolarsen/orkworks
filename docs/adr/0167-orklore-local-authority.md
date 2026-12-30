---
type: Architecture Decision
title: Keep OrkLore study permission separate from verification
description: Require one local consent authority, fresh enrollment after restart and independent proof of test outcomes.
tags: [orkworks, orklore, privacy]
status: stable
---

# Keep OrkLore study permission separate from verification

- Status: superseded by [ADR 0171](0171-orklore-reported-outcomes.md) for new work. The historical runner remains blocked.
- Deciders: Repository owner
- Date: 2026-12-28

## Context

A participant wants to see whether scoped repository instructions help a
coding agent pass a fixed suite on its first submission. They must be able
to decline or withdraw without losing ordinary verification. The
[offline exercise](https://github.com/Rambolarsen/orkworks/pull/4132)
shows how to count invented attempts and recover after a process exit.
It trusts fixed Python code and serializes clients in one process. Those
assumptions fail for independent app instances and arbitrary repository code.

This decision originated in [#4133](https://github.com/Rambolarsen/orkworks/issues/4133)
and covers only the [local producer](https://github.com/Rambolarsen/orkworks/blob/main/specs/orklore-producer.md).
[#4135](https://github.com/Rambolarsen/orkworks/issues/4135) accepts the
local scope, notice, collection windows and isolation architecture for
qualification. The detailed platform profiles below are verification targets.
No implementation, runner build, enrollment or transfer is enabled.

## Decision

### One authority owns the local choice

Designate one sidecar per local OS account as the sole study writer. Require
exclusive ownership of a private study directory for its lifetime. Other
instances must reach that same authority over an authenticated local channel.
No fallback writer may take over an active comparison. If an instance cannot
reliably stop the observer, that configuration is ineligible. Keep normal
sessions and checks independent of this channel.

Use the private file, lock and durable replacement patterns in
`crates/orkworksd/src/privacy_authority/storage.rs`. Keep study files out of
provider settings, ordinary session history, backups managed by the app and
the selected checkout. Use bounded, versioned records for the decision and
publication marker. Keep observations in a separate, disposable directory per
generation. Reject links, wrong ownership, unexpected formats and oversized
records before use. Never migrate an existing permission into study consent.

Electron main presents the local notice and exact selection for review.
On explicit confirmation, the authority consumes a single-use review tied
to the current revision, purpose, notice, study profile, personal declaration
and revalidated checkout. Write a pending marker, the decision and a
completion marker in order, making each durable before the next. All three
writes refer to the same fresh generation. Issue permission in memory only
after the decision and final marker agree and no stop intervened.

### Withdrawal wins over stale work

Serialize publication and use under the same authority. On stop, block the
generation in memory before disk access, disconnect observation and drop
queued facts. Recheck the generation when accepting a fact and immediately
before committing a result or returning a preview. Invalidate open views.
Finish the participant's ordinary checks independently.

| Interruption | Required recovery |
| --- | --- |
| Stop during publication or a blocked denial write | Prevent publication and use. Report unconfirmed withdrawal and allow retry. |
| Denial committed, cleanup interrupted | Keep denial effective. Show pending deletion until the authority verifies removal of observations, previews and temporary copies. |
| Authority restarts, even with a complete record or restored backup | Start closed. Discard the comparison before another enrollment. Require a new review and confirmation. |
| Missing, conflicting or unreadable state | Permit recovery and denial only. Never reconstruct a grant from study data. |

A decision and marker restored together cannot prove freshness. End the
pair on every authority restart until an independent freshness mechanism
and uninterrupted coverage are separately approved. A fresh confirmation
always starts a new baseline. Keep owner-authenticated inspection, export
and deletion of remaining decision evidence independent of enrollment.
Block activation until retention of that evidence has an approved limit.

### Only the independent runner can attest to checks

The participant initiates verification in an independently installed runner.
Its trusted controller owns the fixed test manifest, acceptance order and
check reservations. Bind a fresh local connection to the verified controller,
checkout, task, generation and reviewed runner profile. Accept only bounded,
versioned evidence events. Keep code, paths, output and commands out of
study records. An exit code, matching executable path or printed pass alone
cannot establish a result.

For the first qualification, use a disposable virtual machine per candidate
on each target platform. Pin the guest image, interpreter and dependencies.
Keep the controller and acceptance journal on the host. Disable guest
networking and host directory sharing. Pass only bounded test inputs and
responses over a dedicated channel. The controller evaluates each response
against its own expectations. The guest receives an immutable snapshot
and separate scratch space, with no access to
the study store, study channel, credentials or test definitions. The
controller must independently verify the declared assertions ran. A suite
that imports the candidate into the trusted controller is ineligible.
Preserve acceptance before snapshot creation. A failed snapshot stays
unknown after a retry. Missing acceptance evidence invalidates the pair.

### Platform qualification targets

Use separate test machines. The packaged desktop gains no virtualization
privileges. The independently installed runner owns guest lifecycle. These
targets require evidence on the actual host and guest builds.

| Target | Guest transport | Study peer checks to demonstrate |
| --- | --- | --- |
| Apple silicon macOS, arm64 Linux guest | Apple Virtualization with a dedicated [Virtio socket](https://developer.apple.com/documentation/virtualization/vzvirtiosocketdevice) | Require mutual [XPC signing requirements](https://developer.apple.com/documentation/xpc/xpc_connection_set_peer_code_signing_requirement%28_%3A_%3A%29), exact reviewed signing identities and builds, and the same local account. |
| Windows 11 Pro or Enterprise x64 with [Hyper-V prerequisites](https://learn.microsoft.com/en-us/virtualization/hyper-v-on-windows/reference/hyper-v-requirements), x64 Linux guest | A dedicated [Hyper-V socket](https://learn.microsoft.com/en-us/windows-server/virtualization/hyper-v/make-integration-service) bound to the specific VM and service | Require a local-only named pipe restricted to the owner. Verify both endpoint processes, account and session against held process handles and pinned signed images. Reject identity changes and ambiguous process reuse. |

Treat guest messages as untrusted data. Never bridge the guest socket to
study IPC. Prove the guest cannot open unrelated host services. Bind each
study connection to a fresh challenge, the current grant and the reviewed
peer. Reject replay after disconnect. Test a different signed application,
a replaced executable, another account and a copied endpoint. Require zero
accepted events from each. Reject any configuration where those checks
cannot be enforced. No silent switch to a host interpreter or shared VM.

### Evidence required before a prototype

Record one immutable build manifest per target. Include the runner source
revision, controller binary digest and signer, host OS and hypervisor builds,
guest kernel and image digests, interpreter and dependency versions, suite
digest, allowed message shapes and size limits. Record the exact tested
privileges and shutdown procedure. Requalify on change. The fixed Python
example in `scripts/orklore/fixture_runner.py` shares a process with test
code and cannot fill this manifest. No qualifying runner artifact has been
identified. A platform name or CI job cannot substitute for one.

Document private directory ownership, maximum record sizes, publication
ordering, durable flush guarantees and cleanup checks for each filesystem.
Require a failed flush or a lost lock to close admission. Exercise deletion
with a file still open, interrupted cleanup and a restored pre-stop copy.
The only valid outcomes are verified removal or visible blocked recovery.

## Consequences

A sidecar restart can cost weeks of comparison data. Explain this before
enrollment. The alternative of silently resuming from a restored grant
could override withdrawal. The local pilot stays unavailable on any platform
where peer identity, candidate isolation or reliable withdrawal remains
unproved. No runner qualifies through this decision.

### Implementation sequence

Before either prototype, review the build manifest, storage and recovery
details and test plan above. Resolve any change to this boundary separately.
The decision-evidence retention proposal still requires review before real use.

1. Exercise a consent-only sidecar prototype in disposable profiles on macOS
   and Windows. Use two independent clients, terminate the writer between
   durable writes, restore a prior copy and deny filesystem writes. Require
   zero stale commits, no automatic restart and verifiable cleanup before
   fresh enrollment.
2. In parallel, qualify one fixed runner with invented repositories. Test
   peer substitution, inherited handles, altered manifests, forged results,
   empty suites and hidden retries. Require no disclosure or credited pass
   in those cases. Prove ordinary checks finish through withdrawal.
3. Only after both pass, exercise the joined workflow on synthetic tasks.
   Reconcile starts and outcomes at each freeze, delete task details at
   each boundary and verify offline expiry, independent rights access and
   deletion. Apply every producer qualification case on each target build.
4. Before any participant use, complete the processing register, recipient
   and risk review, deletion drills and build-specific evidence required by
   the producer specification. Local participation can never authorize sharing.
