//! The owner's offline command for one workspace's saved sessions: look at the
//! storage, switch it to SQLite, finish or undo an interrupted switch, back up
//! and restore. It runs before any router, runtime or background task exists,
//! and only over the existing activation and backup operations.
//!
//! Changing anything needs the workspace lease, no agent left from an earlier
//! run, and words typed by a person at a terminal.
use super::activation::{
    assess_maintenance_recovery, complete_interrupted_activation, detect_unexpected_legacy_writes,
    discard_failed_publication, discard_owned_staging, discard_unpublished_restore_fence,
    inspect_workspace_storage_format, publish_staged_activation_with_faults,
    read_retained_import_record, upgrade_workspace_schema_v3_to_v4, ActivationError,
    MaintenanceRecoveryAssessment, PublishBoundary, RetainedImportRecord,
    WorkspaceStorageInspection,
};
use super::backup::{
    capture_workspace_backup_with_hook, read_restore_fence,
    replace_workspace_from_backup_with_hook, validate_workspace_backup, BackupFormatSummary,
    BackupPurpose, CaptureBoundary, ReplaceBoundary, ValidatedWorkspaceBackup,
    WorkspaceBackupError, WorkspaceBackupSeal, BUNDLE_SEAL_FILE,
};
use super::org_parity::SchemaV3ParityStore;
use super::org_parity_staging::StagingImportError;
use super::{SessionStore, StoreError};
use crate::workspace_runtime::{iso_now, read_origin_file, workspace_hash, WorkspaceLease};
use std::collections::BTreeSet;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const USAGE: &str = "\
Usage: orkworksd workspace-storage <command> <workspace folder> [options]

  inspect <folder>                    Show how this workspace's sessions are stored. Changes nothing.
  switch  <folder>                    Back up, then move the sessions from JSON files to SQLite.
  upgrade <folder>                    Back up, then upgrade a SQLite schema-3 workspace to schema 4.
  recover <folder> [--finish|--discard]
                                      Finish or undo a switch that was interrupted.
  backup  <folder>                    Make a complete backup.
  restore <folder> <backup folder>    Replace the saved data with a backup.

  --backup-dir <folder>               Where switch, upgrade, backup and restore write their backups.

Close OrkWorks and stop all processes started by its sessions first.
Commands that change something ask you to confirm in a terminal.
";

const MARGIN: u64 = 32 * 1024 * 1024;
/// Measured peak while importing 1,000 and 3,000 records: 6 times their size.
const IMPORT_GROWTH: u64 = 8;
const SESSION_VARIABLE: &str = "ORKWORKS_SESSION_ID";
const LISTED: usize = 20;
const UNSUPPORTED: &str = "Switching to SQLite is not supported on this kind of computer yet.";

/// A refusal or failure, in words for the owner.
type Outcome<T> = Result<T, String>;

#[derive(Debug, PartialEq, Eq)]
enum Request {
    Help,
    Inspect(PathBuf),
    Switch(PathBuf, Option<PathBuf>),
    Upgrade(PathBuf, Option<PathBuf>),
    Recover(PathBuf, Option<Resolution>),
    Backup(PathBuf, Option<PathBuf>),
    Restore(PathBuf, PathBuf, Option<PathBuf>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Resolution {
    Finish,
    Discard,
}

/// A process that still carries an OrkWorks session's environment.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Agent {
    pid: u32,
    name: String,
    session: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Capture(CaptureBoundary),
    Publish(PublishBoundary),
    Replace(ReplaceBoundary),
}

/// What the command reads from the machine. Tests replace all of it.
struct Host {
    home: PathBuf,
    agents: Box<dyn Fn() -> Vec<Agent>>,
    free_space: Box<dyn Fn(&Path) -> io::Result<u64>>,
    switch_supported: bool,
    at: Box<dyn Fn(Step)>,
}

struct Console<'a> {
    out: &'a mut dyn Write,
    input: &'a mut dyn BufRead,
    /// Both ends are a terminal, and not one inside an OrkWorks session.
    interactive: bool,
}

/// Returns the process exit code.
pub(crate) fn run(args: impl Iterator<Item = std::ffi::OsString>) -> i32 {
    let request = match parse(args) {
        Ok(request) => request,
        Err(reason) => {
            eprintln!("{reason}\n\n{USAGE}");
            return 2;
        }
    };
    let Some(home) = dirs::home_dir() else {
        eprintln!("Your home folder could not be found.");
        return 1;
    };
    let host = Host {
        home: home.join(".orkworks"),
        agents: Box::new(running_agents),
        free_space: Box::new(|path| fs2::available_space(path)),
        switch_supported: cfg!(any(unix, all(windows, target_arch = "x86_64"))),
        at: Box::new(|_| {}),
    };
    let interactive = io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && std::env::var_os(SESSION_VARIABLE).is_none();
    let mut console = Console {
        out: &mut io::stdout(),
        input: &mut io::stdin().lock(),
        interactive,
    };
    match execute(&host, &mut console, request) {
        Ok(()) => 0,
        Err(reason) => {
            eprintln!("\n{}", readable(&reason));
            1
        }
    }
}

fn parse(args: impl Iterator<Item = std::ffi::OsString>) -> Outcome<Request> {
    let mut places = Vec::new();
    let mut backup_dir = None;
    let mut resolution = None;
    let mut args = args.peekable();
    let command = args.next().unwrap_or_default();
    while let Some(argument) = args.next() {
        match argument.to_str() {
            Some("--help" | "-h") => return Ok(Request::Help),
            Some("--backup-dir") if backup_dir.is_none() => {
                let folder = args.next().ok_or("--backup-dir needs a folder.")?;
                backup_dir = Some(PathBuf::from(folder));
            }
            Some("--finish") if resolution.is_none() => resolution = Some(Resolution::Finish),
            Some("--discard") if resolution.is_none() => resolution = Some(Resolution::Discard),
            Some(option) if option.starts_with('-') => {
                return Err(format!("Unexpected option: {option}"));
            }
            _ => places.push(PathBuf::from(argument)),
        }
    }
    let command = command.to_str().unwrap_or_default().to_owned();
    let takes_backup_dir = matches!(
        command.as_str(),
        "switch" | "upgrade" | "backup" | "restore"
    );
    if backup_dir.is_some() && !takes_backup_dir {
        return Err(format!("--backup-dir does not apply to {command:?}."));
    }
    if resolution.is_some() && command != "recover" {
        return Err("--finish and --discard apply only to recover.".into());
    }
    let mut places = places.into_iter();
    let request = match (command.as_str(), places.next(), places.next()) {
        ("" | "help" | "--help" | "-h", None, None) => Request::Help,
        ("inspect", Some(folder), None) => Request::Inspect(folder),
        ("switch", Some(folder), None) => Request::Switch(folder, backup_dir),
        ("upgrade", Some(folder), None) => Request::Upgrade(folder, backup_dir),
        ("recover", Some(folder), None) => Request::Recover(folder, resolution),
        ("backup", Some(folder), None) => Request::Backup(folder, backup_dir),
        ("restore", Some(folder), Some(backup)) => Request::Restore(folder, backup, backup_dir),
        ("restore", Some(_), None) => return Err("restore also needs the backup folder.".into()),
        ("inspect" | "switch" | "upgrade" | "recover" | "backup" | "restore", None, _) => {
            return Err(format!("{command} needs the workspace folder."));
        }
        ("inspect" | "switch" | "upgrade" | "recover" | "backup", _, _) => {
            return Err(format!("{command} was given too many folders."));
        }
        _ => return Err(format!("Unknown command: {command:?}")),
    };
    if places.next().is_some() {
        return Err(format!("{command} was given too many folders."));
    }
    Ok(request)
}

fn execute(host: &Host, console: &mut Console, request: Request) -> Outcome<()> {
    match request {
        Request::Help => console.say(USAGE),
        Request::Inspect(folder) => inspect(host, console, &folder),
        Request::Switch(folder, backups) => switch(host, console, &folder, backups),
        Request::Upgrade(folder, backups) => upgrade(host, console, &folder, backups),
        Request::Recover(folder, resolution) => recover(host, console, &folder, resolution),
        Request::Backup(folder, backups) => backup(host, console, &folder, backups),
        Request::Restore(folder, bundle, backups) => {
            restore(host, console, &folder, &bundle, backups)
        }
    }
}

impl Console<'_> {
    fn say(&mut self, text: impl AsRef<str>) -> Outcome<()> {
        writeln!(self.out, "{}", readable(text.as_ref()))
            .and_then(|()| self.out.flush())
            .map_err(|error| format!("The terminal could not be written to: {error}"))
    }

    /// Only words typed at a terminal count. There is deliberately no option,
    /// variable or file that answers this instead.
    fn confirm(&mut self, words: &str) -> Outcome<()> {
        if !self.interactive {
            return Err(
                "Nothing was changed. This needs a person to confirm it in a terminal outside OrkWorks."
                    .into(),
            );
        }
        write!(self.out, "\nType \"{words}\" to continue: ")
            .and_then(|()| self.out.flush())
            .map_err(|error| format!("The terminal could not be written to: {error}"))?;
        let mut line = String::new();
        self.input
            .read_line(&mut line)
            .map_err(|error| format!("Your answer could not be read: {error}"))?;
        if line.trim() == words {
            return self.say("");
        }
        Err("Nothing was changed.".into())
    }
}

/// Windows gives a resolved path a prefix that few other programs accept.
fn readable(text: &str) -> std::borrow::Cow<'_, str> {
    if cfg!(windows) {
        let text = text.replace(r"\\?\UNC\", r"\\");
        return text.replace(r"\\?\", "").into();
    }
    text.into()
}

/// One workspace and where OrkWorks keeps its data.
struct Target {
    path: PathBuf,
    /// The workspace's name inside its own records.
    workspace: String,
    root: PathBuf,
    backups: PathBuf,
}

impl Target {
    fn find(host: &Host, folder: &Path) -> Outcome<Self> {
        let path = std::fs::canonicalize(folder)
            .map_err(|error| format!("{} could not be opened: {error}", folder.display()))?;
        if !path.is_dir() {
            return Err(format!("{} is not a folder.", path.display()));
        }
        let workspace = path
            .to_str()
            .ok_or("This folder's name is not readable text, so its data cannot be handled here.")?
            .to_owned();
        let hash = workspace_hash(&path);
        // Backups and cleanup refuse a folder reached through a link.
        let home = std::fs::canonicalize(&host.home).unwrap_or_else(|_| host.home.clone());
        let root = home.join("workspaces").join(&hash);
        if let Some(origin) = read_origin_file(&root) {
            if origin.canonical_path != path {
                return Err(format!(
                    "{} belongs to {}, not to this workspace.",
                    root.display(),
                    origin.canonical_path.display()
                ));
            }
        }
        Ok(Self {
            path,
            workspace,
            root,
            backups: home.join("backups").join(hash),
        })
    }

    fn exists(&self) -> Outcome<bool> {
        match std::fs::symlink_metadata(&self.root) {
            Ok(meta) if meta.is_dir() => Ok(true),
            Ok(_) => Err(format!("{} is not a plain folder.", self.root.display())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(unreadable(&self.root, &error)),
        }
    }

    fn require_data(&self) -> Outcome<()> {
        match self.exists()? {
            true => Ok(()),
            false => Err(self.no_data()),
        }
    }

    fn no_data(&self) -> String {
        format!("OrkWorks has no saved data for {}.", self.path.display())
    }

    fn lease(&self) -> Outcome<Arc<WorkspaceLease>> {
        WorkspaceLease::acquire(&self.root)
            .map(Arc::new)
            .map_err(|error| match error.kind() {
                io::ErrorKind::WouldBlock => {
                    "OrkWorks has this workspace open. Close OrkWorks completely, then try again."
                        .into()
                }
                _ => unreadable(&self.root, &error),
            })
    }

    fn assess(&self) -> MaintenanceRecoveryAssessment {
        assess_maintenance_recovery(&self.root, &self.workspace)
    }

    /// Backups hold private session text, so keep them out of a folder whose
    /// contents may be committed or shared.
    fn backup_folder(&self, chosen: Option<PathBuf>, purpose: &str) -> Outcome<PathBuf> {
        let Some(chosen) = chosen else {
            return Ok(self.backups.join(purpose));
        };
        let chosen = plain_path(&chosen)?;
        let existing = std::fs::canonicalize(nearest_existing(&chosen))
            .map_err(|error| unreadable(&chosen, &error))?;
        if existing.starts_with(&self.path) {
            return Err(
                "The backup would be inside the workspace folder. Choose a place outside it."
                    .into(),
            );
        }
        Ok(chosen)
    }
}

fn inspect(host: &Host, console: &mut Console, folder: &Path) -> Outcome<()> {
    let target = Target::find(host, folder)?;
    console.say(format!("Workspace:  {}", target.path.display()))?;
    if !target.exists()? {
        return console.say("Saved data: none yet");
    }
    // The lock file is only used when it exists, so that nothing is created.
    let _lease = match std::fs::symlink_metadata(target.root.join(".sidecar.lock")) {
        Ok(_) => Some(target.lease()?),
        Err(_) => None,
    };
    let size = folder_size(&target.root)?;
    console.say(format!(
        "Saved data: {} ({})",
        target.root.display(),
        bytes(size)
    ))?;
    let state = target.assess();
    console.say(format!("Storage:    {}", storage_name(&state)))?;
    match &state {
        MaintenanceRecoveryAssessment::NoRecoveryNeededFormat2 { marker, .. }
        | MaintenanceRecoveryAssessment::NeedsSchemaUpgrade { marker, .. } => {
            console.say(format!("Switched:   {}", marker.activated_at))?;
            console.say(format!("Sessions:   {}", sql_sessions(&target)?))?;
            let changed = detect_unexpected_legacy_writes(&target.root, &target.workspace)
                .map_err(activation_failure)?;
            if !changed.is_clean() {
                let paths = [changed.changed_or_added_paths, changed.missing_paths].concat();
                console.say(format!(
                    "\nThe old JSON files changed after the switch. OrkWorks ignores these changes:\n{}",
                    list(paths)
                ))?;
            }
        }
        MaintenanceRecoveryAssessment::NoRecoveryNeededLegacy
        | MaintenanceRecoveryAssessment::DiscardableOwnedStaging { .. }
        | MaintenanceRecoveryAssessment::ImportOnlyRecoverable { .. } => {
            let records = legacy_records(&target.root)?;
            console.say(format!("Sessions:   {} JSON records", records.ids.len()))?;
            if !records.unfinished.is_empty() {
                console.say(format!(
                    "            {} not recorded as ended",
                    records.unfinished.len()
                ))?;
            }
        }
        // The JSON files may be out of date here, so counting them would mislead.
        _ => console.say("Sessions:   not known until this is repaired")?,
    }
    let leftovers = leftovers(&target)?;
    if !leftovers.ids.is_empty() {
        console.say(format!(
            "\n{} sessions exist only in the old folder {}:\n{}",
            leftovers.ids.len(),
            leftovers.folder.display(),
            list(leftovers.ids.iter().cloned())
        ))?;
    }
    for (path, sealed_at) in saved_backups(&target) {
        console.say(format!("Backup:     {} ({sealed_at})", path.display()))?;
    }
    for purpose in ["backups", "replaced"] {
        let copies = unfinished_copies(&target.backups.join(purpose));
        if !copies.is_empty() {
            console.say(copies.trim_start_matches('\n'))?;
        }
    }
    let agents = (host.agents)();
    if !agents.is_empty() {
        console.say(format!(
            "\nThese agents are still running:\n{}",
            list(agents.iter().map(describe_agent))
        ))?;
    }
    console.say(format!("\n{}", next_step(&target, &state)))
}

fn switch(
    host: &Host,
    console: &mut Console,
    folder: &Path,
    backups: Option<PathBuf>,
) -> Outcome<()> {
    if !host.switch_supported {
        return Err(UNSUPPORTED.into());
    }
    let target = Target::find(host, folder)?;
    target.require_data()?;
    let lease = target.lease()?;
    let state = target.assess();
    match state {
        MaintenanceRecoveryAssessment::NoRecoveryNeededLegacy => {}
        MaintenanceRecoveryAssessment::NoRecoveryNeededFormat2 { .. } => {
            return Err("This workspace already uses SQLite. Nothing was changed.".into());
        }
        _ => return Err(next_step(&target, &state)),
    }
    require_no_agents(host)?;
    let records = legacy_records(&target.root)?;
    let leftovers = leftovers(&target)?;
    if leftovers.app_will_import {
        return Err(format!(
            "OrkWorks has not brought in the sessions from {} yet. Open this workspace in OrkWorks once, close it, then try again.",
            leftovers.folder.display()
        ));
    }
    let backups = target.backup_folder(backups, "backups")?;
    let size = folder_size(&target.root)?;
    let records_size = folder_size(&target.root.join("sessions"))?
        + folder_size(&target.root.join("session-state"))?;
    require_space(
        host,
        &[
            (&backups, size),
            (&target.root, records_size.saturating_mul(IMPORT_GROWTH)),
        ],
    )?;

    console.say(format!(
        "Switch {} to SQLite.\n\n\
         1. Copy all saved data ({}) to {}\n   and check the copy.\n\
         2. Import {} sessions into a new database.\n\
         3. Make that database the only place OrkWorks reads and writes sessions.\n\n\
         The JSON files stay where they are, but are no longer used.\n\
         Only a build of OrkWorks with SQLite storage can open the workspace afterwards.\n\
         The only way back is to restore the backup, which loses everything written after it.",
        target.path.display(),
        bytes(size),
        backups.display(),
        records.ids.len(),
    ))?;
    if !leftovers.ids.is_empty() {
        console.say(format!(
            "\n{} sessions exist only in the old folder {}.\n\
             They will not be imported, and there is no supported way to add them later.\n\
             Their files are not deleted.\n{}",
            leftovers.ids.len(),
            leftovers.folder.display(),
            list(leftovers.ids.iter().cloned())
        ))?;
        console.confirm(&format!("leave {} behind", leftovers.ids.len()))?;
    }
    confirm_agents_stopped(console, &records.unfinished)?;
    console.confirm("switch")?;
    require_no_agents(host)?;

    console.say("Making the backup...")?;
    let saved = capture(host, &target, &lease, &backups)?;
    console.say(format!("Backup made: {}", saved.bundle_dir.display()))?;
    console.say("Importing the sessions...")?;
    let switched = publish(host, &target, &lease, &saved).and_then(|retained| {
        console.say("Checking the switched workspace...")?;
        verify_switched(&target, lease, &retained)
    });
    match switched {
        Ok(sessions) => console.say(format!(
            "\nDone. {sessions} sessions now live in SQLite.\nKeep the backup until you are sure: {}",
            saved.bundle_dir.display()
        )),
        Err(reason) => Err(format!(
            "The switch did not finish: {reason}\n\n{}\nThe backup is at {}",
            next_step(&target, &target.assess()),
            saved.bundle_dir.display()
        )),
    }
}

fn upgrade(
    host: &Host,
    console: &mut Console,
    folder: &Path,
    backups: Option<PathBuf>,
) -> Outcome<()> {
    if !host.switch_supported {
        return Err(UNSUPPORTED.into());
    }
    let target = Target::find(host, folder)?;
    target.require_data()?;
    let lease = target.lease()?;
    let state = target.assess();
    match state {
        MaintenanceRecoveryAssessment::NeedsSchemaUpgrade { .. } => {}
        MaintenanceRecoveryAssessment::NoRecoveryNeededFormat2 { .. } => {
            return Err("This workspace already uses SQLite schema 4. Nothing was changed.".into());
        }
        _ => return Err(next_step(&target, &state)),
    }
    require_no_agents(host)?;
    let unfinished = sql_unfinished(&target)?;
    let expected_sessions = sql_sessions(&target)?;
    let backups = target.backup_folder(backups, "backups")?;
    let size = folder_size(&target.root)?;
    require_space(host, &[(&backups, size), (&target.root, size)])?;

    console.say(format!(
        "Upgrade {} from SQLite schema 3 to schema 4.\n\n\
         1. Copy all saved data ({}) to {}\n   and verify the schema-3 backup.\n\
         2. Add the schema-4 transfer_fences table and update format.json.\n\n\
         To roll back later, restore that backup with `workspace-storage restore`.",
        target.path.display(),
        bytes(size),
        backups.display(),
    ))?;
    confirm_agents_stopped(console, &unfinished)?;
    console.confirm("upgrade")?;
    require_no_agents(host)?;

    console.say("Making and verifying the pre-upgrade schema-3 backup...")?;
    let saved = capture(host, &target, &lease, &backups)?;
    let validated =
        validate_workspace_backup(&saved.bundle_dir, &target.workspace).map_err(backup_failure)?;
    if !matches!(
        validated.manifest.format,
        BackupFormatSummary::Format2Sqlite {
            schema_version: 3,
            ..
        }
    ) {
        return Err(format!(
            "Pre-upgrade backup at {} did not validate as SQLite schema 3. Nothing was changed.",
            saved.bundle_dir.display()
        ));
    }
    console.say(format!("Backup verified: {}", saved.bundle_dir.display()))?;
    console.say("Upgrading database to schema 4...")?;

    let upgraded =
        upgrade_workspace_schema_v3_to_v4(&lease, &target.root, &target.workspace, &iso_now())
            .map_err(activation_failure)
            .and_then(|_| {
                console.say("Checking the upgraded workspace...")?;
                verify_upgraded(&target, lease, expected_sessions)
            });
    match upgraded {
        Ok(sessions) => console.say(format!(
            "\nDone. {sessions} sessions now live in SQLite schema 4.\nKeep the pre-upgrade backup for rollback: {}",
            saved.bundle_dir.display()
        )),
        Err(reason) => Err(format!(
            "The upgrade did not finish: {reason}\n\n{}\nRestore the pre-upgrade backup from {}",
            next_step(&target, &target.assess()),
            saved.bundle_dir.display()
        )),
    }
}

fn verify_upgraded(
    target: &Target,
    lease: Arc<WorkspaceLease>,
    expected_sessions: i64,
) -> Outcome<u64> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let counted: Result<u64, StoreError> = runtime.block_on(async {
        let store = SessionStore::open_activated_workspace(
            target.root.clone(),
            target.workspace.clone(),
            lease,
        )
        .await?;
        let counts = store.workspace_inventory_counts().await;
        store.close().await?;
        Ok(counts?.total)
    });
    let counted = counted.map_err(|error| error.to_string())?;
    if i64::try_from(counted).ok() != Some(expected_sessions) {
        return Err(format!(
            "{expected_sessions} sessions existed before upgrade but {counted} were found."
        ));
    }
    Ok(counted)
}

fn publish(
    host: &Host,
    target: &Target,
    lease: &WorkspaceLease,
    saved: &ValidatedWorkspaceBackup,
) -> Outcome<RetainedImportRecord> {
    let retained = || {
        read_retained_import_record(&target.root, &target.workspace)
            .map_err(ActivationError::InvalidMarker)
    };
    // Set once the staged files are this run's own.
    let mut staged = false;
    let published = publish_staged_activation_with_faults(
        lease,
        &target.root,
        &target.workspace,
        &iso_now(),
        |boundary| {
            staged = true;
            if boundary == PublishBoundary::BeforePublishDatabase {
                require_backup_of(&retained()?, saved)?;
            }
            (host.at)(Step::Publish(boundary));
            Ok(())
        },
    );
    if published.is_err() && staged {
        discard_failed_publication(lease, &target.root);
    }
    published.map_err(activation_failure)?;
    retained().map_err(activation_failure)
}

/// The way back must hold exactly what was imported.
fn require_backup_of(
    retained: &RetainedImportRecord,
    saved: &ValidatedWorkspaceBackup,
) -> Result<(), ActivationError> {
    let is_record =
        |path: &str| path.starts_with("sessions/") || path.starts_with("session-state/");
    let backed_up: BTreeSet<_> = saved
        .manifest
        .entries
        .iter()
        .filter(|entry| is_record(&entry.relative_path))
        .map(|entry| (&entry.relative_path, &entry.sha256))
        .collect();
    let imported: BTreeSet<_> = retained
        .manifest
        .source_files
        .iter()
        .map(|entry| (&entry.relative_path, &entry.sha256))
        .collect();
    let changed_paths: BTreeSet<String> = backed_up
        .symmetric_difference(&imported)
        .map(|(path, _)| (*path).clone())
        .collect();
    match changed_paths.is_empty() {
        true => Ok(()),
        false => Err(ActivationError::SourceDrift {
            changed_paths: changed_paths.into_iter().collect(),
        }),
    }
}

/// Opens the store the way OrkWorks does, and counts what it finds.
fn verify_switched(
    target: &Target,
    lease: Arc<WorkspaceLease>,
    retained: &RetainedImportRecord,
) -> Outcome<u64> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let counted: Result<u64, StoreError> = runtime.block_on(async {
        let store = SessionStore::open_activated_workspace(
            target.root.clone(),
            target.workspace.clone(),
            lease,
        )
        .await?;
        let counts = store.workspace_inventory_counts().await;
        store.close().await?;
        Ok(counts?.total)
    });
    let counted = counted.map_err(|error| error.to_string())?;
    if counted != retained.manifest.imported_sessions as u64 {
        return Err(format!(
            "{} sessions were imported but {counted} were found.",
            retained.manifest.imported_sessions
        ));
    }
    Ok(counted)
}

fn recover(
    host: &Host,
    console: &mut Console,
    folder: &Path,
    resolution: Option<Resolution>,
) -> Outcome<()> {
    use MaintenanceRecoveryAssessment as State;
    let target = Target::find(host, folder)?;
    target.require_data()?;
    let lease = target.lease()?;
    let state = target.assess();
    let failed = |error| activation_failure(error);
    match (&state, resolution) {
        (State::NoRecoveryNeededLegacy | State::NoRecoveryNeededFormat2 { .. }, _)
        | (State::NeedsSchemaUpgrade { .. }, _)
        | (State::RecoverableByOpening { .. }, _) => {
            return console.say(next_step(&target, &state))
        }
        (State::RequiresBackupRestore { .. }, _) => return Err(next_step(&target, &state)),
        (State::ImportOnlyRecoverable { .. }, None) => return Err(next_step(&target, &state)),
        (State::ImportOnlyRecoverable { retained }, Some(Resolution::Finish)) => {
            if !host.switch_supported {
                return Err(UNSUPPORTED.into());
            }
            require_no_agents(host)?;
            console.say(format!(
                "Finish the interrupted switch of {}.\n\
                 {} sessions are already imported, and the JSON files have not changed since.\n\
                 The only way back afterwards is to restore the backup made before the switch.",
                target.path.display(),
                retained.manifest.imported_sessions
            ))?;
            confirm_agents_stopped(console, &legacy_records(&target.root)?.unfinished)?;
            console.confirm("finish")?;
            require_no_agents(host)?;
            complete_interrupted_activation(&lease, &target.root, &target.workspace, &iso_now())
                .map_err(failed)?;
            let sessions = verify_switched(&target, lease, retained)?;
            return console.say(format!("Done. {sessions} sessions now live in SQLite."));
        }
        (State::DiscardableOwnedStaging { .. }, Some(Resolution::Finish)) => {
            return Err(
                "The switch stopped too early to finish. Use --discard, then switch again.".into(),
            );
        }
        (State::DiscardableOwnedStaging { .. }, _)
        | (State::ImportOnlyRecoverable { .. }, Some(Resolution::Discard)) => {
            console.say(format!(
                "Undo the interrupted switch of {}.\n\
                 The unfinished database is deleted. OrkWorks keeps using the JSON files, which have not changed.",
                target.path.display()
            ))?;
            console.confirm("discard")?;
            discard_owned_staging(&lease, &target.root, &target.workspace).map_err(failed)?;
        }
        (State::DiscardableRestoreFenceTemp { .. }, Some(Resolution::Finish)) => {
            return Err(
                "The restore stopped before it replaced anything. Use --discard, then restore again."
                    .into(),
            );
        }
        (State::DiscardableRestoreFenceTemp { .. }, _) => {
            console.say(format!(
                "Clear a restore of {} that stopped before it replaced anything.",
                target.path.display()
            ))?;
            console.confirm("discard")?;
            discard_unpublished_restore_fence(&lease, &target.root, &target.workspace)
                .map_err(failed)?;
        }
    }
    console.say(format!("Done. {}", next_step(&target, &target.assess())))
}

fn backup(
    host: &Host,
    console: &mut Console,
    folder: &Path,
    backups: Option<PathBuf>,
) -> Outcome<()> {
    let target = Target::find(host, folder)?;
    target.require_data()?;
    let lease = target.lease()?;
    let state = target.assess();
    let unfinished = match &state {
        MaintenanceRecoveryAssessment::NoRecoveryNeededLegacy => {
            legacy_records(&target.root)?.unfinished
        }
        MaintenanceRecoveryAssessment::NoRecoveryNeededFormat2 { .. }
        | MaintenanceRecoveryAssessment::NeedsSchemaUpgrade { .. } => sql_unfinished(&target)?,
        _ => return Err(next_step(&target, &state)),
    };
    require_no_agents(host)?;
    let backups = target.backup_folder(backups, "backups")?;
    let size = folder_size(&target.root)?;
    require_space(host, &[(&backups, size)])?;
    console.say(format!(
        "Copy all saved data of {} ({}) to {} and check the copy.\n\
         It contains your session text, so keep it private.",
        target.path.display(),
        bytes(size),
        backups.display()
    ))?;
    confirm_agents_stopped(console, &unfinished)?;
    console.confirm("backup")?;
    require_no_agents(host)?;
    let saved = capture(host, &target, &lease, &backups)?;
    console.say(format!("Backup made: {}", saved.bundle_dir.display()))
}

fn restore(
    host: &Host,
    console: &mut Console,
    folder: &Path,
    bundle: &Path,
    backups: Option<PathBuf>,
) -> Outcome<()> {
    let target = Target::find(host, folder)?;
    let bundle = plain_path(bundle)?;
    console.say("Checking the backup...")?;
    let chosen = validate_workspace_backup(&bundle, &target.workspace).map_err(backup_failure)?;
    if chosen.seal.purpose != BackupPurpose::RecoverableWorkspace {
        return Err(
            "This is a copy of data that was replaced or damaged, kept as evidence. It cannot be restored."
                .into(),
        );
    }
    let had_data = target.exists()?;
    let lease = target.lease()?;
    require_no_agents(host)?;
    let state = target.assess();
    let unfinished = match &state {
        MaintenanceRecoveryAssessment::NoRecoveryNeededLegacy => {
            legacy_records(&target.root)?.unfinished
        }
        MaintenanceRecoveryAssessment::NoRecoveryNeededFormat2 { .. }
        | MaintenanceRecoveryAssessment::NeedsSchemaUpgrade { .. } => sql_unfinished(&target)?,
        // Nothing here says how the last run ended.
        _ => vec!["(this workspace's records cannot be read)".into()],
    };
    let now = match &state {
        _ if !had_data => "no saved data".into(),
        MaintenanceRecoveryAssessment::NoRecoveryNeededLegacy => format!(
            "JSON files, {} sessions",
            legacy_records_ids(&target.root)?.len()
        ),
        MaintenanceRecoveryAssessment::NoRecoveryNeededFormat2 { .. }
        | MaintenanceRecoveryAssessment::NeedsSchemaUpgrade { .. } => {
            format!("SQLite, {} sessions", sql_sessions(&target)?)
        }
        other => storage_name(other).to_owned(),
    };
    let kept = target.backup_folder(backups, "replaced")?;
    let size = folder_size(&target.root)?;
    require_space(
        host,
        &[
            (&kept, size.saturating_add(chosen.seal.total_object_bytes)),
            (&target.root, chosen.seal.total_object_bytes),
        ],
    )?;
    console.say(format!(
        "Replace all saved data of {} with a backup.\n\n\
         Now:    {} ({})\n\
         Backup: {}, made {} ({})\n\n\
         Everything saved after that backup disappears from OrkWorks.\n\
         A copy of the current data is kept in {}.",
        target.path.display(),
        now,
        bytes(size),
        backup_contents(&chosen.manifest.format),
        chosen.seal.sealed_at,
        bytes(chosen.seal.total_object_bytes),
        kept.display()
    ))?;
    confirm_agents_stopped(console, &unfinished)?;
    console.confirm("restore")?;
    require_no_agents(host)?;
    let replaced = replace_workspace_from_backup_with_hook(
        &bundle,
        &target.workspace,
        &target.root,
        &lease,
        &kept,
        &iso_now(),
        |boundary| {
            (host.at)(Step::Replace(boundary));
            Ok(())
        },
    )
    .map_err(|error| {
        format!(
            "The restore did not finish: {}\n\n{}{}",
            backup_failure(error),
            next_step(&target, &target.assess()),
            unfinished_copies(&kept)
        )
    })?;
    console.say(format!(
        "Done. {}\nThe replaced data is kept at {}",
        next_step(&target, &target.assess()),
        replaced.preservation_backup.bundle_dir.display()
    ))
}

fn capture(
    host: &Host,
    target: &Target,
    lease: &WorkspaceLease,
    backups: &Path,
) -> Outcome<ValidatedWorkspaceBackup> {
    capture_workspace_backup_with_hook(
        &target.root,
        &target.workspace,
        lease,
        backups,
        BackupPurpose::RecoverableWorkspace,
        &iso_now(),
        |boundary| {
            (host.at)(Step::Capture(boundary));
            Ok(())
        },
    )
    .map_err(|error| {
        format!(
            "The backup was not made, and the workspace was not changed.\n{}{}",
            backup_failure(error),
            unfinished_copies(backups)
        )
    })
}

fn require_no_agents(host: &Host) -> Outcome<()> {
    let agents = (host.agents)();
    if agents.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Agents started by OrkWorks are still running. Stop them, then try again. Nothing was changed.\n{}",
        list(agents.iter().map(describe_agent))
    ))
}

/// An ended session can leave child processes that the scan cannot see.
fn confirm_agents_stopped(console: &mut Console, unfinished: &[String]) -> Outcome<()> {
    console.say(
        "\nOrkWorks cannot see every process. Check that all agents, shells and background\n\
         jobs started by OrkWorks sessions have stopped, even if the sessions ended.",
    )?;
    if !unfinished.is_empty() {
        console.say(format!(
            "These sessions were never recorded as ended:\n{}",
            list(unfinished.iter().cloned())
        ))?;
    }
    console.confirm("agents stopped")
}

/// Every process with a session's environment, whichever workspace it is for:
/// OrkWorks must be closed, so none should exist.
fn running_agents() -> Vec<Agent> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_environ(UpdateKind::Always),
    );
    let mut agents: Vec<_> = system
        .processes()
        .values()
        .filter(|process| process.thread_kind().is_none())
        .filter_map(|process| {
            let session = process.environ().iter().find_map(|variable| {
                variable
                    .to_str()?
                    .strip_prefix(SESSION_VARIABLE)?
                    .strip_prefix('=')
                    .map(str::to_owned)
            })?;
            Some(Agent {
                pid: process.pid().as_u32(),
                name: process.name().to_string_lossy().into_owned(),
                session,
            })
        })
        .collect();
    agents.sort_by_key(|agent| agent.pid);
    agents
}

fn describe_agent(agent: &Agent) -> String {
    format!(
        "{} (process {}, session {})",
        agent.name, agent.pid, agent.session
    )
}

#[derive(Default)]
struct LegacyRecords {
    ids: BTreeSet<String>,
    unfinished: Vec<String>,
}

fn legacy_records(root: &Path) -> Outcome<LegacyRecords> {
    let mut records = LegacyRecords::default();
    for (id, path) in session_files(&root.join("sessions"))? {
        let bytes = std::fs::read(&path).map_err(|error| unreadable(&path, &error))?;
        if !recorded_as_ended(&bytes) {
            records.unfinished.push(id.clone());
        }
        records.ids.insert(id);
    }
    Ok(records)
}

/// A damaged record is reported by the backup; here it proves nothing ended.
fn recorded_as_ended(record: &[u8]) -> bool {
    serde_json::from_slice::<crate::metadata::SessionMetadata>(record)
        .is_ok_and(|record| record.lifecycle == "dead" && record.lifecycle_phase == "ended")
}

struct Leftovers {
    folder: PathBuf,
    ids: Vec<String>,
    /// OrkWorks copies this folder itself while the workspace has no records.
    app_will_import: bool,
}

/// Sessions an old version saved inside the workspace folder. Never changed.
fn leftovers(target: &Target) -> Outcome<Leftovers> {
    let folder = target.path.join(".orkworks").join("sessions");
    let known = legacy_records_ids(&target.root)?;
    let ids: Vec<_> = session_files(&folder)?
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| !known.contains(id))
        .collect();
    let app_will_import = !ids.is_empty()
        && known.is_empty()
        && target
            .path
            .join(".orkworks")
            .join("workspace.json")
            .exists();
    Ok(Leftovers {
        folder,
        ids,
        app_will_import,
    })
}

fn legacy_records_ids(root: &Path) -> Outcome<BTreeSet<String>> {
    Ok(session_files(&root.join("sessions"))?
        .into_iter()
        .map(|(id, _)| id)
        .collect())
}

fn session_files(folder: &Path) -> Outcome<Vec<(String, PathBuf)>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(unreadable(folder, &error)),
    };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.map_err(|error| unreadable(folder, &error))?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            let id = path.file_stem().unwrap_or_default().to_string_lossy();
            files.push((id.into_owned(), path));
        }
    }
    files.sort();
    Ok(files)
}

/// Reads the settled database without locks or side files.
fn with_database<T>(
    target: &Target,
    read: impl FnOnce(&SchemaV3ParityStore) -> Result<T, StoreError>,
) -> Outcome<T> {
    let database = match inspect_workspace_storage_format(&target.root, &target.workspace) {
        WorkspaceStorageInspection::Format2SqliteReady { database_path, .. }
        | WorkspaceStorageInspection::Format2SqliteNeedsUpgrade { database_path, .. } => {
            database_path
        }
        _ => return Err("The database is no longer settled. Try again.".into()),
    };
    SchemaV3ParityStore::open_read_only_immutable_accepting_v3_or_v4(&database, &target.workspace)
        .and_then(|store| read(&store))
        .map_err(|error| error.to_string())
}

fn sql_sessions(target: &Target) -> Outcome<i64> {
    with_database(target, |store| {
        Ok(store
            .conn()
            .query_row("SELECT COUNT(*) FROM sessions WHERE deleted=0", [], |row| {
                row.get(0)
            })?)
    })
}

fn sql_unfinished(target: &Target) -> Outcome<Vec<String>> {
    with_database(target, |store| {
        let mut rows = store.conn().prepare(
            "SELECT id, metadata FROM sessions WHERE deleted=0 AND state<>'closed' ORDER BY id",
        )?;
        let mut rows = rows.query([])?;
        let mut unfinished = Vec::new();
        while let Some(row) = rows.next()? {
            // An archived session keeps its own lifecycle, usually ended.
            if !recorded_as_ended(row.get_ref(1)?.as_bytes().unwrap_or_default()) {
                unfinished.push(row.get(0)?);
            }
        }
        Ok(unfinished)
    })
}

fn saved_backups(target: &Target) -> Vec<(PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(target.backups.join("backups")) else {
        return Vec::new();
    };
    let mut found: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let seal = std::fs::read(entry.path().join(BUNDLE_SEAL_FILE)).ok()?;
            let seal: WorkspaceBackupSeal = serde_json::from_slice(&seal).ok()?;
            Some((entry.path(), seal.sealed_at))
        })
        .collect();
    found.sort_by(|a, b| a.1.cmp(&b.1));
    found
}

/// Copies that stopped before they were complete. They hold private text and
/// take space, but only the owner may decide to delete one.
fn unfinished_copies(folder: &Path) -> String {
    let mut found: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            // A killed restore leaves its working copy, which no later run reuses.
            name.starts_with("restore-staging-")
                || name.starts_with("backup-") && !path.join(BUNDLE_SEAL_FILE).exists()
        })
        .map(|path| path.display().to_string())
        .collect();
    if found.is_empty() {
        return String::new();
    }
    found.sort();
    format!(
        "\n\nThese copies are incomplete and cannot be restored. You can delete them:\n{}",
        list(found)
    )
}

fn storage_name(state: &MaintenanceRecoveryAssessment) -> &'static str {
    use MaintenanceRecoveryAssessment as State;
    match state {
        State::NoRecoveryNeededLegacy => "JSON files",
        State::NoRecoveryNeededFormat2 { .. } => "SQLite",
        State::NeedsSchemaUpgrade { .. } => "SQLite (schema 3, upgrade required)",
        State::RecoverableByOpening { .. } => "SQLite, last write interrupted",
        State::DiscardableOwnedStaging { .. } | State::ImportOnlyRecoverable { .. } => {
            "JSON files, switch interrupted"
        }
        State::DiscardableRestoreFenceTemp { .. } => "a restore stopped before it began",
        State::RequiresBackupRestore { .. } => "needs a restore",
    }
}

fn next_step(target: &Target, state: &MaintenanceRecoveryAssessment) -> String {
    use MaintenanceRecoveryAssessment as State;
    match state {
        State::NoRecoveryNeededLegacy => "The workspace uses JSON files and needs no recovery.".into(),
        State::NoRecoveryNeededFormat2 { .. } => {
            "The workspace uses SQLite and needs no recovery.".into()
        }
        State::NeedsSchemaUpgrade { .. } => {
            "The workspace uses SQLite schema 3 and needs a closed-app schema 4 upgrade. Run `workspace-storage upgrade`.".into()
        }
        State::RecoverableByOpening { .. } => {
            "OrkWorks stopped during a write. Open the workspace in OrkWorks once to repair it. Do not restore a backup for this: that would lose saved work.".into()
        }
        State::DiscardableOwnedStaging { .. } => {
            "A switch was interrupted early. The JSON files are unchanged and still current. Run recover with --discard, then switch again.".into()
        }
        State::ImportOnlyRecoverable { .. } => {
            "A switch was interrupted near the end. The JSON files are unchanged and still current. Run recover with --finish to complete it, or --discard to undo it.".into()
        }
        State::DiscardableRestoreFenceTemp { .. } => {
            "A restore stopped before it replaced anything. Run recover with --discard, then restore again.".into()
        }
        State::RequiresBackupRestore { reason } => {
            let which = match read_restore_fence(&target.root) {
                Ok(Some(fence)) => format!(
                    "A restore was interrupted. Run restore again with the same backup (backup-{}).",
                    fence.backup_attempt_id
                ),
                _ => "This workspace can only be repaired by restoring a backup.".into(),
            };
            format!("{which}\nReason: {reason}")
        }
    }
}

fn backup_contents(format: &BackupFormatSummary) -> String {
    match format {
        BackupFormatSummary::LegacyFormat1 { session_files, .. } => {
            format!("JSON files, {session_files} sessions")
        }
        BackupFormatSummary::Format2Sqlite { total_sessions, .. } => {
            format!("SQLite, {total_sessions} sessions")
        }
        BackupFormatSummary::Unresolved { .. } => "unreadable".into(),
    }
}

/// Needs on the same disk add up. Where disks cannot be told apart, assume one.
fn require_space(host: &Host, needs: &[(&Path, u64)]) -> Outcome<()> {
    let mut disks: Vec<(_, PathBuf, u64)> = Vec::new();
    for (path, needed) in needs {
        let folder = nearest_existing(path);
        let disk = disk_of(&folder);
        match disks.iter_mut().find(|(known, _, _)| *known == disk) {
            Some((_, _, total)) => *total = total.saturating_add(*needed),
            None => disks.push((disk, folder, *needed)),
        }
    }
    for (_, folder, needed) in disks {
        let needed = needed.saturating_add(MARGIN);
        let free = (host.free_space)(&folder).map_err(|error| unreadable(&folder, &error))?;
        if free < needed {
            return Err(format!(
                "Not enough free disk space at {}: {} needed, {} free. Nothing was changed.",
                folder.display(),
                bytes(needed),
                bytes(free)
            ));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn disk_of(folder: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(folder).ok().map(|meta| meta.dev())
}

/// The drive or network share that the path is on.
#[cfg(not(unix))]
fn disk_of(folder: &Path) -> Option<std::ffi::OsString> {
    match std::fs::canonicalize(folder).ok()?.components().next()? {
        std::path::Component::Prefix(disk) => Some(disk.as_os_str().to_owned()),
        _ => None,
    }
}

/// An absolute path without `..`, which the backup operations refuse. What
/// comes before a `..` is resolved on disk, because it may be a link.
fn plain_path(path: &Path) -> Outcome<PathBuf> {
    let mut plain = PathBuf::new();
    for part in std::path::absolute(path)
        .map_err(|error| unreadable(path, &error))?
        .components()
    {
        if part == std::path::Component::ParentDir {
            plain = std::fs::canonicalize(&plain).map_err(|error| unreadable(&plain, &error))?;
            plain.pop();
        } else {
            plain.push(part);
        }
    }
    Ok(plain)
}

fn nearest_existing(path: &Path) -> PathBuf {
    path.ancestors()
        .find(|folder| folder.exists())
        .unwrap_or(path)
        .to_path_buf()
}

fn folder_size(folder: &Path) -> Outcome<u64> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(unreadable(folder, &error)),
    };
    let mut total = 0u64;
    for entry in entries {
        let entry = entry.map_err(|error| unreadable(folder, &error))?;
        let meta = entry
            .metadata()
            .map_err(|error| unreadable(&entry.path(), &error))?;
        total = total.saturating_add(match meta.is_dir() {
            true => folder_size(&entry.path())?,
            false => meta.len(),
        });
    }
    Ok(total)
}

fn bytes(size: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if size < 1024 {
        return format!("{size} bytes");
    }
    let mut value = size as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    let items: Vec<_> = items.into_iter().collect();
    let mut lines: Vec<_> = items
        .iter()
        .take(LISTED)
        .map(|item| format!("  - {item}"))
        .collect();
    if items.len() > LISTED {
        lines.push(format!("  - and {} more", items.len() - LISTED));
    }
    lines.join("\n")
}

fn unreadable(path: &Path, error: &io::Error) -> String {
    format!("{} could not be read: {error}", path.display())
}

fn changed_files(paths: Vec<String>) -> String {
    format!(
        "These files changed while the command was running:\n{}",
        list(paths)
    )
}

fn activation_failure(error: ActivationError) -> String {
    match error {
        ActivationError::SourceDrift { changed_paths }
        | ActivationError::StagingImport(StagingImportError::SourceDrift { changed_paths }) => {
            changed_files(changed_paths)
        }
        ActivationError::StagingImport(StagingImportError::Rejected { issues }) => format!(
            "These records cannot be imported:\n{}",
            list(
                issues
                    .into_iter()
                    .map(|issue| format!("{}: {}", issue.relative_path, issue.reason))
            )
        ),
        ActivationError::StagingImport(StagingImportError::Store(StoreError::DiskFull))
        | ActivationError::Store(StoreError::DiskFull) => "The disk is full.".into(),
        ActivationError::StagingImport(StagingImportError::Io(error))
        | ActivationError::Io(error) => error.to_string(),
        ActivationError::StagingImport(StagingImportError::Store(error))
        | ActivationError::Store(error) => format!("The database could not be written: {error}"),
        other => format!("{other:?}"),
    }
}

fn backup_failure(error: WorkspaceBackupError) -> String {
    match error {
        WorkspaceBackupError::SourceDrift { changed_paths } => changed_files(changed_paths),
        WorkspaceBackupError::Store(StoreError::DiskFull) => "The disk is full.".into(),
        WorkspaceBackupError::Io(error) => error.to_string(),
        WorkspaceBackupError::InvalidArgument(reason)
        | WorkspaceBackupError::LeaseMismatch(reason)
        | WorkspaceBackupError::UnsafeFilesystemEntry(reason)
        | WorkspaceBackupError::UnexpectedWorkspaceEntry(reason)
        | WorkspaceBackupError::UnsettledState(reason)
        | WorkspaceBackupError::InvalidPurpose(reason)
        | WorkspaceBackupError::UnsupportedVersion(reason)
        | WorkspaceBackupError::WorkspaceMismatch(reason)
        | WorkspaceBackupError::MissingSeal(reason)
        | WorkspaceBackupError::CorruptBundle(reason)
        | WorkspaceBackupError::Conflict(reason) => reason,
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
mod tests;
