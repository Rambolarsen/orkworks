---
type: Implementation Plan
title: Windows image attachment upgrade compatibility
description: Qualify stable Codex and Antigravity upgrades before activating the shared discovery and launch policy.
tags: [orkworks, windows, codex, antigravity, images]
status: draft
workflow_status: active
---

# Windows image attachment upgrade compatibility

Goal: Keep the New session composer compatible with upgraded native
Codex and Antigravity, without changing image storage or permissions.

- [Approved design](../specs/2026-11-30-windows-codex-image-upgrade-design.md)
- [#2375](https://github.com/Rambolarsen/orkworks/issues/2375) and [#2990](https://github.com/Rambolarsen/orkworks/issues/2990)

## Deliverables

- [x] Red/green Rust regressions for strict banner grammar, both floors,
  stream separation and complete help options. Reuse the bounded process
  runner in `harness/detect.rs` with overflow rejection for Windows image
  probes only. Apply the same checks to discovery and creation in
  `image_context.rs`; retain native pinning, storage and command constraints.
- [ ] In the isolated qualification checkout, confirm actual native version
  and help probes; test the installed newer builds using the disposable
  ordinary-session PTY fixture. Codex requires ordered byte and single-turn
  capture; Antigravity requires ordered visual identification and one turn.
  Both require image-only, non-ASCII/spaced paths and denied-read evidence.
  A user-controlled qualification run is required; do not launch another
  coding harness from an active development session.
- [ ] Before activation on main, record the results and update user and harness
  compatibility guidance. Run focused Rust tests, full repository verification,
  documentation checks and the required current-diff review. If qualification
  is unavailable, retain the candidate branch without production activation.

## Review

Dependencies 3 (installed CLI and authenticated disposable fixture); blast
radius 2 (image starts only); state change 1 (no format changes); rollback
1 (revert policy); uncertainty 4 (actual newer native PTY delivery not yet
verified). Total 11. Shared discovery/creation policy and explicit probe
bounds address inconsistent or incomplete evidence; the gate on main prevents
unqualified delivery from shipping. No new data ownership or persistence.
Disposition: Ready for candidate implementation and offline verification;
activation depends on native evidence and required review.


## Candidate evidence (Windows x64, 2026-12-05)

- Original regression: the exact 1.5.20 predicate rejected installed agy
  1.5.23. After the candidate change, the focused `image_` Rust test filter
  passed 38 tests (6 opt-in helpers ignored, zero failures).
- The four ignored `qualify_windows` checks passed: installed native
  capability resolution for both tools, publication rollback, and refusal at
  Start after a disposable executable copy was replaced. The final installed
  versions were Codex 0.174.0 and agy 1.5.25 (agy upgraded during this task).
  These tests only probe version/help or reject creation before launch.
- Native process rejection checks covered failed exit, timeout, stdout and
  stderr overflow. Strict grammar tests covered older/prerelease/malformed
  versions and missing or split help evidence. Existing storage and
  executable-pinning tests passed.
- The production sidecar build, `cargo fmt --check`, `git diff --check`,
  documentation checks (2,798 tests in the main documentation suite) and
  documentation build passed. The full verifier stopped
  at its prerequisite: required Node 22, installed Node 24.22.3. The public
  user guidance deliberately still describes the qualified main behavior,
  because the candidate has not passed live image delivery. No existing
  session, installed tool, permissions, or global tooling was modified.
- Pending: live disposable PTY and Codex byte-identical Responses capture,
  current-diff review gate, full verifier/CI, and source-guidance updates.
  Do not merge or claim production image compatibility until these are met.
