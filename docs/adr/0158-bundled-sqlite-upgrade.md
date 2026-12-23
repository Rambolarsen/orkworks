---
type: Architecture Decision
title: Upgrade the bundled SQLite before storage qualification
description: Accepted move from SQLite 3.46.0 to 3.54.0 or later, replacing the version pin in ADR 0119 and reopening the evidence tied to it.
tags: [orkworks, sqlite, security, qualification]
status: stable
---

# Upgrade the bundled SQLite before storage qualification

- Status: accepted; implemented with `rusqlite` 0.41.1 and `libsqlite3-sys` 0.39.1 (SQLite 3.54.1)
- Deciders: repository owner, 2026-12-23
- Date: 2026-12-23
- Tracking: [#1244](https://github.com/Rambolarsen/orkworks/issues/1244), [#1176](https://github.com/Rambolarsen/orkworks/issues/1176)
- Supersedes: only the 3.46.0 version pin in decision 1 of [ADR 0119](0119-pair-build-startup-custody.md)

## Context

The sidecar bundles SQLite 3.46.0 through `rusqlite` 0.32.1 and
`libsqlite3-sys` 0.30.1. [RUSTSEC-2026-0459](https://rustsec.org/advisories/RUSTSEC-2026-0459.html)
(CVE-2026-119375) affects SQLite before 3.54.0: opening a database beside a
crafted `-wal` file with another page size can return uninitialized memory. The
attack is local and needs the victim to open the files.

This is not limited to the unreleased session store. The app already opens the
Codex and OpenCode databases read-only with the bundled library.

ADR 0119 fixes 3.46.0 for the Windows x64 pair candidate, and its evidence cites
that version. The [activation plan](../superpowers/plans/2026-12-22-sqlite-activation.md)
qualifies session storage in step 9. Upgrading after that would repeat the work.

## Decision

1. Keep one bundled SQLite instance, at 3.54.0 or later. That needs
   `libsqlite3-sys` 0.39.0 or later. The implementing PR picks and locks the exact
   versions.
2. Deliver it as its own PR, before step 9 of the activation plan.
3. Keep every other part of ADR 0119, including the build flag that removes
   `SQLITE_ENABLE_MEMORY_MANAGEMENT`, the startup order and all execution gates.
4. Treat pair evidence for 3.46.0 as history. It does not qualify the new
   version. This decision authorizes no new Windows probe run.

## Consequences

- Once the upgrade ships, the known advisory is closed for the session store and for reading Codex and
  OpenCode databases.
- The version checks in `windows_pair_handle_probe.rs` and
  `pair-handle-probe.yml` must change with the lockfile, or the probe refuses to
  start.
- Pair source findings that cite 3.46.0 lines or hashes must be checked again
  before the pair candidate relies on them. #1176 stays open.
- Some calls need code changes. A trial `cargo check` by another session reported
  seven compile errors, from unsigned-integer binding and mutable connections.
  Runtime behaviour, Windows, macOS and existing databases are untested.
