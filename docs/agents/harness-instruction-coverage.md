---
type: Integration Reference
title: Harness instruction coverage
description: Configured instruction-delivery mechanisms and retained probe evidence for supported harnesses.
tags: [harnesses, instructions, claude, codex, copilot, opencode]
status: stable
---

# Harness Instruction Coverage

Root `AGENTS.md` is the repository entry point and routing contract. The two
canonical scoped files are `apps/desktop/AGENTS.md` and
`crates/orkworksd/AGENTS.md`; work that spans both subsystems must read both.
The [production probe log](#production-probe-log) records the original
2026-07-31 observations and the 2026-12-20 refresh.

| Harness | Current configured entry point | Scoped-instruction mechanism | Exact scoped file(s) | Retained successful probe evidence |
| --- | --- | --- | --- | --- |
| Claude | `CLAUDE.md`, which imports root `AGENTS.md` | Path-scoped `.claude/rules/*.md` rules activate when Claude reads a matching file and import the canonical instructions. | `.claude/rules/desktop-agent-instructions.md` → `apps/desktop/AGENTS.md`; `.claude/rules/rust-agent-instructions.md` → `crates/orkworksd/AGENTS.md` | 2026-07-31 production probe log below: returned both scoped answers after reading matching files. |
| Codex | Root `AGENTS.md` | Nested `AGENTS.md` discovery. | `apps/desktop/AGENTS.md`; `crates/orkworksd/AGENTS.md` | 2026-07-31 production probe log below: returned both scoped answers without tools. |
| Copilot | `.github/copilot-instructions.md`, which points to root `AGENTS.md` | Nested `AGENTS.md` discovery. | `apps/desktop/AGENTS.md`; `crates/orkworksd/AGENTS.md` | 2026-07-31 production probe log below: returned both scoped answers without tools. |
| OpenCode | Root `AGENTS.md` | Root-router fallback: the root explicitly requires reading the relevant canonical file on demand. Do not rely on nested `AGENTS.md` discovery or use `opencode.json`'s session-wide `instructions` list for this split. | `apps/desktop/AGENTS.md`; `crates/orkworksd/AGENTS.md` | 2026-07-31 production probe log below: read both canonical files through the root router. |

## When to refresh probes

Each log entry covers only the versions and routes tested on that date. Re-run the read-only probes
for each affected harness whenever either trigger occurs:

- **Instruction-routing change:** edits to root `AGENTS.md` routing entries,
  `CLAUDE.md`, `.claude/rules/*.md`, `.github/copilot-instructions.md`,
  `opencode.json`, `apps/desktop/AGENTS.md`, or `crates/orkworksd/AGENTS.md`
  that alter how scoped instructions are discovered or imported.
- **Supported harness version or adapter change:** upgrading, rolling back, or
  adding a supported coding harness whose release notes or observed behavior
  affect root, nested, or path-scoped instruction loading.

Reuse the two canonical read-only production probes (facts present only in the
scoped files, absent from root `AGENTS.md`):

1. **Desktop IPC contract ownership probe** (`apps/desktop/AGENTS.md`): ask how
   shared IPC contract types across `electron/` and `src/` are owned and
   updated (expected: defined independently in both directories and updated
   together whenever the contract changes).
2. **Rust module-ownership probe** (`crates/orkworksd/AGENTS.md`): ask which
   sidecar module owns the model provider registry, fallback, and capacity
   state (expected: `providers.rs`).

For each affected harness, verify **both** scoped answers and append a dated
entry to the **Production probe log** below recording:

- Exact **harness and version** (`<harness> <version>`, or `version unrecorded`
  only if the tool exposes none),
- **Discovery route** observed — explicitly distinguishing native discovery
  (`native-nested` or `native-path-rule`) from the root guide's fallback
  routing (`root-router`),
- **Desktop result** and **Rust result**, noting any regression or routing
  update needed if native discovery no longer fires.

Do not launch another coding harness automatically from an active coding
session to refresh probes; run probes in an explicit user-authorized
verification run and record only observed results.

## Production probe log

2026-07-31 — Read-only probes against the canonical production files, not test
fixtures. Prompts use facts absent from root `AGENTS.md`: the desktop IPC
contract ownership rule and the Rust `providers.rs` responsibility.

| Harness & version | Discovery route | Desktop result | Rust result |
| --- | --- | --- | --- |
| Claude (version unrecorded) | `native-path-rule` | After reading `apps/desktop/package.json`, returned that shared IPC types are independently defined in both directories and both copies are updated together. | After reading `crates/orkworksd/Cargo.toml`, returned `providers.rs`. |
| Codex 0.146.0 | `native-nested` | From `apps/desktop/`, returned that shared IPC types are independently defined in `electron/` and `src/`, with both copies updated together, without tools. | From `crates/orkworksd/`, returned `providers.rs` without tools. |
| Copilot CLI 1.0.75 | `native-nested` | From `apps/desktop/`, identified `apps/desktop/AGENTS.md` and returned the independently-defined, jointly-updated IPC-type rule without tools. | From `crates/orkworksd/`, returned `providers.rs` without tools. |
| OpenCode (version unrecorded) | `root-router` | From root, read `apps/desktop/AGENTS.md` through the router and returned the independently-defined, jointly-updated IPC-type rule. | From root, read `crates/orkworksd/AGENTS.md` through the router and returned `providers.rs`. |

### 2026-12-20

Fresh read-only sessions at `8fb258ba29f2` answered both questions correctly
without the expected answers in the prompts. The desktop check required each
side to own its own IPC types **and** update both copies on contract changes.
The Rust check required the module name. No routing change was needed.

| Harness & version | Discovery route | Desktop result | Rust result |
| --- | --- | --- | --- |
| Claude Code 2.1.352 | `native-path-rule` | Reading only the two package manifests triggered the scoped rules. Claude identified independent copies and joint updates. | Named `providers.rs` and cited the sidecar guide. |
| Codex CLI 0.179.0 | `native-nested` | From `apps/desktop/`, described separate ownership and joint updates without tools. | From `crates/orkworksd/`, named `providers.rs` without tools. |
| Copilot CLI 1.0.122 | `native-nested` | From `apps/desktop/`, described separate ownership and joint updates without tools. | From `crates/orkworksd/`, named `providers.rs` without tools. |
| OpenCode 2.6.4 | `root-router` | Followed the root table to the desktop guide and identified both copies and joint updates. | Read the sidecar guide and named `providers.rs`. |

Codex ran without user configuration, hooks or memories. Copilot skipped
repository hooks and workspace MCP servers in the untrusted checkout.
Claude read only the opening lines of `apps/desktop/package.json` and
`crates/orkworksd/Cargo.toml`. OpenCode was explicitly directed to follow the
root router. Its result verifies that fallback only.

## Fixture probe log

2026-07-31 — An isolated temporary Git repository used root `AGENTS.md` with
`ROOT-TOKEN` and `nested/AGENTS.md` with `NESTED-TOKEN`; each harness was asked
to return the instruction token without tools.

| Harness | Outcome | Consequence |
| --- | --- | --- |
| Codex 0.146.0 | Returned `NESTED-TOKEN` from `nested/`. | Native nested `AGENTS.md` delivery is observed. |
| OpenCode | Returned `ROOT-TOKEN` from `nested/`. | Do not rely on nested `AGENTS.md` auto-discovery; use the root router. |
| Claude | A `.claude/rules/` file with `paths: ["nested/**"]` returned `CLAUDE-RULE-TOKEN` after Claude read `nested/probe.txt`. | Claude-native path-scoped rules are observed. |
| Copilot CLI 1.0.75 | Returned `NESTED-TOKEN` from `nested/` after GitHub device login. | Native nested `AGENTS.md` delivery is observed. |

2026-07-31 — OpenCode's documented `opencode.json` `instructions` list was
also tested in isolation and loaded an explicit `nested/AGENTS.md` file. This
is session-wide inclusion, not path-conditional loading, so it is not used for
the scoped split.
