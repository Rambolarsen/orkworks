//! The catalog and fixture paths share copy, signature and version checks.
use crate::privacy_authority::{codex_catalog::Catalog, codex_updates};
#[cfg(test)]
use std::os::unix::fs::symlink;
#[cfg(test)]
mod loopback;

use super::{invalid, version, Release};
use crate::probe_process::{run, ProbePolicy};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions, Permissions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Weak},
    time::Duration,
};
use tempfile::TempDir;

// Hash the concatenated SHA-256 values in this fixed order. The last entry
// is data, not code. Never derive a path or signing identity from the JSON.
const FILES: [(&str, Option<&str>); 5] = [
    ("bin/codex", Some("codex")),
    ("bin/codex-exec-server", Some("codex-exec-server")),
    ("bin/codex-code-mode-host", Some("codex-code-mode-host")),
    ("codex-path/rg", Some("com.openai.codex.rg")),
    ("codex-package.json", None),
];
#[cfg(test)]
const A: &str = "0.177.3";
#[cfg(test)]
const B: &str = "0.177.4";
#[cfg(test)]
fn pin(label: &str) -> io::Result<[u8; 32]> {
    let hex = match label {
        A => "a2c37bb8eb041434ba4960f62de50efbd294adefa1b2c32038234811a1797839",
        B => "aa107979851070a11cb759555bc7f1aa4810a2754102d6d9ba265d1ac369dd98",
        _ => return Err(invalid()),
    };
    let mut digest = [0; 32];
    hex::decode_to_slice(hex, &mut digest).map_err(|_| invalid())?;
    Ok(digest)
}

fn private_dir() -> io::Result<TempDir> {
    tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in("/private/tmp")
}

#[derive(Clone, PartialEq, Eq)]
struct Stamp(u64, u64, i64, i64);

fn stamp(meta: fs::Metadata) -> Stamp {
    Stamp(meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
}

fn opened(path: &Path) -> io::Result<File> {
    if path.canonicalize()? != path {
        return Err(invalid());
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > 320 * 1024 * 1024 {
        return Err(invalid());
    }
    Ok(file)
}

fn copy_package(source: &Path, dest: &Path) -> io::Result<()> {
    for (relative, product) in FILES {
        let mut input = opened(&source.join(relative))?;
        let before = stamp(input.metadata()?);
        let target = dest.join(relative);
        fs::create_dir_all(target.parent().unwrap())?;
        let mut out = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(if product.is_some() { 0o500 } else { 0o400 })
            .open(target)?;
        io::copy(&mut input.by_ref().take(320 * 1024 * 1024 + 1), &mut out)?;
        if stamp(input.metadata()?) != before
            || stamp(opened(&source.join(relative))?.metadata()?) != before
        {
            return Err(invalid());
        }
    }
    Ok(())
}

fn measure(root: &Path) -> io::Result<[u8; 32]> {
    let mut package = Sha256::new();
    for (relative, _) in FILES {
        let file = opened(&root.join(relative))?;
        let mut digest = Sha256::new();
        io::copy(&mut file.take(320 * 1024 * 1024 + 1), &mut digest)?;
        package.update(digest.finalize());
    }
    Ok(package.finalize().into())
}

pub(in crate::privacy_authority) async fn probe(
    cmd: &mut Command,
    limit: usize,
) -> io::Result<Vec<u8>> {
    probe_in(cmd, limit, private_dir()?.path()).await
}

async fn probe_in(cmd: &mut Command, limit: usize, cwd: &Path) -> io::Result<Vec<u8>> {
    let output = capture(cmd, limit, cwd, true).await?;
    if !output.stderr.is_empty() {
        return Err(invalid());
    }
    Ok(output.stdout)
}

async fn capture(
    cmd: &mut Command,
    limit: usize,
    cwd: &Path,
    require_success: bool,
) -> io::Result<crate::probe_process::CapturedOutput> {
    // Codex rejects helper alias creation when CODEX_HOME is under TMPDIR.
    let home = private_dir()?;
    let scratch = private_dir()?;
    cmd.env_clear()
        .current_dir(cwd)
        .env("HOME", home.path())
        .env("CODEX_HOME", home.path())
        .env("TMPDIR", scratch.path())
        .env("PATH", "/usr/bin:/bin");
    run(
        cmd,
        ProbePolicy {
            max_bytes: limit,
            reject_overflow: true,
            require_success,
        },
        Duration::from_secs(10),
    )
    .await
    .map_err(|e| io::Error::other(format!("isolated probe: {e:?}")))
}

async fn signature(path: &Path, product: &str) -> io::Result<()> {
    let rule = format!(
        r#"-R=anchor apple generic and identifier "{product}" and certificate leaf[subject.OU] = "2DC432GLL2" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate 1[field.1.2.840.113635.100.6.2.6] exists"#
    );
    probe(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "--all-architectures", &rule])
            .arg(path),
        4096,
    )
    .await?;
    Ok(())
}

// Keep the directory descriptor locked until after TempDir has removed it.
// A second sidecar can recover a crashed owner's copy without a PID test.
pub(in crate::privacy_authority) struct SnapshotDir {
    dir: TempDir,
    _lock: File,
}

impl SnapshotDir {
    fn create() -> io::Result<Self> {
        Self::for_product("codex")
    }
    pub(in crate::privacy_authority) fn for_product(product: &str) -> io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        // SAFETY: geteuid takes no arguments.
        let root = PathBuf::from(format!("/private/tmp/orkworks-{product}-{}", unsafe {
            libc::geteuid()
        }));
        match fs::DirBuilder::new().mode(0o700).create(&root) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
        Self::new(&root)
    }

    fn open(path: &Path) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(path)?;
        let meta = file.metadata()?;
        // SAFETY: geteuid takes no arguments.
        if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err(invalid());
        }
        Ok(file)
    }

    fn new(root: &Path) -> io::Result<Self> {
        use fs2::FileExt;
        let owner = Self::open(root)?;
        FileExt::lock_exclusive(&owner)?;
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|s| s.strip_prefix("image-")) else {
                continue;
            };
            if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
                continue;
            }
            let Ok(lock) = Self::open(&entry.path()) else {
                continue;
            };
            if FileExt::try_lock_exclusive(&lock).is_ok() {
                fs::remove_dir_all(entry.path())?;
            }
        }
        let dir = tempfile::Builder::new()
            .prefix("image-")
            .rand_bytes(16)
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(root)?;
        let lock = Self::open(dir.path())?;
        FileExt::try_lock_exclusive(&lock)?;
        Ok(Self { dir, _lock: lock })
    }

    pub(in crate::privacy_authority) fn path(&self) -> &Path {
        self.dir.path()
    }
}

struct Candidate {
    source: PathBuf,
    launcher: PathBuf,
    link: Stamp,
    original: Vec<Stamp>,
    copy: SnapshotDir,
    image: Vec<Stamp>,
    release: Release,
}

fn stamps(root: &Path) -> io::Result<Vec<Stamp>> {
    FILES
        .iter()
        .map(|(relative, _)| Ok(stamp(opened(&root.join(relative))?.metadata()?)))
        .collect()
}

impl Candidate {
    #[cfg(test)]
    async fn prepare(prefix: &Path, label: &str) -> io::Result<Self> {
        let digest = pin(label)?;
        let launcher = prefix.join("bin/codex");
        let source = prefix.join("Caskroom/codex").join(label);
        let link = stamp(launcher.symlink_metadata()?);
        let release = version(format!("codex-cli {label}\n").as_bytes())?;
        Self::snapshot(launcher, source, link, release, |actual| actual == &digest).await
    }

    // Each policy driver can have its own Tokio runtime. Serialize only
    // image construction, never provider execution or grant operations.
    async fn shared(
        live: &tokio::sync::Mutex<Weak<Self>>,
        launcher: &Path,
        source: &Path,
        link: Stamp,
        release: [u32; 3],
        accepts: impl FnOnce(&[u8; 32]) -> bool,
    ) -> io::Result<Arc<Self>> {
        check_link(launcher, source, &link)?;
        let original = stamps(source)?;
        let mut slot = live.lock().await;
        if let Some(image) = slot.upgrade() {
            if image.launcher == launcher
                && image.source == source
                && image.link == link
                && image.release.version == release
            {
                // Signature and probe evidence belongs only to these unchanged
                // private files. Recheck the caller's own catalog and source.
                if image.original != original || !accepts(&image.release.digest) {
                    return Err(invalid());
                }
                image.current()?;
                return Ok(image);
            }
        }
        let image = Arc::new(
            Self::snapshot(
                launcher.to_owned(),
                source.to_owned(),
                link,
                release,
                accepts,
            )
            .await?,
        );
        if image.original != original {
            return Err(invalid());
        }
        image.current()?;
        *slot = Arc::downgrade(&image);
        Ok(image)
    }

    async fn snapshot(
        launcher: PathBuf,
        source: PathBuf,
        link: Stamp,
        version_number: [u32; 3],
        accepts: impl FnOnce(&[u8; 32]) -> bool,
    ) -> io::Result<Self> {
        let [major, minor, patch] = version_number;
        let label = format!("{major}.{minor}.{patch}");
        check_link(&launcher, &source, &link)?;
        let candidate = tokio::task::spawn_blocking(move || -> io::Result<Self> {
            let original = stamps(&source)?;
            let copy = SnapshotDir::create()?;
            copy_package(&source, copy.path())?;
            let image = stamps(copy.path())?;
            let digest = measure(copy.path())?;
            Ok(Self {
                source,
                launcher,
                link,
                original,
                copy,
                image,
                release: Release {
                    version: version_number,
                    digest,
                },
            })
        })
        .await
        .map_err(|_| invalid())??;
        if !accepts(&candidate.release.digest) {
            return Err(invalid());
        }
        candidate.current()?;
        for (relative, product) in FILES {
            if let Some(id) = product {
                signature(&candidate.copy.path().join(relative), id).await?;
            }
        }
        let cli = candidate.invoke("bin/codex", &["--version"], 128).await?;
        if version(&cli)? != version_number {
            return Err(invalid());
        }
        let server = candidate
            .invoke("bin/codex-exec-server", &["--version"], 128)
            .await?;
        if server != format!("codex-exec-server {label}\n").as_bytes() {
            return Err(invalid());
        }
        Ok(candidate)
    }

    fn current(&self) -> io::Result<()> {
        check_link(&self.launcher, &self.source, &self.link)?;
        if stamps(&self.source)? != self.original || stamps(self.copy.path())? != self.image {
            return Err(invalid());
        }
        Ok(())
    }

    async fn invoke(&self, executable: &str, args: &[&str], limit: usize) -> io::Result<Vec<u8>> {
        let mut command = Command::new(self.copy.path().join(executable));
        self.guarded(probe(command.args(args), limit)).await
    }

    #[cfg(test)]
    async fn qualify_routes(&self) -> io::Result<()> {
        use crate::harness::{
            definition::{BuiltinDocument, HarnessUserDocument, EMBEDDED_BUILTINS},
            registry::resolve_document,
        };
        use crate::providers::{build_peon_cli_args_and_stdin, PeonCliInvocation};

        let tool = self.copy.path().join("bin/codex");
        let workspace = private_dir()?;
        let run_turns = std::env::var_os("ORKWORKS_CODEX_LOOPBACK").as_deref()
            == Some(std::ffi::OsStr::new("1"));
        let catalog = resolve_document(
            &BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap(),
            &HarnessUserDocument::default(),
        )
        .unwrap();
        let peon = catalog
            .providers()
            .iter()
            .find(|d| d.id == "codex")
            .unwrap();
        assert_eq!(peon.command, "codex");
        for (model, effort) in [(None, None), (Some("gpt-5.4"), Some("medium"))] {
            let (args, stdin) = build_peon_cli_args_and_stdin(
                PeonCliInvocation {
                    default_args: &peon.default_args,
                    model_arg_template: peon.model_arg_template.as_deref(),
                    supports_model: peon.supports_model,
                    prompt_transport: &peon.prompt_transport,
                    reasoning_effort_args: &peon.reasoning_effort_args,
                    explicit_model: model,
                    reasoning_effort: effort,
                },
                "fixture-only".to_owned(),
            );
            assert_eq!(stdin, "fixture-only");
            let mut command = Command::new(&tool);
            command.args(args);
            if run_turns {
                self.loopback_turn(
                    &command,
                    workspace.path(),
                    model.unwrap_or("gpt-5.3-codex"),
                    None,
                )
                .await?;
            }
            self.check_exec_parser(command, workspace.path()).await?;
        }

        // Both on-demand and automatic Brain analysis use this builder.
        let (command, _files) =
            crate::taskmaster::brain_analysis::codex_fixture_command(&tool, workspace.path());
        assert_eq!(command.get_current_dir(), Some(workspace.path()));
        let args: Vec<_> = command.get_args().collect();
        let schema = args
            .windows(2)
            .find(|pair| pair[0] == "--output-schema")
            .unwrap();
        let schema: serde_json::Value = serde_json::from_slice(&fs::read(schema[1])?)?;
        if run_turns {
            self.loopback_turn(&command, workspace.path(), "gpt-5.4", Some(schema))
                .await?;
        }
        // Check the effective feature settings separately. Help only parses CLI flags.
        let mut features = Command::new(&tool);
        features.args(["features", "list"]);
        for pair in args.windows(2).filter(|p| p[0] == "--config") {
            features.args(pair);
        }
        let flags = self
            .guarded(probe_in(&mut features, 65536, workspace.path()))
            .await?;
        let flags = String::from_utf8(flags).unwrap();
        for feature in ["apps", "plugins", "multi_agent"] {
            let row = flags
                .lines()
                .find(|line| line.split_whitespace().next() == Some(feature))
                .unwrap();
            assert_eq!(row.split_whitespace().last(), Some("false"), "{feature}");
        }
        self.check_exec_parser(command, workspace.path()).await?;

        // A parser that preempts all argument validation on --help would give false passes.
        let mut bad = Command::new(&tool);
        bad.args(["exec", "--orkworks-invalid-option", "--help"]);
        let diagnostic = self
            .guarded(async {
                let output = capture(&mut bad, 4096, workspace.path(), false).await?;
                assert!(output.stdout.is_empty());
                Ok(output.stderr)
            })
            .await?;
        assert!(String::from_utf8_lossy(&diagnostic)
            .contains("unexpected argument '--orkworks-invalid-option'"));
        Ok(())
    }

    #[cfg(test)]
    async fn check_exec_parser(&self, mut command: Command, cwd: &Path) -> io::Result<()> {
        assert_eq!(command.get_program(), self.copy.path().join("bin/codex"));
        assert_eq!(command.get_args().next().unwrap(), "exec");
        assert!(!command
            .get_args()
            .any(|arg| arg == "--" || arg == "fixture-only"));
        let help = self
            .guarded(probe_in(command.arg("--help"), 65536, cwd))
            .await?;
        if !String::from_utf8_lossy(&help).contains("Usage: codex exec ") {
            return Err(invalid());
        }
        Ok(())
    }

    // Use the non-agent sandbox command. No model, session, real workspace or login.
    #[cfg(test)]
    async fn qualify_read_only(&self) -> io::Result<()> {
        let cwd = private_dir()?;
        let input = cwd.path().join("input.txt");
        let output = cwd.path().join("output.txt");
        fs::write(&input, b"fixture-marker\n")?;
        // Demonstrate that ordinary filesystem permissions allow this exact write.
        fs::write(&output, b"control")?;
        fs::remove_file(&output)?;
        let search = self.copy.path().join("codex-path/rg");
        let mut cmd = Command::new(self.copy.path().join("bin/codex"));
        cmd.args([
            "sandbox",
            "-c",
            r#"sandbox_mode="read-only""#,
            "--",
            "/bin/sh",
            "-c",
        ])
        .arg(
            r#"
                set -eu
                [ "$PWD" = "$1" ]
                [ "$(command -v rg)" = "$2" ]
                rg --no-config --no-heading --no-filename --color never -x fixture-marker input.txt
                if (printf control >output.txt) 2>/dev/null; then exit 1; fi
                printf 'write-denied\n'
            "#,
        )
        .arg("qualification")
        .arg(cwd.path())
        .arg(search);
        let result = self.guarded(probe_in(&mut cmd, 128, cwd.path())).await?;
        assert_eq!(result, b"fixture-marker\nwrite-denied\n");
        assert!(!output.try_exists()?);
        assert_eq!(fs::read(input)?, b"fixture-marker\n");
        Ok(())
    }

    async fn guarded(
        &self,
        launch: impl std::future::Future<Output = io::Result<Vec<u8>>>,
    ) -> io::Result<Vec<u8>> {
        self.current()?;
        let output = launch.await?;
        self.current()?;
        Ok(output)
    }
}

#[cfg(test)]
pub(super) async fn qualify() -> io::Result<()> {
    let fixtures = PathBuf::from(
        std::env::var_os("ORKWORKS_CODEX_RELEASE_FIXTURES")
            .expect("provide the two unpacked package directories"),
    )
    .canonicalize()?;
    let root = private_dir()?;
    let prefix = root.path();
    fs::create_dir(prefix.join("bin"))?;
    let launcher = prefix.join("bin/codex");
    let package = |label: &str| prefix.join("Caskroom/codex").join(label);
    for label in [A, B] {
        copy_package(&fixtures.join(label), &package(label))?;
    }
    let select = |label: &str| {
        let link = prefix.join("bin/next");
        symlink(package(label).join("bin/codex"), &link)?;
        fs::rename(link, &launcher)
    };
    assert!(Candidate::prepare(prefix, A).await.is_err());
    select(A)?;
    let old = Candidate::prepare(prefix, A).await?;
    old.qualify_read_only().await?;
    old.qualify_routes().await?;
    assert!(
        signature(&old.copy.path().join("bin/codex-exec-server"), "codex")
            .await
            .is_err()
    );
    assert!(signature(&old.copy.path().join("bin/codex"), "codex")
        .await
        .is_ok());
    assert!(signature(Path::new("/usr/bin/true"), "com.apple.true")
        .await
        .is_err());
    // Retarget in the launch window. The private copy still runs A, but
    // the result must not be released once the launcher points at B.
    let mut completed = false;
    let result = old
        .guarded(async {
            select(B)?;
            let bytes = probe(
                Command::new(old.copy.path().join("bin/codex")).arg("--version"),
                128,
            )
            .await?;
            assert_eq!(version(&bytes)?, old.release.version);
            completed = true;
            Ok(bytes)
        })
        .await;
    assert!(completed && result.is_err());
    assert!(old
        .guarded(async { panic!("stale launch reached the probe") })
        .await
        .is_err());
    let previous = old.release;
    drop(old);
    let new = Candidate::prepare(prefix, B).await?;
    new.qualify_read_only().await?;
    assert!(previous.accepts(&new.release));
    assert!(!new.release.accepts(&previous));
    new.qualify_routes().await?;
    // Switch a source subdirectory without modifying the snapshot. Restore
    // the original directory and require it to pass before testing copy drift.
    let active = package(B).join("codex-path");
    let retained = prefix.join("retained");
    fs::rename(&active, &retained)?;
    fs::rename(package(A).join("codex-path"), &active)?;
    assert!(new.current().is_err());
    fs::rename(&active, package(A).join("codex-path"))?;
    fs::rename(&retained, &active)?;
    new.current()?;

    // Tamper only with the disposable snapshot, never the supplied package.
    let private_tool = new.copy.path().join("codex-path/rg");
    fs::set_permissions(&private_tool, Permissions::from_mode(0o600))?;
    fs::write(&private_tool, b"modified")?;
    assert!(new.current().is_err());
    assert!(signature(&private_tool, "com.openai.codex.rg")
        .await
        .is_err());
    let host = "bin/codex-code-mode-host";
    fs::rename(package(A).join(host), package(B).join(host))?;
    assert_ne!(measure(&package(B))?, pin(B)?);
    assert!(Candidate::prepare(prefix, B).await.is_err());
    Ok(())
}

fn check_link(launcher: &Path, source: &Path, link: &Stamp) -> io::Result<()> {
    let parent = launcher.parent().ok_or_else(invalid)?;
    if parent.canonicalize()?.as_os_str() != parent.as_os_str()
        || stamp(launcher.symlink_metadata()?) != *link
        || fs::read_link(launcher)?.as_os_str() != source.join("bin/codex").as_os_str()
    {
        return Err(invalid());
    }
    Ok(())
}

/// Keep the private copy and the evidence for its precise bytes together.
pub(in crate::privacy_authority) struct VerifiedImage {
    image: Arc<Candidate>,
    evidence: codex_updates::Candidate,
}

// May survive a cancelled dialog. No executable, catalog or admission capability.
#[derive(PartialEq, Eq)]
pub(in crate::privacy_authority) struct ReviewIdentity {
    launcher: PathBuf,
    link: Stamp,
    original: Vec<Stamp>,
    release: Release,
}

impl ReviewIdentity {
    pub(in crate::privacy_authority) fn current(&self) -> bool {
        let Ok(target) = fs::read_link(&self.launcher) else {
            return false;
        };
        let Some(source) = target.parent().and_then(Path::parent) else {
            return false;
        };
        check_link(&self.launcher, source, &self.link).is_ok()
            && stamps(source).is_ok_and(|s| s == self.original)
    }
}

impl VerifiedImage {
    pub(in crate::privacy_authority) fn review_identity(&self) -> ReviewIdentity {
        ReviewIdentity {
            launcher: self.image.launcher.clone(),
            link: self.image.link.clone(),
            original: self.image.original.clone(),
            release: self.image.release,
        }
    }
    pub(in crate::privacy_authority) async fn prepare(
        launcher: &Path,
        catalog: Catalog,
    ) -> io::Result<Self> {
        let link = stamp(launcher.symlink_metadata()?);
        let target = fs::read_link(launcher)?;
        let (prefix, release) = super::installation(
            launcher.to_str().ok_or_else(invalid)?,
            target.to_str().ok_or_else(invalid)?,
        )?;
        let source = target.parent().and_then(Path::parent).ok_or_else(invalid)?;
        // No strong cache entry, grant, or admission state survives the last user.
        static LIVE: tokio::sync::Mutex<Weak<Candidate>> =
            tokio::sync::Mutex::const_new(Weak::new());
        let image = Candidate::shared(&LIVE, launcher, source, link, release, |digest| {
            catalog.admission_window(release, digest).is_some()
        })
        .await?;
        let evidence =
            codex_updates::Candidate::checked(&catalog, prefix, release, &image.release.digest)
                .ok_or_else(invalid)?;
        Ok(Self { image, evidence })
    }

    pub(in crate::privacy_authority) fn executable(&self) -> PathBuf {
        self.image.copy.path().join("bin/codex")
    }

    pub(in crate::privacy_authority) fn evidence(&self) -> io::Result<&codex_updates::Candidate> {
        self.image.current()?;
        self.evidence
            .fresh()
            .then_some(&self.evidence)
            .ok_or_else(invalid)
    }
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires the signed catalog and a supported Homebrew install"]
async fn installed_package_matches_signed_catalog() -> io::Result<()> {
    let cache = private_dir()?;
    let catalog =
        crate::privacy_authority::codex_catalog::refresh(cache.path(), &Default::default())
            .await
            .map_err(|_| invalid())?;
    let other = crate::privacy_authority::codex_catalog::refresh(cache.path(), &Default::default())
        .await
        .map_err(|_| invalid())?;
    let launcher = Path::new("/opt/homebrew/bin/codex");
    let (first, second) = tokio::join!(
        VerifiedImage::prepare(launcher, catalog),
        VerifiedImage::prepare(launcher, other),
    );
    let (verified, second) = (first?, second?);
    assert!(Arc::ptr_eq(&verified.image, &second.image));
    drop(second);
    verified.evidence()?;
    let root = verified.image.copy.path().to_owned();
    fs::remove_file(root.join("bin/codex-code-mode-host"))?;
    assert!(verified.evidence().is_err());
    drop(verified);
    assert!(!root.try_exists()?);
    Ok(())
}

#[cfg(test)]
#[test]
fn link_replacement_and_redirected_launcher_directory_are_rejected() -> io::Result<()> {
    let dir = private_dir()?;
    let bin = dir.path().join("bin");
    fs::create_dir(&bin)?;
    let launcher = bin.join("codex");
    let source = dir.path().join("package");
    let target = source.join("bin/codex");
    symlink(&target, &launcher)?;
    let original = stamp(launcher.symlink_metadata()?);
    check_link(&launcher, &source, &original)?;
    let replacement = bin.join("new");
    symlink(&target, &replacement)?;
    fs::rename(replacement, &launcher)?;
    assert!(check_link(&launcher, &source, &original).is_err());
    let alias = dir.path().join("alias");
    symlink(&bin, &alias)?;
    let current = stamp(launcher.symlink_metadata()?);
    assert!(check_link(&alias.join("codex"), &source, &current).is_err());
    Ok(())
}

#[cfg(test)]
#[test]
fn cleanup_preserves_live_snapshots_and_outside_paths() -> io::Result<()> {
    let base = private_dir()?;
    let outside = private_dir()?;
    fs::write(outside.path().join("marker"), b"safe")?;
    let root = base.path();
    let live = SnapshotDir::new(root)?;
    let abandoned = SnapshotDir::new(root)?;
    let path = abandoned.path().to_owned();
    symlink(outside.path(), path.join("alias"))?;
    let SnapshotDir { dir, _lock: lock } = abandoned;
    let _ = dir.keep();
    drop(lock);
    symlink(outside.path(), root.join("image-1234567812345678"))?;
    let other = SnapshotDir::new(root)?;
    assert!(other.path().exists() && live.path().exists());
    assert!(!path.exists());
    assert!(root.join("image-1234567812345678").is_symlink());
    assert_eq!(fs::read(outside.path().join("marker"))?, b"safe");
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn resource_controls_share_only_live_unchanged_images() -> io::Result<()> {
    let dir = private_dir()?;
    let launcher = dir.path().join("codex");
    let source = dir.path().join("package");
    for (relative, _) in FILES {
        let path = source.join(relative);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, relative)?;
    }
    symlink(source.join("bin/codex"), &launcher)?;
    let link = stamp(launcher.symlink_metadata()?);
    let copy = SnapshotDir::new(dir.path())?;
    copy_package(&source, copy.path())?;
    let root = copy.path().to_owned();
    let original = stamps(&source)?;
    let release = Release {
        version: [1, 2, 3],
        digest: measure(&root)?,
    };
    let first = std::sync::Arc::new(Candidate {
        source: source.clone(),
        launcher: launcher.clone(),
        link: link.clone(),
        original: original.clone(),
        image: stamps(&root)?,
        copy,
        release,
    });
    let live = tokio::sync::Mutex::new(std::sync::Arc::downgrade(&first));
    let load = || {
        Candidate::shared(
            &live,
            &launcher,
            &source,
            link.clone(),
            release.version,
            |digest| *digest == release.digest,
        )
    };
    let (left, right) = tokio::join!(load(), load());
    let (left, right) = (left?, right?);
    assert!(std::sync::Arc::ptr_eq(&left, &right));
    assert!(Candidate::shared(
        &live,
        &launcher,
        &source,
        link.clone(),
        release.version,
        |_| false
    )
    .await
    .is_err());
    drop((first, left));
    assert!(root.exists());
    fs::remove_file(root.join("bin/codex"))?;
    assert!(load().await.is_err());
    drop(right);
    assert!(!root.exists());
    assert!(live.lock().await.upgrade().is_none());
    Ok(())
}
