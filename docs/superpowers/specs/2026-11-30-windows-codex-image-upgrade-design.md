---
type: Design Proposal
title: Windows Codex image attachment compatibility
description: Proposed version admission and native delivery evidence for Windows x64 Codex upgrades.
tags: [orkworks, windows, codex, image-context]
status: draft
workflow_status: accepted
---

# Windows Codex image attachment compatibility

## Scope

[#2375](https://github.com/Rambolarsen/orkworks/issues/2375) addresses the New session composer losing image attachments after a Codex upgrade. The current Windows x64 route admits native Codex 0.172.0 on fixed local NTFS storage. The sidecar rejects other versions before checking for the image option. The decision below was approved by the owner on 2026-12-05 under the [image-context spec](../../../specs/session-image-context.md#coding-tool-delivery) and [ADR 0089](../../adr/0089-new-session-image-context.md). Production admission remains at 0.172.0 until native qualification and activation.

## Approved compatibility rule

Use 0.172.0 as the Windows x64 floor. Continue admitting that release when its current executable and storage checks pass. After demonstrating the delivery contract on a newer stable release, admit stable versions at or above the floor when the same installed native executable passes all of these checks:

1. Resolve and pin the native executable with the existing Windows image route. Keep the fixed local NTFS metadata storage requirement. Require the selected program's canonical path to be an eligible native `.exe`. Refuse selected shell and package-manager script shims. Qualification uses the official native build. Runtime continues to trust the configured executable within the existing custody checks. The file extension, handles, and probe output do not authenticate a publisher or distinguish an arbitrary forwarding PE executable.
2. Require successful bounded `--version` and `--help` probes on the pinned executable, with the existing three-second deadline and 64 KiB per-stream bounds. For the Windows image route, reject output overflow before interpreting either probe. Accept one complete `codex-cli MAJOR.MINOR.PATCH` banner on either stream after trimming surrounding whitespace, with only whitespace on the other stream. Each component is a decimal ASCII integer that fits in an unsigned 64-bit value. A component may start with zero only when the component is zero. Reject banners split across streams, extra tokens, old versions, prerelease and build suffixes, timeouts, and probe failures. Apply the existing `--image <FILE>...` option match to a complete help line within one stream.
3. Apply the same decision in capability discovery and at Start. Start resolves and checks the executable again and retains its verified handles through PTY launch. If an upgrade changes eligibility between those requests, return the existing visible unsupported-image error for a launch with attachments. Keep the draft available for retry.

The Windows banner requires a Codex-specific check. The generic detector also accepts two-part versions and searches for a numeric token in surrounding text. Keep the existing macOS arm64 compatibility policy.

This proposal qualifies the interface rather than adding every release to an allowlist. A newer release can advertise the same flag and still change how it reads images. Native qualification is required before the rule first widens admission. Read and startup failures remain visible after activation. Keep the option to restore exact 0.172.0 admission by reverting the policy change. Retain existing bundles and cleanup on rollback.

## Native qualification

Use an owner-controlled Windows x64 checkout and the existing [disposable qualification fixture](../plans/2026-11-26-windows-codex-image-storage.md#running-the-disposable-windows-fixture). Test a stable native Codex build newer than 0.172.0 with the proposed rule in the qualification checkout. Keep the production rule on `main` until the evidence is reviewed. On 2026-11-30, [OpenAI's latest stable release](https://github.com/openai/codex/releases/tag/rust-v0.172.0) was still 0.172.0, and newer listed versions were prereleases. A newer stable candidate is pending.

| Scenario | Required result |
| --- | --- |
| Two distinct images and a text prompt | An ordinary OrkWorks PTY start sends both original image byte sequences in selection order and the text in one initial user turn. No second submission through the PTY. |
| Image-only start | An ordinary OrkWorks PTY start sends the original image bytes in one initial user turn with the existing default description prompt. |
| Unreadable attachment before preflight | An exclusive read lock yields the existing visible attachment-specific startup error, no Codex session PID, and no text-only fallback. |

Run the cases on fixed local NTFS with spaces and non-ASCII characters in the paths. Use a disposable loopback Responses endpoint to compare ordered image bytes and inspect turn evidence. Keep the loopback byte and turn assertions mandatory. If the existing ignored fixture stops at a visual assertion, separate visual observation from the mechanical assertions in the qualification checkout so both cases produce evidence for the direct comparison. Record the exact Codex version, Windows build and architecture, OrkWorks commit, provider and model used, and outcome for each case. Require both readable cases to start and complete one initial turn in the owner-approved disposable authenticated session. Record the visual answers separately. The prior qualification observed identical client bytes and a color discrepancy that also occurred in a direct Codex launch for the multiple-image case. If a candidate's visual answer differs from the fixture, repeat that case directly using the same executable, images, prompt, provider and model. A matching discrepancy can be recorded separately from delivery. If the discrepancy occurs only through OrkWorks or the direct control cannot be completed, defer activation pending diagnosis and owner review.

## Implementation and release checks

1. Change the Windows predicate in `image_context.rs` and reuse the existing installation, bounded process runner and launch paths. Give the Windows image route strict stream and overflow handling without changing shared detector behavior. Keep the storage and attachment custody, path and executable pinning, prompt ownership, and visible failure behavior. Test acceptance of 0.172.0 and a newer stable banner, as well as old, malformed and suffixed versions, split or truncated output, selected script shims, missing image help and failed probes. Check that the same ineligible executable is refused by discovery and Start. Replace an eligible executable with an ineligible one after discovery and verify Start refuses it. Confirm in the Windows New session composer that a qualified upgrade leaves Attach available, and that rejection at Start shows the existing error with the selected images intact. The current text-only launch path and other platforms keep their existing behavior.
2. Record the native evidence above before enabling the rule in production. Run the focused Windows image and launch tests, the repository verifier and applicable CI and code review. A simulated executable or a macOS test can verify guard behavior but cannot qualify Windows delivery.
3. Record the accepted policy in the image-context spec and ADR, and put the verified source compatibility in the harness contract and user guidance. Distinguish the exact tested versions from compatibility-based admission and source behavior from published installers.

Preparation review covers scope, custody, rollback and evidence. Capability discovery and Start share the existing sidecar route, so this change needs no new API or storage format. The material risk is making a new Windows executable eligible for image-bearing launch. Native qualification and the existing per-launch checks cover that risk before activation. Owner approved the compatibility design for both Codex and Antigravity on 2026-12-05. Native qualification remains pending.

## Accepted Antigravity extension - 2026-12-05

[#2990](https://github.com/Rambolarsen/orkworks/issues/2990) extends the same
Windows x64 compatibility rule to native `agy.exe`, with a stable version
floor of 1.5.20 and a bare MAJOR.MINOR.PATCH banner on exactly one stream.
Require the existing interactive prompt flag match within an individual help
stream. Preserve the executable pin, standard startup arguments, private fixed
local NTFS store, command-line size bound, ordered image references, single
initial turn and visible denied-read error. Native visual identification on the
newer build is required before activation; no provider/permission change.

Installed executables report Codex 0.174.0 and Antigravity 1.5.23 and advertise
the respective flags. This is probe evidence only, not delivery qualification.
Existing exact-version production admission stays in force on main until
native qualification and review.
