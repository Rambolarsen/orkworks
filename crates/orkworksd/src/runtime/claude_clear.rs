//! Offline ADR 0154 qualification. Inputs represent already authenticated
//! clear events, exclusive of typed reservations. Process lifetime evidence
//! and monotonic time are injected. No CLI, hook or attention writes.
use super::claude_inventory::decode;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Root {
    generation: u64,
    pid: u32,
    os_start: u64,
}

// Owned transitions prevent consuming a pending end or probe twice.
struct Clear {
    root: Root,
    epoch: u64,
    retired: Uuid,
    received: Instant,
}

impl Clear {
    fn end(
        root: Root,
        epoch: u64,
        bound: &str,
        end: &str,
        inventory: &[u8],
        now: Instant,
    ) -> Option<Self> {
        let retired = Uuid::parse_str(bound).ok()?;
        if root.os_start == 0 || bound != end || retired.is_nil() || retired.to_string() != bound {
            return None;
        }
        decode(inventory, root.pid, bound).ok()?;
        Some(Self {
            root,
            epoch: epoch.checked_add(1)?,
            retired,
            received: now,
        })
    }

    fn current(&self, root: Root, epoch: u64, now: Instant) -> bool {
        self.root == root
            && self.epoch == epoch
            && now
                .checked_duration_since(self.received)
                .is_some_and(|age| age < Duration::from_secs(10))
    }
}

// Only a successful compare-and-retire can produce a waiting state.
// A failed write requires a separate durable recovery fence before activation.
struct Retired(Clear);

impl Clear {
    fn retire(self, store: &crate::metadata::MetadataStore, session: &str) -> Option<Retired> {
        use crate::metadata::session_transactions::WriteScope;
        let expected = self.retired.to_string();
        store
            .mutate_session_optional(session, WriteScope::NONE, |meta| {
                let Some(memory) = meta.resume.as_mut() else {
                    return Ok(false);
                };
                if meta.harness != "claude-code"
                    || memory.harness_session_id.as_deref() != Some(expected.as_str())
                {
                    return Ok(false);
                }
                memory.harness_session_id = None;
                memory.latest_fallback = false;
                memory.preferred_strategy = crate::harness::ResumeStrategy::Exact;
                Ok(true)
            })
            .ok()??;
        Some(Retired(self))
    }
}

impl Retired {
    // The caller supplies IDs from earlier epochs.
    fn start(
        self,
        root: Root,
        epoch: u64,
        id: &str,
        now: Instant,
        previous: &[Uuid],
    ) -> Option<Probe> {
        let candidate = Uuid::parse_str(id).ok()?;
        if !self.0.current(root, epoch, now)
            || candidate.is_nil()
            || candidate == self.0.retired
            || previous.contains(&candidate)
            || candidate.to_string() != id
        {
            return None;
        }
        Some(Probe {
            pending: self.0,
            candidate,
            started: now,
        })
    }
}

struct Probe {
    pending: Clear,
    candidate: Uuid,
    started: Instant,
}

impl Probe {
    fn verify(self, root: Root, epoch: u64, now: Instant, inventory: &[u8]) -> Option<Uuid> {
        if now < self.started || !self.pending.current(root, epoch, now) {
            return None;
        }
        decode(inventory, root.pid, &self.candidate.to_string()).ok()?;
        Some(self.candidate)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const OLD: &str = "bca03a1b-a9b2-4441-b03e-14a78803b1d4";
    const NEW: &str = "39dc905e-92db-4173-ac87-60ac5bfa3d39";
    const ROOT: Root = Root {
        generation: 1,
        pid: 42,
        os_start: 200,
    };

    fn row(id: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!([{"kind":"interactive","pid":42,"startedAt":500,"sessionId":id,"status":"idle"}])).unwrap()
    }

    #[test]
    fn end_requires_previously_verified_binding() {
        let now = Instant::now();
        assert!(Clear::end(ROOT, 4, OLD, NEW, &row(OLD), now).is_none());
        assert!(Clear::end(ROOT, 4, OLD, OLD, &row(NEW), now).is_none());
        assert!(Clear::end(ROOT, 4, OLD, OLD, &row(OLD), now).is_some());
    }
    fn pending(now: Instant) -> Retired {
        Retired(Clear::end(ROOT, 4, OLD, OLD, &row(OLD), now).unwrap())
    }

    #[test]
    fn start_is_single_use_and_fenced_across_probe() {
        let now = Instant::now();
        for (root, epoch, elapsed, rows) in [
            (
                Root {
                    generation: 2,
                    ..ROOT
                },
                5,
                0,
                row(NEW),
            ),
            (
                Root {
                    os_start: 201,
                    ..ROOT
                },
                5,
                0,
                row(NEW),
            ),
            (Root { pid: 43, ..ROOT }, 5, 0, row(NEW)),
            (ROOT, 6, 0, row(NEW)),
            (ROOT, 5, 10, row(NEW)),
            (ROOT, 5, 0, row(OLD)),
            (ROOT, 5, 0, vec![]),
        ] {
            let check = pending(now).start(ROOT, 5, NEW, now, &[]).unwrap();
            assert!(check
                .verify(root, epoch, now + Duration::from_secs(elapsed), &rows)
                .is_none());
        }
        assert!(pending(now).start(ROOT, 5, OLD, now, &[]).is_none());
        assert!(pending(now)
            .start(ROOT, 5, NEW, now, &[Uuid::parse_str(NEW).unwrap()])
            .is_none());
        assert!(pending(now)
            .start(ROOT, 5, NEW, now + Duration::from_secs(10), &[])
            .is_none());
        assert!(pending(now).start(ROOT, 4, NEW, now, &[]).is_none());
        assert!(pending(now).start(ROOT, 5, "garbage", now, &[]).is_none());
    }

    use crate::metadata::{HarnessSessionMergeResult, HarnessSessionReport, MetadataStore};
    const SESSION: &str = "claude-clear";

    fn save(store: &MetadataStore, id: &str) -> HarnessSessionMergeResult {
        store.merge_harness_session_report(
            SESSION,
            &HarnessSessionReport {
                harness_session_id: id.into(),
                source: "claude_hook".into(),
                confidence: 0.98,
            },
            "2026-12-20T12:00:00Z",
        )
    }
    fn reopen(path: &std::path::Path) -> Option<String> {
        MetadataStore::new(path)
            .read_session(SESSION)
            .unwrap()
            .resume
            .unwrap()
            .harness_session_id
    }

    #[test]
    fn retirement_survives_reopen_and_failed_replacement() {
        let now = Instant::now();
        for failure in ["superseded", "retire", "replace", "none"] {
            let dir = tempfile::tempdir().unwrap();
            let store = MetadataStore::new(dir.path());
            let mut meta = crate::test_support::test_session_metadata(
                SESSION,
                "Manual",
                "workspace",
                "running",
                "now",
                "now",
            );
            meta.harness = "claude-code".into();
            store.try_write_session(&meta).unwrap();
            assert_eq!(save(&store, OLD), HarnessSessionMergeResult::Accepted);
            let bound = reopen(dir.path()).unwrap();
            let pending = Clear::end(ROOT, 4, &bound, OLD, &row(OLD), now).unwrap();
            let block = || {
                std::fs::create_dir_all(
                    store.sessions_dir().join("claude-clear.json.write-blocked"),
                )
                .unwrap()
            };
            if failure == "superseded" {
                assert_eq!(save(&store, NEW), HarnessSessionMergeResult::Accepted);
                assert!(pending.retire(&store, SESSION).is_none());
                assert_eq!(reopen(dir.path()).as_deref(), Some(NEW));
                continue;
            }
            if failure == "retire" {
                block();
                assert!(pending.retire(&store, SESSION).is_none());
                assert_eq!(reopen(dir.path()).as_deref(), Some(OLD));
                continue;
            }
            let pending = pending.retire(&store, SESSION).unwrap();
            assert_eq!(reopen(dir.path()), None);
            assert!(
                !MetadataStore::new(dir.path())
                    .read_session(SESSION)
                    .unwrap()
                    .resume
                    .unwrap()
                    .latest_fallback
            );
            let probe = pending.start(ROOT, 5, NEW, now, &[]).unwrap();
            let id = probe
                .verify(ROOT, 5, now + Duration::from_secs(9), &row(NEW))
                .unwrap();
            if failure == "replace" {
                block();
                assert_eq!(
                    save(&store, &id.to_string()),
                    HarnessSessionMergeResult::PersistFailed
                );
                assert_eq!(reopen(dir.path()), None);
            } else {
                assert_eq!(
                    save(&store, &id.to_string()),
                    HarnessSessionMergeResult::Accepted
                );
                assert_eq!(reopen(dir.path()).as_deref(), Some(NEW));
            }
        }
    }
}
