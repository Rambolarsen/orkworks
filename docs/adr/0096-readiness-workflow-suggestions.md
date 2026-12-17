---
type: Architecture Decision
title: Readiness assessment followed by a grounded workflow suggestion
description: Proposed combined action preserving independent score history and workflow recommendation publication.
tags: [orkworks, architecture, taskmaster, readiness]
status: stable
workflow_status: approved
---

# Readiness assessment followed by a grounded workflow suggestion

- Status: accepted; owner approved the concrete design and implementation on 2026-10-27 (active Brain analysis UX superseded on 2026-12-06 by [ADR 0133](0133-simplified-read-only-brain-analysis.md))
- Tracking: [#1091](https://github.com/Rambolarsen/orkworks/issues/1091)
- Concrete design/checks: [readiness suggestions plan](../superpowers/plans/2026-10-26-readiness-suggestions.md)

## Context

A saved 46/100 assessment did not lead to an actionable recommendation.
ADR 0095 intentionally separates scores from workflow recommendations. Preserve
those evidence/storage boundaries while connecting the user-facing workflow.
Low scores can reflect missing evidence or model limitations rather than defects.

## Decision

Add explicit **Assess and suggest**. A sidecar operation saves readiness history,
then seeks one suggestion through the existing workflow assessment under the same
shared analysis lease. The combined four-call ceiling comprises existing two-call
stages; standalone scoring is unchanged. A bounded source-free operation record
supplies child linkage, visible outcomes and recovery without inference replay.

The second stage uses fresh repository evidence. A low score is not a citation and
does not waive deduplication, dismissal, active-card, privacy, current-input or
explicit Fix with AI gates. Keep both existing report formats and recommendation
provenance unchanged. Display evidence limits and model-profile qualification
without silently changing the selected model.

## Consequences and approval

Users can request a score and next step together while retaining independent
history and the established recommendation lifecycle. The combined action may
cost four provider calls and can honestly yield no proposal. It adds a bounded
progress record and lease-transfer seam.

This supersedes ADR 0095 only for the absence of a combined action;
retain its score storage, signed rubric, history and privacy decisions by
reference. Approval establishes the implementation contract, not model quality
or availability in a published installer.

## Partial supersession on 2026-10-30

Accepted [ADR 0100](0100-score-directed-readiness-improvements.md) supplies scored
areas as investigation pointers and budget-feasible readiness preferences. It
supersedes the concrete plan's score-input exclusion only; this ADR's independent
evidence, score/history, authority, call ceiling and recovery decisions remain.
