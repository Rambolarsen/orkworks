---
type: Design
title: Qualify Copilot SDK for focused plan review
description: Compares the Copilot SDK and CLI on one plan question with checked input, scoped access, and an attributable result.
tags: [orkworks, taskmaster, review, copilot, qualification]
status: draft
---

# Qualify Copilot SDK for focused plan review

**Proposed qualification.** Can a user ask a separate reviewer one question
about a selected plan and see the answer against the version the reviewer read?
Compare the Copilot SDK and CLI on that workflow. The deliverable is a
reproducible comparison and a recommendation on whether the SDK merits an
adapter design. Live model-backed trials require scoped authorization. This
draft records no installed-runtime evidence or production capability.

The proposed workflow sits under
[review handoff #1899](https://github.com/Rambolarsen/orkworks/issues/1899) and
[explicit Start #68](https://github.com/Rambolarsen/orkworks/issues/68).
[The accepted preview binding](2026-11-19-review-handoff-binding-design.md)
owns ordinary plan-review preparation and reference-only Start.
[Session Plan Review](../../../specs/session-plan-review.md) owns the existing
fixed prompt to the selected session. The narrow fixture access explored here
would need its own approved production contract before becoming a consumer.

## User workflow

1. Taskmaster proposes a separate reviewer for one question about one plan.
   The preview shows the source session and anchored plan, the exact question,
   the proposed tool and model, their effective access, and where the question
   and plan content would be sent.
2. The user presses **Start**. The existing admission owner revalidates the
   inspected inputs and reserves one attempt. A material edit before Start
   requires a refreshed preview. Reviewing the proposal has no execution effect.
3. Show the answer and a short list of findings in the existing review context.
   Each finding may link to a section or line in the version actually supplied.
   If the selected plan changes during review, the answer can still belong to
   the earlier version. The user's acceptance remains a separate decision.

Binding the launch to an inspected plan reference establishes what was approved.
Binding the result to an exact reviewed version requires evidence of which bytes
were supplied during execution. The accepted Start-time path validation alone
cannot establish that. If the CLI reports that it read a path and the trial
cannot establish which bytes it received, record the version as **Unconfirmed**.

## Two paths to compare

Use a synthetic, owner-created Markdown plan with a data-format migration.
Version A leaves rollback after the first write unspecified. Version B adds a
specific trigger, an owner, and a rollback procedure. In both paths ask whether
rollback is usable after the first write. Give both paths the same plan,
question and model. If the available runtime/model configurations differ,
record that difference and limit the comparison accordingly. Use a new session
for each attempt so the fixture version and result are attributable.

| Path | What to qualify |
| --- | --- |
| Copilot CLI | Run the scoped review in a disposable fixture workspace. Capture which plan it can access, what its native controls enforce, and how a completion can be correlated to the attempt. Establish plan-byte provenance only when the trial can observe delivery of those bytes. |
| Copilot SDK | Offer one host-defined read operation scoped to the selected version. It takes no path and returns fixture bytes held by the trial. Record the artifact digest at delivery. Exercise native tool selection and permissions with the effective configuration and record any remaining access. Request a structured, request-correlated result. |

Start with one local Windows setup. Record OS, exact CLI/SDK/runtime versions,
model and endpoint, fixture digest, effective configuration, and the relevant
provider and managed-policy conditions. Use synthetic content and avoid
retaining credentials, raw tool output, or unrelated session data in the
evidence. Record observed permissions using the existing
[native role guardrails](2026-11-02-native-role-guardrails-design.md) standard.
The prior [Copilot research #740](https://github.com/Rambolarsen/orkworks/issues/740)
is a partial baseline. The approved scope and allowance for that research ended.

The [Copilot SDK reference](https://github.com/microsoft/copilot-sdk/blob/main/nodejs/README.md)
documents client-defined tools, session permissions, and request-correlated
structured output. Structured output is preview functionality and requires a
compatible runtime, model, and endpoint. It validates shape, while the review
consumer must validate artifact references. A wait timeout leaves runtime work
running until cancellation or completion, so observe runtime settlement
separately from the caller seeing a timeout.

## Qualification cases

Use synthetic event and response fixtures for adverse cases first. If a live
comparison is approved, repeat each applicable behavior on the exact profile and
label each conclusion with the evidence used.

| Case | Expected observation |
| --- | --- |
| Version A then B | A reviewer can identify the missing rollback provision in A and refer to the actual procedure in B. Each result belongs to its own attempt. This small fixture checks the workflow and does not establish general reviewer quality. |
| Read scope | The selected plan is delivered. Unrelated reads, writes, and shell requests exercise the chosen controls. Record any behavior controlled solely by instructions. |
| Plan changes before Start | Admission rejects the old preview and starts zero sessions. Use a fixture for the owning admission contract until the production Start path qualifies. |
| Plan changes after delivery | The finding remains attributable to the bytes actually supplied and appears with the earlier version. Unconfirmed input stays unconfirmed. |
| Malformed result or bad location | Reject malformed output. For a structurally valid finding with an unresolvable location, show it without a plan link. Validate location against the reviewed artifact. |
| Duplicate request, cancel, timeout, or late answer | The attempt owner admits once and rejects results from another attempt. Show whether shutdown was observed. A result arriving after cancellation or timeout cannot become current. |

Use the existing [Taskmaster review result](../../../specs/taskmaster.md#structured-review-result)
shape for the answer and findings. Treat the SDK result as agent output. Session,
attempt and artifact identities come from their owning observations. A lack of
findings does not constitute user acceptance.

## Deliverables and decision

- [ ] Record the fixture inputs, versions and effective profiles for both paths.
- [ ] Run the synthetic cases and identify which claims require installed-runtime
  evidence. If authorized, run the finite local comparison and report the
  supported, unsupported, or unverified cases.
- [ ] Compare artifact scope, result attribution and cancellation. Recommend
  the SDK for a later adapter design only if it produces a material improvement
  over the CLI on one of those dimensions and the required cases pass on the
  selected profile.

Disposition is **ready for specification review**. Production permission
mapping, data dispatch, artifact custody, launch admission, and result
publication are separate contracts. Keep the AHP observer work independent of
this comparison.
