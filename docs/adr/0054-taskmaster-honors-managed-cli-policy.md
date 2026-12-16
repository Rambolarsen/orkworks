---
type: "Architecture Decision"
title: "Taskmaster reuses CLI logins and honors managed policy"
description: "Architecture decision record: Taskmaster reuses CLI logins and honors managed policy."
tags: ["orkworks", "architecture"]
---

# Taskmaster reuses CLI logins and honors managed policy

- Status: accepted (amended on 2026-12-06 by [ADR 0133](0133-simplified-read-only-brain-analysis.md) to permit read-only workspace inspection for Brain analysis while keeping managed CLI policies authoritative and prohibiting writes or coding actions)
- Deciders: repository owner
- Date: 2026-09-10

## Context

The owner requires existing CLI authentication, not separate API credentials.
The initial ADR 0053 interpretation required isolation from every hook and
instruction source. Installed CLIs deliberately preserve administrator-managed
policy despite ordinary safe-mode or ignore-user-config switches. The owner
explicitly chose to honor those policies rather than bypass or reject them.

## Decision

Supersede ADR 0053's absolute CLI isolation requirement. Its signed knowledge
distribution, independent model selection, budgets, evidence validation, and
explicit action handoff remain the design, as recorded in the
[knowledge specification](../../specs/taskmaster-knowledge.md).

Use fixed recommendation-only CLI profiles with existing authentication and
private temporary working directories. Disable optional tools/integrations where
supported while leaving managed policy authoritative. Do not modify policy
sources, override a policy conflict, copy credentials, or fall back to another
provider. Preserve the explicit model argument and Peon's applied selection.
Version-check supported CLI profiles before sending context; failed or unknown
compatibility checks do not run inference. Custom command wrappers are not
automatically eligible for a builtin profile.

## Consequences

CLI inference can honor required hooks, added instructions, and managed routing.
OrkWorks bounds its own collected context and request; it cannot promise the CLI
has no additional policy-driven effects. Disclose this in Settings and user docs.
Unexpected tool-action output is rejected, but post-run parsing cannot undo CLI
side effects. Taskmaster still requests no coding actions and never automatically
executes generated recommendations. Unsupported transports remain unavailable.

## Amendment - 2026-12-02

The owner approved the [installed-Codex reuse design](../superpowers/specs/2026-12-02-taskmaster-installed-codex-design.md)
for non-inference qualification under [#2769](https://github.com/Rambolarsen/orkworks/issues/2769).
The existing decision stands: reuse authentication and honor managed policy using
the fixed recommendation-only profile. Resolve that profile's native executable
explicitly on Windows, permitting the verified official Store package after a
confirmed existing CLI lookup miss only. Native package/file provenance and
custody, exact profile/model/effort/preference qualification, and captured identity
through dispatch and publication remain required. Detection and version/help
observations do not grant inference authority. No automatic install, PATH edit,
wrapper acceptance or blanket prerelease support; no activation until separately
reviewed qualification. The [knowledge specification](../../specs/taskmaster-knowledge.md)
records the accepted but qualification-pending contract.


### Protected Store package boundary (2026-12-02)

After the approved complete ancestor pin failed at the OS-protected WindowsApps
root, the owner approved the narrow protected-store alternative described in
the [design amendment](../superpowers/specs/2026-12-02-taskmaster-installed-codex-design.md#protected-windows-package-store-amendment-owner-approved-2026-12-02).
Trust only verified current-user Store registration on the OS-managed online
system/default package volume; retain every package-root descendant and exact
signed executable identity, verify actual child before context and revalidate
registration and identity before publication. Do not generalize this to ordinary
paths or alter permissions. Production volume/signer/currentness and functional
qualification gates remain pending; version-only evidence grants no inference.

### Structured-only compatibility (2026-12-02)

The owner approved implementation of the narrower packaged Taskmaster route
after the synthetic trial accepted all seven structured response shapes and
rejected the no-schema exact-text check. The qualified identity and evidence are
recorded in the linked plan. No-schema inference for that candidate is excluded;
ordinary PATH and interactive behavior are unchanged. No runtime activation
until independent platform provenance/custody, dispatch and publication fences
and normal verification/review gates are satisfied. No further model requests
are authorized by the exhausted synthetic trial.
