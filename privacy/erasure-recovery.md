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

## Before enabling recovery

The [proposed recovery design](../docs/superpowers/specs/2026-12-15-session-erasure-recovery-design.md) describes how to reject stale backups and check loose files. It awaits owner review.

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
