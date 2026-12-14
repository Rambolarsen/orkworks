# Reviewing processing changes

[Open the source register](processing-register.json). This sanitized baseline
uses [#2172](https://github.com/Rambolarsen/orkworks/issues/2172), the
[initial inventory](https://github.com/Rambolarsen/orkworks/issues/2172#issuecomment-7229208946)
and the linked repository evidence. It covers source at b561dede, including
dormant paths and proposed operations identified in the trigger field.
No entry qualifies an installer, approves a vendor or establishes a legal basis.

## On each pull request to main

Include exactly one standalone declaration in the description. For example,

```text
Privacy: unchanged - Moves the heading without changing settings or events.
```

or

```text
Privacy: changed [peon, diagnostics] - Replaces prompt text in error logs with a count.
```

Use lowercase activity IDs. Explain the before and after for changed processing.
Update the register and link synthetic checks, notice impact and the review
decision in the PR. If existing entries already cover the change, explain why.
Maintainers can add declarations to automated PRs. Editing the description
reruns the check. Check the latest description and run before merging.

Reviewers should trace new reads, storage, logging and transfers through
defaults, error paths, background work and upgrades, even for an unchanged
declaration. The workflow warns on broad code and configuration paths.
It cannot determine whether a declaration is honest, a vendor is suitable
or every new flow has been registered. Branch protection is separate.

## Maintain the inventory

Each activity references a recipient, retention policy and review by stable
ID. Split shared records when the purpose, recipient terms or treatment
diverge. Record the minimum fields required, justification, access and
recovery route. Link a repository Markdown file that describes the flow.
Preserve retired IDs while copies or obligations remain.

Review dates describe this source inventory and a proposed quarterly
follow-up. Owner roles are routing suggestions pending confirmation.
Unknown regions, vendor terms, lawful bases, retention and deletion coverage
remain open decisions. Keep personal data, credentials, agreements and
assessment records outside the repository.

Follow [the change review procedure](../specs/gdpr-readiness.md#proposed-procedure-for-reviewing-processing-changes)
on vendor changes even without a PR. Reassess onward recipients, training,
transfers, authorization and exit terms before the effective date.
Record the decision privately and update the sanitized entry. Verify
[local rights procedures](../docs/user/privacy-requests.md) and the
[release matrix](https://github.com/Rambolarsen/orkworks/issues/2171)
separately before activation.

## Local checks

From the repository root run `python3 -B scripts/privacy_review.py` for
register validation and `python3 -B scripts/privacy_review_test.py` for
regression tests. CI also reads the PR event file and compares the merge
commit with its first parent. No external services are queried by the validator.
