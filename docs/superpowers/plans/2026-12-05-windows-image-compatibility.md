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
- [x] In the isolated qualification checkout, confirm actual native version
  and help probes; test the installed newer builds using the disposable
  ordinary-session PTY fixture. Codex requires ordered byte and single-turn
  capture; Antigravity requires ordered visual identification and one turn.
  Both require image-only, non-ASCII/spaced paths and denied-read evidence.
  The owner explicitly authorized these disposable PTY fixture runs on
  2026-12-05; no additional development harness, permission change or global
  configuration change was made.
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
  at its prerequisite: required Node 22, installed Node 24.22.3. At that checkpoint, public
  guidance deliberately described the qualified main behavior pending live
  image delivery. No existing
  session, installed tool, permissions, or global tooling was modified.
- Pending at this checkpoint: live qualification, current-diff review gate,
  full verifier/CI, and source guidance updates.

## Native delivery qualification (2026-12-05)

Windows 11 build 26300, x64, fixed local NTFS, candidate code commit
`de0e85d1d88f5ea3c72a33124aa8f9941f6bfc63`. Installed native CLI versions:
Codex 0.174.0, Antigravity 1.5.25. Owner explicitly authorized the disposable
authenticated runs. The ordinary OrkWorks PTY fixture used a previously
trusted workspace and separate generated metadata paths containing spaces and
non-ASCII characters. No trust approvals, permissions or global settings
were changed to qualify delivery.

| Case | Codex (GPT-6.2-Sol High) | Antigravity (Gemini 4 Neon High) |
| --- | --- | --- |
| Multiple images and text | Actual answer red, green, blue, orange in order; local Responses capture confirmed two ordered byte-identical PNGs and one image-bearing user message | Actual visual answer in correct order |
| Image-only | Actual single initial prompt completed; answer described red circle but omitted green square. Local Responses capture confirmed one byte-identical PNG and one image-bearing user message. Direct native control with the same PNG, model and prompt reproduced omission. | Actual answer described red circle and green square |
| Denied read | Typed `ImageAttachmentUnavailable` before launch; no PID | Typed `ImageAttachmentUnavailable` before launch; no PID |

The local mechanical control used a separate disposable Codex home, local
loopback Responses endpoint, no Authorization header, and the same existing
workspace trust. Hooks and plugins were disabled in that scratch profile to
avoid executing unapproved hooks. The authenticated runs used the owner's
ordinary settings. For each of two separate image-bearing launches the
endpoint verified the actual request's image count, exact ordered bytes
against the published PNGs identified by native image markers, and the exact
initial prompt appearing once. The CLI's injected environment-context
message and one auxiliary request were not initial user turns. Synthetic
response text only drove completion; it is not live visual evidence.

Captured SHA-256 (same first PNG in both cases):

- PNG 0: `962df75e9af659ec944fd5ab1731ce22a791efff947d893a35aff22ca29d5044`
- PNG 1: `4023e88fb0ee67c3642bfea7fae7b64985ffae15237d77b2b5f3003b421515e2`

The separate authenticated direct `codex exec` control used the same first
PNG (verified hash), default configured provider, GPT-6.2-Sol, and the
identical image-only prompt. It completed a turn and likewise described a
bright red circle on white, claiming no other imagery. Thus the omission is
not specific to OrkWorks delivery. The mechanical and startup requirements
passed; the visual discrepancy is recorded rather than presented as a
passing visual assertion. Antigravity's ordinary PTY fixture passed all
three cases.

The compatibility policy is now qualified for both routes; source guidance
is updated. Published installer availability is not established.

## Verification follow-up

A checksum-verified portable Node 22.23.5 and task-local Python 3 shim
resolved the earlier prerequisite without changing global tools. The full
repository verifier passed prerequisites, Rust format, dependency policy
and Rust build, but the full Windows Rust suite stopped the verifier:
3,419 passed, 126 failed, 54 ignored. No image-context or new image-probe
test failed in that run. Failures included unrelated HTTP hook assertions,
managed-worktree creation errors, and cascaded poisoned test locks. An
isolated rerun reproduced the HTTP permission-hook status mismatch
(400 vs 200) and the managed-worktree creation error; an isolated
assessment-context test passed. The same two persistent failures were then
reproduced against the exact original base image-code files (base `80fc5c63`) with isolated test processes:
HTTP hook 400 vs 200 and Git worktree creation failed with the same errors.
The candidate code was restored byte-for-byte. This establishes representative
baseline failures, not a complete passing local verifier or proof of every
one of the 126 failures.

The rendered desktop image composer fixture passed under Node 22, and the
updated documentation build and repository doc/worktree checks ran. The
README currency warning does not require an edit: no architectural boundary,
milestone, or README claim changed. The draft PR's code head previously
passed its GitHub Rust, Windows custom-inference, documentation and CodeQL
checks. Remaining: current-head CI and completed
`/code-review low` (the separate review-only session needs owner authorization).

After refreshing against main `7d1e1bf4`, the only conflict was the
documentation-plan index. The three image-code files and their complete
diff against main were byte-identical to the qualified code diff
(SHA-256 `790f531a1b7a67d7b166328fff2e6dccea08a66e077327be313e6db07129cd7f`).
The focused Rust image suite (38 passing, six ignored), four installed
pre-launch checks, rendered composer and documentation build all passed
again under the refreshed branch.
