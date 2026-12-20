//! Offline qualification only. No permission, provider or session is created.
use std::{io, path::Path};

const FIRST: &str = "2.1.351";
const NEXT: &str = "2.1.352";

#[test]
fn only_exact_homebrew_layout_and_forward_releases() {
    let prefix = Path::new("/opt/homebrew");
    let first = release(
        prefix,
        Path::new("/opt/homebrew/Caskroom/claude-code/2.1.351/claude"),
    )
    .unwrap();
    let next = release(
        prefix,
        Path::new("/opt/homebrew/Caskroom/claude-code/2.1.352/claude"),
    )
    .unwrap();
    assert!(first.accepts(&next));
    assert!(next.accepts(&next));
    assert!(!next.accepts(&first));
    assert!(!next.accepts(&Release {
        digest: first.digest,
        ..next
    }));
    for bad in [
        "/opt/homebrew/Caskroom/claude-code/02.1.351/claude",
        "/opt/homebrew/Caskroom/claude-code/2.1.351/./claude",
        "/opt/homebrew/Caskroom/claude-code@latest/2.1.351/claude",
        "/opt/homebrew/Caskroom/claude-code/2.1.351/wrapper",
        "/opt/homebrew/Caskroom/claude-code/2.1.353/claude",
        "/usr/local/Caskroom/claude-code/2.1.351/claude",
        "Caskroom/claude-code/2.1.351/claude",
    ] {
        assert!(release(prefix, Path::new(bad)).is_err(), "{bad}");
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "unqualified Claude Code fixture",
    )
}

#[derive(Clone, Copy)]
struct Release {
    version: [u32; 3],
    digest: [u8; 32],
    size: u64,
}

impl Release {
    fn accepts(&self, next: &Self) -> bool {
        self.version < next.version
            || (self.version == next.version
                && self.digest == next.digest
                && self.size == next.size)
    }
}

// ADR 0150 pins two independently authenticated manifests for offline tests only.
fn release(prefix: &Path, target: &Path) -> io::Result<Release> {
    for (label, version, size, hash) in [
        (
            FIRST,
            [2, 1, 351],
            329482240,
            "0f19a841eeb28706d4264421655fdf2a456d256ec2f3a154ee7f0bce0171634c",
        ),
        (
            NEXT,
            [2, 1, 352],
            332306800,
            "366bea1a9845844a54b928f99fb746a1c1924c3eaceac684b9f601e7a65d5148",
        ),
    ] {
        let expected = prefix
            .join("Caskroom/claude-code")
            .join(label)
            .join("claude");
        if target.as_os_str() == expected.as_os_str() {
            let mut digest = [0; 32];
            hex::decode_to_slice(hash, &mut digest).map_err(|_| invalid())?;
            return Ok(Release {
                version,
                digest,
                size,
            });
        }
    }
    Err(invalid())
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod native {
    use super::*;
    use crate::probe_process::{run, ProbePolicy};
    use sha2::{Digest, Sha256};
    use std::{
        fs::{self, OpenOptions, Permissions},
        os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        path::PathBuf,
        process::Command,
        time::Duration,
    };
    use tempfile::TempDir;

    #[derive(PartialEq, Eq)]
    struct Stamp(u64, u64, i64, i64);

    fn stamp(meta: fs::Metadata) -> Stamp {
        Stamp(meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
    }

    struct Snapshot {
        release: Release,
        launcher: PathBuf,
        source: PathBuf,
        dir: TempDir,
        link: Stamp,
        original: Stamp,
        image: Stamp,
    }

    impl Snapshot {
        fn current(&self) -> io::Result<()> {
            let copy = self.dir.path().join("claude");
            if stamp(self.launcher.symlink_metadata()?) != self.link
                || fs::read_link(&self.launcher)?.as_os_str() != self.source.as_os_str()
                || self.launcher.canonicalize()?.as_os_str() != self.source.as_os_str()
                || stamp(self.source.symlink_metadata()?) != self.original
                || stamp(copy.symlink_metadata()?) != self.image
            {
                return Err(invalid());
            }
            Ok(())
        }
    }

    async fn snapshot(prefix: &Path) -> io::Result<Snapshot> {
        let launcher = prefix.join("bin/claude");
        if prefix.join("bin").canonicalize()? != prefix.join("bin") {
            return Err(invalid());
        }
        let link = stamp(launcher.symlink_metadata()?);
        let source = fs::read_link(&launcher)?;
        let release = release(prefix, &source)?;
        if source.canonicalize()?.as_os_str() != source.as_os_str() {
            return Err(invalid());
        }
        let mut input = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&source)?;
        let meta = input.metadata()?;
        if !meta.is_file() || meta.len() != release.size {
            return Err(invalid());
        }
        let original = stamp(meta);
        let dir = tempfile::Builder::new()
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in("/private/tmp")?;
        let copy = dir.path().join("claude");
        let mut output = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o500)
            .open(&copy)?;
        if io::copy(
            &mut io::Read::take(&mut input, release.size + 1),
            &mut output,
        )? != release.size
        {
            return Err(invalid());
        }
        let image = stamp(output.metadata()?);
        drop(output);
        let candidate = Snapshot {
            release,
            launcher,
            source,
            dir,
            link,
            original,
            image,
        };
        candidate.current()?;
        let mut sha = Sha256::new();
        io::copy(&mut fs::File::open(&copy)?, &mut sha)?;
        if sha.finalize()[..] != release.digest {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Claude Code fixture digest mismatch",
            ));
        }
        const RULE: &str = r#"-R=anchor apple generic and identifier "com.anthropic.claude-code" and certificate leaf[subject.OU] = "Q6L2SF6YDW" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate 1[field.1.2.840.113635.100.6.2.6] exists"#;
        let result = run(
            Command::new("/usr/bin/codesign")
                .env_clear()
                .current_dir(candidate.dir.path())
                .args(["--verify", "--strict", "--all-architectures", RULE])
                .arg(&copy),
            ProbePolicy {
                max_bytes: 4096,
                reject_overflow: true,
                require_success: true,
            },
            Duration::from_secs(10),
        )
        .await
        .map_err(|e| io::Error::other(format!("signature check: {e:?}")))?;
        if !result.stderr.is_empty() {
            return Err(invalid());
        }
        candidate.current()?;
        Ok(candidate)
    }

    #[tokio::test]
    #[ignore = "requires two signed Claude Code release fixtures, see ADR 0150"]
    async fn two_native_releases() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let fixtures = PathBuf::from(
            std::env::var_os("ORKWORKS_CLAUDE_RELEASE_FIXTURES").expect("see ADR 0150"),
        );
        let root = TempDir::new_in("/private/tmp")?;
        let prefix = root.path();
        fs::create_dir(prefix.join("bin"))?;
        let link = prefix.join("bin/claude");
        let target = |v: &str| prefix.join("Caskroom/claude-code").join(v).join("claude");
        for v in [FIRST, NEXT] {
            fs::create_dir_all(target(v).parent().unwrap())?;
            fs::copy(fixtures.join(v).join("claude"), target(v))?;
        }
        symlink(target(FIRST), &link)?;
        let old = snapshot(prefix).await?;
        old.current()?;
        fs::remove_file(&link)?;
        symlink(target(NEXT), &link)?;
        assert!(old.current().is_err());
        let new = snapshot(prefix).await?;
        new.current()?;
        assert!(old.release.accepts(&new.release));
        assert!(!new.release.accepts(&old.release));
        // A same-length change must fail the digest check before codesign.
        use std::io::Write;
        let changed = target(NEXT);
        fs::set_permissions(&changed, Permissions::from_mode(0o600))?;
        OpenOptions::new()
            .write(true)
            .open(&changed)?
            .write_all(&[0])?;
        assert!(new.current().is_err());
        let mismatch = snapshot(prefix).await.err().expect("same-size tampering");
        assert_eq!(mismatch.to_string(), "Claude Code fixture digest mismatch");
        fs::remove_file(target(NEXT))?;
        fs::copy(target(FIRST), target(NEXT))?;
        assert!(new.current().is_err());
        assert!(snapshot(prefix).await.is_err());
        fs::remove_file(target(NEXT))?;
        symlink(target(FIRST), target(NEXT))?;
        assert!(snapshot(prefix).await.is_err());
        Ok(())
    }
}
