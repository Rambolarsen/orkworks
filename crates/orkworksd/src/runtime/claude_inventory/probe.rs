//! Qualification only. The caller supplies an isolated fixture executable
//! and disposable home. No executable lookup or production hook dispatch.
use super::{observation, MAX_BYTES};
use crate::probe_process::{self, ProbePolicy};
use crate::runtime::{claude_process::Sample, prompt_authority::PromptAuthorityRegistry};
use std::{
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

struct Probe<'a> {
    registry: &'a PromptAuthorityRegistry,
    session: &'a str,
    generation: &'a str,
    executable: &'a Path,
    home: &'a Path,
}

// Neither command output nor unrelated session metadata crosses this boundary.
struct Match {
    root: Sample,
    started_at: u64,
    native_id: uuid::Uuid,
}

impl Match {
    fn follows(&self, old: &Self) -> bool {
        self.root.continues(&old.root)
            && self.native_id != old.native_id
            && self.started_at == old.started_at
    }
}

impl Probe<'_> {
    // The fixture models authenticated reports. Verify the existing binding
    // before admitting the end and never adopt the inventory ID as a binding.
    async fn end(&self, bound: &str) -> Option<Match> {
        if !self
            .registry
            .native_id_matches(self.session, "claude-code", self.generation, bound)
        {
            return None;
        }
        let baseline = self.sample(bound).await?;
        let root = self
            .registry
            .sample_claude_root(self.session, self.generation)?;
        if !root.continues(&baseline.root) {
            return None;
        }
        self.registry
            .observe_claude_clear_end(
                self.session,
                self.generation,
                bound,
                Instant::now(),
                Some(root),
            )
            .then_some(baseline)
    }

    async fn start(&self, baseline: Match, candidate: &str) -> bool {
        let root = self
            .registry
            .sample_claude_root(self.session, self.generation);
        if self
            .registry
            .observe_claude_clear_start(self.session, self.generation, candidate, root)
            != Some(true)
        {
            return false;
        }
        self.sample(candidate).await.is_some_and(|current| {
            current.follows(&baseline)
                && baseline.root.at.elapsed()
                    < crate::runtime::prompt_authority::CLAUDE_CLEAR_WINDOW
                && self.registry.native_id_matches(
                    self.session,
                    "claude-code",
                    self.generation,
                    &baseline.native_id.to_string(),
                )
        })
    }

    async fn sample(&self, native_id: &str) -> Option<Match> {
        let id = uuid::Uuid::try_parse(native_id).ok()?;
        if id.is_nil()
            || id.to_string() != native_id
            || !self.executable.is_absolute()
            || !self.home.is_absolute()
        {
            return None;
        }
        let sample = || {
            self.registry
                .sample_claude_root(self.session, self.generation)
        };
        let before = sample()?;
        let start = Instant::now();
        let timeout = Duration::from_millis(500);
        let output = probe_process::run(
            Command::new("/usr/bin/sandbox-exec")
                .args([
                    "-p",
                    "(version 1)(allow default)(deny network*)(deny file-write*)",
                ])
                .arg(self.executable)
                .args(["agents", "--json"])
                .env_clear()
                .env("HOME", self.home)
                .env("PATH", "/usr/bin:/bin")
                .current_dir(self.home),
            ProbePolicy {
                max_bytes: MAX_BYTES,
                reject_overflow: true,
                require_success: true,
            },
            timeout,
        )
        .await
        .ok()?;
        if !output.stderr.is_empty() {
            return None;
        }
        let row = observation(&output.stdout, before.pid, native_id).ok()?;
        drop(output);
        let root = sample()?;
        if !root.continues(&before) || start.elapsed() >= timeout {
            return None;
        }
        Some(Match {
            root,
            started_at: row.started_at,
            native_id: id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, process::Stdio};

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
        let baseline = probe.end(OLD).await.unwrap();
        assert!(probe.sample(NEW).await.is_none());
        rows(NEW, 124);
        assert!(!probe.start(baseline, NEW).await);
        assert!(probe.end(NEW).await.is_none());
        rows(OLD, 123);
        let baseline = probe.end(OLD).await.unwrap();
        rows(NEW, 123);
        assert!(probe.start(baseline, NEW).await);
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
        let baseline = probe.end(OLD).await.unwrap();
        rows(NEW, 123);
        let (matched, ()) = tokio::join!(biased;
            probe.start(baseline, NEW),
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
}
