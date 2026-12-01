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
