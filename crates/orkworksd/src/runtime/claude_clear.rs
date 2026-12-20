//! Offline ADR 0154 qualification. Inputs represent already authenticated
//! clear events, exclusive of typed reservations. Process lifetime evidence
//! and monotonic time can be injected or sampled from an owned test child.
//! No Claude CLI, hook or attention writes.
use super::claude_inventory::observation;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Root {
    generation: u64,
    pid: u32,
    os_start: u64,
}

impl Root {
    // The handle must still belong to the caller. Bracket the OS lookup
    // with liveness checks on that handle, never a PID-only lookup.
    fn sample(child: &mut dyn portable_pty::Child, generation: u64) -> Option<Self> {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        if child.try_wait().ok()?.is_some() {
            return None;
        }
        let pid = child.process_id().filter(|pid| *pid != 0)?;
        let target = Pid::from_u32(pid);
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[target]),
            true,
            ProcessRefreshKind::nothing(),
        );
        let os_start = system.process(target)?.start_time();
        if os_start == 0 || child.try_wait().ok()?.is_some() {
            return None;
        }
        Some(Self {
            generation,
            pid,
            os_start,
        })
    }
}

const CLEAR_WINDOW: Duration = Duration::from_secs(10);

// Owned transitions prevent consuming a pending end or probe twice.
struct Clear {
    root: Root,
    epoch: u64,
    inventory_start: u64,
    retired: Uuid,
    received: Instant,
}

// Before enabling native clears, disable launch for the currently verified
// conversation. A write attempted for the first time at SessionEnd is too
// late if the disk becomes unwritable. No hook or runtime uses this yet.
struct Armed<'a> {
    store: &'a crate::metadata::MetadataStore,
    session: &'a str,
    root: Root,
    epoch: u64,
    inventory_start: u64,
    bound: Uuid,
}

impl<'a> Armed<'a> {
    fn prepare(
        store: &'a crate::metadata::MetadataStore,
        session: &'a str,
        root: Root,
        epoch: u64,
        bound: &str,
        inventory: &[u8],
    ) -> Option<Self> {
        use crate::harness::{ResumeState, ResumeStrategy};
        use crate::metadata::session_transactions::WriteScope;
        let id = Uuid::parse_str(bound).ok()?;
        if root.os_start == 0 || id.is_nil() || id.to_string() != bound {
            return None;
        }
        // Claude's inventory clock is independent of OS process time.
        let inventory_start = observation(inventory, root.pid, bound).ok()?.started_at;
        store
            .mutate_session_optional(session, WriteScope::NONE, |meta| {
                let Some(memory) = meta.resume.as_mut() else {
                    return Ok(false);
                };
                if meta.harness != "claude-code"
                    || meta.lifecycle != "alive"
                    || meta.lifecycle_phase != "active"
                    || memory.state != ResumeState::Available
                    || memory.harness_session_id.as_deref() != Some(bound)
                {
                    return Ok(false);
                }
                memory.state = ResumeState::Unavailable;
                memory.latest_fallback = false;
                memory.preferred_strategy = ResumeStrategy::Exact;
                Ok(true)
            })
            .ok()??;
        Some(Self {
            store,
            session,
            root,
            epoch,
            inventory_start,
            bound: id,
        })
    }

    fn end(self, root: Root, epoch: u64, payload: &[u8], now: Instant) -> Option<Retired> {
        let id = clear_id(payload, "SessionEnd")?;
        if self.root != root || self.epoch != epoch || self.bound != id {
            return None;
        }
        let clear = Clear {
            root,
            epoch: epoch.checked_add(1)?,
            inventory_start: self.inventory_start,
            retired: id,
            received: now,
        };
        clear.retire(self.store, self.session)
    }
}

// Synthetic hook payloads only. Authentication, generation validation and
// exclusion of typed reservations must precede this classification.
fn clear_id(payload: &[u8], expected: &str) -> Option<Uuid> {
    // Only missing fields may default to None. An explicit null is evidence
    // of a supplied field, even for values we otherwise ignore.
    fn present<'de, D, T>(input: D) -> Result<Option<T>, D::Error>
    where
        D: serde::Deserializer<'de>,
        T: serde::Deserialize<'de>,
    {
        T::deserialize(input).map(Some)
    }

    #[derive(serde::Deserialize)]
    struct Hook<'a> {
        hook_event_name: &'a str,
        session_id: &'a str,
        #[serde(default, deserialize_with = "present")]
        reason: Option<&'a str>,
        #[serde(default, deserialize_with = "present")]
        source: Option<&'a str>,
        #[serde(default, deserialize_with = "present")]
        agent_id: Option<serde::de::IgnoredAny>,
        #[serde(default, deserialize_with = "present")]
        agent_type: Option<serde::de::IgnoredAny>,
    }
    let event: Hook = serde_json::from_slice(payload).ok()?;
    if event.hook_event_name != expected || event.agent_id.is_some() || event.agent_type.is_some() {
        return None;
    }
    match (expected, event.reason, event.source) {
        ("SessionEnd", Some("clear"), None) | ("SessionStart", None, Some("clear")) => {}
        _ => return None,
    }
    let id = Uuid::parse_str(event.session_id).ok()?;
    (!id.is_nil() && id.to_string() == event.session_id).then_some(id)
}

impl Clear {
    fn current(&self, root: Root, epoch: u64, now: Instant) -> bool {
        self.root == root
            && self.epoch == epoch
            && now
                .checked_duration_since(self.received)
                .is_some_and(|age| age < CLEAR_WINDOW)
    }
}

// Only a successful compare-and-retire can produce a waiting state.
// Even before retirement the persisted resume state already blocks launch.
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
                    || meta.lifecycle != "alive"
                    || meta.lifecycle_phase != "active"
                    || memory.state != crate::harness::ResumeState::Unavailable
                    || memory.latest_fallback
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
        payload: &[u8],
        now: Instant,
        previous: &[Uuid],
    ) -> Option<Probe> {
        let candidate = clear_id(payload, "SessionStart")?;
        if !self.0.current(root, epoch, now)
            || candidate == self.0.retired
            || previous.contains(&candidate)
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
    fn verify_owned(
        self,
        child: &mut dyn portable_pty::Child,
        generation: u64,
        epoch: u64,
        inventory: &[u8],
    ) -> Option<Uuid> {
        let root = Root::sample(child, generation)?;
        let expected = self.pending.root;
        let received = self.pending.received;
        let candidate = self.verify(root, epoch, Instant::now(), inventory)?;
        // A child can exit during parsing. Recheck the handle and deadline.
        (Root::sample(child, generation)? == expected && received.elapsed() < CLEAR_WINDOW)
            .then_some(candidate)
    }

    fn verify(self, root: Root, epoch: u64, now: Instant, inventory: &[u8]) -> Option<Uuid> {
        if now < self.started || !self.pending.current(root, epoch, now) {
            return None;
        }
        let row = observation(inventory, root.pid, &self.candidate.to_string()).ok()?;
        (row.started_at == self.pending.inventory_start).then_some(self.candidate)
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
        inventory(42, id)
    }

    fn inventory(pid: u32, id: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!([{"kind":"interactive","pid":pid,"startedAt":500,"sessionId":id,"status":"idle"}])).unwrap()
    }

    fn pending(now: Instant) -> Retired {
        Retired(Clear {
            root: ROOT,
            epoch: 5,
            inventory_start: 500,
            retired: Uuid::parse_str(OLD).unwrap(),
            received: now,
        })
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
            let check = pending(now)
                .start(ROOT, 5, &hook("SessionStart", NEW), now, &[])
                .unwrap();
            assert!(check
                .verify(root, epoch, now + Duration::from_secs(elapsed), &rows)
                .is_none());
        }
        assert!(pending(now)
            .start(ROOT, 5, &hook("SessionStart", OLD), now, &[])
            .is_none());
        assert!(pending(now)
            .start(
                ROOT,
                5,
                &hook("SessionStart", NEW),
                now,
                &[Uuid::parse_str(NEW).unwrap()]
            )
            .is_none());
        assert!(pending(now)
            .start(
                ROOT,
                5,
                &hook("SessionStart", NEW),
                now + Duration::from_secs(10),
                &[]
            )
            .is_none());
        assert!(pending(now)
            .start(ROOT, 4, &hook("SessionStart", NEW), now, &[])
            .is_none());
        assert!(pending(now)
            .start(ROOT, 5, &hook("SessionStart", "garbage"), now, &[])
            .is_none());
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

    fn assert_recovery(path: &std::path::Path, exact: bool) {
        use crate::harness::{
            definition::{BuiltinDocument, HarnessUserDocument, EMBEDDED_BUILTINS},
            registry::resolve_document,
            ResumeStrategy,
        };
        use crate::resume_diagnostics::{derive_assessment, validate_launch, ResumeContext};
        let registry = resolve_document(
            &BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap(),
            &HarnessUserDocument::default(),
        )
        .unwrap();
        let meta = crate::metadata::reconcile_orphaned_session(
            MetadataStore::new(path).read_session(SESSION).unwrap(),
            "later",
        );
        let harness = registry.get("claude-code").unwrap();
        let ctx = ResumeContext::for_launch(
            false,
            false,
            Some(harness),
            Some("claude-code"),
            meta.resume.as_ref(),
            None,
        );
        assert_eq!(
            validate_launch(&ctx, None).ok(),
            exact.then_some(ResumeStrategy::Exact)
        );
        assert_eq!(
            validate_launch(&ctx, Some(ResumeStrategy::Exact)).is_ok(),
            exact
        );
        assert!(validate_launch(&ctx, Some(ResumeStrategy::LatestCwd)).is_err());
        assert!(validate_launch(&ctx, Some(ResumeStrategy::LatestRepo)).is_err());
        let projection = ResumeContext::for_projection(
            false,
            false,
            Some(harness),
            Some("claude-code"),
            meta.resume.as_ref(),
            &Default::default(),
        );
        let options = derive_assessment(&projection).options;
        assert_eq!(
            options
                .iter()
                .filter(|option| option.available)
                .map(|option| option.strategy.clone())
                .collect::<Vec<_>>(),
            if exact {
                vec![ResumeStrategy::Exact]
            } else {
                vec![]
            }
        );
    }

    fn seed(store: &MetadataStore) {
        let mut meta = crate::test_support::test_session_metadata(
            SESSION,
            "Manual",
            "workspace",
            "running",
            "now",
            "now",
        );
        meta.harness = "claude-code".into();
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        store.try_write_session(&meta).unwrap();
        assert_eq!(save(store, OLD), HarnessSessionMergeResult::Accepted);
    }

    fn hook(name: &str, id: &str) -> Vec<u8> {
        let field = if name == "SessionEnd" {
            "reason"
        } else {
            "source"
        };
        serde_json::to_vec(
            &serde_json::json!({"hook_event_name":name,"session_id":id,(field):"clear"}),
        )
        .unwrap()
    }

    #[test]
    fn null_hook_fields_are_invalid() {
        for (event, opposite) in [("SessionEnd", "source"), ("SessionStart", "reason")] {
            let bytes = hook(event, OLD);
            assert!(clear_id(&bytes, event).is_some());
            for field in ["agent_id", "agent_type", opposite] {
                let mut data: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                data[field] = serde_json::Value::Null;
                assert!(
                    clear_id(&serde_json::to_vec(&data).unwrap(), event).is_none(),
                    "{event} {field}"
                );
            }
        }
    }

    #[test]
    fn clear_payload_requires_matching_event_and_root() {
        let end = hook("SessionEnd", OLD);
        assert!(clear_id(&end, "SessionStart").is_none());
        assert!(clear_id(&hook("SessionStart", NEW), "SessionEnd").is_none());
        for (field, value) in [
            ("agent_id", "child"),
            ("agent_type", "nested"),
            ("reason", "resume"),
            ("source", "clear"),
            ("session_id", "invalid"),
        ] {
            let mut event: serde_json::Value = serde_json::from_slice(&end).unwrap();
            event[field] = value.into();
            assert!(clear_id(&serde_json::to_vec(&event).unwrap(), "SessionEnd").is_none());
        }
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        seed(&store);
        assert!(Armed::prepare(&store, SESSION, ROOT, 4, OLD, &row(NEW)).is_none());
        let armed = Armed::prepare(&store, SESSION, ROOT, 4, OLD, &row(OLD)).unwrap();
        assert!(armed
            .end(ROOT, 4, &hook("SessionEnd", NEW), Instant::now())
            .is_none());
        assert_eq!(reopen(dir.path()).as_deref(), Some(OLD));
        assert_recovery(dir.path(), false);
    }

    #[test]
    fn retirement_process_exit() {
        use crate::metadata::atomic_write::testing::{install, SyncPoint};
        const MODE: &str = "ORKWORKS_TEST_CLAUDE_CLEAR_EXIT";
        if let Ok(mode) = std::env::var(MODE) {
            std::fs::create_dir("disposable-clear").unwrap();
            let store = MetadataStore::new(std::path::Path::new("disposable-clear"));
            seed(&store);
            let armed = Armed::prepare(&store, SESSION, ROOT, 4, OLD, &row(OLD)).unwrap();
            let _fault = install(move |point, path| {
                if path.ends_with("claude-clear.json") && format!("{point:?}") == mode {
                    std::process::exit(73);
                }
                Ok(())
            });
            let _ = armed.end(ROOT, 4, &hook("SessionEnd", OLD), Instant::now());
            panic!("retirement never reached the requested sync boundary");
        }
        for point in [
            SyncPoint::File,
            #[cfg(unix)]
            SyncPoint::Directory,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .current_dir(dir.path())
                .env(MODE, format!("{point:?}"))
                .args([
                    "--exact",
                    "runtime::claude_clear::tests::retirement_process_exit",
                ])
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(73));
            let path = dir.path().join("disposable-clear");
            assert_eq!(
                reopen(&path).as_deref(),
                (point == SyncPoint::File).then_some(OLD)
            );
            assert_recovery(&path, false);
        }
    }

    #[test]
    fn owned_child_across_repeated_clears_and_exit() {
        use std::process::{Command, Stdio};
        const CHILD: &str = "ORKWORKS_CLEAR_LIFETIME_FIXTURE";
        if std::env::var(CHILD).as_deref() == Ok("1") {
            // Close the pipe to let the child exit without a timer or signal.
            std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
            // Distinguish the child fixture from a filter matching zero tests.
            std::process::exit(74);
        }
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        seed(&store);
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "runtime::claude_clear::tests::owned_child_across_repeated_clears_and_exit",
            ])
            .env_clear()
            .env(CHILD, "1")
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let root = Root::sample(&mut child, 1).expect("live child with OS start time");
        assert_eq!(root.pid, child.id());
        let mut previous = Vec::new();
        const THIRD: &str = "98ab2ac4-d21b-4162-b62f-e75c39847a3e";
        for (epoch, bound, candidate) in [(4, OLD, NEW), (5, NEW, THIRD)] {
            let armed = Armed::prepare(
                &store,
                SESSION,
                root,
                epoch,
                bound,
                &inventory(root.pid, bound),
            )
            .unwrap();
            let pending = armed
                .end(
                    Root::sample(&mut child, 1).unwrap(),
                    epoch,
                    &hook("SessionEnd", bound),
                    Instant::now(),
                )
                .unwrap();
            assert_recovery(dir.path(), false);
            let probe = pending
                .start(
                    Root::sample(&mut child, 1).unwrap(),
                    epoch + 1,
                    &hook("SessionStart", candidate),
                    Instant::now(),
                    &previous,
                )
                .unwrap();
            let rows = inventory(root.pid, candidate);
            let verified = probe.verify_owned(&mut child, 1, epoch + 1, &rows).unwrap();
            assert_eq!(verified.to_string(), candidate);
            assert_eq!(
                save(&store, &verified.to_string()),
                HarnessSessionMergeResult::Accepted
            );
            assert_eq!(reopen(dir.path()).as_deref(), Some(candidate));
            assert_recovery(dir.path(), true);
            previous.push(Uuid::parse_str(bound).unwrap());
        }
        let pending = Armed::prepare(&store, SESSION, root, 6, THIRD, &inventory(root.pid, THIRD))
            .unwrap()
            .end(root, 6, &hook("SessionEnd", THIRD), Instant::now())
            .unwrap();
        let fresh = "bd90bd16-a67f-47e3-9135-633e9702bb6d";
        let probe = pending
            .start(
                root,
                7,
                &hook("SessionStart", fresh),
                Instant::now(),
                &previous,
            )
            .unwrap();
        let rows = inventory(root.pid, fresh);
        // wait() closes piped stdin before waiting.
        assert_eq!(child.wait().unwrap().code(), Some(74));
        assert!(probe.verify_owned(&mut child, 1, 7, &rows).is_none());
        assert_eq!(reopen(dir.path()), None);
        assert_recovery(dir.path(), false);
    }

    #[test]
    fn changed_inventory_start_keeps_recovery_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        seed(&store);
        let now = Instant::now();
        let probe = Armed::prepare(&store, SESSION, ROOT, 4, OLD, &row(OLD))
            .unwrap()
            .end(ROOT, 4, &hook("SessionEnd", OLD), now)
            .unwrap()
            .start(ROOT, 5, &hook("SessionStart", NEW), now, &[])
            .unwrap();
        let mut changed: serde_json::Value = serde_json::from_slice(&row(NEW)).unwrap();
        changed[0]["startedAt"] = 501.into();
        assert!(probe
            .verify(ROOT, 5, now, &serde_json::to_vec(&changed).unwrap())
            .is_none());
        assert_recovery(dir.path(), false);
    }

    #[test]
    fn retirement_survives_reopen_and_failed_replacement() {
        let now = Instant::now();
        for failure in ["prepare", "superseded", "retire", "replace", "none"] {
            let dir = tempfile::tempdir().unwrap();
            let store = MetadataStore::new(dir.path());
            seed(&store);
            let block = || {
                std::fs::create_dir_all(
                    store.sessions_dir().join("claude-clear.json.write-blocked"),
                )
                .unwrap()
            };
            if failure == "prepare" {
                block();
                assert!(Armed::prepare(&store, SESSION, ROOT, 4, OLD, &row(OLD)).is_none());
                assert_eq!(reopen(dir.path()).as_deref(), Some(OLD));
                continue;
            }
            let armed = Armed::prepare(&store, SESSION, ROOT, 4, OLD, &row(OLD)).unwrap();
            assert_recovery(dir.path(), false);
            let end = hook("SessionEnd", OLD);
            if failure == "superseded" {
                assert_eq!(save(&store, NEW), HarnessSessionMergeResult::Accepted);
                assert!(armed.end(ROOT, 4, &end, now).is_none());
                assert_eq!(reopen(dir.path()).as_deref(), Some(NEW));
                continue;
            }
            if failure == "retire" {
                block();
                assert!(armed.end(ROOT, 4, &end, now).is_none());
                assert_eq!(reopen(dir.path()).as_deref(), Some(OLD));
                assert_recovery(dir.path(), false);
                continue;
            }
            let pending = armed.end(ROOT, 4, &end, now).unwrap();
            assert_eq!(reopen(dir.path()), None);
            assert_recovery(dir.path(), false);
            assert!(
                !MetadataStore::new(dir.path())
                    .read_session(SESSION)
                    .unwrap()
                    .resume
                    .unwrap()
                    .latest_fallback
            );
            let probe = pending
                .start(ROOT, 5, &hook("SessionStart", NEW), now, &[])
                .unwrap();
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
                assert_recovery(dir.path(), false);
            } else {
                assert_eq!(
                    save(&store, &id.to_string()),
                    HarnessSessionMergeResult::Accepted
                );
                assert_eq!(reopen(dir.path()).as_deref(), Some(NEW));
                assert_recovery(dir.path(), true);
            }
        }
    }
}
