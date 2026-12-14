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
No release binary includes the fixture verifier or its pins.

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

Expect three passing tests. The native test copies the five pinned files
from each package, validates the product identities and checks exact CLI
and execution server versions. It uses `exec --help` to exercise command
parsing. It does not test a model request, tool execution or the sandbox
inside a real session. The user-supplied fixture directories remain intact.
Remove the disposable input directories after the run.
