---
name: diagnosing-harness-upgrades
description: Use when a coding tool upgrade, rollback, path change or version mismatch may have broken OrkWorks launch, hooks, resume, model discovery, Peon or Taskmaster authorization.
---

# Diagnose a harness upgrade

## Locate the first difference

1. Identify the failing operation and last successful time. Separate an OrkWorks-initiated provider call from the user's interactive tool. Determine whether dispatch was blocked before launch, launch failed, or an expected result never arrived. Use bounded diagnostic fields. Keep credentials, prompts, raw terminal output and private paths out of reports.
2. Compare the app's **actual** launch definition and environment with the shell. Record command override, invocation path, symlink or shim target, package source and version for both known-good and failing runs when available. On macOS/Linux inspect symlinks and versioned install directories. On Windows distinguish a registered package, executable, alias and script wrapper. Preserve invocation spelling when testing a dispatcher. An unchanged shell lookup can point to a new target. If the desktop route is unknown, label shell results provisional.
3. Check the affected contract in the repository and the installed version's supported behavior. Use the versioned official release notes when needed. Version output alone proves neither capability nor trust. Compare the smallest relevant evidence:

| Symptom | Check |
| --- | --- |
| Saved permission, silent observation | Compare current disclosure status for the exact workspace identity and purpose. Check model, effort, endpoint, arguments, transport and scope under `specs/gdpr-provider-controls.md`. Separate local tracking from inference. |
| Missing hook or failed resume | Compare effective registration, event name, payload shape, delivery, session identity and parser against `docs/agents/harness-integration-contracts.md`. Preserve native session ownership. |
| Model list or launch changed | Compare configured and applied selection, supported flags, stdin vs argument transport, output format and exit status. Distinguish a CLI incompatibility from account availability. |

## Prove and recover

Use disposable fixtures or sanitized event replay. Change one input at a time.
For a stable launcher that switches from version A to B, hold workspace,
model and arguments constant and move only the fixture symlink. Check the
expected status before and after, a same-version replacement, a missing target,
and a rollback. For a hook, replay old and new payloads plus an unrelated
session and verify the resulting state, including no false success.

Prefer capability evidence over a global version cutoff. Follow current
approval policy even for signed updates. If an exact binding changed, direct
the owner to review only affected purposes in Model providers. Never rewrite
the grant store or trust a command name to suppress prompts. A change to
what survives upgrades needs its own approved trust design and negative tests.
Report the first proven difference, a reversible recovery and what remains
unverified. Do not launch a live coding session to test a hypothesis.
