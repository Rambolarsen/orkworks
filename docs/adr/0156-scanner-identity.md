---
type: Architecture Decision
title: Validate the suspended Git scanner before resuming it
description: Check the selected macOS process against a second compiled identity after path-based verification.
tags: [orkworks, git, macos, privacy]
status: stable
---

# Validate the suspended Git scanner before resuming it

- Status: accepted for the qualification build only
- Deciders: Repository owner
- Date: 2026-12-21
- Tracking: [#2173](https://github.com/Rambolarsen/orkworks/issues/2173)

## Context

[ADR 0155](0155-git-scanner.md) checks the proposed helper's location and
whole-file digest. A replacement can still occur before the OS opens the
executable. Checking the path again after launch can miss a swap followed
by restoration of the original file.

## Decision

Keep the original file pin. For the opt-in native macOS target, also pin
the [code directory hash](https://developer.apple.com/documentation/technotes/tn3126-inside-code-signing-hashes)
of the approved final helper for that architecture. Derive both pins during
the trusted build. Rebuild the parent after any signing change. A matching
hash alone says nothing about whether the operator approved that signer.

After suspended launch and before resuming, obtain a dynamic code reference
for the child the parent still owns. Require [dynamic validation](https://developer.apple.com/documentation/security/seccodecheckvalidity(_:_:_:))
against the exact compiled code directory hash. Never accept a hash from
the child, runtime environment or current pathname as the expected value.
Only accept a result while the parent still owns the unreaped child.
If validation stalls, kill and reap on timeout or shutdown. Discard any
late result and keep the concurrency permit until the validator exits. Treat a missing pin, lookup
failure, invalid code, timeout or mismatch as unavailable. Kill and reap
without resuming. Recheck the existing deadline and shutdown gate before
allowing execution. Preserve the original concurrency and cleanup budgets.

## Consequences

This check is about which code the parent resumes. It does not lock the
filesystem, authenticate data files or establish denial of Keychain access.
The qualification build uses disposable local signatures. Keep release
selection disabled pending independently verified signing, entitlement,
installation, upgrade and [denial checks](../agents/release-signing.md#git-scanner-isolation-proposal-and-drill).
Discard a failed test package. Never downgrade an enrolled installation.

### Disposable API experiment

On macOS 27.2.1 arm64, a temporary launcher used the local ad hoc
scanner's code directory hash as the requirement. It created each child
suspended, looked up the unreaped child by PID, checked the dynamic code
and killed and reaped it without resuming. The alternate executable was
a temporary copy of the locally built sidecar.

| Executable at spawn | File at validation | Observed status |
| --- | --- | --- |
| Expected scanner | Expected scanner | 0, valid |
| Alternate | Alternate | -67050, requirement failed |
| Alternate | Original scanner restored | -67034, disk and running code differed |

These are observations on one machine. Require success only for the expected
case. A different error code on another OS still blocks use. This experiment
did not use a Developer ID, Keychain item or installed app.

### Verification plan

1. Confirm the original worker succeeds with both pins. Reject missing,
   malformed and wrong process pins even if the file check succeeds.
2. Replace the worker after checking its bytes, spawn suspended and put
   the original back before validation. Check the replacement never runs
   and its process is reaped. Repeat without restoring the path.
3. Rerun the timeout, environment, descriptor and shutdown probes with a
   native helper. Keep the ordinary build and release workflow unchanged.
