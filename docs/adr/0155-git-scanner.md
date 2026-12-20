---
type: Architecture Decision
title: Separate packaged Git inspection from the sidecar
description: Bind macOS Git context scans to a dedicated helper before granting the sidecar recovery access.
tags: [orkworks, git, macos, privacy]
status: stable
---

# Separate packaged Git inspection from the sidecar

- Status: accepted for the qualification build only
- Deciders: Repository owner
- Date: 2026-12-20
- Tracking: [#2173](https://github.com/Rambolarsen/orkworks/issues/2173)

## Context

[Git inspection](0008-git-context-detection-not-control.md) uses a child
process to bound libgit2 reads. Running the same executable with a mode
flag leaves the worker with the same signed identity. The
[scanner comparison](https://github.com/Rambolarsen/orkworks/pull/3784)
established that a separate executable can produce the same results on
synthetic repositories. It did not establish a denial of Keychain access.

## Decision

Implement a separately selected macOS sidecar build for qualification.
Require the running sidecar at the exact relative path
`Contents/Helpers/OrkWorksSidecar.app/Contents/MacOS/orkworksd` in the
outer app. Resolve only `Contents/Helpers/OrkWorksGitScanner` under that
same outer app. Reject the current loose Resources layout in this build.
Build the worker first. Pin the SHA-256 digest of the
final worker bytes in the parent at compile time. The release operator
must verify the approved worker signature, identity and entitlements
before supplying that digest. Never read a pin or executable override
from the runtime environment, a workspace or a manifest next to the helper.
Re-signing the worker requires rebuilding and signing the parent.

Require a regular, executable, single-link file under the expected bundle
layout. Reject links, changed contents, missing evidence and unexpected
layouts. In this build refuse direct invocation of the old scan mode.
Start the worker with only the scan request, a minimal environment, closed
stdin and captured output. Use one five-second budget from the start of
helper resolution through validation, hashing, launch and response. Bound
concurrent validation and launch tasks so a stalled read cannot accumulate
work. Start suspended with descriptors closed by default. The background task
checks the deadline before resuming the child. Kill and reap a late child
without running the helper. Retain the task slot until cleanup finishes
without blocking the caller. On orderly shutdown stop admitting scans,
cancel active work and allow up to 500 ms to drain. This does not guarantee
cleanup after forced termination or an uninterruptible OS call. Reject an incomplete output pipe after exit. Preserve the existing 64 KiB
output limit and terminate and reap the child on failure.
Return unavailable Git context without retrying
through the sidecar or the in-process scanner. Leave the session usable.

## Consequences

This leaves the default build, other platforms and release selection
unchanged until qualification. A digest identifies bytes. It cannot establish
the signing authority, stop an attacker replacing an executable between a
path check and launch, or prove access denial. Require verified launch
integrity and the [signed worker tests](../agents/release-signing.md#git-scanner-isolation-proposal-and-drill)
before activation. Keep key access disabled. Repository-root discovery
and the Changes viewer remain separate in-process operations.

### Implementation and verification

1. Test missing, malformed, linked, substituted and valid helpers in an
   isolated bundle. Check that failed validation never starts the rejected
   program. Verify the old mode cannot start a server in the selected build.
2. Reuse the existing scanner protocol and result handling. Compare clean
   and dirty repositories and verify the worker cannot inherit a synthetic
   credential. Retain existing timeout and unavailable-context coverage.
3. Verify the ordinary build and the separate build. Before any release
   change require signed install and upgrade checks. Roll back qualification
   by discarding the test package. Never downgrade an enrolled profile to
   a binary that bypasses its recovery policy.
