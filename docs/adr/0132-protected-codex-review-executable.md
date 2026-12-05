---
type: Architecture Decision
title: Protect Codex review probes with an administrator provisioned executable
description: Require a protected local installation for the dormant macOS arm64 Codex evidence operation.
tags: [orkworks, architecture, codex, macos, custody]
status: stable
---

# Protect Codex review probes with an administrator provisioned executable

- Status: accepted for bounded qualification
- Deciders: project owner
- Date: 2026-11-30

## Context

[#2353](https://github.com/Rambolarsen/orkworks/issues/2353) needs the kernel to
select the exact file held by the dormant version and help probe owner. A
pathname and descriptor comparison cannot prevent replacement during lookup
in a writable directory. A suspended child can also be resumed by another
process with permission to signal it.

## Decision

The owner approved the [protected installation design](../superpowers/specs/2026-11-30-review-codex-protected-executable-design.md)
and a bounded native fixture after reviewing [draft PR #2378](https://github.com/Rambolarsen/orkworks/pull/2378).
For Stage 4A, select an independently approved digest at
`/Library/OrkWorks/Codex/<sha256>/codex`. A trusted administrator provisions
the root-owned version on the protected boot volume and keeps its name
bound to that object until consumers stop. The unprivileged probe owner
validates the path, ACLs, mount, opened file, and digest before direct
pathname launch. Retain the existing [capture custody boundary](0122-startup-sealed-codex-custody.md)
for the five capture resources.

## Consequences

The bounded fixture may provision synthetic files on an ephemeral
macOS arm64 runner. Missing or indeterminate ownership, volume, provenance,
or native evidence leaves the profile unavailable. The decision adds no
production installer, ordinary discovery change, supported production
profile, or prepared Start authority.
