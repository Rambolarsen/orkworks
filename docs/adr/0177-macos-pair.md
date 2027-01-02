---
type: Architecture Decision
title: Qualify one-file research on macOS with a single storage owner
description: Select a local APFS candidate for planning and separate evidence for a lost reply and a lost process.
tags: [orkworks, taskmaster, macos, storage, recovery]
status: stable
workflow_status: accepted
---

# Qualify one-file research on macOS with a single storage owner

- Status: accepted for qualification planning only
- Decider: Repository owner, 2027-01-02 after [#4423](https://github.com/Rambolarsen/orkworks/pull/4423)
- Date: 2027-01-02
- Tracking: [#610](https://github.com/Rambolarsen/orkworks/issues/610)

## Context

[The recovery checks](../superpowers/plans/2027-01-02-one-file-storage.md#restart-and-platform-checks-on-2027-01-02)
can reject a different database or a stale view when an owner supplies
independent evidence. An older copy of both files can still agree about a
child that the user later deleted. The worker that knew about the deletion
may be gone.

The private reader admits macOS and Linux. [ADR 0112](0112-pair-native-enforcement.md)
selects Windows and local NTFS for storage qualification. Porting the reader
to Windows would leave macOS storage unresolved. Opening two database paths
with stock SQLite would leave the association between the original files,
SQLite's handles and its journal operations unproved.

## Decision

Select [one macOS arm64 candidate](../superpowers/specs/2027-01-02-macos-pair-design.md)
on one local APFS volume in a disposable workspace. Keep the original
ordinary worker, one attached transaction and the ownership and resource
limits of [ADR 0176](0176-one-file-storage.md). Give that worker a private
SQLite virtual file system (VFS) with fixed file roles. Reject the candidate
if the implementation cannot prove control of a required operation.

Separate two questions. The original worker can resolve a lost reply while
it still holds the files and knows the latest outcome. After process loss
the product must report unavailable. For qualification only, use an
independent test observer to compare the recovered state with the last
known change. The observer cannot supply product authority.

## Consequences

A crash can leave a charged slot and a child that never started. Preserve
both for investigation. This decision cannot release capacity, authorize
a second attempt or recover a launch. It leaves the Windows candidate,
existing stores, installers and ordinary startup unchanged.

Follow the [qualification plan](../superpowers/plans/2027-01-02-macos-pair.md).
Native code, physical schemas, a durable restart authority and live
orchestration each remain gated. No recorded result on one platform qualifies another.
