---
name: adding-harness
description: Use before adding or changing an OrkWorks harness adapter so launch, resume, native session ID capture, hooks, status probes, voice, capacity, tests, and docs are reviewed consistently.
---

# Adding Harnesses

Use this skill before adding a new harness or changing an existing harness adapter.

## Where harness code lives

- `crates/orkworksd/src/harness/definition.rs` — `HarnessDefinition` (launch/resume command templates, capability flags, usage-limit patterns, `labelResetCommands`) and the `harnesses-v2.json` builtin document it parses from `crates/orkworksd/resources/harnesses-v2.json`
- `crates/orkworksd/src/harness/registry.rs` — builtin resolution and persistence of user-defined configs to `~/.orkworks/harnesses.json`
- `crates/orkworksd/src/providers.rs` — Peon inference provider definitions (`builtin_provider_registry()`). This is currently a separate registry: a harness that should also serve as a Peon inference tool needs a matching `ProviderDefinition` here. (A unification that derives providers from `HarnessConfig` is designed but not yet implemented — `docs/superpowers/specs/2026-07-03-harness-registry-unification-design.md`.)
- `crates/orkworksd/src/http/harness_handlers.rs` — harness CRUD endpoints
- `apps/desktop/src/harnessTypes.ts` — renderer-side harness types

## Required Checks

For a new adapter, work through the full list. For a fix, check the affected
behavior and any contracts that depend on it. Keep required safety checks.

1. Confirm the harness is covered by an authoritative OrkWorks spec or create/update the spec first.
2. Record the launch command, required working directory behavior, model argument syntax, and whether OrkWorks must preserve the selected model string exactly.
3. Prefer launching the harness binary directly in `command-template` definitions. Do not wrap it in a login shell (`bash -lc`, `sh -l`): login-shell profile output (nvm/rbenv init, MOTDs) arrives before the harness's first render and, for hookless harnesses, confounds first-turn work-signal inference. OrkWorks tolerates roughly the 2-second startup attention grace of banner output (issue #390), but a direct spawn avoids the class entirely.
4. Verify exact resume support from primary documentation or a local CLI help command. Record the command shape.
5. Verify latest-session fallback semantics. If undocumented, do not invent fallback behavior.
6. Identify native session ID capture sources in reliability order:
   - environment variable
   - hook JSON payload
   - structured JSONL event
   - documented status command
   - deterministic output parser
   - manual entry
   - Peon inference
7. Mark any capture path that types into the harness session or writes harness config as user-approved only.
8. Record provider/model detection behavior and whether Peon is allowed to infer missing fields.
9. Record native voice support. Voice must remain pass-through unless a spec explicitly says otherwise.
10. Record capacity/context/status signals the harness exposes and whether they are documented enough to parse.
11. Record in-session label-reset commands per ADR 0040 (`HarnessDefinition.labelResetCommands`): verify the harness's start-fresh commands against primary documentation or the installed CLI, declare them with cited evidence, or explicitly declare none — an empty declaration must be verified-absent, never unexamined.
12. Changing a harness's `labelResetCommands` (including going from verified-none to declared) invalidates any existing test that pins that harness's declaration state. Search the test suite for premises that assume the harness declares no reset commands (or a specific set) and update them in the same change — PR #432 declared Codex's `["/clear", "/new"]` and silently invalidated the premise of the scope test `declared_reset_is_scoped_to_the_harness_that_declares_it`, requiring a follow-up fix (#448, #450) that a declaration-focused checklist alone did not catch.
13. Add or update tests for launch command rendering, resume strategy selection, session ID capture, label-reset command declarations, and remembered-session UI state.
14. Update `docs/agents/architecture.md`, relevant specs, and ADRs if the adapter adds routes, metadata fields, protocol changes, or new boundaries.
15. For reporter-backed hooks, pass the native event name explicitly in each installed command (`--event` or the platform equivalent) along with any event-specific flags. Do not depend on inferring the event from stdin or payload unless the harness contract guarantees it.
16. Exercise the commands produced by the installer, not only direct reporter calls: fixture both POSIX and PowerShell quoting/argument parsing, including the event and lifecycle source. Cover install, repeated install/reconciliation, exact probe, and uninstall while preserving unrelated configuration. When one hook is expected per declared event, allow one owned entry in each event array and report duplicate owned entries within one event as ambiguous.
17. Keep prompt-event readiness separate from aggregate adapter status when unrelated hooks cannot report prompt state. Test that prompt-hook drift revokes prompt readiness and unrelated event-hook drift does not, where the authoritative contract requires that boundary.

## Output

For a routine fix that preserves the adapter contract, use the existing
contract and test the affected behavior. Skip the adapter note.

For a new adapter or a change to its contract, record the decisions below
in the relevant spec or plan before implementation. Link existing answers
and document only new or changed details. Keep all required approvals.

- harness ID
- adapter ID
- launch command
- exact resume command
- latest fallback behavior
- native session ID capture source
- confidence/source string for capture
- user-approval requirements
- label-reset command declaration (with cited evidence, or verified-none)
- test files to update
