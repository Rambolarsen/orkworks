mod erasure;

use super::*;
use crate::metadata::MetadataStore;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::process::Command;
use std::rc::Rc;

const CONFIRM_SWITCH: &str = "agents stopped\nswitch\n";
const CONFIRM_BACKUP: &str = "agents stopped\nbackup\n";
const CONFIRM_RESTORE: &str = "agents stopped\nrestore\n";

const CREATED: &str = "2026-01-01T00:00:00Z";

/// A made-up home folder and workspace. The command never sees the real ones.
struct Fixture {
    _dirs: Vec<tempfile::TempDir>,
    host: Host,
    path: PathBuf,
    root: PathBuf,
}

fn host(home: &Path) -> Host {
    Host {
        home: home.to_path_buf(),
        agents: Box::new(Vec::new),
        free_space: Box::new(|_| Ok(u64::MAX)),
        switch_supported: true,
        at: Box::new(|_| {}),
    }
}

fn record(id: &str, status: &str, workspace: &Path) -> crate::metadata::SessionMetadata {
    let mut meta = crate::test_support::test_session_metadata(
        id,
        id,
        workspace.to_str().unwrap(),
        status,
        CREATED,
        CREATED,
    );
    let running = status == "running";
    meta.lifecycle = if running { "alive" } else { "dead" }.into();
    meta.lifecycle_phase = if running { "active" } else { "ended" }.into();
    meta
}

impl Fixture {
    fn new(sessions: &[(&str, &str)]) -> Self {
        let home = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let path = std::fs::canonicalize(repo.path()).unwrap();
        let root = std::fs::canonicalize(home.path())
            .unwrap()
            .join("workspaces")
            .join(workspace_hash(&path));
        let store = MetadataStore::new(&root);
        for (id, status) in sessions {
            store.try_write_session(&record(id, status, &path)).unwrap();
        }
        std::fs::create_dir_all(root.join("events")).unwrap();
        std::fs::write(root.join("events/a.terminal"), "output\r\n").unwrap();
        crate::workspace_runtime::write_origin_file_if_absent(&root, &path);
        Self {
            host: host(home.path()),
            _dirs: vec![home, repo],
            path,
            root,
        }
    }

    fn old_folder_session(&self, id: &str) -> PathBuf {
        let old = self.path.join(".orkworks/sessions");
        std::fs::create_dir_all(&old).unwrap();
        let file = old.join(format!("{id}.json"));
        std::fs::write(&file, "{}").unwrap();
        file
    }

    fn run(&self, request: Request, typed: &str) -> (Outcome<()>, String) {
        run(&self.host, request, typed)
    }

    fn switch(&self, typed: &str) -> (Outcome<()>, String) {
        self.run(Request::Switch(self.path.clone(), None), typed)
    }

    fn assert_needs_both_confirmations(&self, request: impl Fn() -> Request, action: &str) {
        let before = tree(&self.host.home);
        let (result, shown) = self.run(request(), &format!("{action}\n"));
        assert!(result.is_err(), "{action} alone was accepted");
        assert!(shown.contains("Type \"agents stopped\""), "{shown}");
        assert_eq!(tree(&self.host.home), before);

        let (result, shown) = self.run(request(), "agents stopped\n");
        assert!(result.is_err(), "missing {action} was accepted");
        assert!(shown.contains(&format!("Type \"{action}\"")), "{shown}");
        assert_eq!(tree(&self.host.home), before);
    }

    fn target(&self) -> Target {
        Target::find(&self.host, &self.path).unwrap()
    }

    fn uses_sqlite(&self) -> bool {
        matches!(
            self.target().assess(),
            MaintenanceRecoveryAssessment::NoRecoveryNeededFormat2 { .. }
        )
    }

    fn uses_json(&self) -> bool {
        self.target().assess() == MaintenanceRecoveryAssessment::NoRecoveryNeededLegacy
    }

    fn backups(&self) -> Vec<PathBuf> {
        saved_backups(&self.target())
            .into_iter()
            .map(|(path, _)| path)
            .collect()
    }
}

fn run(host: &Host, request: Request, typed: &str) -> (Outcome<()>, String) {
    let mut out = Vec::new();
    let outcome = execute(
        host,
        &mut Console {
            out: &mut out,
            input: &mut typed.as_bytes(),
            interactive: true,
        },
        request,
    );
    (outcome, String::from_utf8(out).unwrap())
}

fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.insert(path.clone(), Vec::new());
            files.extend(tree(&path));
        } else if entry.file_name() != ".sidecar.lock" {
            files.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    files
}

fn parsed(args: &[&str]) -> Outcome<Request> {
    parse(args.iter().map(|arg| std::ffi::OsString::from(*arg)))
}

#[test]
fn arguments_name_one_command_and_its_folders() {
    let folder = || PathBuf::from("w");
    assert_eq!(parsed(&[]), Ok(Request::Help));
    assert_eq!(parsed(&["inspect", "w"]), Ok(Request::Inspect(folder())));
    assert_eq!(
        parsed(&["switch", "w", "--backup-dir", "b"]),
        Ok(Request::Switch(folder(), Some("b".into())))
    );
    assert_eq!(
        parsed(&["recover", "--discard", "w"]),
        Ok(Request::Recover(folder(), Some(Resolution::Discard)))
    );
    assert_eq!(
        parsed(&["restore", "w", "b"]),
        Ok(Request::Restore(folder(), "b".into(), None))
    );
    for wrong in [
        &["switch"][..],
        &["switch", "w", "--yes"],
        &["switch", "w", "--finish"],
        &["switch", "a", "b"],
        &["restore", "w"],
        &["restore", "a", "b", "c"],
        &["inspect", "w", "--backup-dir", "b"],
        &["recover", "w", "--finish", "--discard"],
        &["erase", "w"],
    ] {
        assert!(parsed(wrong).is_err(), "{wrong:?}");
    }
}

#[test]
fn inspect_reports_the_storage_and_changes_nothing() {
    let fixture = Fixture::new(&[("a", "ended"), ("b", "running")]);
    fixture.old_folder_session("old");
    let before = tree(&fixture.root);

    let (outcome, said) = fixture.run(Request::Inspect(fixture.path.clone()), "");

    outcome.unwrap();
    for expected in [
        "Storage:    JSON files",
        "2 JSON records",
        "1 not recorded as ended",
        "1 sessions exist only in the old folder",
        "  - old",
    ] {
        assert!(said.contains(expected), "{expected:?} missing in:\n{said}");
    }
    assert_eq!(tree(&fixture.root), before);
    assert!(!fixture.root.join(".sidecar.lock").exists());

    fixture
        .switch("leave 1 behind\nagents stopped\nswitch\n")
        .0
        .unwrap();
    let before = tree(&fixture.root);
    let (outcome, said) = fixture.run(Request::Inspect(fixture.path.clone()), "");
    outcome.unwrap();
    assert!(said.contains("Storage:    SQLite"), "{said}");
    assert!(said.contains("Sessions:   2"), "{said}");
    assert!(said.contains("Backup:     "), "{said}");
    assert_eq!(tree(&fixture.root), before);
}

#[test]
fn inspect_of_an_unknown_workspace_creates_nothing() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let (outcome, said) = run(&host(home.path()), Request::Inspect(repo.path().into()), "");
    outcome.unwrap();
    assert!(said.contains("none yet"));
    assert!(tree(home.path()).is_empty());
    let (outcome, _) = run(
        &host(home.path()),
        Request::Switch(repo.path().into(), None),
        CONFIRM_SWITCH,
    );
    assert!(outcome.unwrap_err().contains("no saved data"));
    assert!(tree(home.path()).is_empty());
}

#[test]
fn switch_backs_up_then_opens_with_every_session() {
    let fixture = Fixture::new(&[("a", "ended"), ("b", "ended")]);
    let before = tree(&fixture.root);

    let (outcome, said) = fixture.switch(CONFIRM_SWITCH);

    outcome.unwrap();
    assert!(said.contains("2 sessions now live in SQLite"), "{said}");
    assert!(fixture.uses_sqlite());
    let after = tree(&fixture.root);
    assert!(before
        .iter()
        .all(|(path, bytes)| after.get(path) == Some(bytes)));
    let [backup] = &fixture.backups()[..] else {
        panic!("one backup expected")
    };
    let target = fixture.target();
    let saved = validate_workspace_backup(backup, &target.workspace).unwrap();
    assert!(matches!(
        saved.manifest.format,
        BackupFormatSummary::LegacyFormat1 {
            session_files: 2,
            ..
        }
    ));

    let again = fixture.switch(CONFIRM_SWITCH).0.unwrap_err();
    assert!(again.contains("already uses SQLite"), "{again}");
}

#[test]
fn ended_sessions_still_need_confirmation_before_switch() {
    let fixture = Fixture::new(&[("a", "ended")]);
    fixture
        .assert_needs_both_confirmations(|| Request::Switch(fixture.path.clone(), None), "switch");
}

#[test]
fn ended_sessions_still_need_confirmation_before_backup() {
    let fixture = Fixture::new(&[("a", "ended")]);
    fixture
        .assert_needs_both_confirmations(|| Request::Backup(fixture.path.clone(), None), "backup");
}

#[test]
fn nothing_happens_without_the_right_words_from_a_person() {
    let fixture = Fixture::new(&[("a", "ended")]);
    let before = tree(fixture._dirs[0].path());
    for typed in [
        "",
        "\n",
        "yes\n",
        "y\n",
        "Switch!\n",
        "agents stopped\n",
        "agents stopped\nyes\n",
    ] {
        let refusal = fixture.switch(typed).0.unwrap_err();
        assert!(refusal.contains("Nothing was changed"), "{refusal}");
    }
    let mut out = Vec::new();
    let refusal = execute(
        &fixture.host,
        &mut Console {
            out: &mut out,
            input: &mut CONFIRM_SWITCH.as_bytes(),
            interactive: false,
        },
        Request::Switch(fixture.path.clone(), None),
    )
    .unwrap_err();
    assert!(refusal.contains("needs a person"), "{refusal}");
    assert_eq!(tree(fixture._dirs[0].path()), before);
}

#[test]
fn sessions_only_in_the_old_folder_need_their_own_answer() {
    let fixture = Fixture::new(&[("a", "ended")]);
    let left = fixture.old_folder_session("old");
    fixture.old_folder_session("a");

    assert!(fixture.switch(CONFIRM_SWITCH).0.is_err());
    assert!(fixture.uses_json());

    fixture
        .switch("leave 1 behind\nagents stopped\nswitch\n")
        .0
        .unwrap();
    assert!(fixture.uses_sqlite());
    assert_eq!(std::fs::read(left).unwrap(), b"{}");
}

#[test]
fn an_old_folder_the_app_still_imports_is_not_left_behind() {
    let fixture = Fixture::new(&[]);
    fixture.old_folder_session("old");
    std::fs::write(fixture.path.join(".orkworks/workspace.json"), "{}").unwrap();

    let refusal = fixture
        .switch("leave 1 behind\nagents stopped\nswitch\n")
        .0
        .unwrap_err();

    assert!(refusal.contains("Open this workspace in OrkWorks once"));
    assert!(fixture.uses_json());
}

#[test]
fn the_confirmation_lists_sessions_never_recorded_as_ended() {
    let fixture = Fixture::new(&[("a", "running")]);
    let (outcome, said) = fixture.switch("switch\n");
    assert!(outcome.is_err());
    assert!(said.contains("never recorded as ended"), "{said}");
    assert!(fixture.uses_json());
    fixture.switch(CONFIRM_SWITCH).0.unwrap();
}

#[test]
fn a_running_agent_stops_every_change() {
    let mut fixture = Fixture::new(&[("a", "ended")]);
    let (outcome, _) = fixture.run(Request::Backup(fixture.path.clone(), None), CONFIRM_BACKUP);
    outcome.unwrap();
    let backup = fixture.backups().remove(0);
    let before = tree(fixture._dirs[0].path());
    fixture.host.agents = Box::new(|| {
        vec![Agent {
            pid: 7,
            name: "tool".into(),
            session: "a".into(),
        }]
    });
    for request in [
        Request::Switch(fixture.path.clone(), None),
        Request::Backup(fixture.path.clone(), None),
        Request::Restore(fixture.path.clone(), backup, None),
    ] {
        let refusal = fixture.run(request, "").0.unwrap_err();
        assert!(refusal.contains("tool (process 7, session a)"), "{refusal}");
    }
    assert_eq!(tree(fixture._dirs[0].path()), before);
}

#[test]
fn a_real_process_from_a_session_is_found() {
    const SESSION: &str = "maintenance-fixture";
    if std::env::var(SESSION_VARIABLE).as_deref() == Ok(SESSION) {
        // The parent closes the pipe when it finishes checking our environment.
        std::io::stdin().read_line(&mut String::new()).unwrap();
        return;
    }

    // macOS can hide the environment of system executables such as /bin/sleep.
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "session_store::maintenance::tests::a_real_process_from_a_session_is_found",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .env(SESSION_VARIABLE, SESSION)
        .spawn()
        .unwrap();
    // The child shows this process's image until it has started its own.
    let found = (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        running_agents()
            .iter()
            .any(|agent| agent.pid == child.id() && agent.session == SESSION)
    });
    // wait closes piped stdin before waiting for the child.
    assert!(child.wait().unwrap().success());
    assert!(found);
}

#[test]
fn an_open_workspace_is_left_alone() {
    let fixture = Fixture::new(&[("a", "ended")]);
    let _open = WorkspaceLease::acquire(&fixture.root).unwrap();
    for request in [
        Request::Inspect(fixture.path.clone()),
        Request::Switch(fixture.path.clone(), None),
        Request::Recover(fixture.path.clone(), None),
        Request::Backup(fixture.path.clone(), None),
    ] {
        let refusal = fixture.run(request, CONFIRM_SWITCH).0.unwrap_err();
        assert!(refusal.contains("Close OrkWorks"), "{refusal}");
    }
}

#[test]
fn too_little_space_is_refused_before_anything_is_written() {
    let mut fixture = Fixture::new(&[("a", "ended")]);
    let before = tree(fixture._dirs[0].path());
    fixture.host.free_space = Box::new(|_| Ok(MARGIN));
    let refusal = fixture.switch(CONFIRM_SWITCH).0.unwrap_err();
    assert!(refusal.contains("Not enough free disk space"), "{refusal}");
    assert_eq!(tree(fixture._dirs[0].path()), before);
}

#[cfg(windows)]
#[test]
fn a_drive_is_recognized_however_its_path_is_written() {
    let folder = tempfile::tempdir().unwrap();
    let resolved = std::fs::canonicalize(folder.path()).unwrap();
    assert!(disk_of(folder.path()).is_some());
    assert_eq!(disk_of(folder.path()), disk_of(&resolved));
}

#[cfg(windows)]
#[test]
fn shown_paths_have_no_prefix() {
    let fixture = Fixture::new(&[("a", "ended")]);
    let (outcome, said) = fixture.run(Request::Inspect(fixture.path.clone()), "");
    outcome.unwrap();
    assert!(!said.contains(r"\\?\"), "{said}");
    assert_eq!(readable(r"\\?\UNC\server\share"), r"\\server\share");
}

#[test]
fn a_backup_never_goes_inside_the_workspace() {
    let fixture = Fixture::new(&[("a", "ended")]);
    let inside = fixture.path.join("backups/here");
    let (outcome, _) = fixture.run(
        Request::Switch(fixture.path.clone(), Some(inside.clone())),
        CONFIRM_SWITCH,
    );
    assert!(outcome.unwrap_err().contains("inside the workspace folder"));
    assert!(!inside.exists());
}

#[test]
fn data_of_another_workspace_is_refused() {
    let fixture = Fixture::new(&[("a", "ended")]);
    std::fs::write(
        fixture.root.join("origin.json"),
        r#"{"canonical_path":"/elsewhere"}"#,
    )
    .unwrap();
    let refusal = fixture.switch(CONFIRM_SWITCH).0.unwrap_err();
    assert!(refusal.contains("belongs to /elsewhere"), "{refusal}");
}

#[test]
fn a_damaged_record_leaves_the_json_files_in_use() {
    let fixture = Fixture::new(&[("a", "ended")]);
    std::fs::write(fixture.root.join("sessions/bad.json"), "{").unwrap();
    let before = tree(&fixture.root);
    let refusal = fixture.switch(CONFIRM_SWITCH).0.unwrap_err();
    assert!(refusal.contains("sessions/bad.json"), "{refusal}");
    assert_eq!(tree(&fixture.root), before);
    assert!(fixture.backups().is_empty());
}

#[test]
fn an_unsupported_computer_can_inspect_but_not_switch() {
    let mut fixture = Fixture::new(&[("a", "ended")]);
    fixture.host.switch_supported = false;
    let refusal = fixture.switch(CONFIRM_SWITCH).0.unwrap_err();
    assert!(refusal.contains("not supported"), "{refusal}");
    let (outcome, _) = fixture.run(Request::Inspect(fixture.path.clone()), "");
    outcome.unwrap();
}

/// Changes a record at one step, as a writer that ignores the lease would.
fn change_record_at(fixture: &mut Fixture, step: Step) {
    let file = fixture.root.join("sessions/a.json");
    let path = fixture.path.clone();
    let done = Rc::new(RefCell::new(false));
    fixture.host.at = Box::new(move |reached| {
        if reached == step && !done.replace(true) {
            let mut changed = record("a", "ended", &path);
            changed.label = "changed".into();
            std::fs::write(&file, serde_json::to_vec(&changed).unwrap()).unwrap();
        }
    });
}

#[test]
fn a_record_changed_during_the_switch_stops_it() {
    for (step, made_backup) in [
        (
            Step::Capture(CaptureBoundary::AfterCopyBeforeDriftRecheck),
            false,
        ),
        // The backup is sealed after this, without the change.
        (Step::Capture(CaptureBoundary::BeforeSeal), true),
        (Step::Publish(PublishBoundary::BeforePublishDatabase), true),
        (
            Step::Publish(PublishBoundary::AfterPublishDatabaseBeforeMarker),
            true,
        ),
    ] {
        let mut fixture = Fixture::new(&[("a", "ended")]);
        change_record_at(&mut fixture, step);
        let refusal = fixture.switch(CONFIRM_SWITCH).0.unwrap_err();
        assert!(refusal.contains("sessions/a.json"), "{step:?}: {refusal}");
        // JSON is still current, so the newer record must stay in use.
        assert!(fixture.uses_json(), "{step:?}");
        assert_eq!(!fixture.backups().is_empty(), made_backup, "{step:?}");
        assert_eq!(refusal.contains("incomplete"), !made_backup, "{step:?}");
        let (outcome, said) = fixture.run(Request::Inspect(fixture.path.clone()), "");
        outcome.unwrap();
        assert_eq!(
            said.contains("incomplete"),
            !made_backup,
            "{step:?}: {said}"
        );
        fixture.switch(CONFIRM_SWITCH).0.unwrap();
    }
}

#[test]
fn restore_returns_to_the_backup_and_keeps_what_it_replaced() {
    let fixture = Fixture::new(&[("a", "ended")]);
    let before = tree(&fixture.root);
    fixture.switch(CONFIRM_SWITCH).0.unwrap();
    let backup = fixture.backups().remove(0);

    let request = || Request::Restore(fixture.path.clone(), backup.clone(), None);
    fixture.assert_needs_both_confirmations(request, "restore");
    assert!(fixture.run(request(), "yes\n").0.is_err());
    assert!(fixture.uses_sqlite());
    let (outcome, said) = fixture.run(request(), CONFIRM_RESTORE);
    outcome.unwrap();

    assert!(said.contains("Now:    SQLite, 1 sessions"), "{said}");
    assert!(said.contains("Backup: JSON files, 1 sessions"), "{said}");
    assert_eq!(tree(&fixture.root), before);
    let kept = std::fs::read_dir(fixture.target().backups.join("replaced"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let refusal = fixture
        .run(
            Request::Restore(fixture.path.clone(), kept, None),
            CONFIRM_RESTORE,
        )
        .0
        .unwrap_err();
    assert!(refusal.contains("cannot be restored"), "{refusal}");
    fixture.switch(CONFIRM_SWITCH).0.unwrap();
}

#[test]
fn restore_brings_back_a_lost_data_folder() {
    let fixture = Fixture::new(&[("a", "ended")]);
    let before = tree(&fixture.root);
    let (outcome, _) = fixture.run(Request::Backup(fixture.path.clone(), None), CONFIRM_BACKUP);
    outcome.unwrap();
    std::fs::remove_dir_all(&fixture.root).unwrap();
    let backup = fixture.backups().remove(0);
    let (outcome, said) = fixture.run(
        Request::Restore(fixture.path.clone(), backup, None),
        CONFIRM_RESTORE,
    );
    outcome.unwrap();
    assert!(said.contains("Now:    no saved data"), "{said}");
    assert_eq!(tree(&fixture.root), before);
}

const CHILD: &str = "ORKWORKS_MAINTENANCE_CRASH_FIXTURE";

/// Not a test of its own: the process that the crash tests kill.
#[test]
fn crash_child() {
    let Ok(plan) = std::env::var(CHILD) else {
        return;
    };
    let plan: Vec<&str> = plan.split('\n').collect();
    let [command, step, home, folder, backup] = plan[..] else {
        panic!("bad plan")
    };
    #[cfg(unix)]
    if step == "file limit" {
        let limit = libc::rlimit {
            rlim_cur: 200 * 1024,
            rlim_max: 200 * 1024,
        };
        // SAFETY: a valid limit for this child alone, and a write past it must
        // fail instead of ending the process.
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
        }
    }
    let mut host = host(Path::new(home));
    let step = step.to_owned();
    host.at = Box::new(move |reached| {
        if format!("{reached:?}") == step {
            // No unwinding, destructors or flushing, as in a kill.
            std::process::abort();
        }
    });
    let request = match command {
        "switch" => Request::Switch(folder.into(), None),
        _ => Request::Restore(folder.into(), backup.into(), None),
    };
    run(&host, request, &format!("agents stopped\n{command}\n"))
        .0
        .unwrap();
}

fn kill_at(fixture: &Fixture, command: &str, step: Step, backup: &Path) {
    let plan = [
        command.to_owned(),
        format!("{step:?}"),
        fixture.host.home.display().to_string(),
        fixture.path.display().to_string(),
        backup.display().to_string(),
    ];
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "session_store::maintenance::tests::crash_child"])
        .env(CHILD, plan.join("\n"))
        .output()
        .unwrap();
    // A finished child or a failed assertion would both exit with a code.
    #[cfg(unix)]
    assert_eq!(output.status.code(), None, "{step:?}: {output:?}");
    // Windows reports an abort as a code too, but not as that of a failed assertion.
    #[cfg(windows)]
    assert_ne!(output.status.code(), Some(101), "{step:?}: {output:?}");
    assert!(!output.status.success(), "{step:?}: {output:?}");
}

#[test]
fn a_switch_killed_at_any_step_can_be_undone_or_finished() {
    let steps = [
        (
            Step::Capture(CaptureBoundary::AfterCopyBeforeDriftRecheck),
            None,
        ),
        (Step::Capture(CaptureBoundary::BeforeSeal), None),
        (
            Step::Publish(PublishBoundary::BeforePublishDatabase),
            Some(false),
        ),
        (
            Step::Publish(PublishBoundary::AfterPublishDatabaseBeforeMarker),
            Some(true),
        ),
        (
            Step::Publish(PublishBoundary::AfterMarkerTempBeforeRename),
            Some(true),
        ),
    ];
    // `None`: nothing to recover. Otherwise whether it can still be finished.
    for (step, can_finish) in steps {
        for finish in [false, true] {
            let fixture = Fixture::new(&[("a", "ended"), ("b", "ended")]);
            let before = tree(&fixture.root);
            kill_at(&fixture, "switch", step, Path::new("-"));
            assert!(!fixture.uses_sqlite(), "{step:?}");
            let resolution = Some(match finish {
                true => Resolution::Finish,
                false => Resolution::Discard,
            });
            let words = if finish {
                "agents stopped\nfinish\n"
            } else {
                "discard\n"
            };
            let (outcome, _) =
                fixture.run(Request::Recover(fixture.path.clone(), resolution), words);
            match can_finish {
                Some(false) if finish => assert!(outcome.unwrap_err().contains("too early")),
                Some(true) if finish => {
                    outcome.unwrap();
                    assert!(fixture.uses_sqlite(), "{step:?}");
                    continue;
                }
                _ => {
                    outcome.unwrap();
                    assert_eq!(tree(&fixture.root), before, "{step:?}");
                    fixture.switch(CONFIRM_SWITCH).0.unwrap();
                    assert!(fixture.uses_sqlite(), "{step:?}");
                }
            }
        }
    }
}

#[test]
fn a_switch_killed_after_publishing_is_complete() {
    let fixture = Fixture::new(&[("a", "ended")]);
    kill_at(
        &fixture,
        "switch",
        Step::Publish(PublishBoundary::AfterMarkerRenameBeforeDirSync),
        Path::new("-"),
    );
    assert!(fixture.uses_sqlite());
    let (outcome, said) = fixture.run(Request::Recover(fixture.path.clone(), None), "");
    outcome.unwrap();
    assert!(said.contains("needs no recovery"), "{said}");
}

#[test]
fn an_unfinished_import_needs_a_choice() {
    let fixture = Fixture::new(&[("a", "ended")]);
    kill_at(
        &fixture,
        "switch",
        Step::Publish(PublishBoundary::AfterPublishDatabaseBeforeMarker),
        Path::new("-"),
    );
    fixture.assert_needs_both_confirmations(
        || Request::Recover(fixture.path.clone(), Some(Resolution::Finish)),
        "finish",
    );
    for request in [
        Request::Recover(fixture.path.clone(), None),
        Request::Switch(fixture.path.clone(), None),
    ] {
        let refusal = fixture.run(request, "finish\n").0.unwrap_err();
        assert!(refusal.contains("--finish"), "{refusal}");
    }
    assert!(!fixture.uses_sqlite());
}

#[test]
fn a_restore_killed_at_any_step_can_be_run_again() {
    for boundary in [
        ReplaceBoundary::AfterPreservationBeforeFence,
        ReplaceBoundary::AfterFenceTempBeforePublish,
        ReplaceBoundary::AfterFenceBeforeReplace,
        ReplaceBoundary::DuringReplacementBeforeMarker,
        ReplaceBoundary::AfterReplaceBeforeFenceRelease,
    ] {
        let fixture = Fixture::new(&[("a", "ended")]);
        fixture.switch(CONFIRM_SWITCH).0.unwrap();
        // A SQLite backup, so that the restore also reaches its marker step.
        let (outcome, _) = fixture.run(Request::Backup(fixture.path.clone(), None), CONFIRM_BACKUP);
        outcome.unwrap();
        let backup = fixture.backups().pop().unwrap();
        let before = tree(&fixture.root);
        kill_at(&fixture, "restore", Step::Replace(boundary), &backup);
        let (outcome, said) = fixture.run(Request::Inspect(fixture.path.clone()), "");
        outcome.unwrap();
        assert!(said.contains("restore-staging-"), "{boundary:?}: {said}");

        if boundary == ReplaceBoundary::AfterFenceTempBeforePublish {
            let request = Request::Recover(fixture.path.clone(), None);
            fixture.run(request, "discard\n").0.unwrap();
            assert_eq!(tree(&fixture.root), before);
        } else if !fixture.uses_sqlite() {
            let refusal = fixture
                .run(Request::Recover(fixture.path.clone(), None), "")
                .0
                .unwrap_err();
            let named = backup.file_name().unwrap().to_str().unwrap();
            assert!(refusal.contains(named), "{boundary:?}: {refusal}");
        }
        let request = Request::Restore(fixture.path.clone(), backup, None);
        fixture.run(request, CONFIRM_RESTORE).0.unwrap();
        assert_eq!(tree(&fixture.root), before, "{boundary:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_disk_that_fails_during_the_import_does_not_blame_the_records() {
    let fixture = Fixture::new(&[]);
    let store = MetadataStore::new(&fixture.root);
    for n in 0..40 {
        let mut large = record(&format!("s{n}"), "ended", &fixture.path);
        large.summary = Some("words ".repeat(2000));
        store.try_write_session(&large).unwrap();
    }
    drop(store);
    let before = tree(&fixture.root);

    // Large enough for every record and its copy, too small for the database.
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "session_store::maintenance::tests::crash_child",
            "--nocapture",
        ])
        .env(
            CHILD,
            format!(
                "switch\nfile limit\n{}\n{}\n-",
                fixture.host.home.display(),
                fixture.path.display()
            ),
        )
        .output()
        .unwrap();

    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("The database could not be written"), "{said}");
    assert!(!said.contains("cannot be imported"), "{said}");
    assert_eq!(tree(&fixture.root), before);
    assert_eq!(fixture.backups().len(), 1);
    fixture.switch(CONFIRM_SWITCH).0.unwrap();
}

/// What a real kill leaves while the import is still writing: there is no step
/// to stop at, and no record list yet that proves the files are ours.
#[test]
fn an_import_cut_off_midway_is_cleared_by_its_backup() {
    let fixture = Fixture::new(&[("a", "ended")]);
    let before = tree(&fixture.root);
    let (outcome, _) = fixture.run(Request::Backup(fixture.path.clone(), None), CONFIRM_BACKUP);
    outcome.unwrap();
    std::fs::create_dir(fixture.root.join("session-store")).unwrap();
    std::fs::write(fixture.root.join("session-store/staging.sqlite"), "part").unwrap();

    let (outcome, _) = fixture.run(Request::Recover(fixture.path.clone(), None), "discard\n");
    let refusal = outcome.unwrap_err();
    assert!(refusal.contains("restoring a backup"), "{refusal}");
    let request = Request::Restore(fixture.path.clone(), fixture.backups().remove(0), None);
    fixture.run(request, CONFIRM_RESTORE).0.unwrap();

    assert_eq!(tree(&fixture.root), before);
    fixture.switch(CONFIRM_SWITCH).0.unwrap();
}

#[test]
fn an_archived_session_that_ended_is_not_listed_as_unfinished() {
    let fixture = Fixture::new(&[("a", "ended"), ("b", "running")]);
    fixture.switch(CONFIRM_SWITCH).0.unwrap();
    let database = fixture.root.join("session-store/v1.sqlite");
    let connection = rusqlite::Connection::open(&database).unwrap();
    connection
        .execute("UPDATE sessions SET state='archived' WHERE id='a'", [])
        .unwrap();
    drop(connection);
    assert_eq!(sql_unfinished(&fixture.target()).unwrap(), ["b"]);
}

#[test]
fn inspect_does_not_count_json_files_that_are_out_of_date() {
    let fixture = Fixture::new(&[("a", "ended")]);
    fixture.switch(CONFIRM_SWITCH).0.unwrap();
    std::fs::write(fixture.root.join("session-store/v1.sqlite"), "damaged").unwrap();
    let (outcome, said) = fixture.run(Request::Inspect(fixture.path.clone()), "");
    outcome.unwrap();
    assert!(said.contains("needs a restore"), "{said}");
    assert!(said.contains("not known until"), "{said}");
    assert!(!said.contains("JSON records"), "{said}");
}

#[test]
fn backup_paths_may_go_through_a_parent_folder() {
    let fixture = Fixture::new(&[("a", "ended")]);
    let before = tree(&fixture.root);
    let up = fixture.host.home.join("workspaces/../saved");
    let request = Request::Backup(fixture.path.clone(), Some(up.clone()));
    fixture.run(request, CONFIRM_BACKUP).0.unwrap();
    let saved = std::fs::read_dir(fixture.host.home.join("saved")).unwrap();
    let bundle = up.join(saved.last().unwrap().unwrap().file_name());
    let request = Request::Restore(fixture.path.clone(), bundle, None);
    fixture.run(request, CONFIRM_RESTORE).0.unwrap();
    assert_eq!(tree(&fixture.root), before);

    let inside = fixture.path.join("notes");
    std::fs::create_dir(&inside).unwrap();
    let request = Request::Backup(fixture.path.clone(), Some(inside.join("../copies")));
    let refusal = fixture.run(request, "").0.unwrap_err();
    assert!(refusal.contains("inside the workspace"), "{refusal}");
}

#[test]
fn upgrade_backs_up_schema_3_upgrades_to_schema_4_and_restores_back_to_schema_3() {
    assert_eq!(
        parsed(&["upgrade", "w", "--backup-dir", "b"]),
        Ok(Request::Upgrade(PathBuf::from("w"), Some("b".into())))
    );
    assert_eq!(
        parsed(&["upgrade", "w"]),
        Ok(Request::Upgrade(PathBuf::from("w"), None))
    );

    let fixture = Fixture::new(&[("a", "ended")]);
    let ws_str = fixture.path.to_str().unwrap();
    // Build a realistic schema-3 Format-2 workspace (including retained v3 import-manifest.json).
    let store_dir = fixture.root.join("session-store");
    std::fs::create_dir_all(&store_dir).unwrap();
    let db_path = store_dir.join("v1.sqlite");
    super::super::org_parity::create_legacy_schema_v3_fixture(&db_path, ws_str);
    let source_entry =
        super::super::org_parity_staging::hash_regular_file_entry(&fixture.root, "sessions/a.json")
            .unwrap();
    let ext_entry = super::super::org_parity_staging::hash_regular_file_entry(
        &fixture.root,
        "events/a.terminal",
    )
    .unwrap();
    let import_digest = super::super::org_parity_staging::compute_staging_import_digest(
        ws_str,
        std::slice::from_ref(&source_entry),
        std::slice::from_ref(&ext_entry),
    );
    let epoch: String = {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "UPDATE store_header SET import_digest = ?1 WHERE singleton = 1",
            [&import_digest],
        )
        .unwrap();
        conn.query_row(
            "SELECT epoch FROM store_header WHERE singleton = 1",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    let (db_bytes, db_sha256, prefix) =
        super::super::org_parity_staging::hash_file_streaming_with_prefix(&db_path).unwrap();
    let change_counter = u32::from_be_bytes([prefix[24], prefix[25], prefix[26], prefix[27]]);
    let retained_v3 = RetainedImportRecord {
        manifest: super::super::org_parity_staging::StagingImportManifest {
            manifest_version: super::super::org_parity_staging::STAGING_MANIFEST_VERSION,
            schema_version: 3,
            workspace: ws_str.to_owned(),
            epoch: epoch.clone(),
            import_digest: import_digest.clone(),
            imported_sessions: 0,
            imported_organization_rows: 0,
            imported_transfer_fences: 0,
            proven_absent_sessions: 0,
            source_files: vec![source_entry],
            external_files: vec![ext_entry],
            orphan_organization_records: Vec::new(),
        },
        initial_generation: 0,
        initial_sqlite_change_counter: change_counter,
        initial_database_bytes: db_bytes,
        initial_database_sha256: db_sha256,
    };
    std::fs::write(
        store_dir.join("import-manifest.json"),
        serde_json::to_vec(&retained_v3).unwrap(),
    )
    .unwrap();
    let marker_v3 = serde_json::json!({
        "formatVersion": 2,
        "schemaVersion": 3,
        "workspace": ws_str,
        "epoch": epoch,
        "importDigest": import_digest,
        "activatedAt": CREATED
    });
    std::fs::write(
        fixture.root.join("format.json"),
        serde_json::to_vec(&marker_v3).unwrap(),
    )
    .unwrap();

    // inspect recognizes schema 3 as needing upgrade without mutating anything.
    let (inspect_res, inspect_out) = fixture.run(Request::Inspect(fixture.path.clone()), "");
    inspect_res.unwrap();
    assert!(
        inspect_out.contains("schema 3"),
        "expected schema 3 mention in:\n{inspect_out}"
    );

    // upgrade requires both confirmations, captures a verified v3 backup, and upgrades to v4.
    fixture.assert_needs_both_confirmations(
        || Request::Upgrade(fixture.path.clone(), None),
        "upgrade",
    );
    let (upgrade_res, upgrade_out) = fixture.run(
        Request::Upgrade(fixture.path.clone(), None),
        "agents stopped\nupgrade\n",
    );
    upgrade_res.unwrap();
    assert!(upgrade_out.contains("schema 4"), "{upgrade_out}");
    assert!(fixture.uses_sqlite());
    let backups = fixture.backups();
    assert_eq!(backups.len(), 1);
    let pre_upgrade_backup = &backups[0];
    let validated =
        validate_workspace_backup(pre_upgrade_backup, fixture.path.to_str().unwrap()).unwrap();
    assert!(matches!(
        validated.manifest.format,
        BackupFormatSummary::Format2Sqlite {
            schema_version: 3,
            transfer_fence_count: None,
            transfer_fences_digest: None,
            ..
        }
    ));

    // Backing up the upgraded schema-4 workspace (which retains its schema-3 import-manifest.json) succeeds.
    let (v4_backup_res, _) =
        fixture.run(Request::Backup(fixture.path.clone(), None), CONFIRM_BACKUP);
    v4_backup_res.unwrap();

    // Rollback via `workspace-storage restore` cleanly restores the pre-upgrade schema-3 backup.
    let (restore_res, _) = fixture.run(
        Request::Restore(fixture.path.clone(), pre_upgrade_backup.clone(), None),
        CONFIRM_RESTORE,
    );
    restore_res.unwrap();
    assert!(matches!(
        fixture.target().assess(),
        MaintenanceRecoveryAssessment::NeedsSchemaUpgrade { .. }
    ));

    // Simulated mid-upgrade crash (v1.sqlite upgraded to v4 while format.json stays at v3)
    // fails closed to RequiresBackupRestore and recovers via `workspace-storage restore`.
    super::super::org_parity::SchemaV3ParityStore::upgrade_schema_v3_to_v4(&db_path, ws_str)
        .unwrap();
    assert!(matches!(
        fixture.target().assess(),
        MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
    ));
    let (recover_restore, _) = fixture.run(
        Request::Restore(fixture.path.clone(), pre_upgrade_backup.clone(), None),
        CONFIRM_RESTORE,
    );
    recover_restore.unwrap();
    assert!(matches!(
        fixture.target().assess(),
        MaintenanceRecoveryAssessment::NeedsSchemaUpgrade { .. }
    ));
}
