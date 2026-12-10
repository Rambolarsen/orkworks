---
type: Validation Evidence
title: Read-only Agent Host observation source qualification
description: Source and synthetic fixture evidence for a workspace-bound, read-only Agent Host session observer.
tags: [orkworks, copilot, agent-host-protocol, qualification]
status: draft
---

# Read-only Agent Host observation source qualification

Issue [#2495](https://github.com/Rambolarsen/orkworks/issues/2495) asks whether a local VS Code Agent Host can supply current, workspace-bound Copilot attention without controlling a session. This receipt covers protocol source and a synthetic observer fixture. It does not qualify an installed host or activate an OrkWorks integration.

## Candidate and source boundary

| Item | Recorded value | Limit |
| --- | --- | --- |
| Preparation host | Windows x64, build 26300 | This is the preparation host, not a designated disposable native runner. |
| Installed candidate | VS Code 1.145.2, commit `c4453f8ea430795f941c1b2ff6c9321135a74a02`, reported by `code --version` | No Agent Host process was started. The build's negotiated AHP revision and Copilot adapter behavior are unknown. |
| Protocol source snapshot | [`microsoft/agent-host-protocol` `5c4fd945574cb980b34579400ad94d2edfacf9d7`](https://github.com/microsoft/agent-host-protocol/tree/5c4fd945574cb980b34579400ad94d2edfacf9d7), read on 2026-12-01 | The published reference pages are living documentation; this source pin does not prove the installed VS Code build implements every documented field. |
| Endpoint and credential | VS Code documents a localhost standalone host protected by a connection token. | No endpoint or token was obtained. Its effective permission scope is unverified; token possession must not be treated as read-only authority. |

The [AHP root channel](https://microsoft.github.io/agent-host-protocol/reference/root.html) exposes a paginated `listSessions` catalogue and ephemeral `root/sessionAdded`, `root/sessionRemoved`, and `root/sessionSummaryChanged` notifications. The [session reference](https://microsoft.github.io/agent-host-protocol/reference/session.html) defines `SessionSummary.resource`, `provider`, `status`, and optional `workingDirectories`; `InProgress` is bit 3 and `InputNeeded` is bits 3 and 4 together. The summary can establish a generic **Needs You** state, not the reason for the wait. The [subscription contract](https://github.com/microsoft/agent-host-protocol/blob/5c4fd945574cb980b34579400ad94d2edfacf9d7/docs/specification/subscriptions.md) allows a root subscription in `initialize` and states that notifications are not replayed after reconnect. [VS Code's architecture guide](https://code.visualstudio.com/docs/agents/concepts/agent-host) distinguishes Agent Host-backed sessions from older extension-host sessions, so the source contract does not cover every visible VS Code chat.

## Synthetic fixture result

Run `node --test docs/validation/ahp-observation-fixture.test.mjs`. Nine tests passed on the Windows x64 preparation host. The fixture and its assertions live in [the observer model](ahp-observation-fixture.mjs) and [tests](ahp-observation-fixture.test.mjs). The model never opens a WebSocket, obtains a token, launches a host, writes session metadata, or reads chat/terminal content.

| Case | Synthetic result |
| --- | --- |
| Correlation | A host identity plus session URI is the key. One canonical local working directory equal to the selected disposable root is required. Different roots, matching titles, absent or multiple directories, remote `file:` hosts, and non-file URIs do not project. The same URI on another host remains a different key. |
| Attention | Status `8` projects to working; status `24` projects to generic Needs You. A malformed input-needed-only bit does not project. No reason is inferred from the activity text. |
| Reconnect | Disconnect removes live attention. A complete catalogue with no overlapping session notification can restore it. Any relevant notification during pagination leaves the result unavailable because source ordering against a page is unproven; a later clean catalogue shows a resolved or removed wait as clear. A continuing wait does not alert again, while a later observed working-to-wait transition does. Stale generation responses cannot restore old attention. |
| Page/notification race | A buffered `sessionAdded` reporting Needs You cannot overwrite a newer fetched working summary or emit an alert. The fixture keeps this ambiguous overlap unavailable and requires another complete read. |
| Page response ordering | Each page is accepted only for its outstanding `listSessions` request ID, which identifies the requested cursor. A delayed duplicate first-page response cannot complete the second-page request or hide its sessions. |
| Incomplete read | Only a missing `nextCursor` completes the catalogue. An explicitly empty, null, or repeated cursor, or an expired incomplete page sequence, leaves the projection unavailable. Unsupported protocol versions remain unavailable. |

The fixture's outbound trace for the two-page case is limited to these exact method and parameter shapes. Request IDs are synthetic; the connection token is deliberately absent:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"channel":"ahp-root://","protocolVersions":["0.3.0"],"clientId":"synthetic-read-only-observer","initialSubscriptions":["ahp-root://"]}}
{"jsonrpc":"2.0","id":2,"method":"listSessions","params":{"channel":"ahp-root://","limit":50}}
{"jsonrpc":"2.0","id":3,"method":"listSessions","params":{"channel":"ahp-root://","limit":50,"cursor":"page-2"}}
{"jsonrpc":"2.0","method":"unsubscribe","params":{"channel":"ahp-root://"}}
```

The candidate client message allowlist is `initialize`, root `listSessions`, and root `unsubscribe`, plus connection setup and teardown. No `dispatch`, chat/session/terminal command, approval, prompt, or tool message is in the fixture. This is a modeled trace, not a captured native transport trace.

## Decision and next qualification

The documented summary and notification shape supports a **proposed** read-only observer for a verified local workspace. The fixture proves only the conservative projection rules above. A wait that resolves and reopens entirely while disconnected can look identical to one continuing wait in the refreshed summary; suppressing a duplicate alert can therefore miss that new wait. A host may also omit or coalesce fields. These limits must remain visible in any product design.

Before native qualification or a product spec change, freeze a disposable Windows runner and the exact VS Code binary/build, then record the actual standalone endpoint, token permission scope, negotiated AHP revision, Windows `file:` URI/path behavior, Copilot summary values, full pagination, reconnect ordering, and owned-process cleanup. Use two synthetic workspace roots and the read-only allowlist above. Stop if host identity, directory authority, protocol compatibility, or token scope is ambiguous. The issue requires separate approval before starting the real host or adapter. Until that evidence exists, no live attention source, alert producer, or session metadata writer is qualified.

## Pinned source-profile synthetic implementation — 2026-12-10

The owner accepted the [dormant observer design](../superpowers/specs/2026-12-10-dormant-ahp-observation-design.md)
and [ADR 0134](../adr/0134-dormant-agent-host-observation.md). This is separate
from the generic 0.3.0 fixture above. The pinned VS Code 1.145.2 source
[version registry](https://github.com/microsoft/vscode/blob/c4453f8ea430795f941c1b2ff6c9321135a74a02/src/vs/platform/agentHost/common/state/protocol/version/registry.ts#L19-L79)
predicts negotiation of a 1.1.0-only offer; its
[catalogue handler](https://github.com/microsoft/vscode/blob/c4453f8ea430795f941c1b2ff6c9321135a74a02/src/vs/platform/agentHost/node/protocolServerHandler.ts#L2391-L2420)
returns one `{items}` response. Source inspection also confirms the
explicit-provider standard `ahp-session` scheme and the legacy
provider-scheme distinction in `AgentSession` helpers. The synthetic
implementation admits only the standard scheme, not legacy aliases.
Actual installed VS Code 1.149.0 is a different candidate and unqualified.

In `crates/orkworksd/src/harness/ahp_observation.rs` the observer is included
only under `#[cfg(test)]`; the tests feed bytes and a caller-provided
synthetic clock and trusted local drive-URI mapping. Only initialize,
single root list and unsubscribe requests are constructed. No sockets,
discovery, credentials, filesystem opens based on host values, persistence,
alert producer, or ordinary-session integration are present. Source
records allow unrelated metadata fields but discard them; malformed
object shapes, resource IDs, duplicate resource keys, over-limit replies,
stale tickets cannot restore a view; untrusted directories never project
as matching sessions. A root
change retires any pending catalogue request and invalidates the view;
a fresh quiet catalogue restores current levels only.

Run `cargo test --locked --offline --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd harness::ahp_observation::tests`.
Windows x64 Rust 1.100.0 TDD red: 13 expected failures against the stub;
green: 13 passed. Independent static review found sequence-shaped Serde
records and permissive URL escapes; subsequent negative tests reproduced
both (14 passed, 2 failed), then the object-shape guards and strict raw
URI validation passed all 16 tests. Host-only and workspace-only selection
tests also retire earlier replies. The untouched nine-test JavaScript
fixture remains independent generic pagination evidence.

Local full verifier used a checksum-verified Node 22.22.2 executable,
pnpm 12.18.0 and Python 3.14.10 in the owned checkout. Formatting,
route-policy graph and production Rust build passed. The unfiltered Rust
unit suite stopped verification with 3,178 passed, 56 failed, 56 ignored
(3,290 cases). All changes to Rust are under the test-only module gate;
reported failures include existing branch-document/managed-worktree, Git
context and workspace tests, with a native reporter Set-Acl
SeSecurityPrivilege error also observed. Failure attribution beyond
observed diagnostics is unverified. No unrelated assertion, permission,
budget or environment policy was weakened. The known branch-document path
fixture is separately tracked by #3176; its PR #3177 merged after this task's
base. This is not a full-green local verification claim.

Separate Clippy on all crate targets exited zero (existing warnings; no
new observer-module diagnostic), and the pinned Node 22 docs build passed
2,365 included checks; 22 OKF and nine generic AHP checks passed separately.
Desktop type-check exited zero. The unchanged OpenCode reporter suite
passed 57/59 with two context-recipient assertions failing; their cause is
unverified and outside the observer slice. Static low-effort current-code
review found no remaining substantive issue after the red/green fixes.

This establishes synthetic behavior only. No native Agent Host process,
network connection, installed Copilot session, credentials or model call
was used. Actual negotiation, local directory identity, token scope,
native needs-input/reconnect ordering and production integration remain
unverified; #2495 stays open.
