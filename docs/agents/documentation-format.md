---
type: Policy
title: Documentation format
description: OKF 0.3 authoring rules and automated checks for all repository documentation under docs/.
tags: [orkworks, documentation, okf, workflow]
status: stable
---

# Documentation format

All repository-authored Markdown under `docs/` is one Open Knowledge Format
(OKF) 0.3 bundle, rooted at [the documentation index](../index.md). This includes
public guides, agent references, ADRs, validation evidence, implementation plans,
and design history. Dependency files under `node_modules/` and root-level
VitePress tooling and build output under `.vitepress/` (and `.git/`) are outside
the bundle; this repository authoring profile intentionally checks nested
authored directories rather than skipping all dot-prefixed paths. Product
specifications under the repository's `specs/` directory retain their own
authoring contract.

The format is pinned to the [upstream OKF 0.3 specification](https://github.com/open-knowledge-format/open-knowledge-format/blob/527e81aff55992be21507e97004286789126f88c/SPEC.md).
Update this policy, validator and fixtures together when deliberately changing
versions. Upstream changes do not silently change the repository's contract.

## Concept metadata

Every Markdown concept starts with parseable YAML delimited by `---` lines:

```yaml
---
type: Process Guide
title: A useful, specific title
description: One sentence describing what this document helps the reader do.
tags: [orkworks, workflow]
---
```

The repository requires non-empty `type`, `title`, `description`, and a non-empty
list of non-empty string `tags`. OKF itself requires only `type`; the additional
fields are this repository's authoring profile for discovery and routing.
Type names are descriptive, producer-defined strings. VitePress fields such as
`layout`, repository extension fields such as `workflow_status`, and OKF 0.3
namespaced extension keys (`x-<producer>-<name>`) are allowed and preserved.

Optional OKF `status` is `draft`, `stable`, or `deprecated`. Omit it when no
lifecycle judgment has been made; format conversion does not establish review,
completion, freshness, or product availability. Deprecated concepts may also set
`superseded_by` to a local bundle path pointing to the replacement concept: a
leading `/` resolves from the bundle root `docs/`, and a relative path resolves
from the deprecated concept's directory. `superseded_by` is only valid when
`status: deprecated`, must stay inside the bundle, and must resolve to another
existing concept (not itself or a reserved `index.md`/`log.md` file). Put plan
execution and approval states such as `active` or `accepted` in the extension
field `workflow_status`. Retain existing review evidence and authoritative
status in document bodies. Do not invent `generated`, `verified`, source
attribution, or timestamps to populate metadata. Historical design and
implementation plans describe their original scope; their presence does not
establish current product behavior.

## Directory indexes

Every documentation directory has an `index.md` routing map. Link each immediate
concept and child directory with an ordinary relative Markdown list entry and
a short description. Keep concept paths stable and follow links only as needed.
Update the index in the same change that adds, moves, or removes a document.

Only the bundle-root `docs/index.md` has index frontmatter. It must declare
`okf_version: "0.3"` and may include optional OKF 0.3 bundle metadata
(`title`, `description`, `license`) and `x-*` extension keys. Nested indexes
have no frontmatter. `index.md` and `log.md` are reserved names, not concepts.
Optional `log.md` files use date-grouped entries with `## YYYY-MM-DD` headings
and no concept metadata. Existing `README.md` files remain concepts and retain
their paths. The public landing-page concept lives at `docs/home.md`; VitePress
continues to serve it at the site's root URL. Public-site links to
repository-only plans and the ADR template are rendered as GitHub source links;
the source indexes retain portable relative paths.

## Checks and maintenance

```bash
pnpm --dir docs install --frozen-lockfile
pnpm --dir docs docs:check
node --test docs/.vitepress/okf.test.mjs
pnpm --dir docs docs:build
```

The checker scans all documentation, including new files and historical plans.
It fails on malformed or missing metadata, invalid lifecycle states or broken
`superseded_by` paths, invalid or misplaced index frontmatter, invalid log date
headings, missing directory indexes, unindexed documents/directories, and
broken local index links. It permits unknown concept types and extension keys.
This is a repository authoring check, not a general-purpose consumer or a
complete semantic/provenance audit.

Both `docs:build` and `docs:dev` run it before VitePress starts. PR CI runs its
regression tests and builds the docs on every PR; deployment and the scheduled
documentation-audit workflow use the same gated build. VitePress also checks
site links. The informational doc-drift hook remains a separate currency nudge.
New files receive the same checks without a historical allowlist.
