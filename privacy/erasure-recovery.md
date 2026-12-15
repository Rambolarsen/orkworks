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

Each case creates two ended sessions in temporary storage. The target has
saved replay and two observations that produce one recommendation. The
test saves selected files in memory, calls Forget, checks file removal and
opens the workspace with fresh application state. It then puts the selected
old bytes back, reopens and explicitly refreshes recommendations. The other
session and its replay must survive each inspection.

Observed on macOS arm64 using source based on `56eb7398` with the
[test harness](../crates/orkworksd/src/session_application/erasure_recovery_tests.rs).
Session and replay columns report direct store reads, not UI visibility.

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

The default regression test checks the clean reopen and recommendation-only
case. The opt-in drill reports measurements. A successful command means the
drill ran. **Any true flag or nonzero count after rollback means recovery
failed the erasure check.** Record the revision, platform, scenario and
counts privately when repeating the drill. Keep session content out of tickets.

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

## Before enabling recovery

The [proposed recovery design](../docs/superpowers/specs/2026-12-15-session-erasure-recovery-design.md) describes how to reject stale backups and check loose files. See [proposed ADR 0145](../docs/adr/0145-session-erasure-custody.md) for the storage, key and retirement decisions still under review. Only the synthetic model is approved. Runtime implementation still needs review.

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
