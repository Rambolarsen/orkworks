---
type: Architecture Decision
title: Version inert readiness assessment prose
description: Keep generated readiness explanations display-only while retaining score, evidence and explicit action checks.
tags: [orkworks, architecture, taskmaster, readiness, security]
status: stable
workflow_status: approved
---

# Version inert readiness assessment prose

- Status: accepted; source delivery and usefulness verification pending.
- Decider: repository owner (approval in the 2026-12-04 conversation).
- Date: 2026-12-04.
- Tracking: [#2905](https://github.com/Rambolarsen/orkworks/issues/2905), related [#2757](https://github.com/Rambolarsen/orkworks/issues/2757).

## Context

The latest owner-started readiness assessment advanced to scoring and failed with
`scoring_invalid_prose`. The exact text is not retained. The legacy classifier has
known false positives; this change does not establish which rule rejected that run.
The separately qualified-for-recommendation-usefulness Brain improvement producer
is not activation-qualified and is outside this decision.

## Decision

Use the existing `InertAdvice` policy (ADR 0115) for new standalone and combined
readiness scoring, identified by prompt v6 and the matching current collector and
versions identity. Retain required nonempty fields, existing character limits,
control/bidi exclusions and completed-verification-claim rejection. Preserve the
strict wire shape, rubric and citation checks, evidence access, unknown ratings,
equal-weight totals, selected model, call budget, persistence and explicit action gates.
Generated readiness prose is untrusted plain display text, never executable or
an instruction source. The prompt and native schema continue to request descriptive
role-based explanations, not instructions or literal commands. The v6 focus context
contains typed identifiers, ratings and signed next-level criteria only: omit the
model-generated transition. Legacy text policies and recommendation handoffs remain
unchanged. Select the new policy only for matching v6 provenance; fail closed on
contradictory identities. Prior v1-v5 history stays readable under its original policy,
not current or comparable to v6. No history migration. An older sidecar may refuse
new records; retain the data and use compatible source rather than rewriting history.

## Consequences

Readiness can retain bounded descriptions that previously failed lexical command
classification, without adding action or evidence authority. The display remains an
estimate, not a verification report. Offline tests establish contract behavior only;
no new live experiment, model qualification, release or production activation is
approved by this decision. This narrowly supersedes ADR 0087's lexical rejection
requirement for v6 readiness only; other assessment producers keep that ADR.
