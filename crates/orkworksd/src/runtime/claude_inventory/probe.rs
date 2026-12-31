//! Read-only comparison. Never expose the inventory or adopt a reported ID.
use super::{observation, MAX_BYTES};
use crate::probe_process::{self, ProbePolicy};
use crate::runtime::{claude_process::Sample, prompt_authority::PromptAuthorityRegistry};
use std::{process::Command, time::Duration};

#[cfg(target_arch = "aarch64")]
static INVENTORY_LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

const BUDGET: Duration = Duration::from_millis(500);

async fn read(
    cmd: &mut Command,
    pid: u32,
    native: &str,
    budget: Duration,
) -> Option<super::Observation> {
    let output = probe_process::run(
        cmd,
        ProbePolicy {
            max_bytes: MAX_BYTES,
            reject_overflow: true,
            require_success: true,
        },
        budget,
    )
    .await
    .ok()?;
    if !output.stderr.is_empty() {
        return None;
    }
    observation(&output.stdout, pid, native).ok()
}

#[cfg(target_arch = "aarch64")]
impl PromptAuthorityRegistry {
    pub(crate) async fn compare_inventory(
        &self,
        session: &str,
        generation: &str,
        native: &str,
        end: bool,
        before: &mut Sample,
    ) -> bool {
        let (reject, started) = self
            .compare_with(session, generation, native, end, before, async {
                Self::inventory_sample(native, before, BUDGET)
                    .await
                    .map(|row| row.started_at)
            })
            .await;
        before.inventory_start = started;
        reject
    }

    async fn compare_with(
        &self,
        session: &str,
        generation: &str,
        native: &str,
        end: bool,
        before: &Sample,
        probe: impl std::future::Future<Output = Option<u64>>,
    ) -> (bool, Option<u64>) {
        if !self.inventory_eligible(session, generation, native, end, before) {
            return (false, None);
        }
        // An admitted start is already a different ID with no typed
        // reservation. Freeze its rejection before yielding to the probe.
        let reject_registration = !end;
        let started = probe.await.filter(|_| {
            self.sample_claude_root(session, generation)
                .is_some_and(|after| after.continues(before))
                && before.at.elapsed() < BUDGET
                && self.inventory_eligible(session, generation, native, end, before)
        });
        (reject_registration, started)
    }

    async fn with_inventory_slot<T>(
        probe: impl std::future::Future<Output = Option<T>>,
    ) -> Option<T> {
        let _permit = INVENTORY_LIMIT.try_acquire().ok()?;
        probe.await
    }

    pub(super) async fn inventory_sample(
        native: &str,
        before: &Sample,
        budget: Duration,
    ) -> Option<super::Observation> {
        use crate::privacy_authority::InventoryImage;
        Self::with_inventory_slot(async {
            let id = uuid::Uuid::try_parse(native).ok()?;
            if id.is_nil() || id.to_string() != native {
                return None;
            }
            let image = before.image.upgrade()?.get()?.clone();
            if !InventoryImage::supports(before.pid) {
                return None;
            }
            let mut cmd = image.command()?;
            let row = tokio::time::timeout(budget, read(&mut cmd, before.pid, native, budget))
                .await
                .ok()??;
            (InventoryImage::supports(before.pid) && image.current()).then_some(row)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Stdio, time::Instant};

    struct Probe<'a> {
        registry: &'a PromptAuthorityRegistry,
        session: &'a str,
        generation: &'a str,
        executable: &'a Path,
        home: &'a Path,
    }

    impl Probe<'_> {
        async fn sample(&self, native: &str) -> Option<Sample> {
            let mut before = self
                .registry
                .sample_claude_root(self.session, self.generation)?;
            let mut cmd = Command::new("/usr/bin/sandbox-exec");
            cmd.args([
                "-p",
                "(version 1)(allow default)(deny network*)(deny file-write*)",
            ])
            .arg(self.executable)
            .args(["agents", "--json"])
            .env_clear()
            .env("HOME", self.home)
            .env("PATH", "/usr/bin:/bin")
            .current_dir(self.home);
            before.inventory_start =
                Some(read(&mut cmd, before.pid, native, BUDGET).await?.started_at);
            let after = self
                .registry
                .sample_claude_root(self.session, self.generation)?;
            after.continues(&before).then_some(before)
        }

        async fn end(&self, bound: &str) -> Option<()> {
            let before = self
                .registry
                .sample_claude_root(self.session, self.generation)?;
            if !self.registry.inventory_eligible(
                self.session,
                self.generation,
                bound,
                true,
                &before,
            ) {
                return None;
            }
            let sample = self.sample(bound).await?;
            self.registry
                .observe_claude_clear_end(
                    self.session,
                    self.generation,
                    bound,
                    Instant::now(),
                    Some(sample),
                )
                .then_some(())
        }

        async fn start(&self, candidate: &str) -> bool {
            let Some(before) = self
                .registry
                .sample_claude_root(self.session, self.generation)
            else {
                return false;
            };
            if !self.registry.inventory_eligible(
                self.session,
                self.generation,
                candidate,
                false,
                &before,
            ) {
                return false;
            }
            let sample = self.sample(candidate).await;
            self.registry
                .observe_claude_clear_start(self.session, self.generation, candidate, sample)
                .is_some_and(|pair| pair.inventory_matched)
        }
    }
    const OLD: &str = "bca03a1b-a9b2-4441-b03e-14a78803b1d4";
    const NEW: &str = "39dc905e-92db-4173-ac87-60ac5bfa3d39";

    fn fixture(path: &Path, body: &str) {
        let script = format!(
            r#"#!/bin/sh
[ "$#" = 2 ] && [ "$1" = agents ] && [ "$2" = --json ] || exit 1
[ -z "$ORKWORKS_REPORT_TOKEN$ANTHROPIC_API_KEY$CLAUDE_CONFIG_DIR" ] || exit 2
{body}
"#
        );
        fs::write(path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn setup<'a>(
        registry: &'a PromptAuthorityRegistry,
        home: &'a Path,
        path: &'a Path,
    ) -> (
        Probe<'a>,
        std::process::Child,
        crate::runtime::claude_process::Owner,
    ) {
        fixture(path, "exec /bin/cat rows");
        let child = Command::new("/bin/cat")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        registry.issue_with_native_id("s", "claude-code", "gen", Some(OLD));
        let owner = registry.attach_claude_root("s", "gen", &child).unwrap();
        let probe = Probe {
            registry,
            session: "s",
            generation: "gen",
            executable: path,
            home,
        };
        (probe, child, owner)
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn claude_escape_requires_standalone_input_and_never_confirms_parent_stop() {
        use crate::runtime::prompt_authority::{ClaudeJobs::*, ClaudePrompt, TaskPresence::Empty};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture");
        let registry = PromptAuthorityRegistry::default();
        let (_probe, mut child, _owner) = setup(&registry, dir.path(), &path);
        let escape = || registry.claude_escape("s", "\x1b", false);
        for data in ["", "\x1b[A", "\x1bx", "paste\x1b", "\x1b\x1b"] {
            assert!(registry.claude_escape("s", data, false).is_none());
        }
        assert!(registry.claude_escape("s", "\x1b", true).is_none());
        let (generation, native, first) = escape().unwrap();
        assert_eq!((generation.as_str(), native.as_str()), ("gen", OLD));
        assert!(first.current() && !first.active && !first.empty_parent);
        registry.claude_submission("s", "gen", OLD, (1, 0), ClaudePrompt::fixture(1));
        let report = |event| {
            registry
                .observe_claude_jobs("s", "gen", OLD, event, ClaudePrompt::fixture(1), (1, 0))
                .unwrap()
        };
        report(SubagentStart {
            agent: "a".repeat(64),
        });
        assert!(!first.current());
        let waiting = escape().unwrap().2;
        assert!(waiting.active && !waiting.empty_parent);
        let stop = report(Stop { tasks: Empty }).completion.unwrap();
        assert!(!waiting.current());
        assert!(!escape().unwrap().2.empty_parent);
        assert!(stop.current());
        assert!(registry.reserve_reset("s", "claude-code", "/clear"));
        assert!(escape().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn claude_completion_is_superseded_by_jobs_reset_and_replacement() {
        use crate::runtime::prompt_authority::{ClaudeJobs::*, ClaudePrompt, TaskPresence::Empty};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture");
        let registry = PromptAuthorityRegistry::default();
        let (_probe, mut child, _owner) = setup(&registry, dir.path(), &path);
        registry.claude_submission("s", "gen", OLD, (1, 0), ClaudePrompt::fixture(1));
        let report = |event| {
            registry
                .observe_claude_jobs("s", "gen", OLD, event, ClaudePrompt::fixture(1), (1, 0))
                .unwrap()
        };
        let parent = || report(Stop { tasks: Empty }).completion.unwrap();
        let first = parent();
        assert!(first.current());
        assert!(first.empty_parent);
        let agent = "a".repeat(64);
        assert!(report(SubagentStart {
            agent: agent.clone()
        })
        .completion
        .is_none());
        assert!(!first.current());
        let waiting = parent();
        assert!(waiting.active);
        let last = report(SubagentStop {
            agent,
            tasks: Empty,
        })
        .completion
        .unwrap();
        assert!(!waiting.current());
        assert!(!last.active && !last.empty_parent);
        let second = parent();
        assert!(!last.current());
        assert!(registry.reserve_reset("s", "claude-code", "/clear"));
        assert!(!second.current());
        registry.issue_with_native_id("s", "claude-code", "gen", Some(OLD));
        let third = parent();
        registry.issue_with_native_id("s", "claude-code", "gen", Some(OLD));
        assert!(!third.current());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[cfg(target_arch = "aarch64")]
    #[tokio::test]
    async fn claude_untyped_start_cannot_join_a_reset_reserved_during_inventory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture");
        let registry = PromptAuthorityRegistry::default();
        let (_, mut child, _owner) = setup(&registry, dir.path(), &path);
        let mut bound = registry.sample_claude_root("s", "gen").unwrap();
        bound.inventory_start = Some(42);
        assert!(registry.observe_claude_clear_end("s", "gen", OLD, Instant::now(), Some(bound)));
        let before = registry.sample_claude_root("s", "gen").unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let (decision, ()) = tokio::join!(biased;
            registry.compare_with("s","gen",NEW,false,&before,async {rx.await.ok()}),
            async {
                assert!(registry.reserve_reset("s","claude-code","/clear"));
                tx.send(42).unwrap();
            }
        );
        assert_eq!(decision, (true, None));
        assert_eq!(registry.acknowledge_reset("s"), Some(None));
        assert!(child.wait().unwrap().success());
    }

    #[tokio::test]
    async fn inventory_probe_requires_a_continuous_owned_child_and_unique_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture");
        let registry = PromptAuthorityRegistry::default();
        let (probe, mut child, owner) = setup(&registry, dir.path(), &path);
        let pid = child.id();
        let rows = |id: &str, started: u64| {
            let data = serde_json::json!([
                {"kind":"interactive","startedAt":started,"sessionId":id,"pid":pid,"status":"idle"},
                {"kind":"interactive","startedAt":42,"sessionId":"unrelated","pid":pid+1,"status":"busy","name":"private"}
            ]);
            fs::write(dir.path().join("rows"), data.to_string()).unwrap();
        };
        rows(OLD, 123);
        probe.end(OLD).await.unwrap();
        assert!(probe.sample(NEW).await.is_none());
        rows(NEW, 124);
        assert!(!probe.start(NEW).await);
        assert!(probe.end(NEW).await.is_none());
        rows(OLD, 123);
        probe.end(OLD).await.unwrap();
        rows(NEW, 123);
        assert!(probe.start(NEW).await);
        assert!(registry.native_id_matches("s", "claude-code", "gen", OLD));
        assert_eq!(registry.epoch("s"), Some(0));
        for body in [
            "/bin/cat rows; exit 1",
            "echo broken",
            "echo warning >&2; /bin/cat rows",
            "exec /usr/bin/head -c 262145 /dev/zero",
            "exec /bin/sleep 5",
        ] {
            fixture(&path, body);
            assert!(probe.sample(NEW).await.is_none());
        }
        assert!(registry.native_id_matches("s", "claude-code", "gen", OLD));
        assert_eq!(registry.epoch("s"), Some(0));
        fixture(&path, "exec /bin/cat rows");
        rows(OLD, 123);
        probe.end(OLD).await.unwrap();
        rows(NEW, 123);
        let (matched, ()) = tokio::join!(biased;
            probe.start(NEW),
            async { registry.revoke("s", "gen"); }
        );
        assert!(!matched);
        assert!(probe.sample(NEW).await.is_none());
        assert!(child.wait().unwrap().success());
        drop(owner);
    }

    #[tokio::test]
    async fn inventory_probe_rejects_exit_even_before_waiter_marker_drops() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture");
        let registry = PromptAuthorityRegistry::default();
        let (probe, mut child, owner) = setup(&registry, dir.path(), &path);
        let data = serde_json::json!([
            {"kind":"interactive","startedAt":123,"sessionId":OLD,"pid":child.id(),"status":"idle"}
        ]);
        fs::write(dir.path().join("rows"), data.to_string()).unwrap();
        assert!(probe.sample(OLD).await.is_some());
        assert!(child.wait().unwrap().success());
        assert!(registry.native_id_matches("s", "claude-code", "gen", OLD));
        assert!(probe.sample(OLD).await.is_none());
        drop(owner);
    }

    #[cfg(target_arch = "aarch64")]
    #[tokio::test]
    async fn claude_contended_clear_probe_never_invents_a_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture");
        let registry = PromptAuthorityRegistry::default();
        let (_probe, mut child, _owner) = setup(&registry, dir.path(), &path);
        let before = registry.sample_claude_root("s", "gen").unwrap();
        let busy = INVENTORY_LIMIT.acquire().await.unwrap();
        let sample = || {
            registry.compare_with(
                "s",
                "gen",
                OLD,
                true,
                &before,
                PromptAuthorityRegistry::with_inventory_slot(async { Some(42) }),
            )
        };
        assert_eq!(sample().await, (false, None));
        drop(busy);
        assert_eq!(sample().await, (false, Some(42)));
        assert!(registry.native_id_matches("s", "claude-code", "gen", OLD));
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
