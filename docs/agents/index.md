# Agent Knowledge Bundle

Durable agent-facing project knowledge is organized into the concepts below.
Start with the context relevant to the task, then follow related links as
needed. This index is a routing map; do not load the entire bundle for every task.

## Project and product context

- [Project context](project-context.md) — Product identity, repository state,
  CI routing, package management, and optional containerized development.
- [Product boundaries](product-boundaries.md) — Product scope, terminology,
  non-goals, and load-bearing user-experience constraints.
- [Runtime contracts](runtime-contracts.md) — Scoped implementation constraints,
  metadata paths, and explicit runtime approval gates.
- [Architecture](architecture.md) — Electron, React, Rust sidecar, API, and
  runtime architecture reference.
- [Runtime state machines](runtime-state-machines.md) — State transitions and
  regression evidence across the desktop and sidecar.
- [Domain entities](domain-entities.md) — The session state model and its
  core domain concepts.

## Development and agent operations

- [Documentation format](documentation-format.md) — OKF 0.3 authoring rules
  and automated checks for all documentation under `docs/`.

- [Development workflow](development-workflow.md) — Issue, planning,
  documentation, decision, and maintenance workflow reference.
- [Release signing](release-signing.md) — Signing, notarization, and release-secret setup.
- [Taskmaster knowledge publication](taskmaster-knowledge-publication.md) — Signed knowledge promotion, paired starter trust, artifact identities and offline recovery.
- [Site maintenance](site-maintenance.md) — Public-site content, generated facts,
  publishing, and scheduled documentation proposals.
- [Local SonarQube analysis](local-sonarqube.md) — Free local complexity measurements, snapshot scans and simplification workflow.
- [APM and agent plugins](apm.md) — APM-managed dependencies, generated
  assets, and agent-plugin operations.
- [Subagent model policy](subagent-model-policy.md) — Default model tier and
  escalation guidance for delegated work.

## Harnesses and integrations

- [Harness integration contracts](harness-integration-contracts.md) — Evidence
  and constraints for coding-tool integrations and signals.
- [Harness instruction coverage](harness-instruction-coverage.md) — How each
  supported harness receives repository and scoped instructions.

## Troubleshooting

- [Claude hook troubleshooting](claude-hook-troubleshooting.md) — Identifying
  the effective hook owner and stage behind silent Claude Code hook failures.
- [Codex API troubleshooting](codex-api-troubleshooting.md) — Safe diagnostics
  for generic Codex API failures.
- [Peon timeout troubleshooting](peon-timeout-troubleshooting.md) — Recovery
  and diagnostics for Peon provider timeouts.
- [Peon model detection troubleshooting](peon-model-detection-troubleshooting.md) —
  Interpreting Peon model-detection and capacity/cap observations and
  separating self-referential noise from real defects.
- [Serena MCP startup troubleshooting](serena-mcp-startup-troubleshooting.md) —
  Diagnosing MCP startup failures caused by Serena and restoring a healthy
  `.serena/project.yml`.

- [Isolated headless replay](headless-replay.md) — Fixed container fixture, qualification, ownership and cleanup evidence.

- [Session CPU diagnostics](session-cpu-diagnostics.md) — Bounded macOS CPU measurements and profile interpretation.
