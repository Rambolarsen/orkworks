---
type: Validation Evidence
title: Structured Claude review offline preflight
description: Synthetic loopback and evidence refusal checks, plus Windows cleanup observations from the existing harmless process-ownership suite.
tags: [orkworks, claude, review, qualification, windows]
status: stable
---

# Structured Claude review offline preflight

This packet covers the harmless preparation for [#2570](https://github.com/Rambolarsen/orkworks/issues/2570)
and the [Windows trial plan](../../../superpowers/plans/2026-12-01-claude-structured-review-windows-trial.md).
It starts a bounded Anthropic-style HTTP peer on IPv4 loopback, a harmless
Node client and no Claude process. The peer returns scripted tool and report
frames. The verifier receives independently supplied synthetic approval,
live, saved and lifecycle observations. The peer does not assign native child
identity. Its request ID and completed response provide only one corroborating
fact.

From the repository root, use Node 22 and run:

```sh
node --test docs/validation/fixtures/claude-native-plan-review/preflight.test.mjs
```

The fixture checks exact Unicode and CRLF input, refusal of an additional text
slot, bounded routes and request bodies, disconnect, and a canceled response
that cannot subsequently corroborate a report. The synthetic verifier refuses
wrong or merged approval IDs, results reordered before their matching call,
wrong-worktree and competing saved rows, changed output, stale cancellation
and unsettled cleanup. Artifact pin checks use harmless byte files. Results
show only `synthetic-complete` or `unavailable`.

The [hosted Windows x64 run](https://github.com/Rambolarsen/orkworks/actions/runs/46614126740)
also ran the existing process-ownership fixture unchanged. Seven library
checks and twelve Job Object tests passed with harmless targets. These
checks exercise owner membership, cancellation and independent exit
observation. They qualify only the substitute behavior on that runner.

Before requesting native execution, verify external egress denial in the
selected disposable guest and connect the exact SDK launcher to an
independently verified ownership and cleanup route. Prove which native
evidence binds the child context to a loopback request and which saved
evidence recovers the original output. The offline tests intentionally
supply those observations. This packet consumes no native attempt and authorizes
no Claude launch, model request, hosted provider or change to product behavior.
