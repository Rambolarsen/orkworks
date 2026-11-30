---
type: Design
title: Protect the Codex executable used for review qualification
description: Proposed admin provisioned macOS arm64 executable custody for dormant Taskmaster review qualification.
tags: [orkworks, taskmaster, codex, macos, custody]
status: draft
---

# Protect the Codex executable used for review qualification

[#2353](https://github.com/Rambolarsen/orkworks/issues/2353) needs the code that
runs the version and help probes to come from the executable OrkWorks pinned.
The owner agreed to pursue an installation protected from writes by the
running user. This document proposes the concrete layout, installation
contract and fixture. The owner accepted this design for bounded fixture qualification in [ADR 0127](../../adr/0127-protected-codex-review-executable.md). Runtime implementation remains gated.

This extends the [review capture design](2026-11-22-review-codex-capture-design.md)
and the [isolation evidence contract](2026-11-20-review-codex-isolation-design.md).
The [Stage 4A plan](../plans/2026-11-29-review-codex-native-isolation-custody.md)
continues to own probe limits, evidence liveness, and the Stage 3 join.

## Trust boundary

Use an administrator provisioned, immutable version directory on the local
macOS boot volume. OrkWorks runs as an ordinary user. Trust macOS ownership
enforcement and the administrator who provisions, retains and retires that
directory. A compromised administrator, changed OS mount or kernel, or
tampered sidecar is outside the proof. The expected executable can start
immediately after a direct pathname spawn because the administrator's protocol
keeps the name bound to the checked object for the full observation and launch
interval. The design does not require sole control of a suspended child.

This proof covers executable selection for a known, independently qualified
native artifact. It does not prove the behavior of a binary that merely
reports the expected version or flag. The existing capability owner still
needs evidence for the actual release, model and isolation behavior. On
the first profile it must also establish that the standalone artifact gets
its executable dependencies from the trusted macOS system and that the
fixed probe context cannot introduce user code. Probe the exact two flags
in a clean environment under the approved context policy. The future launcher
owns a separate proof for prepared Start.

Apple distinguishes checking a public pathname twice from controlling who can
change its directory. Its
[secure file guidance](https://developer.apple.com/library/archive/documentation/Security/Conceptual/SecureCodingGuide/Articles/RaceConditions.html)
informs this boundary. XNU's
[signal authorization and resume path](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_sig.c)
also rules out relying on a suspended child as an exclusive approval gate.
A signature or digest can identify content, while directory protection and
the administrator's lifecycle govern the name that the kernel resolves.

## Select, install and retain one exact object

1. Use the single absolute path
   `/Library/OrkWorks/Codex/<sha256>/codex`. The owner-selected digest is
   exactly 64 lowercase hexadecimal characters. A profile selects an exact
   digest from its own independently verified release evidence. The lookup
   constructs this literal path. It never selects a mutable current link,
   searches PATH, or interprets a caller-supplied executable pathname.
2. A trusted administrator obtains the approved stock standalone arm64
   artifact and independently verifies its release provenance and digest.
   Create a new file inside a private root-owned staging directory on the same
   approved volume. Copy and check the bytes there. Never adopt an inode from
   a user-writable directory, since another process may still hold a writable
   descriptor to it. Establish root ownership, directory modes of 0755,
   executable mode of 0555, and no extended ACL on managed entries. Close
   writable handles before publishing. Publish the complete version with a
   same-volume no-replace operation. A pre-existing version may be accepted
   only after validation as an already installed object. It is never repaired
   or overwritten in place.
3. A second release publishes under its own digest. An explicit profile
   selection changes the owner epoch before new qualification. The old
   selection cannot silently follow the newer release. Rollback selects an
   independently verified retained digest and requalifies it. During this
   slice the administrator removes a version only after all consuming
   sidecars and probes have stopped and cleanup is confirmed. Publication
   and retirement never change or reuse a live version's path.
4. Provide no installation mechanism in OrkWorks for this slice. An
   unprovisioned or noncompliant machine reports the dormant profile as
   unavailable. User-installed copies, Homebrew, npm, and a user-writable
   .app cannot enter this path. Ordinary Codex discovery continues to own
   those installations. Any production installer or distribution of Codex
   requires separate packaging and provenance review under the
   [release contract](../../../specs/release-pipeline.md).

## Read and qualify without elevated privileges

Before launch, walk from the OS root using descriptor-relative, no-follow
directory opens. Require root-owned directories with no group or other
write bits and no extended ACL. Treat unreadable or indeterminate ownership,
ACL or mount observations as unavailable. Permit only the OS-controlled boot
volume's normal APFS System/Data relationship. Reject an extra mount,
network/removable filesystem, or mount that ignores ownership. Confirm in
the fixture how this relationship appears on the selected OS. Do not assume
that root ownership alone enforces the policy.

Open the last component with the required no-follow, nonblocking and
close-on-exec flags. Require a regular file, a single hard link, root ownership
and exact mode 0555. Require a thin arm64 `MH_EXECUTE` Mach-O file. Hash at
most 256 MiB from that descriptor and reject an over-limit or changing
file. Compare the digest with the one selected by the independent owner.
Match the descriptor to the protected directory entry, then retain its
device, inode, mode, size, modification and change timestamps. Keep traversed
directory descriptors transient and retain just the executable descriptor
with the qualification evidence. A disagreement between the protected
pathname and the pinned descriptor fails closed before launch.

Launch directly by the protected pathname with literal probe arguments and
the existing bounded process cleanup contract. Recheck the protected
path and retained identity around both probes. Capture and status observe
the same custody and compare the published evidence under the existing
owner fence. Version retirement or an observed mismatch invalidates the
affected evidence. It cannot reappear merely because the same pathname is
visible again. The administrator's stable-name contract, rather than the
before/after comparison, is what excludes replacement during lookup.

## Qualification handoff

1. Before code, record the accepted installation and administrator trust
   decision in an ADR and reconcile Stage 4A's launch seam. Preserve the
   five-resource startup-sealed policy in
   [ADR 0122](../../adr/0122-startup-sealed-codex-custody.md). Reuse the private
   Stage 4A module and capture owner. Add no production installer, worker,
   discovery route, persistence, or alternate ordinary startup.
2. Run a dedicated fixture on an ephemeral macOS arm64 runner. Record OS,
   SDK, APFS mount evidence, effective users and exact fixture source.
   Provision two locally built marker binaries in a test-only root with
   the same volume and permissions. Use administrator access only for
   provisioning, negative setup and cleanup. Run the probe and filesystem
   mutation checks as the unprivileged sidecar user. A
   [macos-15 arm64 runner](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
   is a candidate if it supplies these controls. The existing listener job
   does not execute this fixture.
3. Prove the compliant file runs the expected marker and that the unprivileged
   user cannot write it, change permissions or ACLs, rename or delete it, or
   substitute a parent directory. Prove that a separately provisioned second
   digest can coexist without changing the first. For deliberate noncompliant
   layouts, require denial before any marker runs. Cover ownership, writable
   mode or ACL, link or alias, a disallowed mount observation, unexpected format,
   digest mismatch, bounds, and incomplete publication. Use a native test where
   it can establish the property and a controlled input test for a mount
   variant the runner cannot safely create.
4. After the native installation proof, run the existing Stage 4A probe and
   Stage 3 checks, including five consecutive native passes and cleanup.
   Missing path protection, provenance, or native fixture proof leaves Stage
   4A at Investigate. Reverting dormant source requires no file migration.
   The administrator can remove retained fixture or installation roots after
   proven quiescence.

## Review disposition

**Ready for owner review of the concrete design.** The new dependency is an
administrator who can provision and retain independently verified releases.
An install with a writable ancestor is ineligible. The plan's dominant
uncertainty is whether the normal boot-volume layout and default ACLs satisfy
the selected rules on a supported macOS arm64 host. Verify that before the
dormant Rust runner is built. This design sets no production availability.

## Native protected installation fixture

The owner approved the layout and bounded fixture on 2026-11-30. The
[recorded GitHub Actions job](https://github.com/Rambolarsen/orkworks/actions/runs/46371201335/job/141688178167)
ran on macOS 15.8.2 (24H232), arm64, SDK 15.5. The
[fixture source](https://github.com/Rambolarsen/orkworks/blob/741f5dc9486a239721795352921d07b2947464ae/scripts/qualify-protected-codex-fixture.py)
was checked out at `741f5dc9486a239721795352921d07b2947464ae`.
The fixture saw APFS and `/Library` on the boot Data volume
`/System/Volumes/Data`.

- Two locally built marker executables ran at their own protected digest
  paths. The first retained the same identity and still ran after publishing
  the second. The probes and mutation attempts ran with effective UID 501.
  That runner account belonged to the admin group and used passwordless
  `sudo` for provisioning and cleanup.
- Seven unelevated changes were denied: opening the executable for writing,
  changing its mode or ACL, renaming or deleting it, and renaming either
  its version directory or the managed root.
- Eight noncompliant layouts were refused before launch: group-writable
  parent, extended ACL, non-root ownership, missing file, symlink, FIFO,
  script wrapper, and a different Mach-O binary under the original digest.
  The job confirmed cleanup of the owned installation.

This run establishes the observed permission denials for operations performed
without elevation on the stated platform. The check with a separate fixture
account that lacks administrator and `sudo` access remains open. Any later
native run needs its own authorization. The fixture used a single trusted
provisioner. Concurrent administrator publication, a disallowed mounted volume,
and the maximum file size remain untested. The stock Codex release and probe
context, production source ownership, bounded version/help runner, and the
five Stage 3 capture/status passes remain open.

GitHub recorded one run, at attempt 1. The temporary workflow's attempt guard
applied to reruns of a single workflow run. A new matching push could have
started another run while the workflow was present. The workflow was removed
after the recorded run. The fixture source stays available at the pinned
commit.
