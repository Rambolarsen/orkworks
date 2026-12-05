use std::collections::HashMap;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[cfg(test)]
thread_local! {
    pub(crate) static CWD_PROBE_COUNTS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// Resolves the current working directory of every given pid in one
/// `sysinfo` scan, cross-platform (Linux/macOS/Windows) — so a poll covering
/// N sessions costs one OS process-table probe rather than N. Pids that are
/// gone, denied, or unsupported are simply absent from the returned map.
pub fn live_cwds(pids: &[u32]) -> HashMap<u32, String> {
    if pids.is_empty() {
        return HashMap::new();
    }
    #[cfg(test)]
    CWD_PROBE_COUNTS.with(|counts| {
        let (batches, singles) = counts.get();
        counts.set(if pids.len() == 1 {
            (batches, singles + 1)
        } else {
            (batches + 1, singles)
        });
    });
    let targets: Vec<Pid> = pids.iter().copied().map(Pid::from_u32).collect();
    let mut system = System::new();
    // `cwd` isn't collected by default; opt in explicitly rather than paying
    // for a full-process refresh.
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&targets),
        true,
        ProcessRefreshKind::nothing().with_cwd(UpdateKind::Always),
    );
    targets
        .into_iter()
        .filter_map(|pid| {
            system
                .process(pid)
                .and_then(|process| process.cwd())
                .map(|path| (pid.as_u32(), path.display().to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};

    struct FixtureChild(Child);

    impl FixtureChild {
        fn spawn(dir: &Path) -> Self {
            Self(
                sleep_command()
                    .current_dir(dir)
                    .stdin(Stdio::null())
                    .spawn()
                    .expect("spawn short-lived child"),
            )
        }

        fn id(&self) -> u32 {
            self.0.id()
        }
    }

    impl Drop for FixtureChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn assert_cwd(resolved: Option<&String>, expected: &Path) {
        let resolved = PathBuf::from(resolved.expect("live_cwds should resolve a running process"));
        assert_eq!(
            resolved.canonicalize().unwrap(),
            expected.canonicalize().unwrap()
        );
    }

    #[test]
    fn live_cwd_resolves_a_running_child_process() {
        let dir = tempfile::tempdir().unwrap();
        let child = FixtureChild::spawn(dir.path());
        let resolved = live_cwds(&[child.id()]);

        assert_cwd(resolved.get(&child.id()), dir.path());
    }

    #[test]
    fn live_cwds_resolves_multiple_pids_in_one_batched_scan() {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let child_a = FixtureChild::spawn(dir_a.path());
        let child_b = FixtureChild::spawn(dir_b.path());
        let resolved = live_cwds(&[child_a.id(), child_b.id()]);

        assert_eq!(resolved.len(), 2);
        assert_cwd(resolved.get(&child_a.id()), dir_a.path());
        assert_cwd(resolved.get(&child_b.id()), dir_b.path());
    }

    #[test]
    fn live_cwds_of_empty_slice_does_no_probing_and_returns_empty() {
        assert!(live_cwds(&[]).is_empty());
    }

    #[test]
    fn live_cwds_omits_a_pid_once_the_process_has_exited() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = FixtureChild::spawn(dir.path());
        let pid = child.id();
        child.0.kill().expect("kill child");
        child.0.wait().expect("wait for child exit");

        assert!(!live_cwds(&[pid]).contains_key(&pid));
    }

    #[cfg(unix)]
    fn sleep_command() -> Command {
        // Resolve the sleeper once, validating existence, and spawn it by
        // absolute path: a bare `sleep` would make the child exec search
        // PATH in the parent environ, which concurrently-running
        // env-mutating tests (FakePath/FakeHome/PEON_* helpers) can tear
        // into a spurious ENOENT. Resolution-time existence checks also
        // keep hosts without an FHS /bin (e.g. NixOS) working.
        let mut candidates: Vec<std::path::PathBuf> = std::env::var_os("PATH")
            .map(|path| {
                std::env::split_paths(&path)
                    .map(|directory| directory.join("sleep"))
                    .collect()
            })
            .unwrap_or_default();
        candidates.push("/bin/sleep".into());
        candidates.push("/usr/bin/sleep".into());
        let resolved = candidates.iter().find(|candidate| candidate.is_file());
        match resolved {
            Some(resolved) => {
                let mut command = Command::new(resolved);
                command.arg("5");
                command
            }
            None => panic!(
                "no sleep binary found for procfs tests, searched: {:?}",
                candidates
            ),
        }
    }

    #[cfg(windows)]
    fn sleep_command() -> Command {
        // timeout.exe exits immediately with redirected stdin. Reuse this
        // executable to keep the Windows child independent of console input.
        let mut command = Command::new(std::env::current_exe().expect("locate test executable"));
        command
            .args([
                "--ignored",
                "--exact",
                "procfs::tests::windows_cwd_fixture_child",
            ])
            .stdout(Stdio::null());
        command
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "spawned by the process working-directory tests"]
    fn windows_cwd_fixture_child() {
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
}
