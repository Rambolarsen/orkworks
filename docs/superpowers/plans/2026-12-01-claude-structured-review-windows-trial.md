---
type: Qualification Plan
title: Windows loopback trial for structured Claude review
description: Proposed pinned Windows x64 native trial with synthetic input, local scripted responses and bounded saved-result verification.
tags: [orkworks, claude, review, qualification, windows]
status: draft
workflow_status: proposed-for-scoped-owner-review
---

# Windows loopback trial for structured Claude review

[#2570](https://github.com/Rambolarsen/orkworks/issues/2570) tracks the
[structured review design](../specs/2026-12-01-claude-structured-review-design.md).
When asked to approve that design as the basis for planning, the owner replied
“keep going.” This plan interprets the reply as approval to draft the trial.
The objective is to prove that the actual native runtime can bind one approved
snapshot to one specific foreground child invocation and recover that
invocation’s original report after exit. A scripted local provider supplies
responses. The trial measures transport and evidence, with review quality
and hosted provider behavior outside its scope.

## Candidate and start conditions

- Pin one disposable Windows Server 2022 x64 guest, the exact guest build and
  Node 22 binary. Stage the reviewed runner, fixture scripts and locked
  dependencies before isolating the guest. Use a clean account, scratch
  OrkWorks workspace, two synthetic worktrees and a private Claude profile.
- Pin the published `@anthropic-ai/claude-agent-sdk@0.3.332` and
  [its matching native release](https://github.com/anthropics/claude-agent-sdk-typescript/releases/tag/v0.3.332).
  SDK archive SHA-512 in base64 is
  `N0ejnrTLMNJYXkvhdmLEy8QSfjym2ljJCkUBCrLKesYNGgqooi8zHDHawNsi+An6zav/ImPnpi27sbRsRjfcOw==`.
  Windows x64 package SHA-512 is
  `UgAe9yBXZJU3km8SY2/jRetE16HpPtWhEcfmQscS4PQFwqGvKHbpUjIZ6J917gAKA8jpJ2PRtDNpDHvCcgrOqg==`.
  The package member `package/claude.exe` has SHA-256
  `e6652f9170a07df45f1db3e0520f1df0f7b385181ff74f70f49398a67b5fd320`. Verify the staged archives
  and hash the executable at its explicit launch path. Never resolve an ambient
  `claude` installation. [Native SDK distribution](https://code.claude.com/docs/en/agent-sdk/typescript#installation)
- Use one owned CLI process per attempt, launched through the SDK on stdio.
  Configure a fixed Anthropic-compatible loopback fixture at
  `127.0.0.1` using `ANTHROPIC_BASE_URL` and a fixture-only credential.
  Disable external networking at the guest boundary and independently prove
  loopback works and external connections fail before launch. Use an explicit
  environment, no real credentials, no inherited settings or hooks, no
  workspace tools beyond the single foreground Agent needed for the case,
  and no arbitrary I/O capability in the reviewer. Verify effective
  settings with a harmless substitute. Verify the pinned route can disable
  automatic request retries for the disconnect case before admitting it. [Claude gateway configuration](https://code.claude.com/docs/en/llm-gateway)
- The launcher owns the process tree through Windows Job Object evidence.
  Exercise launch, cancellation and cleanup with a harmless child and
  descendant before approval. Keep the guest isolated through cleanup. A
  failed prerequisite blocks native launch. [Windows ownership fixture](https://github.com/Rambolarsen/orkworks/tree/4e563c35/crates/process-ownership-fixture)

## Cases and evidence

The preflight scripts must distinguish parent and child provider requests
using independently observed native evidence. Use an isolated native session,
the exact approved user UUID, the parent Agent tool-use and result IDs, the
child identity, and a unique output boundary. A deliberately authored
provider echo, arrival order or prompt similarity cannot identify a child
request. If the observed native source cannot establish that association,
stop and record unavailable. Compute the digest of the complete decoded
UTF-8 plan block inside the independently identified child request in memory.
Compare it with the sidecar fixture approval digest. Include Unicode and
CRLF and document any reversible representation changes.

| Native attempt | Expected evidence |
| --- | --- |
| Approve revision A and finish | Exact native prompt, complete child input A, successful parent tool result and one original child report. |
| Approve identical revision A again | Separate request, native parent and child provenance. Neither report can be attached to the other request. |
| Approve revision B at the same path, then edit the source after admission | The child receives only the approved B snapshot. The saved report stays labeled B. |
| Supply a wrong or incomplete child snapshot through the fixture | The verifier records unavailable even if the tool reports success. |
| Cancel while the fixture holds the child response | Cancel fences publication. Releasing the response cannot publish. The launcher verifies exit and process-tree cleanup. |
| End the provider connection before a successful result | No report, retry or implicit launch. An unresolved native outcome remains unavailable. |

For each claimed success, close the CLI and observer, then cold-read the
exact original output from the authorized saved-data scope. Compare original
output identity and digest from the live receipt without using its excerpt
as the saved-read source. Exercise a matching linked-worktree decoy and the
saved-read fixture’s wrong, duplicate and overwritten invocation cases
offline. Cover changed archive bytes, wrong or merged UUIDs, reordered
results and stale cancel acknowledgments offline before launch.

## Limits and approval

Request one batch of at most six native launches. Allow up to 45 seconds
from each launch to verification or cancellation, followed by at most
15 seconds for cleanup, within an eight-minute batch deadline. Allow at
most eight loopback model-shaped requests per attempt with a 256 KiB limit
per request and response. Use synthetic plan blocks no larger than 8 KiB
and retain at most a 2 KiB verified excerpt per success. Allow zero hosted
requests, no reruns and no fallback launch. A mismatch in the pinned
inputs, an unexpected destination, excess, loss of ownership or unsettled
cleanup stops the batch. Record cases left unrun.

Keep only local case aliases, verified identities or non-secret references,
digests, findings excerpts and verdicts. Remove synthetic saved data and
scratch files after verification and keep the redacted receipt locally for
at most seven days. The trial operator verifies process-tree cleanup and then discards the
disposable guest. The run packet must pin the exact
fixture/program revisions, guest, launcher and operator and record passing
offline controls before an execution decision.

**Disposition — Investigate.** Dependencies **5** because the native runtime
must supply identity across separate sidecar, SDK and saved-data owners.
Blast radius **1**, state changes **2**, and reversibility **1** apply only
with the verified disposable guest and owned launcher. Uncertainty **5**
remains for native child attribution and stable recovery. The source pin is
ready. The trial assessment remains incomplete until the fixture, guest
isolation and process-tree cleanup evidence are available.
