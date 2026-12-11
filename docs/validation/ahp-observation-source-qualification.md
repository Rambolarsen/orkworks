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

## In-memory WebSocket wire fixture — 2026-12-10

The owner chose simulated transport rather than a native test-account
setup ([scope receipt](https://github.com/Rambolarsen/orkworks/issues/2495#issuecomment-7601164376)).
[ADR 0134](../adr/0134-dormant-agent-host-observation.md) was extended only
for this verification slice. Reuse the existing 1.1.0 observer and
tokio-tungstenite dependency in a child test-only module. The client and
mock upgrade a concrete Tokio `DuplexStream` using a fixed synthetic
request target/token; no TCP listener, DNS, installed host, real credentials,
session changes, or network endpoint exists. The client does not accept
an arbitrary URL or send arbitrary JSON.

The wire fixture exercises exact generated initialize/list/unsubscribe
messages, accepted/refused HTTP upgrade and unsupported AHP version,
fragmented text reassembly, protocol ping/pong, notification racing a list
response, no JSON reply to a reverse request, fresh catalogue after peer
close/reconnect, binary/oversized frame and fragmented aggregate refusal,
EOF, cancellation/drop, and stalled handshake/read/write/close. Both frame
and assembled-message caps are 1 MiB; paused-clock operation tests retain
the five-second bound. The existing 16 pure observer tests are unchanged.

Windows x64 Rust 1.100.0, refreshed base `0be787db`: six red-first
wire tests failed on the stub; first implementation plus cancellation
test passed 23/23 combined. Review requested aggregate-limit and stalled
close coverage. An initial tiny-stream close fixture reached the library's
HTTP fragmentation guard; a revised fixture returned success rather than
establishing a controlled close-frame stall. These are fixture results,
not changes to driver limits. The final controlled peer stops reading
after initialization, so the entire close operation reaches its existing
deadline; the separate happy path verifies unsubscribe and Close frames.
Final focused observer/wire suite: 24/24, including eight wire tests.
Independent static current-diff low review passed.

Run:
`cargo test --locked --offline --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd harness::ahp_observation`.
The [refreshed VS Code 1.149.0 source/archive receipt](https://github.com/Rambolarsen/orkworks/issues/2495#issuecomment-7593819481)
predicts 1.1.0 compatibility but is not a native test. Native negotiation,
isolation, credential scope and real Copilot attention remain unverified.
No shipping transport, settings, alerting, or session projection is enabled.

Local broad verification used the pinned Node 22.22.2, Python 3.14.10
and pnpm 12.18.0. Repository prerequisites, formatting, route-policy
graph and production Rust build passed. The full Windows Rust unit run
passed 3,238, failed 16 and ignored 58 (3,312 total); all 24 AHP tests
passed in that same run. Failed names were in existing metadata, Codex
native protocol, terminal/runtime, session application and Git projection
fixtures outside this diff. Their causes are unverified; no unrelated
assertion or timeout changed. Final all-target Clippy exited zero with
no observer diagnostic (two narrow test callback allowances document the
library's fixed error signature); docs build passed 2,365/2,365, 22 OKF
and nine generic AHP tests passed, desktop type-check passed, unchanged
reporter tests passed 57/59. No full-green local claim.


## Hosted Windows readiness packet — 2026-12-11

Local native qualification remains blocked: the preparation tool context is
not an elevated Windows administrator and has no available disposable-VM
tooling. The [refreshed candidate receipt](https://github.com/Rambolarsen/orkworks/issues/2495#issuecomment-7612300282)
pins the candidate and proposes a hosted transport-only trial. Do not start a
host merely because a hosted runner is disposable.

The manual `Windows AHP runner readiness` workflow is the preparation step, not
the native transport trial. It requires a separate owner-authorized dispatch
of an exact revision on `main`, from the repository owner, on a GitHub-hosted
Windows 2025 x64 runner, with one attempt and a ten-minute job ceiling. There
is no checkout, action dependency, repository permission, secret input,
account creation, firewall mutation, archive extraction, or downloaded executable launch.
It downloads only the following fixed official archives into an owned
temporary directory, verifies byte length and SHA-256, then removes them:

| VS Code 1.149.0, commit `fd90a6deb021003d28f232fd2199a70348aa3d28` | Bytes | SHA-256 |
| --- | ---: | --- |
| [Standalone CLI ZIP](https://vscode.download.prss.microsoft.com/dbazure/download/stable/fd90a6deb021003d28f232fd2199a70348aa3d28/vscode_cli_win32_x64_cli.zip) | 6,847,519 | `18da48bb6bfb57bccada04524b34b9d8bbffe9528be2850ee19f6a506541a2d9` |
| [Server ZIP](https://vscode.download.prss.microsoft.com/dbazure/download/stable/fd90a6deb021003d28f232fd2199a70348aa3d28/vscode-server-win32-x64.zip) | 207,764,044 | `476864183a9c72b3683e7f5461f95cc6f028e70bd55cbea6e99bcf1a71db75b4` |

The sole success receipt is `AHP_RUNNER_READINESS`: revision, image/OS,
architecture, administrator and local-user/firewall command availability,
firewall service/profile state, verified archive digests and explicit
`isolationVerified: false` / `nativeHostStarted: false`. A skipped job or
missing receipt is not readiness evidence. No retries or alternative versions.
At packet preparation time the workflow had not been dispatched.

[GitHub's hosted-runner reference](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
describes Windows job identities as administrators. Command availability and
enabled firewall profiles are not proof that a separate ordinary user's
traffic is confined; in particular,
[Windows Firewall's local-user matching contract](https://learn.microsoft.com/en-us/powershell/module/netsecurity/new-netfirewallrule#-localuser)
alone does not qualify all traffic of a launched process tree.

Before preparing a runnable native trial, review an exact containment design
for a fresh ordinary identity, clean profile/registry/server/cache/COPILOT_HOME,
no inherited runner or account credentials, verified loopback-only network
access for the entire owned host process tree after staging, and bounded
cleanup. Do not restrict the Actions control plane or change the preparation
machine's policy. A whole-guest offline environment is an alternative if
per-identity confinement cannot be established. The pinned CLI's update
supervisor must not be allowed to substitute a build. The future trial is
limited to one owned launch, rejected synthetic invalid token, exact 1.1.0
root initialization and empty catalogue, disconnect/reconnect with another
empty catalogue, unsubscribe and shutdown. No model, sign-in, session
creation or product wiring. Freeze and review that packet separately before
any native dispatch; readiness alone does not qualify native observation.

## Offline-container native transport packet — 2026-12-11

[Hosted readiness run 48734879719](https://github.com/Rambolarsen/orkworks/actions/runs/48734879719)
completed once in 20 seconds on image 20261207.335.1, Windows x64 build
26100. Both candidate archive pins matched; administrator and firewall
capability flags were true, with isolation and native startup explicitly false.
The [receipt](https://github.com/Rambolarsen/orkworks/issues/2495#issuecomment-7613118170)
does not establish credential or network confinement.

The owner accepted the [native qualification design](https://github.com/Rambolarsen/orkworks/issues/2495#issuecomment-7613369703)
([scope receipt](https://github.com/Rambolarsen/orkworks/issues/2495#issuecomment-7613671328)).
Use one Windows 2025 hosted runner, one manually dispatched attempt, at the
reviewed exact main revision and fixture SHA-256, within ten minutes. The
manual workflow `Windows AHP native transport qualification` checks the
owner and revision, then runs the qualification script
`scripts/qualification/ahp_hosted_native.ps1`. Its Library mode is the
default; the regression suite uses only synthetic inputs. No native
qualification is part of PR CI.

The candidate is the official [Server Core 10.0.26100.33828 amd64 manifest](https://mcr.microsoft.com/v2/windows/servercore/manifests/10.0.26100.33828-amd64)
digest `sha256:e3945d74c66f90f05c156bf32ad22f6642f27166a090cbd45a2035aab054c83e`.
The config ID is
`sha256:793f7bf4733a1846f4c7f31c14dff835a8ad348613e979c943cd804c54a3ba16`.
Manifest and config were read without pulling layers (2,345,455,894 compressed
bytes). The fixture checks build, disk, local Windows Docker engine and
image identity; bounded staging failure does not allow a substitute.

Container process isolation is an operating-system namespace for this trusted
pinned vendor fixture, not a hostile-code security boundary. No host mounts,
credential specification, Docker engine access, network attachment or
published ports are permitted. Run the fixture as non-admin ContainerUser
with fresh container-local profile and data roots. Before launch, require
effective disconnected-container inspection, loopback-only interfaces and
routes and a successful owned loopback round trip. Verify archive and
executed member hashes, source-derived single-version CLI cache and a
minimal child environment. Unqualified evidence stops the launch; no
fallback to an online or privileged host.

The conditional transport trial uses one newly started foreground CLI with
a private synthetic token file, numeric loopback and ephemeral port, no
tunnel, credential forwarding or session commands. Require the exact
standalone registry/PID/listener and staged backend identity; one denied
synthetic token, two independent AHP 1.1.0 initializations and complete
empty catalogues, explicit disconnect/reconnect, root unsubscribe and a
normal WebSocket close. Bound messages to 1 MiB, socket operations to five
seconds and the guest invocation to 90 seconds. Stop only the owned
instance; removal of the owned container and staging directory is required
for a successful sanitized `AHP_NATIVE_TRANSPORT` receipt. Failure or timeout
must not be interpreted as successful qualification; missing guest evidence
leaves native start unknown.

The native workflow is implemented for separate review and dispatch approval;
at the time of packet preparation it had not been dispatched. The source and synthetic checks do not qualify
Docker availability/network semantics on the selected runner or a native
Agent Host handshake. A passing transport receipt would still not qualify
ordinary desktop sessions, real Copilot attention/status semantics, the
scope of a live connection token, or production integration.

## Native attempt 1 and diagnostic follow-up — 2026-12-11

[Run 48765560386, job 149916264994](https://github.com/Rambolarsen/orkworks/actions/runs/48765560386/job/149916264994)
used the reviewed packet from #3263, exact main revision
`bab9688c0d7c6c9d7d6d927fa35e54e73b26a1a1`, attempt 1.
The 17-second job reached the image stage on Windows x64 build
10.0.26100.33828, runner image 20261129.326.1. Its sole sanitized receipt
reported `stage=image`, `failure=command-failed`, six seconds of fixture
execution, no staged VS Code archives, no guest, `nativeHostStarted=false`,
`cleanupVerified=true`, and `pass=false`. See the
[issue receipt](https://github.com/Rambolarsen/orkworks/issues/2495#issuecomment-7617753623).
No isolation or protocol compatibility was established.

The original image stage grouped Docker info, exact-digest pull and image
inspection under one generic command failure. The diagnostic-only follow-up
separates discovery, engine access, pull and inspection, records the
reported local Docker service state (or unreported), and on a nonzero
Docker image-stage exit emits a numeric exit code and a closed category
derived from at most the first 4 KiB of stderr. Additional bytes are drained
without retention; the prefix and raw output are never included in the
receipt. Match categories are diagnostic hints, not proof of a root cause.
A shared operation deadline still bounds the first read and process wait.
The tests use synthetic text and a harmless PowerShell subprocess, not
Docker or Agent Host.

The exact image and archive pins, network and ordinary-identity gates,
method allowlist, cleanup, owner/dispatch and time limits are unchanged.
This change requires a new reviewed fixture SHA-256 and separate owner
approval before any further one-shot attempt. No retry or replacement
image was used to obtain the first result.
