//! Test-only exact child isolation for fixtures that use real Git/libgit2.
use super::FakeHome;
use crate::probe_process::{self, ProbePolicy};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const CHILD: &str = "ORKWORKS_ISOLATED_GIT_FIXTURE_CHILD";

// Set once in an exact fixture child, before application paths are resolved.
static INSTALLATION_HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub(crate) fn bind_installation_home(home: &Path) {
    assert!(std::env::var_os(CHILD).is_some());
    assert_eq!(std::env::var_os("HOME").as_deref(), Some(home.as_os_str()));
    INSTALLATION_HOME.set(home.to_path_buf()).unwrap();
}

pub(crate) fn installation_home() -> Option<&'static Path> {
    INSTALLATION_HOME.get().map(PathBuf::as_path)
}

/// Parent owns the private home; the exact child restores HOME after a
/// deliberate independent panic and executes its original fixture assertions.
pub(crate) async fn home(name: &str, prefix: &str, fixture_file: &str) -> Option<PathBuf> {
    const RESTORED: &str = "isolated Git fixture home restored";
    if let Some(child_test) = std::env::var_os(CHILD) {
        assert_eq!(child_test, name);
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(home.parent(), Some(std::env::temp_dir().as_path()));
        assert!(home
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(prefix));
        let unrelated = tempfile::tempdir().unwrap();
        let failure = std::panic::catch_unwind(|| {
            let _home = FakeHome::set(unrelated.path());
            panic!("intentional unrelated Git fixture failure");
        });
        assert_eq!(
            failure.unwrap_err().downcast_ref::<&str>().copied(),
            Some("intentional unrelated Git fixture failure")
        );
        assert_eq!(std::env::var_os("HOME").as_deref(), Some(home.as_os_str()));

        // libgit2 does not honor all Git CLI configuration variables.
        // SAFETY: this exact-test child has no other tests or Git callers;
        // this runs before opening a repository or starting Git work.
        for level in [
            git2::ConfigLevel::System,
            git2::ConfigLevel::Global,
            git2::ConfigLevel::XDG,
            git2::ConfigLevel::ProgramData,
        ] {
            unsafe { git2::opts::set_search_path(level, &home.join("empty-git")) }.unwrap();
        }
        println!("{RESTORED}");
        return Some(home);
    }

    let home = tempfile::Builder::new().prefix(prefix).tempdir().unwrap();
    let empty = home.path().join("empty-git");
    fs::create_dir(&empty).unwrap();
    let config = home.path().join("empty.gitconfig");
    fs::write(&config, "").unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    // No inherited repository routing, Git config overrides or hooks.
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            command.env_remove(key);
        }
    }
    command
        .args(["--exact", name, "--nocapture"])
        .current_dir(home.path())
        .env(CHILD, name)
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join("xdg"))
        .env("GIT_CONFIG_GLOBAL", &config)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TEMPLATE_DIR", &empty)
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "core.hooksPath")
        .env("GIT_CONFIG_VALUE_0", &empty);
    #[cfg(windows)]
    command
        .env("USERPROFILE", home.path())
        .env("APPDATA", home.path().join("appdata"))
        .env("LOCALAPPDATA", home.path().join("localappdata"))
        .env_remove("HOMEDRIVE")
        .env_remove("HOMEPATH");

    // The outer deadline bounds the fixture process. On Unix, inner Git
    // probes use their own process groups and deadlines; an abrupt outer
    // termination cannot guarantee cleanup of those separate groups.
    let service = probe_process::ProbeService::new().unwrap();
    let (output, ok) = service
        .run_allowing_failure(
            &mut command,
            ProbePolicy {
                max_bytes: 1024 * 1024,
                reject_overflow: true,
                require_success: false,
            },
            Duration::from_secs(180),
        )
        .await
        .expect("bounded exact Git fixture child");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let restored = stdout.contains(RESTORED);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let poisoned = stderr.contains("PoisonError");
    // Keep only a numeric source location, never raw child stderr or paths.
    let location_marker = format!("{fixture_file}:");
    let fixture_line = stderr
        .lines()
        .filter_map(|line| {
            let (_, location) = line.rsplit_once(&location_marker)?;
            location.split(':').next()?.parse::<u32>().ok()
        })
        .last();
    assert!(
        ok && restored && stdout.contains("test result: ok. 1 passed; 0 failed;"),
        "isolated Git fixture {name} failed (home restored: {restored}, poison error: {poisoned}, fixture line: {fixture_line:?})"
    );
    None
}
