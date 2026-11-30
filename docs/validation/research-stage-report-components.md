---
type: Validation Evidence
title: Offline research reports across stage cancellation
description: Four decoded witnesses for first and corrected research reports on either side of an explicit stage continuation.
tags: [orkworks, research, reports, cancellation, continuation, validation]
status: draft
workflow_status: finite-stage-report-components-only
---

# Offline research reports across stage cancellation

Tracking [#1689](https://github.com/Rambolarsen/orkworks/issues/1689) and
[#1089](https://github.com/Rambolarsen/orkworks/issues/1089). The
[scoped acceptance](../superpowers/specs/2026-11-16-research-stage-report-design.md#scoped-acceptance-for-offline-components)
covers these four decoded alternatives. Gate 2 remains **Investigate**.

| Report | Order after cancellation | Result of explicit continuation |
| --- | --- | --- |
| First | Report, then Continue | Assessing with the new input |
| Correction | Report, then Continue | Blocked with the corrected input |
| First | Continue, then report | Assessing, with a later input revision |
| Correction | Continue, then report | Blocked, with a later input revision |

Each alternative starts from the retained approved research prefix. The original
cancellation captures the active plan, current input and child ownership. The
cancelled plan remains in history with its grant revoked, and the original
reservation and child runtime still identify the collecting task. Cancellation
does not advance collection or expectation versions. The report advances these
versions, the input revision and the run version once. It preserves the copied
parent assessment and the entire lifecycle selector, including its row origin.
Continuation uses the current input and shown context, retains the exact
historical cancellation reference and clears only the stage gate and pointer.

The tests check both stale capture orderings, unavailable parent, unresolved
clarification, the live rather than frozen task version, and exact original
report, cancellation and continuation outcomes. Separate mutation tests exercise
source, producer, history and version bounds. The Python generator and JS
validator independently check the retained byte measurements.

| Alternative | Report charge bytes | Report wrapper bytes |
| --- | ---: | ---: |
| First before | 9,341 | 10,547 |
| Correction before | 9,580 | 10,786 |
| First after | 9,323 | 10,535 |
| Correction after | 9,560 | 10,772 |

Report totals cover six represented rows, including the report head, receipt,
input, run, collection and expectation. Lifecycle measurements cover each original
decision record, including embedded source snapshots. Charges omit the outer
commit and the duplicated receipt commit. These are partial logical byte
measurements. Actual authorization and native disposition, complete source and
consumer membership, original history and proof, physical storage and complete
command accounting remain open.

From the repository root, run:

```bash
python3 docs/validation/generate-research-stage-report.py --output /tmp/research-stage-report-components.json
cmp /tmp/research-stage-report-components.json docs/validation/research-stage-report-components.json
node --test docs/validation/research-stage-report-components.test.mjs
```
