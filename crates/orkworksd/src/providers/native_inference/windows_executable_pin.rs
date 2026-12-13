//! Exact Windows executable custody. Binding is not permission to execute.
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek},
    mem::size_of_val,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, RawHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    process::Child,
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FileIdInfo, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_SHARE_READ,
    },
    System::Threading::QueryFullProcessImageNameW,
};

const MAX_PATH_UNITS: usize = 32_768;
const MAX_EXECUTABLE_BYTES: u64 = 1024 * 1024 * 1024;

fn invalid(message: &'static str) -> io::Error {
    io::Error::other(message)
}

fn file_identity(file: &File) -> io::Result<(u64, [u8; 16])> {
    let mut id: FILE_ID_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: an open file handle and a correctly sized writable FILE_ID_INFO.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&mut id as *mut FILE_ID_INFO).cast(),
            size_of_val(&id) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((id.VolumeSerialNumber, id.FileId.Identifier))
}

pub(super) fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; MAX_PATH_UNITS];
    // SAFETY: open handle, writable buffer of the stated capacity.
    let len = unsafe {
        GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
    } as usize;
    if len == 0 || len >= buf.len() {
        return Err(invalid("file handle path unavailable"));
    }
    Ok(PathBuf::from(OsString::from_wide(&buf[..len])))
}

pub(super) struct ExecutablePin {
    pub(super) path: PathBuf,
    pub(super) file: File,
    _parents: Vec<File>,
    pub(super) identity: (u64, [u8; 16]),
}

impl ExecutablePin {
    /// The caller must retain every required ancestor (or a separately
    /// verified protected package anchor) before opening the exact member.
    pub(super) fn open_exact(expected: PathBuf, parents: Vec<File>) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&expected)?;
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || final_path(&file)? != expected
            || fs::canonicalize(&expected)? != expected
        {
            return Err(invalid("bound member does not match executable path"));
        }
        let identity = file_identity(&file)?;
        Ok(Self {
            path: expected,
            file,
            _parents: parents,
            identity,
        })
    }

    #[cfg(test)]
    pub(super) fn verify_child(&self, child: &Child) -> io::Result<()> {
        // SAFETY: `Child` owns a live process handle with query access.
        unsafe { self.verify_child_handle(child.as_raw_handle()) }
    }

    /// Verify a live owned Windows child process handle matches this pinned executable.
    ///
    /// # Safety
    /// `process_handle` must be a valid, live Windows process handle with
    /// `PROCESS_QUERY_LIMITED_INFORMATION` (or fuller) access for the duration of the call.
    pub(super) unsafe fn verify_child_handle(&self, process_handle: RawHandle) -> io::Result<()> {
        let mut buf = vec![0u16; MAX_PATH_UNITS];
        let mut len = buf.len() as u32;
        // SAFETY: caller guarantees `process_handle` is a live process handle with query access;
        // `buf` is writable and initialized with length `len`.
        if unsafe { QueryFullProcessImageNameW(process_handle, 0, buf.as_mut_ptr(), &mut len) } == 0
            || len == 0
            || len as usize >= buf.len()
        {
            return Err(invalid("child image cannot be verified"));
        }
        let actual = fs::canonicalize(PathBuf::from(OsString::from_wide(&buf[..len as usize])))?;
        if actual != self.path || file_identity(&File::open(&actual)?)? != self.identity {
            return Err(invalid("child image does not match bound member"));
        }
        Ok(())
    }

    pub(super) fn digest(&self) -> io::Result<String> {
        let mut file = &self.file;
        if file.metadata()?.len() > MAX_EXECUTABLE_BYTES {
            return Err(invalid("bound executable exceeds the size limit"));
        }
        file.rewind()?;
        let mut digest = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            digest.update(&buf[..n]);
        }
        Ok(format!("{:x}", digest.finalize()))
    }
}

fn local_exe(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        && path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
}

fn open_symbolic_source(path: &Path) -> io::Result<File> {
    let link = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = link.metadata()?;
    if !meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
    {
        return Err(invalid(
            "registered executable is not a transparent symbolic link",
        ));
    }
    Ok(link)
}

fn direct_local_link_target(source: &Path) -> io::Result<PathBuf> {
    let target = fs::read_link(source)?;
    if !local_exe(&target) {
        return Err(invalid(
            "registered symbolic link target must be a direct local absolute exe",
        ));
    }
    let meta = fs::symlink_metadata(&target)?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(invalid("intermediate executable links are not supported"));
    }
    Ok(target)
}

struct SymbolicSource {
    identity: (u64, [u8; 16]),
    direct_target: PathBuf,
}

/// A registered PATH entry can be a transparent direct file symlink (such as
/// WinGet's official link). Pin both namespaces and the resolved local
/// executable. Other reparse points, directories and wrappers stay unavailable.
/// This is a file-identity primitive, not a stable-version or signer admission.
pub(super) struct RegisteredExecutablePin {
    source: PathBuf,
    link: Option<SymbolicSource>,
    pub(super) target: ExecutablePin,
}

impl RegisteredExecutablePin {
    pub(super) fn open(source: &Path) -> io::Result<Self> {
        if !local_exe(source) {
            return Err(invalid(
                "registered executable must be a local absolute exe",
            ));
        }
        let source_parent = source
            .parent()
            .ok_or_else(|| invalid("registered source parent missing"))?;
        let mut parents = crate::workspace_runtime::pin_windows_directory_path(source_parent)?;
        let source_meta = fs::symlink_metadata(source)?;
        let link = if source_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            if !source_meta.file_type().is_symlink() {
                return Err(invalid("opaque registered executable source"));
            }
            let handle = open_symbolic_source(source)?;
            let identity = file_identity(&handle)?;
            parents.push(handle);
            let direct_target = direct_local_link_target(source)?;
            let target_parent = direct_target
                .parent()
                .ok_or_else(|| invalid("registered link target parent missing"))?;
            // Retain the direct target namespace, not just its canonical path.
            parents.extend(crate::workspace_runtime::pin_windows_directory_path(
                target_parent,
            )?);
            if direct_local_link_target(source)? != direct_target {
                return Err(invalid("registered direct link changed"));
            }
            Some(SymbolicSource {
                identity,
                direct_target,
            })
        } else if source_meta.is_file() {
            None
        } else {
            return Err(invalid("registered executable is not a file"));
        };
        let expected = fs::canonicalize(link.as_ref().map_or(source, |link| &link.direct_target))?;
        if !local_exe(&expected) {
            return Err(invalid(
                "registered executable target must be a local absolute exe",
            ));
        }
        let target_parent = expected
            .parent()
            .ok_or_else(|| invalid("registered target parent missing"))?;
        parents.extend(crate::workspace_runtime::pin_windows_directory_path(
            target_parent,
        )?);
        let target = ExecutablePin::open_exact(expected, parents)?;
        let binding = Self {
            source: source.to_owned(),
            link,
            target,
        };
        binding.verify_source()?;
        Ok(binding)
    }

    pub(super) fn verify_source(&self) -> io::Result<()> {
        let meta = fs::symlink_metadata(&self.source)?;
        match &self.link {
            Some(link) if meta.file_type().is_symlink() => {
                if file_identity(&open_symbolic_source(&self.source)?)? != link.identity
                    || direct_local_link_target(&self.source)? != link.direct_target
                {
                    return Err(invalid("registered link identity changed"));
                }
            }
            None if meta.is_file()
                && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {}
            _ => return Err(invalid("registered executable source changed")),
        }
        if fs::canonicalize(&self.source)? != self.target.path
            || file_identity(&File::open(&self.target.path)?)? != self.target.identity
        {
            return Err(invalid("registered executable target changed"));
        }
        Ok(())
    }

    pub(super) fn is_current_registered(&self) -> bool {
        use crate::harness::detect::{strict_local_windows_codex_lookup, WindowsCodexLookup};
        matches!(strict_local_windows_codex_lookup(), WindowsCodexLookup::Registered(path) if path == self.source)
            && self.verify_source().is_ok()
    }
}

/// Hold the executable and its source namespace across every cloned evaluation.
/// Serialize only a local identity digest, never a path or native handle.
#[derive(Clone)]
pub(crate) struct RegisteredCodexBinding {
    pin: std::sync::Arc<RegisteredExecutablePin>,
    identity: String,
    #[cfg(any(test, feature = "windows-brain-qualification"))]
    fixture_current: Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>,
}
pub(crate) enum InstalledCodexSelection {
    Inherited,
    Registered(RegisteredCodexBinding),
    Missing,
    Indeterminate,
}

impl RegisteredCodexBinding {
    fn from_pin(pin: RegisteredExecutablePin) -> io::Result<Self> {
        use std::os::windows::ffi::OsStrExt;
        let encode = |path: &Path| path.as_os_str().encode_wide().collect::<Vec<u16>>();
        let bytes = serde_json::to_vec(&(
            "registered-codex-v1",
            encode(&pin.source),
            pin.link
                .as_ref()
                .map(|link| (link.identity, encode(&link.direct_target))),
            encode(&pin.target.path),
            pin.target.identity,
            pin.target.digest()?,
        ))
        .map_err(|_| invalid("cannot encode registered executable identity"))?;
        Ok(Self {
            pin: std::sync::Arc::new(pin),
            identity: hex::encode(Sha256::digest(bytes)),
            #[cfg(any(test, feature = "windows-brain-qualification"))]
            fixture_current: None,
        })
    }

    pub(crate) fn capture_current() -> io::Result<Option<Self>> {
        Self::capture_resolved(Self::resolve_current()?)
    }

    fn capture_resolved(selection: InstalledCodexSelection) -> io::Result<Option<Self>> {
        match selection {
            InstalledCodexSelection::Registered(binding) => Ok(Some(binding)),
            // Preserve established native behavior only on a known outcome.
            InstalledCodexSelection::Inherited | InstalledCodexSelection::Missing => Ok(None),
            InstalledCodexSelection::Indeterminate => {
                Err(invalid("installed Codex selection could not be verified"))
            }
        }
    }

    pub(crate) fn resolve_current() -> io::Result<InstalledCodexSelection> {
        use crate::harness::detect::{strict_local_windows_codex_lookup, WindowsCodexLookup};
        let path = match strict_local_windows_codex_lookup() {
            WindowsCodexLookup::Inherited(_) => return Ok(InstalledCodexSelection::Inherited),
            WindowsCodexLookup::Registered(path) => path,
            WindowsCodexLookup::Missing => return Ok(InstalledCodexSelection::Missing),
            WindowsCodexLookup::Indeterminate => return Ok(InstalledCodexSelection::Indeterminate),
        };
        let binding = Self::from_pin(RegisteredExecutablePin::open(&path)?)?;
        if !binding.is_current() {
            return Err(invalid("registered executable changed during capture"));
        }
        Ok(InstalledCodexSelection::Registered(binding))
    }

    #[cfg(test)]
    pub(crate) fn fixture(
        path: &Path,
        current: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> io::Result<Self> {
        Self::fixture_with_selection(path, move || {
            current.load(std::sync::atomic::Ordering::SeqCst)
        })
    }

    #[cfg(any(test, feature = "windows-brain-qualification"))]
    pub(crate) fn fixture_with_selection(
        path: &Path,
        current: impl Fn() -> bool + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let mut result = Self::from_pin(RegisteredExecutablePin::open(path)?)?;
        result.fixture_current = Some(std::sync::Arc::new(current));
        Ok(result)
    }

    pub(crate) fn is_current(&self) -> bool {
        #[cfg(any(test, feature = "windows-brain-qualification"))]
        if let Some(current) = &self.fixture_current {
            return current() && self.verify_pinned_source().is_ok();
        }
        self.pin.is_current_registered()
    }

    // Also used by synthetic selection fixtures: the pin can remain valid
    // even when PATH precedence changes.
    pub(crate) fn verify_pinned_source(&self) -> io::Result<()> {
        self.pin.verify_source()
    }

    pub(crate) fn program(&self) -> &Path {
        &self.pin.target.path
    }

    pub(crate) fn identity(&self) -> &str {
        &self.identity
    }

    pub(crate) fn verify_child(&self, child: &Child) -> io::Result<()> {
        // SAFETY: `Child` owns a live process handle with query access.
        unsafe { self.verify_child_handle(child.as_raw_handle()) }
    }

    /// Verify a live owned Windows child process handle matches this bound
    /// executable and confirm the registered selection is still current.
    ///
    /// # Safety
    /// `process_handle` must be a valid, live Windows process handle with
    /// `PROCESS_QUERY_LIMITED_INFORMATION` (or fuller) access for the duration of the call.
    pub(crate) unsafe fn verify_child_handle(&self, process_handle: RawHandle) -> io::Result<()> {
        // SAFETY: caller upholds `process_handle` validity and access requirements.
        unsafe { self.pin.target.verify_child_handle(process_handle) }?;
        // The pinned file may still be valid after PATH precedence changes.
        // Recheck at the final suspended-child gate, after image verification.
        if !self.is_current() {
            return Err(invalid(
                "registered executable selection changed before resume",
            ));
        }
        Ok(())
    }
}
impl std::fmt::Debug for RegisteredCodexBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegisteredCodexBinding")
            .field("identity", &self.identity)
            .finish()
    }
}
impl PartialEq for RegisteredCodexBinding {
    fn eq(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}
impl Eq for RegisteredCodexBinding {}
impl serde::Serialize for RegisteredCodexBinding {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.identity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn registered_native_candidate_requires_a_regular_local_exe() {
        let dir = tempfile::tempdir().unwrap();
        let wrapper = dir.path().join("codex.cmd");
        fs::write(&wrapper, b"not native").unwrap();
        assert!(RegisteredExecutablePin::open(&wrapper).is_err());
        let directory = dir.path().join("codex.exe");
        fs::create_dir(&directory).unwrap();
        assert!(RegisteredExecutablePin::open(&directory).is_err());
        assert!(RegisteredExecutablePin::open(Path::new("codex.exe")).is_err());
    }

    #[test]
    fn registered_pin_holds_target_and_ancestors_until_release() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("bin");
        fs::create_dir(&parent).unwrap();
        let source = parent.join("codex.exe");
        fs::write(&source, b"synthetic executable identity").unwrap();
        let pin = RegisteredExecutablePin::open(&source).unwrap();
        assert_eq!(pin.target.path, source.canonicalize().unwrap());
        assert!(pin.verify_source().is_ok());
        assert!(OpenOptions::new().write(true).open(&source).is_err());
        assert!(fs::rename(&source, parent.join("renamed.exe")).is_err());
        assert!(fs::rename(&parent, dir.path().join("other")).is_err());
        drop(pin);
        OpenOptions::new().write(true).open(&source).unwrap();
        fs::rename(&source, parent.join("renamed.exe")).unwrap();
        fs::rename(&parent, dir.path().join("other")).unwrap();
    }

    #[test]
    #[ignore = "read-only qualification of current registered stable Codex; no process launch or request"]
    fn actual_registered_stable_candidate_can_be_pinned() {
        let crate::harness::detect::WindowsCodexLookup::Registered(path) =
            crate::harness::detect::strict_windows_codex_lookup()
        else {
            panic!("expected the reviewed registered-path candidate")
        };
        let pin = RegisteredExecutablePin::open(&path).unwrap();
        assert_eq!(
            pin.target.digest().unwrap(),
            "3f42b12274b353ecb3ec555e6c8d0a43f6c6cb29c3a546179bc12dee4855deb6"
        );
        assert!(pin.verify_source().is_ok());
        assert!(pin.is_current_registered());
        println!(
            "actual stable registered Codex link and target pinned; no process or model request"
        );
    }
}

#[cfg(test)]
#[test]
#[ignore = "explicit local NTFS symlink fixture; no installed executable mutation"]
fn transparent_registered_link_is_direct_and_held_until_release() {
    use std::os::windows::fs::symlink_file;
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.exe");
    let other = dir.path().join("other.exe");
    let source = dir.path().join("codex.exe");
    let chain = dir.path().join("chain.exe");
    fs::write(&target, b"synthetic first").unwrap();
    fs::write(&other, b"synthetic other").unwrap();
    symlink_file(&target, &source).unwrap();
    symlink_file(&source, &chain).unwrap();
    assert!(
        RegisteredExecutablePin::open(&chain).is_err(),
        "intermediate file link must not be admitted"
    );
    let pin = RegisteredExecutablePin::open(&source).unwrap();
    assert_eq!(pin.target.path, target.canonicalize().unwrap());
    assert!(fs::rename(&source, dir.path().join("renamed.exe")).is_err());
    assert!(fs::remove_file(&source).is_err());
    assert!(OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&source)
        .is_err());
    assert!(OpenOptions::new().write(true).open(&target).is_err());
    drop(pin);
    fs::remove_file(&source).unwrap();
    symlink_file(&other, &source).unwrap();
    assert_eq!(
        source.canonicalize().unwrap(),
        other.canonicalize().unwrap()
    );
}

#[cfg(test)]
#[test]
fn captured_registered_identity_is_stable_private_and_changes_on_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("codex.exe");
    fs::write(&path, b"first synthetic member").unwrap();
    let first =
        RegisteredCodexBinding::from_pin(RegisteredExecutablePin::open(&path).unwrap()).unwrap();
    let encoded = serde_json::to_string(&first).unwrap();
    assert!(!encoded.contains("codex.exe"));
    assert_eq!(first, first.clone());
    assert!(OpenOptions::new().write(true).open(&path).is_err());
    drop(first);
    fs::write(&path, b"second synthetic member").unwrap();
    let second =
        RegisteredCodexBinding::from_pin(RegisteredExecutablePin::open(&path).unwrap()).unwrap();
    assert_ne!(encoded, serde_json::to_string(&second).unwrap());
}

#[cfg(test)]
#[test]
fn capture_rejects_indeterminate_selection_without_legacy_fallback() {
    assert!(
        RegisteredCodexBinding::capture_resolved(InstalledCodexSelection::Indeterminate).is_err()
    );
    assert!(
        RegisteredCodexBinding::capture_resolved(InstalledCodexSelection::Inherited)
            .unwrap()
            .is_none()
    );
    assert!(
        RegisteredCodexBinding::capture_resolved(InstalledCodexSelection::Missing)
            .unwrap()
            .is_none()
    );
}
