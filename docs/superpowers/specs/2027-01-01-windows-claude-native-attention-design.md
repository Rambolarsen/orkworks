---
type: Design Proposal
title: Windows personal-dev trial for Claude native attention
description: Proposed AppContainer-sandboxed inventory probe and win32-x64 trust catalog extending ADR 0164's macOS-only Claude native-attention trial to a personal Windows dev build.
tags: [orkworks, sessions, harnesses, claude, windows, peon]
status: draft
workflow_status: design-proposed
---

# Windows personal-dev trial for Claude native attention

**Design proposed for [#4363](https://github.com/Rambolarsen/orkworks/issues/4363).**
Extends [ADR 0153](../../adr/0153-harness-attention.md) and
[ADR 0164](../../adr/0164-claude-foreground-readiness.md) (amendment
2026-12-31, "opt-in development attention") with a Windows x86_64 personal
dev-build equivalent of the existing Apple-silicon trial. Owner approval of
this design is required before any runtime code ships, per ADR 0164's own
"runtime activation requires concrete design approval" rule.

## Problem

On Windows, Claude Code session state has no deterministic attention source.
It is derived entirely by Peon re-classifying a raw terminal snapshot with an
LLM on every poll (`crates/orkworksd/src/peon.rs`), causing the session state
to flicker before settling — the same class of problem [#3749](https://github.com/Rambolarsen/orkworks/issues/3749)
and [#4058](https://github.com/Rambolarsen/orkworks/issues/4058) already
solved for Apple silicon, but that work is explicitly gated to
`cfg!(all(debug_assertions, target_os = "macos", target_arch = "aarch64"))`
and does not cover Windows.

## Scope

Personal owner dev-build trial only, matching the existing
`crates/orkworksd/AGENTS.md` precedent of "owner's macOS arm64 and Windows
x64 personal builds" used for SQLite activation. Not a path to general
Windows release activation in this iteration. Reuses the existing
`ORKWORKS_CLAUDE_NATIVE_ATTENTION=1` flag and `--dev-claude-status` launch
argument — no new flag.

## Architecture

New code mirrors each existing macOS module 1:1; the two platforms stay
textually separate (matching how Codex and Claude integrations are already
kept separate rather than unified behind a shared abstraction):

| macOS (existing) | Windows (new) |
| --- | --- |
| `privacy_authority/verified_claude.rs` — Homebrew Cellar walk, `libc::proc_pidpath` | Same file, new `cfg(windows)` arm: fixed `%USERPROFILE%\.local\bin\claude.exe` path (no directory walk — the native installer always lands there), `QueryFullProcessImageNameW` for the native-identity check |
| `scripts/claude-catalog/discover.mjs` reading `manifest.platforms['darwin-arm64']` | Extended to also read `platforms['win32-x64']` from the same Anthropic-signed manifest and publish a second catalog |
| `privacy_authority/codex_catalog.rs` — `CLAUDE_SCOPE = "orkworks.claude-code.darwin-arm64.v1"`, `CLAUDE_URL` → `claude-release-list` branch | New `CLAUDE_SCOPE_WIN32 = "orkworks.claude-code.win32-x64.v1"`, new `CLAUDE_URL_WIN32` → new `claude-release-list-win32` branch. Same Ed25519 signing keypair (`scripts/claude-catalog/catalog.pub`); platform separation comes entirely from the scope string, matching the existing Codex/Claude separation |
| `runtime/claude_inventory/probe.rs` — `sandbox-exec` Seatbelt profile `(deny network*)(deny file-write*)` | New `cfg(windows)` probe path using an AppContainer with no capability SIDs granted (network-denied by default without one) |
| `#[cfg(target_arch = "aarch64")]` gates | New parallel `#[cfg(all(target_os = "windows", target_arch = "x86_64"))]` gates |

Decoding in `claude_inventory.rs`, the comparison state machine in
`prompt_authority.rs` and `claude_background.rs`, and `observed_status.rs`
publication are platform-agnostic. The path from a launched Claude process to a
qualified sample is not. The table above is not enough to activate the trial;
the Windows port also needs the prerequisites below.

## Windows prerequisites beyond the probe

Each one is macOS-only today (checked against the source on 2027-01-02). The
trial cannot produce a qualified sample without all of them.

1. **Process creation time and root continuity.**
   `runtime/claude_process.rs::start_time` returns `None` on every platform
   except macOS, so `Root::capture` fails, no Claude root is registered and no
   inventory sample can pass root continuity. Add a Windows `start_time`
   (process creation time from `GetProcessTimes`, paired with the PID) and keep
   the existing waiter-owned lifetime binding. `QueryFullProcessImageNameW`
   replaces only the executable-path check; it does not replace this.
2. **Hook installation and invocation.** The job hooks in
   `harness/integrations/claude.rs` are installed only under
   `cfg(target_os = "macos")`. Add Windows installation and a working
   invocation path for the Stop and SubagentStop reporters.
3. **Submission-digest parity.** `claudePromptDigest` is produced by the shell
   and Python reporters but not by the PowerShell one. Add it so a Windows
   submission carries the same digest.
4. **Completion-gate changes.** Completion scheduling is gated to macOS. Extend
   the gate to the qualified Windows target.

The implementation plan sizes these four first; together they are larger than
the trust catalog and the probe.

## Trust chain (per launch)

1. Locate `%USERPROFILE%\.local\bin\claude.exe`.
2. Hash it (SHA-256) and read its size.
3. Fetch and Ed25519-verify the `win32-x64` catalog (same TTL/freshness
   logic as `Catalog::claude_window` today).
4. Require `(hash, size)` to match a catalog entry for the exact running
   `claude.exe --version`, **and** that version to equal the Windows version
   recorded in the qualification evidence. A signed catalog match authenticates
   a release; it does not show that the release passed the Windows scenarios.
   This mirrors `InventoryImage::prepare`, which pins `INVENTORY_VERSION`
   (currently `2.1.352`) for macOS. Any other version, including an
   auto-updated one the catalog lists, stays on the legacy policy until it is
   requalified. No match → native attention stays inactive; falls back to
   current Peon-only behavior.

Verified against Anthropic's real release manifest
(`https://downloads.claude.ai/claude-code-releases/<version>/manifest.json`):
for the installed build (2.1.358) the published `win32-x64` checksum is an
exact byte-for-byte match with the local binary, confirming the install-path
and digest approach transfers directly. This shows the binary is authentic. It
does not qualify 2.1.358's inventory behavior; step 4 requires that separately.

## Sandboxed probe (replaces `sandbox-exec`)

1. `CreateAppContainerProfile` for this probe, with no capability SIDs added
   — omitting all capabilities is the functional equivalent of
   `(deny network*)`; AppContainer processes are low-integrity and
   network-denied by default.
2. Grant the container narrow file access, each by an explicit ACL entry for
   the container SID:
   - read and execute on the verified `claude.exe` and nothing else in its
     directory;
   - read-only on the live `.claude/sessions` inventory for the bound session,
     and no access to credentials, transcripts or other `.claude` content;
   - write on a throwaway empty directory only (mirrors the macOS profile's
     private `HOME`).

   An AppContainer needs both the user's and the container's permission, so
   the empty scratch directory alone cannot reach the inventory.
   Reproduce the macOS probe's isolation: pass a cleared environment, a
   private `HOME`/`USERPROFILE` in the scratch directory and an explicit
   `CLAUDE_CONFIG_DIR`. Setting `cwd` alone does not do this.
3. Launch `claude.exe agents --json` via `CreateProcess` with
   `STARTUPINFOEX` + `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` pointing
   at the container SID. Same 500 ms budget and `MAX_BYTES` cap as
   `probe.rs::read`; same "non-empty stderr or non-success exit rejects the
   sample" policy. The probe is qualified only by a real PID-matched
   inventory read for a live session, with a check that it opened no
   credential or transcript file.
4. `DeleteAppContainerProfile` after the probe returns — no persistent
   state, consistent with "never expose the inventory or adopt a reported
   ID."

## Open follow-up (not solved by this design)

`SensitivitySnapshot::permits_claude_escape` is currently
`#[cfg(all(target_os = "macos", target_arch = "aarch64"))]`. Windows needs
either its own arm or a shared cross-platform extraction before the
Escape-interrupt qualification scenario below can run. Track this as a
follow-up task in the implementation plan rather than resolving it here.

## Qualification (before the flag is wired up at all)

New `docs/validation/claude-interactive-inventory-windows.md`, same
evidentiary style as the existing macOS doc but a reduced core-scenario
pass on the owner's own machine (not the full macOS matrix):

1. A normal turn completes → AppContainer probe reports Idle, matches a
   fresh Stop hook report.
2. A delegated/background job runs while the parent waits → probe reports
   Working during the wait, Idle after, matches existing
   `claude_background.rs` `background_tasks` snapshot handling.
3. An Escape/interrupt mid-answer → the final combined attention decision is
   Unknown, not a false Idle, whenever the idle sample has neither a qualifying
   parent-Stop report nor stronger evidence. Unknown is that combined decision,
   not an inventory signal (the decoder knows only Busy, Idle, Permission and
   Question) and not Stop-hook output. The macOS record shows the inventory row
   returning to idle after Escape without a Stop hook, so do not require the
   probe and the hook to each report Unknown. Log the hook report received, or
   its absence. Blocked on the open follow-up above.

Each entry logs build/commit, Claude Code version, probe output vs.
Stop-hook output vs. Peon's concurrent guess, and any mismatch. Mark
"comparison only, no activation" until all scenarios pass cleanly at least
twice.

## Testing

- Rust: `verified_claude.rs` Windows unit tests for path resolution,
  hash/size matching, and catalog-scope rejection (a Windows binary must
  not validate against the macOS scope, and vice versa).
- Rust: AppContainer probe tests using a disposable synthetic script (same
  pattern as the existing `sandbox-exec` test fixture), asserting
  budget/byte-cap enforcement and that a capability-less container cannot
  reach network.
- `scripts/claude-catalog/catalog.test.mjs` / `discover.mjs`: extend to
  cover the `win32-x64` manifest key, including rejecting a payload missing
  it.
- Rust: Windows `start_time` and root-capture tests, a version-gate test
  (a catalog-listed version other than the qualified one stays inactive), and
  hook-installation and digest-parity tests for the PowerShell reporter.
- `cargo build --locked` / `cargo test --locked` / `cargo fmt --check`
  against `crates/orkworksd/Cargo.toml`, plus `bash scripts/verify-repo.sh`.

## Rollout

Same amendment pattern ADR 0164 already used for macOS: once approved,
record this as a dated "Windows personal-dev trial" amendment on ADR 0164
(or a new small ADR, owner's preference), stating explicitly: debug builds
only,
x86_64 Windows only, personal dev flag, reduced qualification scope as
above, no packaged-release implication. The implementation plan carries the
same dependencies/blast-radius/state-changes/reversibility/uncertainty
rubric used in
[the macOS rollout plan](../plans/2026-12-20-harness-attention.md), and
needs explicit owner approval before any runtime code ships.

## Review

Sections confirmed in chat on 2027-01-01: architecture/scope, trust/sandbox
flow, qualification/testing/rollout (including the Escape-check follow-up
left open rather than solved here).

Revised on 2027-01-02 after automated review of this PR. Added the Windows
prerequisites section, the exact-version gate, narrow AppContainer file access
and environment isolation, and the combined-decision Unknown criterion, each
checked against the source. The owner confirmed the original scope; the
enlarged scope above has not been confirmed. Awaiting owner re-approval and
written-spec review before `writing-plans`.
