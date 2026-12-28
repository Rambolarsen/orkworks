# Can a forgotten session come back?

Keep copies made before erasure out of the live profile. Follow the
[operator procedure](../docs/user/privacy-requests.md) if you encounter one.
An older copy can also be incomplete. Checking only the session list can miss
surviving data.

## Reproduce the JSON workspace drill

From the repository root, use only the synthetic test harness.

```sh
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd erasure_recovery_tests -- --include-ignored --nocapture
```

Each case creates two ended sessions with replay in temporary storage.
Two target observations generate one recommendation. The drill copies
selected files before either manual Forget or the default retention cycle.
For expiry it simulates settings delivery and runs the real cleanup task
at fixed times. Both sessions archive on day seven. The test marks the
other session as a favorite and checks the target is still present one
second before 30 days of archived age. It runs cleanup at the cutoff.

Both paths check removal of all four target files and a clean reopen,
then put the selected old bytes back, reopen and refresh recommendations.
The other session and its replay must survive each inspection.

Observed on macOS arm64 with the [test harness](../crates/orkworksd/src/session_application/erasure_recovery_tests.rs)
based on `e694be9f`. Both paths gave the same results. Session and replay
columns report direct store reads. The four-file copy excludes organization
state and is only a partial snapshot.

| Files put back | Session readable | Replay readable | Observations | Recommendations |
| --- | --- | --- | ---: | ---: |
| None | No | No | 0 | 0 |
| Recommendation only | No | No | 0 | 0 |
| Observations only | No | No | 2 | 1 |
| Replay only | No | Yes | 0 | 0 |
| Session, replay, observations and recommendation | Yes | Yes | 2 | 1 |

Startup removed the orphan recommendation. Reintroducing observations alone
regenerated a recommendation during evaluation. A restored replay remained
readable by ID even without session metadata. With all four files back, the
old session was readable again.

The default regression tests check clean reopen and recommendation-only
restoration for both paths. The opt-in drill reports measurements. A successful command means the
drill ran. **Any true flag or nonzero count after rollback means recovery
failed the erasure check.** Record the revision, platform, scenario and
counts privately when repeating the drill. Keep session content out of tickets.

## Check a complete backup against a missing destination

The [offline maintenance drill](../crates/orkworksd/src/session_store/maintenance/tests/erasure.rs)
uses temporary JSON workspaces and the real backup validator. Run the regular
cases from the repository root.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd maintenance::tests::erasure::
```

The fixture backs up two ended sessions before Forget or default expiry.
It keeps the second session, then tests both a present destination and one
whose cleaned data folder has been moved aside. A test-only witness remembers
the workspace, exact backup seal and whether this drill subsequently erased
the target. The synthetic review rejects that older copy and holds copies
with missing or mismatched evidence before calling restore. A separate
workspace with the same session ID can still restore its own reviewed backup.
The command also refuses to replace missing data without the second confirmation.

This witness exists only in the test process. A valid seal cannot prove
freshness. The fixture assumes trusted observations and no concurrent changes.
It does not establish platform custody, cross-restart protection or live
enforcement.

### Direct check before release qualification

Run the following test separately. It deliberately skips the synthetic
review and supplies both confirmations to the maintenance handler inside
a disposable fixture. The assertion requires refusal without recreating
the destination. Ordinary CI skips this known failure while #2173 is open.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd missing_destination_must_not_revive_a_forgotten_session -- --ignored --nocapture
```

The macOS source drill restored the forgotten session and replay from the
older backup when the destination was missing. A refusal caused by a file
in an existing destination cannot establish that the candidate is current.
Keep older copies isolated. Before enabling recovery, repeat this check
with independent evidence and verify a current backup can still restore.

## Run the proposed recovery rules in memory

```sh
python3 -B scripts/erasure_model_test.py
```

The model in `scripts/erasure_model.py` and its tests in `scripts/erasure_model_test.py`
run in the PR privacy check. They exercise one synthetic workspace at a time.
The four file types from the JSON drill must be rejected together
and individually in the model, even when copied into a newer manifest. An older
complete set must also be rejected if it contains no targeted files but carries
an earlier checkpoint. A clean backup after Forget must still open.

The [restore decision tests](../docs/superpowers/plans/2026-12-19-default-restore-admission.md)
compare an isolated copy and an installed workspace against the same trusted
checkpoint. They reject proven stale data, isolate conflicting or incomplete
evidence, and pass a match to further validation. A rejected copy must not
open the destination. For a blocked installation, test doubles count attempted
reads, mutations, evaluations and publications across two restarts. The
disposable store compares candidate bytes against the selected checkpoint
before reading either installed owner. Its tests trace actual file access,
check that rejection leaves both owners unchanged and verify that an
unrelated backup remains usable.

The model supplies archived age and the configured threshold as inputs to
expiry. Both expiry and Forget exercise the same interrupted deletion steps.
The model assumes atomic owner acknowledgments. Use the separate witness
tests below for an effect whose acknowledgment was lost.

Each step returns a new immutable state. The model treats one step as atomic
and interleaves other requests between steps. Restart discards an uncommitted
preparation only when the old checkpoint is still authoritative. Once committed,
the model holds access through each owner acknowledgment and the final check.
A restore keeps both manifests fenced until revalidation. A mixed record with
surviving references blocks Forget before commitment.

The fixtures use opaque Python objects for independent decision IDs and state
identity for publication leases. Account, profile, workspace lineage and session
generation are synthetic. Moving a workspace preserves its lineage. Inventory
completeness, integrity, key access and capacity are supplied facts. The model
assumes trusted transitions, an independent current anchor and an independent
maintenance owner. That owner holds the expected job as an immutable value.
Changing the job or the selected restore point invalidates the operation.
Replacing all independent evidence together is outside the model.
It does not implement authentication, physical storage, real concurrent writers,
cross-device recovery or platform crash safety.

**A passing model does not fix the JSON behavior above.** Repeat the real
owner drill separately when changing Forget, storage or recovery. The model
cannot detect a change in production code unless the modeled behavior and its
tests are updated too.

## Rehearse persistence in a disposable directory

Run `python3 -B scripts/erasure_persistence_test.py` with Python 3.9 or
later and the Python `cryptography` package. The PR privacy check uses
Ubuntu system Python. The harness creates its own temporary directories
and synthetic keys. It takes no workspace path or account credentials.

The [ADR 0145 experiment](../docs/superpowers/plans/2026-12-15-session-erasure-custody.md)
uses two alternating AES-GCM encrypted slots and a separately authenticated,
encrypted job inventory. One simulated OS owner holds the selected digest,
sequence and key in memory across reopens. The two synthetic workspaces have
the same session IDs. Each represents multiple payloads in a single file.
The test compares survivors with the Python model and requires byte equality
for backup admission. This is stricter than general historical recovery.

| Exercise | Interruption points | Expected outcome after two reopens |
| --- | ---: | --- |
| Enrollment | 26 | Either both workspaces are available under the committed checkpoint or opening stays blocked. |
| Forget | 47 | Preserve uncommitted data. Hold an ambiguous dispatch. Acknowledge an exact receipt without repeating the effect. |
| Key retirement | 63 | Preserve the unrelated backup. Hold an ambiguous dispatch even when the old owner file returns. |

The simulated authority records the exact intent commitment as unused when
it selects the intent. The experiment checks it before staging and consumes
it immediately before replacing the owner file. Restoring the old file
cannot restore this permission. Losing power after consumption or running
out of space at replacement leaves the operation on hold across two reopens.
If only acknowledgment failed, an exact transactional receipt and matching
owner bytes allow recovery without another owner replacement.

The 21 tests also exercise stale receipts, changed selection, missing inventory,
forks, key loss, expired deadlines and low space. An interrupted loose-file
removal with no atomic receipt must stay blocked. An old rotation receipt
cannot authorize it. Changing a generation in an otherwise valid file does
not establish a new session. The in-memory suite covers legitimate ID reuse.

**Proposed limits for the next synthetic rehearsal only.** Use a 100-tick
epoch and refuse new maintenance below a total budget of eight 64 KiB files
(two slots, two owners, inventory, preserved copy, replacement and staging).
The clock is synthetic. Neither a calendar duration nor a production quota
can be inferred from this fixture. The macOS development run observed 2,641
peak logical file bytes and about 282 ms for one retirement plus reopen under
disk pressure. This excludes filesystem allocation overhead and key storage.
Measure representative payloads, minimum available space and worst-case
recovery time on both target platforms before choosing a production limit.

An interruption raises an exception at a named boundary and constructs a new
reader against the same files. The OS checkpoint, time and operation counters
survive in the test process. The staged replacement is checked then discarded.
This does not test process termination, native key stores, loss of the OS
checkpoint together with its files, real concurrent writers or power failure.
The product still has the JSON recovery gaps above.

## Native checkpoint probes

For erasure, privacy, authority and probe changes, the PR privacy workflow runs
`scripts/qualification/erasure_native.py` on disposable GitHub-hosted macOS and
Windows accounts. An incomplete comparison also runs both probes. The required
register and declaration check runs independently on every eligible PR event.
Leave these helpers on those runners. For a local controller check with fake storage only, run
`python3 -B scripts/qualification/erasure_native_test.py`.

The controller creates two temporary synthetic file versions. Four randomly
named native entries hold a checkpoint (HMAC-SHA256 of the selected file),
a second copy for the loss drill, a separate fixture key and an unrelated
control. Each exact lookup uses a new
helper process. Values travel over standard input. The controller retains
the test key in memory to check equality. This cannot demonstrate native
key isolation or recovery of an actual encryption key.

1. Rotate the checkpoint and exit the writer immediately. Verify the current
   file, then copy the older backup over the candidate. Two fresh checks
   must reject this known stale file while the newer checkpoint survives.
2. Rewrite the checkpoint to its earlier value. The old file now matches,
   demonstrating that local equality alone misses paired rollback.
3. Verify the second checkpoint matches, then delete only that entry.
   Require two fresh checks to hold while the key, original checkpoint and
   unrelated control remain readable. Do not recreate the missing entry.
4. Delete only the fixture key. Two fresh checks must hold even with a
   matching checkpoint and file. Verify the unrelated entry remains intact,
   then remove the remaining fixtures and check absence.

| Job summary | Interpretation |
| --- | --- |
| `data-protection` | macOS Data Protection Keychain, non-synchronizing and device-only while unlocked. A missing entitlement blocks this candidate and is reported as a warning. |
| `file-control` | Comparison with a separate temporary macOS file keychain. Success cannot qualify Data Protection Keychain. |
| `windows` | Windows generic credential with local persistence containing a current-user DPAPI-protected value. |

A completed probe reports
`stale-rejected, checkpoint-loss-held, key-loss-held, rollback-undetectable`.
Older summaries without `checkpoint-loss-held` supply no evidence for that
case. A `missing-entitlement` result leaves the entire affected backend
unqualified even if the CI job succeeds.
Only the controller makes these decisions. A mismatch outside this controlled
fixture could also mean corruption or uncertain provenance. Keep uncertain
copies isolated. No system backup or device restore is performed. A passing job can document
a limitation. It never enables recovery.

These helpers use test identities. No release signing keys are supplied.
Before activation, [ADR 0145](../docs/adr/0145-session-erasure-custody.md)
still requires evidence from packaged identities, independent freshness,
process exclusion, interrupted writes and power loss, locked stores, account
and device transfer, backup exclusions, reset, reinstall and downgrade.

## Simulate a full host restore

Run `python3 -B scripts/erasure_witness_test.py` with the disposable
experiment dependencies above. The privacy workflow runs this on PRs.
The control restores all synthetic files and the simulated OS checkpoint
together. The local reader can see the forgotten target and recommendation
again. With a separate current witness, that same restore must stay blocked
through two restarts without changing the files or publishing results.

The same suite interrupts Forget at 67 points and evidence retirement at
83 points. Each case restores the earlier host files and local checkpoint
together. The local-only control accepts the older backup. The independent
witness must distinguish two outcomes across two restarts.

| Simulated interruption | Cases | Required result |
| --- | ---: | --- |
| Before the witness reserves the operation | 52 | The original decision still applies. Both original workspace backups remain usable. |
| Reservation pending or decision advanced | 98 | Hold access, including backup admission, reads, writes and publication. Keep files, checkpoint, effect count and witness record unchanged. |

The suite also compares each uninterrupted trace with the expected sequence
of interruption points. A new step needs an explicit recovery expectation.
These cases exercise the in-memory witness and temporary files only.

The tests interrupt both the intent and acknowledgment updates. A pending
reservation with only its predecessor must wait indefinitely. An exact
successor can finish finalization after inventory and owner verification.
Once intent finalization may have completed, even an intact pre-deletion
owner can be a rollback. Recovery waits for independent reconciliation
unless it can verify the exact transactional receipt and postimage. This
can lock out a legitimate user who lost power just before deletion.

The fixture assumes trusted empty-profile provisioning, independent launch
policy, authenticated responses, atomic device updates and immediate writer
exclusion on disconnect. The temporary root stands in for installation
identity. No hardware, packaged launcher or physical power loss was tested.
Losing the only witness can block the whole profile. Never reset it or
fall back to an older copy.

## Default installation decision

The owner selected this direction on 2026-12-19 for [#2173](https://github.com/Rambolarsen/orkworks/issues/2173).
Keep the existing timers and saved preferences. For a proposed local restore,
use these rules before opening the candidate in the live profile.

| Evidence | Decision |
| --- | --- |
| An independent decision proves the copy would restore erased data | Reject the restore. Preserve the live workspace. |
| Evidence is missing, incomplete, conflicting or could have been rolled back with the files | Keep the copy isolated for review. Do not open it, refresh recommendations or import selected files. |
| Independent evidence establishes the current generation and all owners agree | Continue the separate complete-set validation. A match alone cannot authorize recovery. |

Today operators must keep candidates isolated. The
[implementation plan](../docs/superpowers/plans/2026-12-19-default-restore-admission.md)
proposes checks before startup cleanup, workspace open and restoration.
Automatic enforcement remains pending. The current local stores cannot reliably detect an undisclosed restore
of the entire profile and its checkpoint together. A new installation or an
empty ledger supplies no evidence about a previous deletion.

## If checkpoint evidence is missing

Keep the affected copy out of use. A missing workspace folder does not
mean a restore is safe. Do not create an empty replacement, reset keys or
use a different profile to open the old files. Record the affected scope,
the reason for the hold and outstanding work privately. Escalate to the
device custodian for independent verification. Keep any unresolved erasure
request open.

The [proposed recovery procedure](../docs/superpowers/specs/2026-12-19-erasure-checkpoint-freshness.md#loss-of-access-and-recovery)
distinguishes a temporary lock from permanent loss of the only authority.
It describes conditions for starting unrelated work in isolation. These
are design requirements. The current application has no verified recovery
or fresh-profile bypass for a lost checkpoint.

## Before enabling recovery

See the [macOS signing checklist](../docs/agents/release-signing.md#macos-erasure-checkpoint-qualification) and [independent checkpoint proposal](../docs/superpowers/specs/2026-12-19-erasure-checkpoint-freshness.md) for two separate qualification gates. Neither enables production recovery.

The [proposed recovery design](../docs/superpowers/specs/2026-12-15-session-erasure-recovery-design.md) describes how to reject stale backups and check loose files. See [proposed ADR 0145](../docs/adr/0145-session-erasure-custody.md) for the storage, key and retirement decisions still under review. Only the synthetic model, disposable experiment, witness simulation and isolated native qualification are approved. Runtime implementation still needs review.

For [#2173](https://github.com/Rambolarsen/orkworks/issues/2173), require
evidence that a candidate cannot reintroduce erased data even if the copy
predates deletion. Verify against independent erasure decisions scoped to
the exact workspace and record generation, including reused IDs. Hold
ambiguous copies for review. Check underlying files and derived outputs
after recovery, refresh and another restart. Preserve unrelated sessions.
Repeat after changes to storage, Forget, evaluation or recovery.

This drill simulates external file replacement. It does not exercise a backup
product, qualify an installer, cover independent Brain reports or SQLite, or
authorize a restore or new deletion policy. The
[backup and restore contract](../docs/superpowers/specs/2026-11-07-session-backup-restore-contract.md)
remains separate. Ordinary workspace open can modify data and must never
serve as a backup validator.
