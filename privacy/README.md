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

## GDPR release readiness dashboard

Open the latest [daily review](https://github.com/Rambolarsen/orkworks/actions/workflows/quarterly-privacy.yml)
and read its job summary. Release checks show the same dashboard for their
pinned source. For a standalone snapshot, run this from the repository root
and open the resulting file in a browser.

```sh
python3 -B scripts/privacy_review.py --dashboard > /tmp/orkworks-readiness.html
```

The snapshot works offline. Regenerate it to refresh the date and data.
Use `--quarterly` for the deadline check. The HTML preview stays available
when deadlines are overdue.

- **Review calendar** lists processing reviews, vendor reviews and notice
  responses in UTC order. Each deadline counts once. One supplier can have
  a review and a notice due at the same time.
- **Vendor assessments** counts service scopes. Expand the table to see
  which activities each scope covers. Reviewed status alone grants no approval.
- **Operator and release evidence** tracks the [publication checklist](operations.md#before-publishing).
  In [release-readiness.json](release-readiness.json), leave an item at
  `null` until the owner records evidence. Use only a non-sensitive
  [record ID](#priority-privacy-review). The file is public. Never add
  names, private addresses, contract terms or evidence contents.

The release owner maintains one snapshot. The `scope` record identifies
the exact builds, configurations and exclusions. Clear stale references
when the candidate or operating arrangements change. Verify each reference
privately before making a claim. An open item means no reference is
recorded here and can include work already performed elsewhere.

The PR check validates the checklist and previews edits. Missing or invalid
checklist data is reported separately in scheduled and release jobs.
No evidence count grants permission to publish or changes the deadline check.

## On each pull request to main

Include exactly one standalone declaration in the description. For example,

```text
Privacy: unchanged - Moves the heading without changing settings or events.
```

or

```text
Privacy: changed [peon, diagnostics] - Replaces prompt text in error logs with a count.
```

If the only processing change removes a flow missing from the register,
explain what stopped and cite a test or report added or updated in this PR.

```text
Privacy: removed-unregistered - Stop dictionary downloads that exposed IP addresses to Google | Evidence: apps/desktop/tests/spellcheck.test.mjs
```

Use the exact repository-relative path. CI checks that the file changed and
still exists and is nonempty. Reviewers must verify the evidence, including remaining copies
or transfers. This form cannot accompany a register edit. For a mixed change,
use `changed` with the affected IDs and describe the removal and evidence in
the PR body. Never use the removal form to introduce an unregistered flow.

Use lowercase activity IDs. Explain the before and after for changed processing.
Update the register and link synthetic checks, notice impact and the review
decision in the PR. If existing entries already cover the change, explain why.
Maintainers can add declarations to automated PRs. Editing the description
reruns the declaration check without restarting the macOS and Windows
checkpoints. New commits and changes to the target branch into main run both
checkpoints. Before merging, check the latest declaration and both native
results for the current commit. A skipped job supplies no native evidence.

The privacy job compares the merged register with the PR base. Its summary
lists added, edited and removed IDs, including activities linked to changed
recipients, retention policies or review records. For example, changing a
recipient shared by two activities while declaring only one flags the other.
Review undeclared changes and explain any administrative edits. Check remaining
copies before removing an activity. When a declared activity has no register
edit, confirm that its existing entry still covers the new behavior.

The comparison reports IDs and changed field names. Some edits require a
[decision for the current commit](#priority-privacy-review).

Reviewers should trace new reads, storage, logging and transfers through
defaults, error paths, background work and upgrades, even for an unchanged
declaration. The workflow warns on broad code and configuration paths.
It cannot determine whether a declaration is honest, a vendor is suitable
or every new flow has been registered. Branch protection is separate.

### Assess unchanged processing

If you declare `unchanged`, look for **Potential processing changes** and
**Dependency privacy review** in the job summary. If either reports a match
or the job cannot compare source or dependencies (including binary source
files), inspect the diff and add
one standalone assessment to the PR description. For example,

```text
Privacy assessment: 0123456789abcdef0123456789abcdef01234567 - The new fetch call uses a mock in a synthetic test. The SDK runs only in that test.
```

Use the full head from `gh pr view <number> --json headRefOid --jq .headRefOid`.
Explain all findings without including personal data or private evidence.
Reassess after each push. Editing the description reruns the job.
If processing changes, use the applicable declaration instead.

CI checks for a single explanation tied to the current head. Reviewers
verify its reasoning. A broad path warning alone needs no extra line.
The [priority decision](#priority-privacy-review) is a separate requirement
and can apply to the same PR.

### Review dependencies and SDKs

The PR job compares committed files with the merge commit's first parent
even when the author declares processing unchanged. It does not install or
execute the packages. Look for **Dependency privacy review** in the summary.

- `package.json` and `Cargo.toml` show added or changed direct declarations,
  including development tools, optional Node dependencies, Cargo features
  on a dependency, build dependencies and target-specific entries.
- Generated pnpm v9 lockfiles and `Cargo.lock` show newly appearing package
  names, including indirect dependencies. A lockfile-only version change
  under the same name is outside this comparison.
- The summary samples up to ten matches per file, additions first. Check the
  full diff for additional entries, versions, source changes and aliases.
  An unreadable or unsupported input calls for manual review. Cargo parsing
  uses Python 3.11 or newer. Older interpreters still check Node inputs.

Check whether the SDK runs during development, builds or ordinary use.
Trace what its default configuration collects, any background connections,
the fields sent, recipients and retention. Verify how to disable collection
and remove data. Review provider terms and update the register and notice
if processing changes. A package match alone does not identify a processor.
Also review vendored code, plugins, configuration and changes to existing
dependencies that do not introduce a new name.

### Priority privacy review

Look for **Priority privacy review** in the job summary even when every
activity is declared. It highlights these register edits.

| Change | What to check |
| --- | --- |
| Recipient added, removed, or destination or region edited | Confirm who receives data, transfer arrangements and what happens to prior copies. |
| Policy added, removed, or duration or removal edited | Verify timers, deletion, recovery and the effect on existing copies. |
| Activity added, removed or linked to another recipient, policy or review group | Trace the old and new routes, defaults, notice and rights procedures. |
| Review group added or removed, or deadline extended | Check coverage and the restricted reassessment record for every linked activity. |

The summary lists linked activities on **both sides** of the diff. If a
recipient changes region and an activity stops using it in the same PR,
review the earlier copies too. An unused new recipient still appears.
Owner changes and earlier deadlines alone do not trigger this section.

Record the rationale, tests, notice impact and any unresolved risks in
the restricted review record. Maintainers may self-review. If the base
register cannot be compared with an edited register, review the diff
manually and follow the same decision process.

For these changes, the required privacy job blocks the PR until you add
one visible line to the PR description alongside the usual `Privacy:`
declaration. After approval, replace both example values below.

```text
Privacy decision: approved 0123456789abcdef0123456789abcdef01234567 | Evidence: PRIV-42
```

- Get the full PR head with `gh pr view <number> --json headRefOid --jq .headRefOid`.
  Every push changes the commit to review. Update the decision after review.
  Editing the description reruns the job.
- Use a non-sensitive record ID of 3–64 ASCII letters, digits, underscores
  or hyphens. Start with a letter or digit and include both a letter and a
  digit. Keep private links and evidence out of the PR.
- There is no pre-existing public registry of record IDs in this repository:
  the reviewer mints the ID to match their private review record outside the
  repository. By convention, OrkWorks PRs use `<TOPIC>-<ISSUE>-<short-sha>`
  (for example, `QUOTA-2172-c65af78b`, `DISC-2172-dc9bbc94`, or
  `QUOTA-4356-50311f4d`).

CI checks the statement and commit. Reviewers verify the record and who
approved it. This step grants no vendor or release approval. Changes to
fields, access, purposes or defaults can still require review without a
priority warning.

### Review potential data flows

The privacy job checks added source lines and selected removals against the
first parent of the PR merge commit, even when the register is untouched or the declaration names
an existing activity. It scans Rust, JavaScript, TypeScript, Vue, Python
and SQL files. Each matching line can appear in multiple categories.

| Category | Examples to review |
| --- | --- |
| Handler | Electron IPC and Rust route registrations |
| IPC message | Renderer calls through `ipcRenderer` and messages sent through `webContents` |
| Outbound | Dynamic navigation through `openExternal` or `loadURL`, HTTP calls including `fetcher`, `fetchImpl` and `backendFetch`, sockets and URL literals |
| Storage | File and session writes, browser storage, cookies, SQL writes and schema changes |
| Logging | Rust tracing, console output and logger calls |
| Telemetry | Analytics events, beacons, crash reports and metrics |
| Subprocess environment | Electron and Node launches, Rust command and PTY builders, Python process calls and copies of the parent environment |
| Environment allowlist additions and removals | Edited key lists for desktop APM, Rust probes and Python helpers, plus direct writes to child environment keys |
| Environment filter additions and removals | Individual key comparisons, blocked environment lists, literal prefixes and suffixes, regular expressions and glob tests |
| Removed environment controls | Deleted Rust `env_clear()` or `env_remove()` calls, JavaScript and Python `env` options and common key removal operations |

The summary shows matching line counts and up to ten repository locations
per category. It omits source text and withholds paths outside a restricted
character set. A match identifies a line to inspect. It does not establish
that data left the device or that an SDK is enabled.

For each candidate, trace the fields, purpose, defaults and recipients.
Check whether a stored copy is covered by retention, access and erasure
procedures. Inspect diagnostic fields and error paths for session text,
paths and identifiers. For a new analytics or crash destination, review
the recipient and its onward transfers before enabling it. Update the
register and declaration where needed. An IPC handler can forward session
text through an existing model client without introducing a URL. For a new
IPC message, check the payload and follow the receiving handler. For a
dynamic URL, check the destination and whether the path or query contains
session identifiers. Local navigation can also match.

For a subprocess, inspect the executable and the settings it receives. Follow
options through helpers, previews and retries. Check for implicit inheritance
or a full environment copy with just a few overrides. Verify that unrelated
credentials stay out with synthetic markers. A launch with an explicit
allowlist can still match. Explain the boundary without posting real values.

The check also looks for simple JavaScript and TypeScript aliases such as
`const parent = process.env` or `const {env: parent} = process`. It flags a
new spread (`{...parent}`), `env: parent`, shorthand `{env}` or
`Object.assign({}, parent)` when the binding appears earlier in the same
diff hunk.

For Python, the check follows simple assignments such as `parent = os.environ`
and imports such as `from os import environ as parent` or `import os as system`.
A leading environment copy with overrides, such as `dict(parent, MODE="test")`,
still carries the other settings. Review added copies (`parent.copy()`,
`dict(parent)`, `{**parent}`) and
forwarding through `env=parent` or an `"env"` dictionary entry. Reading one
key through `parent.get("HOME")` or `parent["HOME"]` alone does not count
as copying the environment.

For **Environment allowlist additions** and **Environment allowlist removals**,
compare the old and new entries in the diff. Counts refer to lines, so one
replacement can appear on both sides and unchanged keys may share a changed
line. Check which executable receives each setting, including before
confirmation. If a credential is newly permitted, verify the destination
and scope and test with synthetic values. Keep names and values out of
public assessment notes.

The check recognizes simple named environment key collections, the APM
probe and install sets, the Rust discovery arrays, uppercase literals in
`for key in [...]` loops and direct assignments such as `env.KEY = value`,
`env["KEY"] = value` and `command.env("KEY", value)`. It does not determine
whether a key contains a secret.

The privacy tests insert and remove a synthetic key in memory in eight
checked-in allowlists across desktop APM, Rust discovery, terminal status,
OpenCode session storage and hook diagnostics. They check the reported
location and that the summary omits key names. If a declaration moves or
changes shape, verify the replacement and update the test alongside it.
These checks do not execute the tools or decide which keys are safe.

For **Environment filter additions** and **Environment filter removals**,
check both sides of the rule. A wider positive match can pass more
credentials to a tool. A narrower exclusion can do the same. Check which
hosts can receive those credentials and test a matching key, a near miss
and an unrelated key with synthetic values.

Check individual exclusions too. Removing `key != "EXAMPLE_TOKEN"` can
expose one credential even when the rest of the filter stays intact.
The job flags common key comparisons against uppercase environment names,
Rust constants and case-insensitive comparisons. It also checks edits to
simple lists such as `BLOCKED_ENV` and `excludedEnvKeys` and common tests
that apply them. Inspect aliases, custom predicates and multiline expressions
manually. A match alone cannot show whether a comparison admits or rejects a key.

The check looks for common literal prefixes and suffixes, including
Rust `.starts_with("FAMILY_")`, plus JavaScript regex tests, Python `re`
calls and glob matches on names such as `key` and `envKey`. It inspects
source text without running the patterns. Named collections such as
`ENV_PREFIXES` and `allowedEnvPatterns` appear under the allowlist categories.

For **Removed environment controls** and both removal categories above,
open the reported line in the base revision. Other categories use the new
revision. Check whether a surviving launch now inherits the full environment. For example, deleting `env: limited`
from an options object can restore default inheritance without adding any code.
If the whole launch was removed or a replacement still filters the environment,
explain that in the assessment for an unchanged declaration. Replacements
can appear in both categories.

Git includes 80 lines of context around each change.
Check distant declarations, reassignments, shadowed
names and cross-file helpers manually. The check does not resolve scopes.

For an unchanged declaration, [assess any matches](#assess-unchanged-processing).
Rust `write_all` hints use common file variable names.
Local calls, test fixtures,
renames and examples can match. Custom filters, split or computed patterns, nested or
computed lists and declarations outside the diff context can go undetected.
Aliases, generated code, changes to existing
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

## Vendor and subprocessor reviews

[Vendor reviews](vendor-reviews.json) tracks potential recipients of each
nonlocal activity from the [processing register](processing-register.json).
The initial inventory follows the [recipient assessment](recipient-assessment.md).
Each key identifies a service and use, not a confirmed legal entity. Keep
the contracting entity, account, agreement, notice and decision in a
restricted record. Split a scope when roles, terms or destinations differ.

- Link one `recipient` and its `activities` by ID. More than one route may
  cover an activity. Add each supported scope and activity pair to
  `REQUIRED_VENDOR_LINKS` in `scripts/privacy_vendors.py` alongside its
  register entry. Removing a route requires updating both. CI checks
  the active tool catalog for native launches, discovery, dynamic session
  catalogs and Peon verification. Check other routes manually, including
  image probes, APM, Taskmaster, direct endpoints, custom commands, project
  services and onward suppliers.
- Start with `status` set to `pending`, or use `blocked` for a refused or
  suspended scope. Use `unresolved` for an unknown role. Use JSON `null`
  for unknown locations, evidence and subprocessor inventory. An empty
  subprocessor object records that none were identified.
- For `reviewed`, select `processor`, `controller` or `joint-controller`.
  Enter `storage` and remote `access` as nonempty arrays of two-letter
  uppercase ISO 3166-1 country codes. Provide opaque `contract` and `transfer` record
  IDs in the [decision reference format](#priority-privacy-review). These
  point to the applicable terms and transfer assessments, including any
  documented finding of inapplicability. Do not upload contracts or URLs.
- List each subprocessor by a stable ID under `subprocessors`. Include
  its own storage, access, contract, transfer and `authorization` reference.
  If this evidence is incomplete, keep the inventory unknown and track
  the proposed change privately with its notice deadline.
  Keep the exact chain and authorizing party in the restricted record.
- A reviewed scope needs `reviewed` and `next` dates in YYYY-MM-DD format.
  Extending `next` requires a later completed review. Pending and blocked
  entries remain visible under the activity review schedule.

When a notice arrives, verify it against the governing agreement. Set
`notice_due` to the earliest action date in UTC and reopen the scope if
necessary. Record the response privately before clearing the date. The
daily and release checks fail on or after any recorded notice or review
deadline. They do not fetch notices, test a vendor account, verify evidence
contents or disable runtime routes.

Editing this file requires a [decision for the current PR head](#priority-privacy-review).
The decision covers the register edit. It cannot authorize a service.
The first addition of an entirely pending inventory requires a current
assessment instead. Pending and blocked entries alone do not stop release.
Keep those uses outside any verified deployment claim.

## Processing review deadlines

[Processing review deadlines](https://github.com/Rambolarsen/orkworks/actions/workflows/quarterly-privacy.yml)
is scheduled daily at 08:17 UTC. Each group's `next` date sets its deadline.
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
Keep unresolved groups due. Extending a deadline requires a later `reviewed`
date no later than today UTC and a [decision for the PR head](#priority-privacy-review)
with a reference to the restricted record. Reviewers must verify that record.
Check Actions notifications for failures and rerun missed checks manually.

Stable, nightly and unsigned alpha workflows check the pinned source during
preflight and again before creating drafts or publishing nightlies. If a
group is due, complete the review and build from the updated commit. Rerunning
an old tag still checks its old register. Before manually publishing a draft,
repeat the command above on its exact source. Hold the draft if the check
fails. GitHub's manual publish button does not run this check.

## Local checks

From the repository root run `python3 -B scripts/privacy_review.py` for
register validation and `python3 -B scripts/privacy_review_test.py` for
regression tests. CI also reads the PR event file and compares the merge
commit with its first parent. No external services are queried by the validator.

Run `python3 -B scripts/privacy_review_test.py EnvironmentSourceRegressionTest`
to check 20 individual deletions against the current checkout. The tests
remove one line at a time in memory from the terminal forwarding filter,
Codex launcher, provider environment setup and offline guest blocklist.
They check the original line number and look for exposed environment names
in the report. They do not launch a tool or modify the files.

If an exclusion moves or changes form, trace what the child receives and
update the corresponding test in the same PR. A missing or ambiguous match
fails the test. Keep the expected exclusions independent of the scanner so
a missed rule cannot silently drop out of coverage. These tests check review
signals. Runtime tests still need to verify the actual child environment.
