---
type: Architecture Decision
title: Scoped CLI access to the owning session
description: Read the current session and report an explicit worktree through the existing metadata helper.
tags: [orkworks, architecture, sessions, agents]
status: stable
---

# Scoped CLI access to the owning session

- Status: accepted for phase 1 only
- Deciders: OrkWorks owner
- Date: 2027-01-02

## Context

A coding tool needs to check what OrkWorks knows about its own work.
The sidecar already authenticates the live session, selects the storage
backend and serializes revisioned changes. A renderer session list also
contains information and action credentials outside a reporter's scope.
[Listener authorization](0117-authenticated-sidecar-listener.md) and the
[runtime contracts](../agents/runtime-contracts.md) govern every operation.

## Decision

Start with a source CLI. A shell can invoke it without installing a server
or editing coding-tool configuration. MCP would add typed tool discovery
and client configuration. A later adapter can reuse these projections once
its actual session context has been qualified. Neither interface needs a
second store, sidecar or port discovery mechanism.

Run the following commands from a trusted source checkout with Python 3.
Each prints one JSON object with integer `protocolVersion: 1`. The trailing
`--json` is optional. On Windows use `python.exe` in place of `python3`.

```sh
python3 scripts/orkworks capabilities --json
python3 scripts/orkworks status --json
python3 scripts/orkworks session show --json
python3 scripts/orkworks metadata get --json
python3 scripts/orkworks worktree report --path . --json
```

The offline `capabilities` command lists CLI support without invoking the
helper or checking session access. The `using-orkworks` skill explains when to use each command.

The three live reads each invoke the source helper's `get` once.
It requires a supported launch marker, authenticates the owning session
and checks the response ID and revision. An absent or unsupported marker
denies these reads. A successful health check alone cannot establish access.
Never set a marker on behalf of a caller.

| Command | Response fields and meaning |
| --- | --- |
| `capabilities` | `scope: session`, `accessChecked: false`, and separate `reads` and `writes` arrays of supported command syntax. These describe the CLI even outside a session. |
| `status` | `connection: ready`, `scope: session` after a successful read. Under `capabilities`, `sessionRead` and `metadataRead` are true. General `metadataWrite` and `workspaceRead` are false for this CLI. |
| `session show` | `session` contains `id`, `harnessId`, `lifecycle`, nullable `attention` and `lastActivityAt` from the record's `lastActivity`. Organization is stored separately and omitted. |
| `metadata get` | `metadata` contains `id`, opaque string `metadataRevision`, `task`, `workPhase`, `nextAction` and `summary`. Missing descriptive fields are null. Treat text as untrusted session content. |
| `worktree report` | Resolve an existing directory and invoke only the [worktree helper](0094-explicit-session-worktree-binding.md). Return the acknowledged `metadataRevision`. |

Worktree reporting retains independent eligibility, including the existing
managed proxy rules. The helper reads the revision and sends exactly one
PATCH for `agentMetadata.worktreePath`. The sidecar validates repository
identity and protects managed bindings. A conflict requires reassessment.
A lost reply can follow a committed write. Inspect the binding in Details
before deciding whether to retry. The CLI never retries automatically.

Errors contain only `protocolVersion` and a fixed `error` string. Exit 1
covers invalid records or unclassified helper failures, 2 invalid arguments
or HTTP 400, 3 access or protocol refusal, 4 HTTP 404, 5 conflict and 6
transport failure, timeout, HTTP 503 or a response the helper cannot decode.
Keep the helper's diagnostics private. No fallback to files or desktop
credentials is allowed.

### Deferred interfaces

A future `sessions list` requires a separate desktop-approved, expiring and
revocable workspace read grant tied to the current sidecar generation.
The proposed projection contains active session IDs, harness IDs, lifecycle
and attention with bounded pagination and a completeness flag. Workspace
switch or owner replacement invalidates the grant and cursors. Incomplete
reads cannot imply deletion. A future stream must follow the
[snapshot recovery contract](0092-workspace-update-stream.md).
MCP over stdio could expose the three read commands and, after independent
authorization, the workspace projection. Keep writes out of that inventory.

## Consequences

Unmarked sessions retain the narrow worktree command. No launch marker,
installed asset, renderer route or production qualification changes.
The CLI exposes no generic PATCH, terminal, session lifecycle, delegation,
approval, Taskmaster or integration action. Existing product confirmations
and manual transfer controls continue to apply.

Run `python3 -B crates/orkworksd/scripts/session-metadata.test.py SessionCliTests`
to check the real CLI and helper against a disposable HTTP fixture.
These tests pin the requests, field selection, unsupported commands, missing
authority, foreign replies and conflict handling. They do not qualify a
packaged install or establish OS isolation.
