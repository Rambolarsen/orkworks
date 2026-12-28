# GDPR readiness for the local-first desktop release

Status: readiness plan accepted for the local-first desktop release. The owner accepted the scope and proposed control direction on 2026-12-02. Specific provider controls and retention policies require scoped approval; the 2026-12-10 retention direction in §3 is accepted for further design, not deletion implementation or activation. The inventory and synthetic verification can start independently.

## Outcome and scope

A user can see what OrkWorks stores and sends, choose whether OrkWorks sends workspace content to a model, and inspect or remove OrkWorks-owned data using documented procedures. The maintainer can explain and demonstrate the processing covered by a named macOS and Windows release and its supported configurations.

Scope covers the desktop app and sidecar, user-selected model providers and coding-tool integrations, the public site and downloads/updates, and OrkWorks support. Hosted inference, sync, accounts, organization-wide dashboards, and employee monitoring require their own assessment and product decision.

The [OrkLore research proposal](orklore-research.md) covers voluntary studies of repository changes. Hosted collection remains outside this release scope and requires separate approval.

The desktop app already keeps terminal replay and session information locally and supports session deletion. Current source builds use staged retention: auto-archive after seven days, including idle Active sessions with advance warning, and delete non-favorited Archived sessions after 30 days of archived age. Either timer can be disabled. Favorited sessions and archived sessions with dirty managed worktrees are protected from automatic cleanup. The source baseline is recorded at [main commit 0460230](https://github.com/Rambolarsen/orkworks/blob/0460230675d7ae56b877f1046aedf8fff4e99764/docs/user/sessions.md#L207-L227). Older installers may retain the legacy age/count settings; verify the actual shipped defaults in the packaged inventory. Enabled Peon inference can use terminal context. Taskmaster can send permitted workflow or repository context to its selected model. See the [getting-started guide](../docs/user/getting-started.md), [session guide](../docs/user/sessions.md), and [Taskmaster knowledge contract](taskmaster-knowledge.md).

## 1. Establish the processing inventory

Trace fresh installs and upgrades on both platforms using synthetic data. Inventory session metadata, paths and native identifiers, raw replay, events and observations, prompts and images, generated reports and recommendations, settings and credentials, diagnostics, temporary files, backups, support, site hosting, and update/download traffic. Follow the handoffs through Peon, Taskmaster, and each coding tool or provider in the proposed release scope. Inventory automatic signed-knowledge refresh separately from application updates and model inference. Record source and packaged-build evidence separately. On each platform, capture a fresh install and an upgrade with model inference disabled, then repeat with knowledge refresh disabled and user-configured inference. Record the observed destinations, triggers and synthetic payload fields for each configuration.

For each flow, identify purpose, data and people affected, trigger and default, owner, storage and retention, access, recipients and region, rights handling, and evidence. Record the applicable roles and lawful basis where OrkWorks determines the purpose and means, and review processor terms, subprocessors, and international transfers where applicable. Distinguish vendor-managed copies and customer-directed use in the inventory. Put sensitive vendor and operational records in a restricted location and publish a sanitized summary. Qualify the configurations with evidence and record exclusions and open decisions. The first [source inventory](https://github.com/Rambolarsen/orkworks/issues/2172#issuecomment-7229208946) and [installer baseline](https://github.com/Rambolarsen/orkworks/issues/2172#issuecomment-7229281248) cover current source and the published v0.2.0 artifacts separately.

The [one-shot Peon evaluation capture inventory](../docs/validation/peon-capture-export-qualification.md)
covers dormant source processing, owner exports and the separate synthetic macOS package evidence.

## 2. Specify what content can leave the device

[Accepted provider dispatch technical design](gdpr-provider-controls.md) —
owner approved the specific provider design on 2026-12-03.

A fresh installation keeps OrkWorks-controlled model dispatch with workspace content disabled until the user configures and enables the intended route. Existing configured routes keep their saved settings. An upgrade prompts for the new disclosure before the first affected dispatch. Show the destination, affected workspace scope, kinds of content and whether requests can run in the background, with a path to turn dispatch off. Apply this to model destinations reached through a native harness when OrkWorks initiates the inference. Disclose user-started coding tools and intentional native prompt/image handoffs where users choose them. The enablement action is a product setting. The applicable lawful basis is determined per processing purpose.

Use existing sidecar provider and context boundaries. Enforce data restrictions at dispatch for each covered path, including retries and background work. Check the approved configuration and destination again after a provider, endpoint, or scope change. Treat custom or unresolved destinations as external or unknown until classified. Verify both the immediate destination and where the selected model executes before describing a configuration as local-only. A loopback endpoint can forward a request to a cloud model, so repeat destination review after a model or routing change as well as an endpoint change. [Ollama Cloud documentation](https://docs.ollama.com/cloud) A blocked or unavailable route reports its state without switching to another provider. Preserve deterministic observations and other local functionality. Review permitted fields for each feature, prefer less revealing inputs where they work, and keep raw content and credentials out of routine diagnostics. Use synthetic markers and local receivers to prove allowed and blocked flows without sending private data.

## 3. Limit retention and verify removal

Reuse [#1249](https://github.com/Rambolarsen/orkworks/issues/1249) for the separate replay retention design. Propose finite defaults with a purpose and expiry trigger per data class, with settings and understandable treatment for archived items. The inventory drives the periods and exceptions. Preserve existing history and preferences during upgrade. Preview the effect and require an explicit decision before applying a policy to existing history. Preserve current protection for active and finalizing sessions and honor existing ownership and evidence-custody rules.


### Scoped owner-approved retention direction — 2026-12-10

The owner replied “go ahead” to these configurable engineering defaults for
further policy/preview and recovery design under
[#2173](https://github.com/Rambolarsen/orkworks/issues/2173), following the
[proposed inventory-led schedule](https://github.com/Rambolarsen/orkworks/issues/2173#issuecomment-7388927696).
They are product choices, not legal requirements or evidence of compliance.

| Data class | Accepted direction | Protection and boundary |
| --- | --- | --- |
| Obsolete independent assessment/readiness/improvement reports | 30 days after completion for obsolete, unprotected reports; configurable, including off | Retain active/unfinished work, current accepted-delivery references, evidence pins and required audit lineage; session deletion does not erase independently owned workspace reports. Latest/current report behavior is not changed. |
| Routine local diagnostics owned by OrkWorks | 7 days after completion; configurable, including off | Protect evidence pins and in-flight work. Do not sweep unknown paths, user-exported evidence, native-tool/provider data or external copies. Keep raw prompts, terminal content and credentials out of routine diagnostics. |
| Raw terminal replay | Off by default per the [accepted #1249 policy](../docs/superpowers/specs/2026-11-30-terminal-replay-retention-design.md#scoped-owner-policy-acceptance--2026-12-10) | Only opted-in eligible unfavorited Closed-session replay can become a candidate after the separate format-2/backup and technical design gates; preserve active, Archived, Favorite and evidence-protected sessions and all retained history and native references. |

Keep existing session archive/delete defaults, saved preferences, and existing
history unchanged. Before any new policy applies to existing data, show a
read-only, workspace-scoped impact preview of affected data classes, counts,
recoverability, protected/unavailable reasons and bytes where known, and require
an explicit decision. Revalidate protection and exact targeting before any
future deletion. Existing ownership, custody and redaction rules remain in
force. Unknown or unreadable ownership never becomes eligible for cleanup.

Resolve exact eligibility/age sources, settings and preview contracts,
recoverable deletion, backup/restore suppression and platform qualification
in reviewed scoped designs before dependent implementation. The separate
operator-controlled backup-rotation suggestion, independent-report current
expiry, retention for other data classes, and any actual cleanup of existing
history remain unapproved. This decision authorizes no runtime change,
retention-setting mutation, deletion, migration or production activation.
The [proposed independent report and diagnostic preview design](../docs/superpowers/specs/2026-12-10-report-diagnostic-retention-preview-design.md)
records the current Brain store and unresolved diagnostic ownership, with a
read-only first slice for scoped technical review.

Verify the existing Delete/Forget and expiry paths against the approved inventory. Handle replay, metadata, events, attachments, observations, recommendations, reports, temporary artifacts, recoverable backups and restore behavior according to their ownership and retention. Identify outputs that have independent scope and retention so cleanup cannot remove another session's or workspace's data. Keep incomplete cleanup visible and retryable, and check that a restart, retry, or restore cannot silently republish data reported as erased. Define any backup expiry or suppression procedure separately in the inventory. Check across the shipped JSON path and the SQLite path if activated. Reuse [#1240](https://github.com/Rambolarsen/orkworks/issues/1240) and Windows attachment work [#1674](https://github.com/Rambolarsen/orkworks/issues/1674) and [PR #2136](https://github.com/Rambolarsen/orkworks/pull/2136) as evidence where qualified. Include local access controls, archive behavior, paths containing non-ASCII characters, failure and retry, and isolation between workspaces and OS accounts.

## 4. Support individual rights

Publish a supported local inspection and retrieval procedure with a documented machine-readable output where applicable. Begin with a safe documented local workflow or utility using existing readers. Add a dedicated interface only if the workflow cannot meet the verified requirements. Scope retrieval to the authorized dataset and avoid exposing credentials, unrelated workspaces, or other people's data. Use synthetic data to show that requests can be scoped and fulfilled without uploading the entire workspace.

Provide a contact route and a restricted request record. Define verification, legal applicability and exceptions, deadlines, action and handoff for access, correction, erasure, restriction, objection and portability where applicable. An individual whose data appears in a session may be someone other than the app user. Document which requests OrkWorks can handle, when the customer's controller is responsible, and where native tools, providers, or customer-held copies require their own action. Drill a request across the local store and a simulated external recipient. [EDPB guidance on individual rights](https://www.edpb.europa.eu/sme/be-compliant/respect-individuals-rights_en)

## 5. Publish the notice and operate the release

Publish an accessible, versioned privacy notice linked from the site and desktop app. Use the verified inventory to describe roles, purposes, applicable bases, destinations/transfers, retention, choices, and rights and contact routes. Explain differences between supported configurations and customer-managed tools. Describe the signed-knowledge refresh separately, including when it can run, what request data the host receives and where users control it. Designate owners for privacy requests, incident assessment and notification, vendor review, and release evidence. Keep applicable processing records and review whether a data protection impact assessment is needed. Put notification thresholds, deadlines, escalation and evidence handling in the incident procedure, and exercise it with a synthetic incident. Reassess new processing and material changes before enabling them.

A release can claim the specific controls verified for its named build and configurations after the maintainer reviews the evidence, operating procedures and applicable legal obligations. The verification packet covers fresh install and upgrade, outbound payloads and destinations, retention and recovery, access and erasure, isolation, and the request/incident drills. Record build IDs, covered configurations and any unresolved scope. Use the [release pipeline](release-pipeline.md) for artifact identity. Record the actual release candidate tested, the prior build used for upgrades and the signing evidence. An earlier published build or current-source fixture can establish its own behavior only. A Norwegian employer considering monitoring individual workers needs its own assessment of workplace rules and impact. [Datatilsynet workplace-monitoring guidance](https://www.datatilsynet.no/personvern-pa-ulike-omrader/personvern-pa-arbeidsplassen/overvaking-av-ansattes-bruk-av-elektronisk-utstyr/)

### Required PR decision for recipient and retention changes

The owner adopted this narrow rule on 2026-12-26 for the existing required
privacy job on pull requests to main. Compare the merge result with its
first parent. Require an explicit approval when a PR adds or removes an
activity, recipient or retention policy, changes an activity's recipient
or retention link, edits a recipient destination or region, or changes a
policy's duration or removal method. Include activities linked before or
after the edit. If a changed register cannot be compared with the base,
require a manual decision too.

The maintainer may self-review. Record the decision and evidence privately.
The public [PR statement](../privacy/README.md#priority-privacy-review)
must identify the current PR head and reference the record without revealing
its contents. CI checks the statement only. Reviewers verify the decision,
evidence and reviewer authority. This check grants no vendor or release
approval. A stale decision requires review of the new head. Correct the
PR description to rerun the check. Revert the rule through a reviewed PR
if it prevents valid decisions from being recorded.

```gherkin
Scenario: A recipient changes region
  Given a PR changes a registered recipient's region
  When the privacy job finds no decision for the current PR head
  Then the job fails even when all activities were declared
  When the maintainer records approval for that head with an evidence reference
  Then the decision check passes
  When the author pushes another commit
  Then the earlier approval no longer satisfies the check

Scenario: A deadline moves earlier
  Given a PR only shortens a review interval
  When the author supplies a valid privacy declaration
  Then the decision check requires no additional statement
```

### Processing review deadlines

On 2026-12-27 the owner adopted daily deadline checks and a release check
against the pinned register. Treat a group as due from the start of its
`next` date in UTC and identify all linked activities. Keep the review
schedule independent of the daily check. Follow the
[release contract](release-pipeline.md#processing-review-deadlines).

Require the same PR decision and evidence reference for adding or removing
a review group, reassigning an activity to a group or extending a deadline.
An extension also requires a newer completed review date. Reject future
review dates. Reviewers verify the private reassessment before merging.

```gherkin
Scenario: A group becomes due during a build
  Given preflight passed before the review deadline
  When the final check runs on the deadline in UTC
  Then the workflow reports the affected activities and stops publication
  And a date extension alone cannot clear the deadline in a register PR
```

### Assessment of unchanged processing

On 2026-12-27 the owner adopted an additional check for PRs to main.
When a PR declares processing unchanged and source or dependency checks
report findings or cannot compare, require one visible
[assessment](../privacy/README.md#assess-unchanged-processing) explaining
why processing stays the same for the current PR head. Reviewers check
the rationale. Keep the register decision independent. General path
warnings alone remain advisory. The changed and removal declarations
retain their existing requirements.

```gherkin
Scenario: A new call reaches an existing handler
  Given the PR declares processing unchanged
  And the source check reports an IPC message
  When the assessment is missing or refers to a prior commit
  Then the privacy job fails and still reports the message location
  When the author explains the match for the current head
  Then the assessment check passes
```

### Vendor register checks

The owner adopted an automated vendor and subprocessor register on
2026-12-27. Link every nonlocal processing activity to at least one
[service scope](../privacy/README.md#vendor-and-subprocessor-reviews)
with the same recipient ID. Require each supported service and activity
pair even when another service handles the same activity. Check active
built-in native and Peon providers against the harness catalog.
A reviewed scope needs a role, a review
interval, storage and remote access countries, terms and transfer evidence
references, and an explicit subprocessor inventory. Each listed subprocessor
needs its own locations, terms, transfer and authorization references.

Require the existing current-head decision for vendor register edits.
For initial creation with only pending scopes, require a current-head
assessment. A PR decision accepts the record change only. Pending and
blocked scopes remain outside verified deployment claims. Apply the daily
and release checks to recorded notice deadlines and completed review
intervals. The operator receives notices and checks restricted evidence.

```gherkin
Scenario: A supplier announces a new subprocessor
  Given the owner records the response deadline for an affected service
  When that date arrives in UTC without a recorded resolution
  Then the daily and release checks fail and identify the service
  And the report omits contract and authorization references
```

### Release readiness dashboard

The [dashboard](../privacy/README.md#gdpr-release-readiness-dashboard)
combines the two registers and a sanitized release evidence checklist.
Show due and overdue deadlines separately from pending vendor scopes
and missing operator, drill, notice and build evidence. Keep the same
UTC clock as the deadline checks. Report only the presence of evidence
references. A reviewer verifies the underlying records and candidate scope.

```gherkin
Scenario: Release evidence is incomplete
  Given no deadlines are due and the private intake has no reference
  When the owner opens the daily report or offline dashboard
  Then the intake remains open and the report grants no release approval

Scenario: A checklist cannot be read
  Given a vendor notice is overdue
  When the release job cannot read the evidence checklist
  Then it reports the checklist problem and still fails on the overdue notice
```

### Proposed procedure for reviewing processing changes

Status — proposal for [#2177](https://github.com/Rambolarsen/orkworks/issues/2177).
The existing requirement to reassess material changes before enabling them
stands. The decision and assessment rules above are adopted. The remaining proposed steps
and intervals await owner adoption.

#### Decide what changed

For each PR the author records either **unchanged** with a reason or
**changed** with the affected processing IDs and a short before/after summary.
The reviewer checks the declaration against the final diff, including
dependencies, configuration, migrations and failure paths. Revisit it when
the scope changes. Treat uncertainty as changed until resolved.

| Example | Review outcome |
| --- | --- |
| Restyle a Settings heading without changing disclosures, controls or events | Explain why processing stays the same. No register edit needed. |
| Add a handler that copies a session title to an existing local diagnostic log | Review the extra copy even if the original field is already registered. Prefer omitting the title. If necessary, justify access and lifetime and test retrieval and removal. |
| Expand Peon input or change a model endpoint, region or provider default | Compare allowed fields and recipients, reassess the provider and verify that prior grants cannot silently authorize wider use. |
| A support vendor announces a new subprocessor without a code change | The vendor owner opens a restricted review before the change takes effect and checks notice and objection deadlines. |

A handler is a code path. Determine separately who decides the purpose and
means of processing and who acts on whose instructions. Review changes to
people affected, purpose, collection, inference, access, disclosure, retention,
restore behavior and rights even when data stays on the device.

#### Record the decision

Maintain one versioned, machine-readable register based on §1. Give each
activity a stable ID and link its recipients and retention rules by ID. Map
the handler, store or outbound route to the activity so reviewers can trace
new copies. Include the §1 fields, applicable legal basis and rationale,
minimum necessary fields, default state, deletion and recovery behavior,
owner, review date, next review and evidence references. Retain retired
entries until remaining copies and obligations are accounted for.

For each changed activity the feature owner records the alternatives considered,
the smallest workable scope, effects on §§2–5 and any notice changes or reason
the notice remains accurate. The designated privacy reviewer records risk to
individuals and the DPIA screening rationale. Where likely high risk requires
a DPIA, complete it before processing and assess prior consultation if high
residual risk remains. Hosted services and workplace monitoring still require
the separate scope decision above.

Keep contracts, named contacts, personal data, raw traces and legal assessments
in restricted records. Publish only sanitized summaries, synthetic evidence
and opaque references. The operator maintains applicable Article 30 records
and verifies the restricted evidence behind those references.

#### Review recipients throughout their lifetime

For each purpose, the vendor owner distinguishes a customer-selected tool,
an independent or joint controller and a processor or subprocessor. Record
who contracts with whom. A local dispatch grant alone establishes neither
the role nor the lawful basis.

Before enabling a new or expanded recipient, verify the service and entity,
data fields, processing and remote access locations, onward recipients,
secondary use including training, security, retention, deletion, incident
support, rights assistance and exit terms. Document applicable transfer
mechanisms and supplementary measures. Where Article 28 applies, verify
sufficient guarantees and binding terms, including audit and return or
deletion obligations. For subprocessors verify prior authorization and
equivalent obligations. Under general authorization track advance notices
and the controller's opportunity to object.

The operator records the approved scope, reviewer, date and evidence or
blocks the affected use. Reopen review on changed terms, subprocessors,
locations, incidents or new uses. As a proposed quarterly backstop, reconcile
active services against the register and check overdue decisions. If a change
cannot be cleared in time, suspend affected operator-controlled transfers,
notify the responsible controller where applicable and document remediation.
On exit revoke access, verify return or deletion and track backup expiry.

#### Verify before activation

- The author links synthetic tests to each affected activity. Exercise permitted
  and denied paths, exact payloads, log redaction, access, removal, retry,
  restore and isolation as applicable. Explain exclusions.
- Proposed CI checks reject missing declarations, unknown recipient or policy
  IDs and missing evidence references. Flag changed storage, logging and
  network paths for review even with an unchanged declaration. Reviewers
  still inspect new paths and decide whether evidence and terms suffice.
- The release owner links the reviewed register revision, operator decision,
  notice version, applicable drills and named build evidence to
  [#2171](https://github.com/Rambolarsen/orkworks/issues/2171). Verify the
  fresh-install and upgrade matrix in §1. Source tests alone cannot qualify
  a packaged configuration.
- Missing ownership, unresolved risks or missing applicable evidence block
  activation. A disabled feature can ship only with evidence that startup,
  upgrade and background paths cannot start the proposed processing.
  Otherwise exclude it from the release. If a regression appears after
  release, contain the affected flow, assess incident and rights obligations,
  reconcile existing copies and repeat review before resuming.

## Delivery order and review

Start the inventory and synthetic fixtures. Use its findings to confirm the release scope and propose specific retention defaults and permitted provider inputs. After owner approval, deliver provider controls and data lifecycle work in parallel where their boundaries allow it. Use both to finalize rights procedures and the notice, then qualify the packaged release. The tracking issue records dependencies and acceptance evidence.

Planning review disposition: readiness plan accepted; start the inventory. Dependencies 4/5 (providers and pending platform/storage qualification). Blast radius 4/5 (shared inference and session lifecycle). State change 4/5 (new expiry can delete user data). Reversibility is unknown until deletion, backup restore and upgrade behavior are verified. Uncertainty 4/5 (provider terms, packaged behavior and actual operator processes require evidence). Block dependent rollout on the corresponding evidence and approval. A documentation-only approach would leave runtime guarantees unverified. A hosted service would add responsibilities outside this release.

## References

- [GDPR, including Articles 5–6, 12–22, 25, 28, 30, 32–35 and Chapter V](https://eur-lex.europa.eu/eli/reg/2016/679/)
- [EDPB controller and processor guidance](https://www.edpb.europa.eu/sme/learn-the-basics/data-controller-or-data-processor_en)
- [EDPB data protection by design and default guidance](https://www.edpb.europa.eu/system/files/documents/files/file1/edpb_guidelines_201904_dataprotection_by_design_and_by_default_v2.0_en.pdf)
- [EDPB data breach guidance](https://www.edpb.europa.eu/sme/assess-the-risks/data-breaches_en)
