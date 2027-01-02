---
type: "User Guide"
title: "Inspect local data and handle privacy requests"
description: "Supported local inspection, retrieval, deletion, and operator procedures for individual privacy requests in OrkWorks."
tags: ["orkworks", "user-guide", "privacy"]
---

# Inspect local data and handle privacy requests

OrkWorks is local-first: session metadata, saved terminal replay, observations,
recommendations, and attachments live on your machine under OrkWorks-owned
directories rather than on an OrkWorks cloud service. This guide explains how
to inspect, export, and remove OrkWorks-owned local data for a scoped privacy
request, where custody boundaries sit with coding tools and model providers,
and how an operator handles individual rights requests under GDPR Articles
12–21.

> **Source vs. published installer note:** The storage layout, privacy-authority
> dispatch controls, staged retention defaults, and Brain analysis snapshots
> described here reflect **current source builds** (`main`). Published
> installers (such as the `v0.2.0` baseline) may use earlier retention settings
> and older assessment views. Verify the exact build version before making
> release-level claims. Release-level operator contact details, packaged
> installer verification, and derived-store erasure qualification remain tracked
> in the [GDPR readiness specification](../../specs/gdpr-readiness.md).

## Who controls which data

Scope every privacy request by who controls the data:

| Data domain | Typical custodian / controller | Notes for privacy requests |
| --- | --- | --- |
| Legacy Codex hook trace shared by the account | Device custodian and affected workspace owners | [Inspect account-level metadata](#legacy-codex-account-inventory) before any decision. |
| OrkWorks-owned local workspace stores | App user or workspace operator | Inspectable and removable locally using the workflow below. |
| Customer workspace files, Git history, branches, and commits | App user or workspace operator | Outside OrkWorks session deletion; OrkWorks does not delete Git branches or rewrite repository history. |
| Native coding tools (Codex, Claude Code, OpenCode, Antigravity, GitHub Copilot) | Separate tool / provider under its own terms | Native transcripts, login state, and tool-side caches remain outside OrkWorks custody. |
| Configured model providers (Ollama endpoints, CLI providers) | Provider or endpoint operator under its own terms | Current source builds gate Peon and Taskmaster Brain dispatch behind reviewed disclosure and privacy-authority grants; content already dispatched is governed by the receiving provider. |
| OS backups, disk snapshots, and user-exported files | Device owner or IT operator | Outside OrkWorks session auto-deletion and manual Forget; handle under the applicable backup policy. |
| Operator-held support records (when a user contacts OrkWorks support) | OrkWorks operator | Handled by the named operator under the restricted request procedure below. |

An individual whose personal data appears in a session (for example, a customer
name, email address, or ticket excerpt pasted into terminal output) may be a
**different person from the app user** and does not need an OrkWorks account to
make a request.

## In-scope OrkWorks-owned local stores

Current Apple silicon source builds can retain an optional verified Codex
or Claude Code permission, its Homebrew prefix, highest admitted version and package digest
in the local authority. The review and later permission checks can refresh a
cached signed list from GitHub. GitHub receives IP and request metadata.
The fixed request omits workspace details, grants and the installed version.
Use **Settings → Model providers → Workspace permissions** to review or
revoke each use. Private copies of the verified tools are temporary and
abandoned copies are reclaimed on the next verification.

In current source, **Settings → Privacy** remembers interest in OrkLore
for the open Git workspace. It starts off. Turning it on saves a small
`orklore-interest-*` file under Electron `userData` using digests of the
path and checkout metadata. This never starts collection or sharing.
Turn it off in that workspace to remove the preference. If the checkout
has moved or disappeared, quit OrkWorks and remove only the
`orklore-interest-*` files to clear all such preferences. Check restored
backups separately. Older installers may lack this control.

Every workspace gets an isolated storage root under `~/.orkworks/workspaces/<workspace-hash>/`
(mapped back to its canonical workspace path by the `canonical_path` field in
`origin.json`). Search only the authorized workspace hash rather than sweeping
unrelated workspaces.

| Store / path | Contents | Machine-readable format & existing reader |
| --- | --- | --- |
| `~/.orkworks/workspaces/<hash>/sessions/<session-id>.json` | Session metadata, lifecycle status, attention/summary metadata, worktree binding, and native session-ID references | JSON; in-app **Sessions** and **Details** views; authenticated sidecar `GET /sessions` |
| `~/.orkworks/workspaces/<hash>/session-state/<session-id>.json` | Archive and Favorite state, archive/restore timestamps, and managed-worktree paths and cleanup notes | JSON; in-app **Sessions** and **Details** views; authenticated sidecar `GET /sessions` |
| `~/.orkworks/workspaces/<hash>/session-store/v1.sqlite` | Session metadata, Archive and Favorite state of a workspace that its owner [moved to SQLite](session-storage.md). Its `sessions/` and `session-state/` files stay as they were at the move | SQLite; in-app **Sessions** and **Details** views; authenticated sidecar `GET /sessions/:id` |
| `~/.orkworks/backups/` (or the folder given to `--backup-dir`) | Complete copies of a workspace's store, made by the offline storage command | Folder with JSON, NDJSON, replay and SQLite files; never deleted automatically |
| `~/.orkworks/workspaces/<hash>/events/<session-id>.ndjson` | Session event log and summary checkpoints | NDJSON; authenticated sidecar `GET /sessions/:id/summary-log` |
| `~/.orkworks/workspaces/<hash>/events/<session-id>.terminal` and `.terminal-size` | Saved terminal replay buffer and terminal dimensions | Length-bounded replay file; in-app saved replay view; authenticated sidecar `GET /sessions/:id/terminal-output` |
| `~/.orkworks/workspaces/<hash>/workflow-observations/<session-id>.ndjson` | Deterministic Peon and agent workflow observations linked to the session | NDJSON; authenticated sidecar `GET /sessions/:id/workflow-observations` |
| `~/.orkworks/workspaces/<hash>/recommendations/` | Workspace-scoped Taskmaster recommendations and lifecycle history | JSON; in-app **Recommendations** view; authenticated sidecar `GET /taskmaster/recommendations`, `GET /taskmaster/recommendations/:id`, `GET /taskmaster/recommendation-inbox/:view` |
| `~/.orkworks/workspaces/<hash>/brain-analysis.json` (and `brain-analysis-usage.json`) | Workspace-scoped Brain readiness snapshots and background usage counters | JSON; in-app **Recommendations → Analysis** view; authenticated sidecar `GET /taskmaster/brain-analysis` |
| `~/.orkworks/workspaces/<hash>/branch-documents/` | Branch-scoped selected plan/spec review document records | JSON; in-app **Review** view; authenticated sidecar `GET /sessions/:id/plan-content` |
| `~/.orkworks/workspaces/<hash>/session-images/<session-id>/` | Accepted image attachments and `owner.json` ownership manifest for the session | Image files + JSON manifest; removed with the owning session on Forget |
| `~/.orkworks/workspaces/<hash>/workspace.json` | Workspace-level metadata and settings | JSON |
| `~/.orkworks/workspaces/<hash>/claude-quota.json` | Latest workspace-scoped Claude Code usage snapshot (percentages, window durations, optional reset times, observation time, and SHA-256 digest of configured launch command; auto-removed on refresh once all windows expire) | JSON; in-app **Settings → Coding tools → Usage**; authenticated sidecar `POST /harnesses/usage/refresh` |
| `~/.orkworks/worktrees/<hash>/<worktree-id>/` | Opt-in managed Git worktrees created by OrkWorks | Filesystem directory; clean worktrees are removed on Archive/Delete, while dirty/failed worktrees and Git branches remain preserved |
| `~/.orkworks/hook-scripts/` | Legacy account-wide Codex trace, lock and possible temporary files | [Local JSON inventory](#legacy-codex-account-inventory) of aggregate metadata only. |
| `~/.orkworks/taskmaster/` | Global Taskmaster settings, verified signed-knowledge activation metadata, and inference-trust records | JSON; in-app **Settings → Recommendations** |
| Electron `userData` directory (`~/Library/Application Support/OrkWorks` on macOS, `%APPDATA%\OrkWorks` on Windows) | `privacy/` dispatch-authorization grants (`GET /settings/privacy/authority`), remembered workspace history, layout preferences, settings recovery, and cached signed knowledge (`knowledge/`) | JSON; in-app **Settings** |

## Legacy Codex account inventory

Run this check only for an authorized device account. Earlier reporters used
one file across workspaces. A session deletion, an empty workspace preview or
the end of a temporary diagnostic run does not remove that file.

From a current source checkout with Python 3.9 or later, run
`python3 -I -B docs/validation/legacy-hook-inventory.py` on macOS or Linux,
or `py -3 -I -B docs/validation/legacy-hook-inventory.py` on Windows.
Use the account and home directory that ran the old reporter. Do not elevate
privileges. The tool accepts no arguments and has no removal mode.

The tool checks directory entries immediately under `~/.orkworks/hook-scripts`.
It reads metadata only. It prints aggregate counts and logical bytes to the
terminal. Keep the result private. Shell transcripts or redirected output
can retain it.

| Result | What to do |
| --- | --- |
| `observed` | Review the three groups separately. A zero-byte lock still counts. Temporary files are possible matches only. |
| `none-observed` | No matching entries were visible during this check. Other home directories, backups, exports and future writes remain outside this result. |
| `unavailable` | Stop. No counts are reliable. Resolve access, changes, links or unexpected file types with the device custodian before repeating the check. |

Every result reports `removal: blocked`. The check cannot establish who owns
the records inside a trace, which sessions they came from, whether an old
writer is running or whether a record is under an evidence hold.

### Account removal review

1. **Confirm scope.** Identify the device custodian and affected workspaces.
   Record the private request reference, time, build and aggregate impact.
   A trace may contain turn and tool-use IDs from unrelated sessions.
   If a request covers only one workspace, do not remove the shared trace.
2. **Verify writer shutdown.** Coordinate with the account owner to finish
   active work safely. Check all installations, running sessions and hook
   registrations, including old copies and restored profiles. Verify that
   each old writer has been stopped or replaced. A quiet file, unchanged
   size, absent lock or recent upgrade cannot prove shutdown.
3. **Check custody and holds.** Ask the responsible owners about support
   cases, investigations, audit evidence and preservation requirements.
   Keep unknown or disputed files unchanged. Review possible temporary
   files independently. Never infer ownership from a filename prefix.
4. **Review recovery and get a decision.** Identify backup, snapshot and
   export owners. Document how restored copies will be quarantined before
   use. Explain the loss of troubleshooting history across all workspaces.
   Record a separate, explicit decision for each verified target. The
   seven-day design for completed diagnostics does not apply here.
5. **Stop at the approval boundary.** This source tool provides inspection only.
   Keep the request open until a separately approved removal procedure can
   revalidate the exact files, writer shutdown and holds immediately before
   action. If anything changes, repeat the review. Do not use a wildcard,
   remove the hook directory or delete a lock to force access.
6. **Verify any future authorized action.** Recheck the account after removal
   and after a normal restart. Verify that updated hooks still report normally.
   Record unresolved copies, failure or reappearance separately and route them
   back to the custodian. An empty scan alone cannot close an erasure request.


## Scoped local inspection and retrieval workflow

Use the existing app views and local JSON/NDJSON stores to gather only the
in-scope records for the authorized workspace and subject—never export an
entire workspace or home directory unreviewed.

1. **Identify the exact workspace and session scope.** Open the target
   workspace in OrkWorks (or verify the `canonical_path` field in
   `~/.orkworks/workspaces/<hash>/origin.json` matches the authorized workspace
   path) and locate the relevant session IDs in **Sessions** (check **All
   unarchived**, **Closed**, and **Archived** filters as needed).
2. **Inspect and collect in-scope records.**
   - Use **Sessions**, **Details**, saved replay, and **Recommendations** for
     interactive review.
   - For a machine-readable response, collect only the exact in-scope files
     from the workspace root above (`sessions/<id>.json`,
     `session-state/<id>.json`, `events/<id>.ndjson`, `events/<id>.terminal`,
     `workflow-observations/<id>.ndjson`, and any matching workspace-scoped
     entries in `recommendations/`, `brain-analysis.json`, or
     `branch-documents/`) or read them via the authenticated local loopback
     sidecar API while the workspace is open.
   - Record which stores and workspace hashes were searched and which were out
     of scope.
3. **Review and redact before handoff.** Before delivering any copy, review
   mixed records and remove or redact:
   - **Credentials and secrets:** API keys, tokens, cookies, passwords, SSH
     keys, or local sidecar bearer tokens. Never include raw `privacy/` lock or
     authentication artifacts.
   - **Unrelated workspaces:** confirm no files from other
     `~/.orkworks/workspaces/<other-hash>/` directories or remembered workspace
     lists are included.
   - **Other people's data:** where terminal replay, observations, or
     recommendations mention third parties who are not the requester, redact
     their personal data unless disclosure is independently authorized.
4. **Package in a commonly used electronic format.** Provide the scoped,
   redacted JSON/NDJSON/plain-text bundle together with the required
   explanatory information (purposes, categories, recipients if any, retention,
   and available rights) over a secure delivery channel.

## Local deletion and verification

For an eligible whole local session:

1. **Close the session first** if it is still running (backed by
   `DELETE /sessions/:id`, which stops the live runtime and marks the session
   `killed` while keeping saved metadata and replay on disk; see
   [Follow your sessions](sessions.md#close-archive-favorite-or-delete-a-session)).
2. **Choose Delete in the session menu.** In current source builds, the
   desktop sends a Delete action to `POST /sessions/:id/state`. It attempts
   to remove a clean managed worktree. The separate sidecar operation
   `DELETE /sessions/:id/forget` requires a closed session and skips the
   managed worktree step. Both paths remove the session record, organization
   state, events, replay and owned image bundle on success.
3. **Handle exceptions explicitly.**
   - If the record was removed but cleanup is incomplete, the session can
     disappear from the list while other data remains. If the outcome is
     unknown, some steps may already have run. Check the remaining data
     before taking further action. Do not repeat Delete based solely on
     an error or a missing row.
   - Record unresolved work privately before closing the app. The current
     warning does not persist across restarts. Automatic expiry has no
     equivalent desktop warning yet.
   - Dirty or failed managed worktrees and all Git branches remain preserved;
     inspect the preserved-path notice and remove them explicitly if within the
     authorized scope.
   - Workspace-scoped `recommendations/`, `brain-analysis.json`, and
     `branch-documents/` records have independent workspace/branch ownership—
     forgetting a single session does not automatically erase unrelated
     workspace Brain snapshots or branch selections.
   - Any conflict, unreadable record, or reported cleanup failure must be
     recorded as a **pending or partial action** rather than reported as
     complete erasure.
4. **Verify after reopening the store.** Reopen the workspace (or re-read the
   on-disk workspace root) and verify individually that the target
   `sessions/<id>.json`, `session-state/<id>.json`, `events/<id>.*`, and
   `session-images/<id>/` records are absent while unrelated sessions remain
   intact. Check `workflow-observations/<id>.ndjson` and recommendations
   that reference the session, including after recommendations refresh.
5. **Remove the copies in a workspace moved to SQLite.** Forget and automatic
   deletion remove the session from `session-store/v1.sqlite` only. Its
   `sessions/<id>.json` and `session-state/<id>.json` from before the move stay,
   and so does every backup. With OrkWorks closed, delete those two files yourself.
   Delete backups that contain the session, or handle them as older copies below.
6. **Keep older copies isolated.** Files saved before Forget or automatic
   deletion can bring back session content or regenerate recommendations.
   Even a replay file alone may remain readable by session ID. Do not copy
   older files into a live profile or open a backup in OrkWorks to check it.
   Have the backup owner compare the isolated copy against an independent
   record of completed erasures. If the owner cannot verify that erased
   records and their derivatives are excluded, keep the copy out of service
   and record the recovery risk. If data has already returned, stop further
   use, restrict access and escalate for incident assessment.

If a requester is a third party mentioned inside a shared or mixed session
record where whole-session deletion is not appropriate, assess a targeted
remedy and confirm which supported operation can actually perform it before
committing to an outcome.

## Operator procedure for individual rights requests

Where OrkWorks acts as controller (such as operator-held support records), or
when assisting an operator who controls local workspace records, follow these
five steps:

1. **Receive and verify.**
   - Receive requests through the approved private contact channel (never ask
     requesters to post personal data on public GitHub issues).
   - Log a request ID, receipt timestamp, scope, assigned owner, and due date
     in the restricted request record.
   - Request only the minimum additional information needed to resolve
     reasonable doubt about identity or representative authority.
   - Acknowledge receipt and act without undue delay—within **one month** of
     receipt. If an extension (up to two additional months) is justified by
     complexity or request volume, notify the requester with reasons within the
     first month.
2. **Locate and review.**
   - Confirm controller/processor role per data flow using the processing
     inventory. Follow the controller's instructions where OrkWorks acts as a
     processor.
   - Search all in-scope stores (local workspace stores where authorized,
     derived observations/reports, temporary files, and operator support
     records) and log every location searched.
   - Redact credentials, unrelated workspaces, and other people's data as
     described above.
3. **Decide and act across applicable rights.** Assess statutory applicability
   and exceptions, then execute and record the verified disposition for each
   requested right:
   - **Access (Art. 15):** deliver the scoped, redacted copy and explanatory
     information in a commonly used electronic format.
   - **Rectification (Art. 16):** correct inaccurate operator-held records or
     document how the workspace operator corrects local records/titles.
   - **Erasure (Art. 17):** execute eligible whole-session Delete/Forget or
     remove operator-held records; document any statutory retention exception
     or partial-cleanup state.
   - **Restriction (Art. 18):** pause further processing (for example, turn off
     background Peon/Taskmaster dispatch or revoke privacy-authority grants in
     **Settings**) while an accuracy or objection dispute is resolved.
   - **Objection (Art. 21):** stop objected processing where applicable (such
     as disabling model dispatch or revoking grants) unless compelling
     legitimate grounds apply.
   - **Portability (Art. 20):** assess whether the specific Article 20
     conditions (consent/contract basis and automated processing) apply; where
     applicable, provide structured JSON/NDJSON output.
4. **Route external and recipient copies.**
   - Identify any native coding-tool transcripts, model-provider records,
     customer-held copies, or OS backups outside OrkWorks custody.
   - Where recipient notification (Art. 19) applies, notify the recipient via
     its private route with only the minimum necessary scope, and record
     dispatch and confirmation status.
   - For separate controllers (such as a user-configured coding tool or model
     provider), explain that controller's own request route clearly—a local
     deletion is evidence only for the local stores actually checked.
   - Escalate unresolved responsibility questions to the named operator before
     closing the request.
5. **Verify and answer.**
   - Independently re-check targeted stores after any modification or erasure.
   - Deliver the final response securely. If any part of a request is refused,
     state the reasons and inform the requester of their right to lodge a
     complaint with a supervisory authority and seek a judicial remedy.
   - Record evidence references, closure date, and the retention trigger for
     the request record itself.

## Restricted request record

Store request tracking records in a restricted operator location—never in
public GitHub issues or repository files. Public engineering tracking uses only
synthetic fixture IDs and pass/fail status.

Each restricted request record should contain:

- Request ID, receipt date, statutory due date (and extension notice date/reason if used)
- Assigned owner and controller/processor role per flow
- Identity/authority verification outcome (record the outcome without retaining identity documents unless a specific documented legal need requires it)
- Requested right(s), scope, and legal decision basis (including any exclusions or redactions)
- Exact stores searched, actions taken, and independent post-action verification checks
- External recipient notifications (recipient, minimum scope, dispatch timestamp, confirmation/status)
- Response delivery date, refusal/remedy notice if applicable, closure date, and retention/review trigger for the request record and working copies

## Verification status and remaining release gates

- **Synthetic source drill (completed):** A Windows source drill against the
  actual sidecar router over loopback seeded two ended sessions with synthetic
  markers, retrieved machine-readable replay for the target session, invoked
  Forget for that session, reopened the on-disk store to confirm the target
  metadata and replay were absent while the unrelated session persisted, and
  verified a simulated external recipient retained its copy until handoff
  (recorded in [#2176](https://github.com/Rambolarsen/orkworks/issues/2176#issuecomment-7229503086)).
- **Packaged source builds.** The macOS and Windows packaged privacy check
  seeds two synthetic ended sessions in a disposable JSON workspace. It reads
  the target replay, calls Forget, restarts the packaged sidecar and checks
  the files and authenticated responses. The other session must remain
  readable. A simulated recipient keeps its in-memory copy until a separate
  handoff. The build receipt records outcomes and elapsed milliseconds under
  `scenarios.rights`. It contains no replay or session IDs from this drill.
  This covers whole-session removal in the tested bundle. It provides no
  evidence of provider deletion, backup erasure or mixed-content redaction.
- **Remaining release gates (still open):** Packaged macOS and Windows
  installer verification, final derived-store and backup/restore erasure
  qualification ([#2173](https://github.com/Rambolarsen/orkworks/issues/2173)),
  named operator and verified private contact/delivery channel confirmation,
  and publication of the dated privacy notice
  ([#2177](https://github.com/Rambolarsen/orkworks/issues/2177)).

## References

- [GDPR Articles 12–21](https://eur-lex.europa.eu/eli/reg/2016/679/)
- [EDPB guidance on individual rights](https://www.edpb.europa.eu/sme/be-compliant/respect-individuals-rights_en)
- [Follow your sessions](sessions.md)
- [Turn workflow friction into a next step](taskmaster.md)
- [GDPR readiness specification](../../specs/gdpr-readiness.md)
