---
type: Architecture Decision
title: Qualify signed Codex upgrades before changing grants
description: Isolate macOS release and launch evidence from provider permissions.
tags: [orkworks, privacy, macos]
---

# Qualify signed Codex upgrades before changing grants

- Status: accepted
- Deciders: Repository owner
- Date: 2026-12-14

## Context

[Issue #3467](https://github.com/Rambolarsen/orkworks/issues/3467) needs
an executable identity that survives a Homebrew symlink change. A single
publisher signs several products. The main executable lacks a bound version
in its Info.plist and one helper rejects the version flag.

## Decision

Follow the [provider controls design](../../specs/gdpr-provider-controls.md#verified-codex-updates-on-macos).
Start with a test-only native qualification in the Rust privacy module.
Use isolated package roots and a disposable launcher. Pin reviewed fixture
bytes from two official releases, validate each product independently,
and probe only private copies through the existing bounded process owner.
Compare numeric versions, retain the accepted image digest and recheck
source and copy identities before and after a synthetic launch. Exercise
the actual CLI parser without providing prompts, credentials or a repository.

## Consequences

Fixture hashes establish evidence for those two packages only. They cannot
authorize an arbitrary future update. Keep production grants exact until
helper provenance and the live launch and publication gates are qualified.
Only the shared verifier is compiled for source integration under [ADR 0148](0148-verified-codex-grants.md). Fixture pins and synthetic turns remain test-only.

## Reproduce on Apple silicon

Use the official `codex-package-aarch64-apple-darwin.tar.gz` assets, without
installing either package. Verify the archive SHA-256 before extracting into
a disposable directory. The two expected values come from the release
asset metadata.

| Release | Archive SHA-256 |
| --- | --- |
| [0.177.3](https://github.com/openai/codex/releases/tag/rust-v0.177.3) | `5cd7fc4752b7f9043fcbbf006ebe3bc733c7171ee5cdbf116fd43df1949b9736` |
| [0.177.4](https://github.com/openai/codex/releases/tag/rust-v0.177.4) | `3bde8796924a26ba7a424aca76c739634bad495517d605b712dbf0a1c565c32c` |

Set `ORKWORKS_CODEX_RELEASE_FIXTURES` to the parent of `0.177.3/` and
`0.177.4/`. Each must contain the original `bin/`, `codex-path/rg` and
`codex-package.json`. Run from the repository root.

```sh
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd privacy_authority::verified_codex -- --include-ignored
```

The installed-package test added by [ADR 0148](0148-verified-codex-grants.md)
also needs an eligible Homebrew install and the public catalog. To run
only the archive fixture, filter to `two_native_releases`. The native test copies the five pinned files
from each package, validates the product identities and checks exact CLI
and execution server versions.

For each release the fixture loads the built-in Peon definition and builds
its arguments with and without explicit model and effort. It also prepares
the Brain invocation shared by both Taskmaster modes using a synthetic
bundle and workspace. It checks that the generated output schema is readable
JSON. It appends `--help` to each command so the real parser sees the flags
without starting a turn. A deliberately unknown option must produce its
specific diagnostic. In a separate `features list` probe, the Brain config
overrides must leave apps, plugins and multi-agent mode disabled.

On both private copies it runs the standalone `codex sandbox`
command with an explicit read-only policy and a disposable working
directory. An unsandboxed control first creates and removes the output file.
Inside the sandbox the shell checks the working directory and resolves
`rg` to the exact private package path before searching a synthetic input.
The same write must fail and leave no output file. A missing search tool,
unexpected stdout or stderr, or changed source or snapshot fails the test.

Run on a Mac that permits the standalone utility to apply its own sandbox.
A nested sandbox that prevents policy installation cannot qualify a release.
The user-supplied fixture directories remain intact. Remove the disposable
input directories after the run.

This evidence covers CLI flag parsing, selected configuration overrides,
search discovery and write denial in the standalone utility. It does not
establish server acceptance of the schema, model-session equivalence,
network isolation, other helper invocation or packaged OrkWorks behavior.
Keep the production gates in the provider controls spec.

## Optional local model simulation

With explicit permission to start the isolated test turns, set
`ORKWORKS_CODEX_LOOPBACK=1` alongside `ORKWORKS_CODEX_RELEASE_FIXTURES`
for the same test command. Leave the loopback setting unset for the
parser and sandbox checks alone.

Each pinned release executes two built-in Peon argument variants and
the shared Brain command in a disposable Git repository. Each invocation
has a fresh temporary home and only synthetic input and credentials.
An outer macOS sandbox restricts network access to the fake Responses
server on one ephemeral loopback port. There is no unsandboxed retry.
The server sends fixed data and never requests a tool call.

Require one request per turn, the expected model and input, the exact
Brain output schema on the wire and the expected text from the real CLI.
Decode Brain JSON events through the production output extractor. This
qualifies the command and response formats. Real account configuration,
the packaged application, grant admission and in-flight publication
still require separate evidence.
