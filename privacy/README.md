# Reviewing processing changes

[Open the source register](processing-register.json). This sanitized baseline
uses [#2172](https://github.com/Rambolarsen/orkworks/issues/2172), the
[initial inventory](https://github.com/Rambolarsen/orkworks/issues/2172#issuecomment-7229208946)
and the linked repository evidence. It covers source at b561dede, including
dormant paths and proposed operations identified in the trigger field.
No entry qualifies an installer, approves a vendor or establishes a legal basis.

Use the [recipient assessment](recipient-assessment.md) to identify vendor
terms, subprocessor notice deadlines and outstanding deployment evidence
for each external route. Act on notices when received, even between scheduled
reviews.

See [privacy operations and incident response](operations.md) for role
assignments, breach decisions, tabletop results and publication checks.
The [working notice](notice-draft.md) remains a draft pending those checks.

See the [erasure recovery drill](erasure-recovery.md) for what can return
when older files are copied back after Forget.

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

The privacy job compares the merged register with the PR base. Its summary
lists added, edited and removed IDs, including activities linked to changed
recipients, retention policies or review records. For example, changing a
recipient shared by two activities while declaring only one flags the other.
Review undeclared changes and explain any administrative edits. Check remaining
copies before removing an activity. When a declared activity has no register
edit, confirm that its existing entry still covers the new behavior.

The register comparison is advisory. It prints IDs only and warns if the base
register cannot be compared.

Reviewers should trace new reads, storage, logging and transfers through
defaults, error paths, background work and upgrades, even for an unchanged
declaration. The workflow warns on broad code and configuration paths.
It cannot determine whether a declaration is honest, a vendor is suitable
or every new flow has been registered. Branch protection is separate.

### Review new handlers and connections

The same job checks added source lines against the first parent of the PR
merge commit, even if the register is untouched or the declaration names an
existing activity. It flags common Electron IPC and Rust route registrations,
HTTP calls including `fetcher`, `fetchImpl` and `backendFetch`, socket
connections and URL literals in Rust, JavaScript,
TypeScript, Vue and Python files. The summary shows matching line counts
and up to ten repository locations per category. It omits source text and
withholds paths outside a restricted character set.

For each candidate, check what data can enter the handler, where it goes,
who receives it and whether the existing activity covers the new purpose,
defaults and retention. Update the register and declaration where needed.
For example, trace an IPC handler that forwards session text through an
existing model client even when no new URL appears in the diff.

The check is advisory. Local calls, test fixtures,
renames and examples can match. Aliases, generated code, changes to existing
payloads and dynamically selected destinations can escape detection. A clean
run cannot establish that all processing was declared. If source comparison
is unavailable, inspect the diff manually.

## Maintain the inventory

Each activity references a recipient, retention policy and review by stable
ID. Split shared records when the purpose, recipient terms or treatment
diverge. Record the minimum fields required, justification, access and
recovery route. Link a repository Markdown file that describes the flow.
Preserve retired IDs while copies or obligations remain.

Review dates describe the source inventory and its quarterly follow-up. Owner roles are routing suggestions pending confirmation.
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

## Quarterly review

[Quarterly privacy review](https://github.com/Rambolarsen/orkworks/actions/workflows/quarterly-privacy.yml)
runs on March 14, June 14, September 14 and December 14 at 08:17 UTC.
Use **Run workflow** on main after a material change or to recheck a decision.
For a local preview run `python3 -B scripts/privacy_review.py --quarterly`.

Open the run summary for activities grouped by review ID, recipient and
retention policy. A deadline on or before the UTC run date fails the job
after publishing the summary. Invalid inventory entries or future review
dates stop the report. This job runs separately from required PR checks.
A green run only confirms register validity and dates.

The operator compares each group with the deployed services and restricted
records. Verify vendor terms, subprocessors, transfers, retention and rights
handling. Record the decision and unresolved risks privately. Update the
sanitized evidence, `reviewed` and `next` in a PR after completing the review.
Keep unresolved groups due. Arrange earlier reviews separately if deadlines
fall between runs. Check Actions notifications for failures and use the manual
run if a scheduled review was missed.

## Local checks

From the repository root run `python3 -B scripts/privacy_review.py` for
register validation and `python3 -B scripts/privacy_review_test.py` for
regression tests. CI also reads the PR event file and compares the merge
commit with its first parent. No external services are queried by the validator.
