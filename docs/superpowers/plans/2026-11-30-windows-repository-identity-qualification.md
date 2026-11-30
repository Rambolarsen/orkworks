---
type: Implementation Plan
title: Windows NTFS repository identity qualification
description: Evidence-first plan for a dormant Windows repository identity adapter under ADR 0080.
tags: [orkworks, repository-identity, windows, plans]
status: draft
workflow_status: accepted-evidence-gated
---

# Windows NTFS repository identity qualification

**Goal:** Make the dormant repository identity registry eligible on a narrowly qualified Windows x64 local NTFS profile, without activating orchestration.

**Contract:** [Accepted Windows design profile](../specs/2026-11-30-windows-repository-identity-design.md), [ADR 0080](../../adr/0080-repository-identity-across-worktrees.md), [platform record](../../validation/repository-identity-platforms.md), and [#2376](https://github.com/Rambolarsen/orkworks/issues/2376). The owner accepted the profile and this evidence-first plan on 2026-11-30; native qualification still precedes dependent adapter code. The accepted v1 registry schema/digests/caps/epochs/retirement remain unchanged.

## Boundaries and deliverables

1. **Native qualification before adapter wiring.** In `crates/orkworksd/src/repository_identity/platform_tests.rs` and a bounded Windows-only test/probe module, prove exact retained-handle directory identity and normalized path behavior on the selected local NTFS volume. Cover primary/linked worktrees, clones, case/non-ASCII/long paths, junctions/symlinks, same-path replacement, relocation, and unsupported filesystem/path classes. The expected negative result is `identity_unsupported` or `identity_invalid`, never path-only identity.
2. **Lock and publication qualification.** Use the existing `store.rs` contract and Windows-only synthetic registry fixtures to prove a retained lock-file identity across two processes, bounded contention, reparse/substitution refusal, and complete-old-or-complete-new results for initial/replacement publication and process interruption. A separate disposable-VM abrupt power-loss test, or independently reviewed equivalent evidence, is mandatory for a durability claim. If unavailable or negative, stop at the unsupported Windows stub and record the precise gap; do not substitute a longer timeout or a process-kill pass.
3. **Dormant adapter only after positive evidence.** Add Windows-specific handle, lock and publication operations in `platform.rs`, bounded registry-file reads and existing lifecycle `cfg` routing in `store.rs`, with focused tests in `platform_tests.rs` and `store.rs`. Reuse the existing `OpenedDirectoryIdentity`, `RetainedRegistryLock` and `publish_registry_bytes` interfaces; keep `records.rs`, `discovery.rs` and `store.rs` wire/storage semantics unchanged unless an observed contract mismatch requires a new owner-reviewed design. No route, desktop, `AppState`, allocation, child spawn or resume wiring.
4. **Record and verify.** Update `docs/validation/repository-identity-platforms.md` and amend ADR 0080 only for a positively qualified profile. Record exact Windows build, filesystem/volume, toolchain, commit and native test/VM receipts. Keep unsupported entries explicit. Run focused Rust tests, `cargo build`, `cargo test`, `cargo fmt --check`, `bash scripts/verify-repo.sh`, docs checks, current-head Windows CI and the applicable `/code-review low` before merge. Stop if any native proof or required check fails.

The implementation should use test-driven development for each behavior change. Preserve all existing macOS/Linux fixtures and the unsupported-platform denial controls. No credential, Git remote, transcript or session data belongs in test receipts.

## Recovery and compatibility checks

- Existing v1 records remain readable without a migration; a failed publication never rewrites the prior valid target into an empty state.
- A post-move failure is unconfirmed until the target is reopened and strictly classified under the retained lock; staging files never become authority.
- A missing registry denies old bindings as unregistered; later explicit enrollment creates a new random epoch. A corrupt/ambiguous registry blocks resolution. The v1 store has no separate post-restart marker that distinguishes a deleted target from a fresh installation.
- A directory or lock-file replacement, changed canonical locator, moved object, unsupported alias or filesystem blocks enrollment and revalidation. Old IDs never reactivate after move-away/back.
- Ordinary sessions and the unsupported Windows result remain unchanged until the entire positive platform qualification is documented and reviewed.

## Plan review — 2026-11-30

| Dimension | Rating | Evidence |
| --- | --- | --- |
| Dependencies | 3 | The dormant platform adapter feeds the existing registry; #610 consumers remain separately gated. |
| Blast radius | 3 | Persistent identity metadata is shared across worktrees, but there is no route or active launch consumer in this slice. |
| State changes | 3 | Existing v1 records stay compatible; Windows enrollment adds records only after native qualification. |
| Reversibility | Unknown | A power-loss recovery proof for Windows NTFS has not yet been run. Disabling the adapter is straightforward; state recovery is unproved. |
| Uncertainty | 5 | Same-volume move durability, alias consistency and retained-lock behavior lack native qualification. |

**Disposition: Investigate.** The owner accepted the design and delivery boundaries on 2026-11-30; Windows runtime implementation remains gated on the native durability/identity evidence. The plan covers each #2376 criterion without broadening the existing registry or #610 authority. Review this plan again only if the profile, publication mechanism, recovery rule or acceptance evidence materially changes.
