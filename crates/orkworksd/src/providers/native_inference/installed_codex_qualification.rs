//! Dormant Windows installed-Codex custody qualification for #2769.
//! No production provider selection, package trust grant, or live inference.
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    mem::size_of_val,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
    Storage::FileSystem::{
        FileIdInfo, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
    System::Threading::QueryFullProcessImageNameW,
};

// These three test-only Kernel32 calls use the exact appmodel.h / system-directory
// ABI (also checked against windows-sys 0.61.2). Do not enable extra production
// dependency features: Cargo.toml is part of an existing frozen evidence corpus.
#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "GetPackagesByPackageFamily"]
    fn get_packages_by_package_family(
        family: *const u16,
        count: *mut u32,
        names: *mut *mut u16,
        buffer_length: *mut u32,
        buffer: *mut u16,
    ) -> u32;
    #[link_name = "GetPackagePathByFullName"]
    fn get_package_path_by_full_name(
        name: *const u16,
        path_length: *mut u32,
        path: *mut u16,
    ) -> u32;
    #[link_name = "GetSystemDirectoryW"]
    fn get_system_directory(path: *mut u16, capacity: u32) -> u32;
}

// The documented appmodel.h origin query is qualification-only. The Windows
// SDK import library is OneCoreUAP; do not alter the frozen Cargo manifest.
#[link(name = "OneCoreUAP")]
unsafe extern "system" {
    #[link_name = "GetStagedPackageOrigin"]
    fn get_staged_package_origin(name: *const u16, origin: *mut i32) -> u32;
}

const MAX_PATH_UNITS: usize = 32_768;
const FAMILY: &str = "OpenAI.Codex_2p2nqsd0c76g0";

fn invalid(message: &'static str) -> io::Error {
    io::Error::other(message)
}

fn plain(path: &Path, directory: bool) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (directory && !meta.is_dir())
        || (!directory && !meta.is_file())
    {
        return Err(invalid("unexpected package member type"));
    }
    Ok(())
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

fn final_path(file: &File) -> io::Result<PathBuf> {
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

struct Pin {
    path: PathBuf,
    file: File,
    _parents: Vec<File>,
    identity: (u64, [u8; 16]),
}

impl Pin {
    fn open(root: &Path) -> io::Result<Self> {
        Self::open_with(root, |_, resources| {
            crate::workspace_runtime::pin_windows_directory_path(resources).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!("complete ancestor pin unavailable: {error}"),
                )
            })
        })
    }

    fn open_with(
        root: &Path,
        parents: impl FnOnce(&Path, &Path) -> io::Result<Vec<File>>,
    ) -> io::Result<Self> {
        let app = root.join("app");
        let resources = app.join("resources");
        let member = resources.join("codex.exe");
        for directory in [root, &app, &resources] {
            plain(directory, true)?;
        }
        plain(&member, false)?;
        let expected = fs::canonicalize(root)?
            .join("app")
            .join("resources")
            .join("codex.exe");
        // Preserve the existing native pin primitive; do not inherit authority
        // to accept a reparse member just because cleanup supports aliases.
        let parents = parents(root, &resources)?;
        for directory in [root, &app, &resources] {
            plain(directory, true)?;
        }
        plain(&member, false)?;
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&expected)?;
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || final_path(&file)? != expected
            || fs::canonicalize(&member)? != expected
        {
            return Err(invalid("bound member does not match package path"));
        }
        let identity = file_identity(&file)?;
        Ok(Self {
            path: expected,
            file,
            _parents: parents,
            identity,
        })
    }

    fn verify_child(&self, child: &Child) -> io::Result<()> {
        let mut buf = vec![0u16; MAX_PATH_UNITS];
        let mut len = buf.len() as u32;
        // SAFETY: owned child handle, writable initialized path buffer and length.
        if unsafe {
            QueryFullProcessImageNameW(child.as_raw_handle(), 0, buf.as_mut_ptr(), &mut len)
        } == 0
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

    fn digest(&self) -> io::Result<String> {
        let mut file = &self.file;
        use std::io::Seek;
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

fn system_cmd() -> io::Result<PathBuf> {
    let mut path = vec![0u16; MAX_PATH_UNITS];
    // SAFETY: writable buffer with declared capacity; no environment-selected executable.
    let len = unsafe { get_system_directory(path.as_mut_ptr(), path.len() as u32) } as usize;
    if len == 0 || len >= path.len() {
        return Err(invalid("system directory unavailable"));
    }
    let path = PathBuf::from(OsString::from_wide(&path[..len]));
    if !path.is_absolute() {
        return Err(invalid("system directory is not absolute"));
    }
    Ok(path.join("cmd.exe"))
}

fn wait_bounded(child: &mut Child) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "synthetic child did not exit",
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct OwnedChild(Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        if matches!(self.0.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = self.0.kill();
        if wait_bounded(&mut self.0).is_err() {
            eprintln!("synthetic fixture child termination unconfirmed");
        }
    }
}

fn harmless_child(pin: &Pin, output: &Path) -> io::Result<OwnedChild> {
    Command::new(&pin.path)
        .args(["/d", "/q", "/k"])
        .current_dir(
            pin.path
                .parent()
                .ok_or_else(|| invalid("fixture directory missing"))?,
        )
        .env("PROMPT", "$_")
        .stdin(Stdio::piped())
        .stdout(Stdio::from(File::create(output)?))
        .stderr(Stdio::null())
        .spawn()
        .map(OwnedChild)
}

// Only use this beneath a separately verified package-store anchor. The fixture
// does not establish the production trust anchor or confer admission authority.
fn pin_package_members(root: &Path, resources: &Path) -> io::Result<Vec<File>> {
    let canonical = fs::canonicalize(root)?;
    let app = root.join("app");
    let mut held = Vec::new();
    for (path, expected) in [
        (root, canonical.clone()),
        (&app, canonical.join("app")),
        (resources, canonical.join("app").join("resources")),
    ] {
        let directory = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let meta = directory.metadata()?;
        if !meta.is_dir()
            || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || final_path(&directory)? != expected
        {
            return Err(invalid("package directory identity changed"));
        }
        held.push(directory);
    }
    Ok(held)
}

#[test]
fn retained_native_member_blocks_mutation_and_verifies_owned_child_before_input() {
    qualify_synthetic_pin(Pin::open);
}

#[test]
fn retained_members_below_anchor_block_mutation_and_verify_child() {
    qualify_synthetic_pin(|root| Pin::open_with(root, pin_package_members));
}

fn qualify_synthetic_pin(open: impl Fn(&Path) -> io::Result<Pin>) {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().join("package");
    let resources = root.join("app/resources");
    fs::create_dir_all(&resources).unwrap();
    // Inert, fixed synthetic system child, not a coding tool. Never run a real Codex here.
    let member = resources.join("codex.exe");
    fs::copy(system_cmd().unwrap(), &member).unwrap();
    let other_root = outer.path().join("other");
    fs::create_dir_all(other_root.join("app/resources")).unwrap();
    fs::copy(&member, other_root.join("app/resources/codex.exe")).unwrap();
    let pin = open(&root).unwrap();
    let other = open(&other_root).unwrap();
    assert_eq!(pin.digest().unwrap(), other.digest().unwrap());
    assert_ne!(
        pin.identity, other.identity,
        "identical bytes are not the same file"
    );
    assert!(OpenOptions::new().write(true).open(&member).is_err());
    assert!(fs::rename(&member, resources.join("renamed.exe")).is_err());
    assert!(fs::rename(&resources, root.join("app/renamed")).is_err());
    assert!(fs::rename(&root, outer.path().join("renamed")).is_err());
    let output_path = outer.path().join("marker-output.txt");
    let mut child = harmless_child(&pin, &output_path).unwrap();
    assert!(other.verify_child(&child.0).is_err());
    pin.verify_child(&child.0).unwrap();
    let mut input = child.0.stdin.take().unwrap();
    input
        .write_all(b"echo orkworks-custody-fixture-ok\r\nexit\r\n")
        .unwrap();
    drop(input);
    let status = wait_bounded(&mut child.0).unwrap();
    let mut output = Vec::new();
    File::open(&output_path)
        .unwrap()
        .take(16 * 1024)
        .read_to_end(&mut output)
        .unwrap();
    assert!(
        status.success()
            && output
                .split(|&byte| byte == b'\n')
                .any(|line| line.strip_suffix(b"\r").unwrap_or(line)
                    == b"orkworks-custody-fixture-ok")
    );
    drop(child);
    drop(other);
    drop(pin);
    // Positive controls: these mutations were possible before/after ownership.
    OpenOptions::new().write(true).open(&member).unwrap();
    fs::rename(&member, resources.join("renamed.exe")).unwrap();
    fs::rename(&resources, root.join("app/renamed")).unwrap();
    fs::rename(&root, outer.path().join("renamed")).unwrap();
}

#[test]
#[ignore = "native junction qualification requires a local NTFS fixture"]
fn package_app_junction_is_rejected_before_member_pin() {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().join("package");
    fs::create_dir(&root).unwrap();
    let outside = outer.path().join("outside");
    fs::create_dir_all(outside.join("resources")).unwrap();
    fs::copy(system_cmd().unwrap(), outside.join("resources/codex.exe")).unwrap();
    // Fixed fixture names only; the target is outside the fake package but within
    // the fixture-owned temp directory. No real package is changed.
    let mut child = OwnedChild(
        Command::new(system_cmd().unwrap())
            .current_dir(&root)
            .args(["/d", "/c", "mklink", "/j", "app", r"..\outside"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    assert!(
        wait_bounded(&mut child.0).unwrap().success(),
        "junction fixture unavailable"
    );
    drop(child);
    let rejected = Pin::open(&root).is_err() && Pin::open_with(&root, pin_package_members).is_err();
    fs::remove_dir(root.join("app")).unwrap();
    assert!(rejected, "redirected package member must be rejected");
}

fn exact_terminated_string(buffer: &[u16], used: u32) -> io::Result<OsString> {
    let buffer = buffer
        .get(..used as usize)
        .ok_or_else(|| invalid("reported string exceeds buffer"))?;
    let Some((&0, content)) = buffer.split_last() else {
        return Err(invalid("unterminated native string"));
    };
    if content.is_empty() || content.contains(&0) {
        return Err(invalid("invalid native string length"));
    }
    Ok(OsString::from_wide(content))
}

#[test]
fn returned_native_string_uses_exact_reported_extent() {
    assert_eq!(exact_terminated_string(&[65, 0, 0], 2).unwrap(), "A");
    for used in [0, 1, 3, 4] {
        assert!(exact_terminated_string(&[65, 0, 0], used).is_err());
    }
}

fn current_registered_package(family: &str) -> io::Result<(OsString, PathBuf)> {
    let family: Vec<u16> = family.encode_utf16().chain([0]).collect();
    let (mut count, mut units) = (0u32, 0u32);
    // SAFETY: NUL-terminated family and valid output pointers; null buffers query sizes.
    let code = unsafe {
        get_packages_by_package_family(
            family.as_ptr(),
            &mut count,
            null_mut(),
            &mut units,
            null_mut(),
        )
    };
    if code != ERROR_INSUFFICIENT_BUFFER
        || count != 1
        || units == 0
        || units as usize > MAX_PATH_UNITS
    {
        return Err(invalid("exactly one bounded registered package required"));
    }
    let mut buf = vec![0u16; units as usize];
    let mut names = [null_mut()];
    // SAFETY: buffers match the queried sizes; changes are rejected, not retried.
    let code = unsafe {
        get_packages_by_package_family(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut units,
            buf.as_mut_ptr(),
        )
    };
    if code != ERROR_SUCCESS
        || count != 1
        || names[0] != buf.as_mut_ptr()
        || units as usize > buf.len()
    {
        return Err(invalid("registered package lookup changed or failed"));
    }
    let name = exact_terminated_string(&buf, units)?;
    let mut path_len = 0u32;
    // SAFETY: the package name is NUL-terminated in the retained buffer.
    let code = unsafe { get_package_path_by_full_name(buf.as_ptr(), &mut path_len, null_mut()) };
    if code != ERROR_INSUFFICIENT_BUFFER || path_len == 0 || path_len as usize > MAX_PATH_UNITS {
        return Err(invalid("registered package path unavailable"));
    }
    let mut path = vec![0u16; path_len as usize];
    // SAFETY: valid name and allocated path buffer of the declared length.
    let code =
        unsafe { get_package_path_by_full_name(buf.as_ptr(), &mut path_len, path.as_mut_ptr()) };
    if code != ERROR_SUCCESS || path_len as usize > path.len() {
        return Err(invalid("package path lookup failed"));
    }
    let root = PathBuf::from(exact_terminated_string(&path, path_len)?);
    if !root.is_absolute() {
        return Err(invalid("registered package path is not absolute"));
    }
    Ok((name, root))
}

#[test]
#[ignore = "read-only explicit installed Store package identity fixture; no inference"]
fn registered_store_member_matches_reviewed_candidate_under_native_pin() {
    let expected = std::env::var_os("ORKWORKS_INSTALLED_CODEX_PACKAGE_ID")
        .expect("exact reviewed package identity");
    let expected_digest =
        std::env::var("ORKWORKS_INSTALLED_CODEX_SHA256").expect("exact reviewed SHA-256");
    let (name, root) = current_registered_package(FAMILY).unwrap();
    assert_eq!(name, expected);
    let pin = Pin::open(&root).unwrap();
    assert_eq!(pin.digest().unwrap(), expected_digest);
    assert_eq!(current_registered_package(FAMILY).unwrap(), (name, root));
    // This fixture proves current registration, retained path/file identity and digest only.
    // It does not validate signer, establish a race-free package-update fence, or run Codex.
}

fn require_store_origin(name: &OsString) -> io::Result<()> {
    let wide: Vec<u16> = name.encode_wide().chain([0]).collect();
    let mut origin = 0i32;
    // SAFETY: bounded NUL-terminated package name and writable PackageOrigin (i32).
    let code = unsafe { get_staged_package_origin(wide.as_ptr(), &mut origin) };
    if code != ERROR_SUCCESS || origin != 3 {
        return Err(invalid("Store package origin unverified"));
    }
    Ok(())
}

const REVIEWED_PACKAGE_ID: &str = "OpenAI.Codex_26.1117.4957.0_x64__2p2nqsd0c76g0";
const REVIEWED_DIGEST: &str = "4069acdd8d101830f63ea5e2775883bfecf8a152ae87ee1b0ef9f14204f850f9";
const REVIEWED_SIGNER: [u8; 20] = [
    0xe8, 0xb9, 0x26, 0xc6, 0xe5, 0x64, 0xcc, 0x8f, 0x90, 0x19, 0x43, 0x2d, 0x78, 0x77, 0x57, 0xe6,
    0x19, 0x22, 0xd0, 0xb9,
];
const REVIEWED_VERSION: &str = "codex-cli 0.171.0-alpha.13";

fn verify_reviewed_store_current(name: &OsString, root: &Path, pin: &Pin) -> io::Result<()> {
    if name != REVIEWED_PACKAGE_ID
        || current_registered_package(FAMILY)? != (name.clone(), root.to_owned())
        || pin.digest()? != REVIEWED_DIGEST
    {
        return Err(invalid("reviewed package or member identity changed"));
    }
    require_store_origin(name)?;
    volume::verify_registered_store_volume(name, root)?;
    signature::verify_signer(&pin.file, &pin.path, &REVIEWED_SIGNER)
}

fn open_reviewed_store_pin() -> io::Result<(OsString, PathBuf, Pin)> {
    let (name, root) = current_registered_package(FAMILY)?;
    if name != REVIEWED_PACKAGE_ID {
        return Err(invalid("reviewed package identity changed"));
    }
    require_store_origin(&name)?;
    volume::verify_registered_store_volume(&name, &root)?;
    let pin = Pin::open_with(&root, pin_package_members)?;
    verify_reviewed_store_current(&name, &root, &pin)?;
    Ok((name, root, pin))
}

#[test]
#[ignore = "explicit exact reviewed package version-only fixture with native volume and signer checks; no inference"]
fn registered_protected_store_member_version_only_with_retained_identity() {
    use crate::process_job::ProcessJob;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

    let (name, root, pin) = open_reviewed_store_pin().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let output_path = scratch.path().join("version.txt");
    let job = ProcessJob::new().unwrap();
    let mut child = OwnedChild(
        Command::new(&pin.path)
            .arg("--version")
            .current_dir(scratch.path())
            .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::from(File::create(&output_path).unwrap()))
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    pin.verify_child(&child.0).unwrap();
    verify_reviewed_store_current(&name, &root, &pin).unwrap();
    job.attach_and_resume(&child.0).unwrap();
    assert!(wait_bounded(&mut child.0).unwrap().success());
    drop(job);
    let mut bytes = Vec::new();
    File::open(output_path)
        .unwrap()
        .take(4096)
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(
        std::str::from_utf8(&bytes).unwrap().trim(),
        REVIEWED_VERSION
    );
    verify_reviewed_store_current(&name, &root, &pin).unwrap();
}

// The separate eight-call trial is exhausted; its historical runner is at
// cabe86c1. The current tests cannot start a provider process. Use fixture
// preferences and an invented response event stream, never real login inputs.
fn offline_profile(
    shape: Option<super::NativeResponseShape>,
    prompt: String,
) -> crate::providers::inference::PreparedInference {
    use super::NativeProfile;
    let invocation = crate::providers::inference::prepare_with_response_shape(
        &NativeProfile::Codex.definition(),
        "gpt-6.2-sol",
        None,
        prompt.clone(),
        shape,
        true,
    )
    .unwrap();
    assert_eq!(invocation.stdin, prompt);
    let args: Vec<_> = invocation.command.get_args().collect();
    assert_eq!(args.first().copied(), Some(std::ffi::OsStr::new("exec")));
    assert!(args.contains(&std::ffi::OsStr::new("--model=gpt-6.2-sol")));
    let schema = args.iter().position(|arg| *arg == "--output-schema");
    assert_eq!(schema.is_some(), shape.is_some());
    if let Some(index) = schema {
        let path = Path::new(args[index + 1]);
        assert_eq!(path.parent(), invocation.command.get_current_dir());
        assert!(path.is_file());
    }
    invocation
}

fn verify_offline_response(
    shape: Option<super::NativeResponseShape>,
    prompt: String,
    response: &str,
) {
    let invocation = offline_profile(shape, prompt);
    let output = [
        serde_json::json!({"type":"turn.started"}),
        serde_json::json!({"type":"item.completed","item":{"type":"agent_message","text":response}}),
        serde_json::json!({"type":"turn.completed"}),
    ].map(|event| event.to_string()).join("\n");
    assert_eq!(invocation.decode(&output).unwrap(), response);
}

#[test]
fn offline_synthetic_discovery_fixture() {
    use super::NativeResponseShape;
    let fixture = serde_json::json!({"version":1,"outcome":"no_candidate","candidate":null,"repositoryFactHashes":[],"knowledgePageIds":[],"requestedFileIds":[],"reason":"No synthetic evidence supplied."});
    let parsed = crate::taskmaster::assessment_discovery::parse_discovery_response(
        &fixture.to_string(),
        &[],
        &[],
        0,
    )
    .unwrap();
    assert_eq!(
        parsed.outcome,
        crate::taskmaster::assessment_discovery::DiscoveryOutcome::NoCandidate
    );
    verify_offline_response(
        Some(NativeResponseShape::DiscoveryV1),
        synthetic_clone_prompt(&fixture),
        &fixture.to_string(),
    );
}

// These isolated expected responses contain invented fixture data only. Decode
// them locally without provider dispatch, then validate the synthetic event shape
// through the same production parser; this is not assessment quality evidence.
fn synthetic_readiness_fixture() -> (
    crate::taskmaster::readiness_rubric::ReadinessRubric,
    serde_json::Value,
) {
    use crate::taskmaster::readiness_rubric::{ReadinessRubric, CONCEPT_IDS};
    let rubric: ReadinessRubric = serde_json::from_value(serde_json::json!({
        "id":"brain-agent-readiness","revision":1,
        "concepts":CONCEPT_IDS.iter().map(|id| serde_json::json!({
            "conceptId":id,"pageId":"synthetic/rubric","pageSha256":"a".repeat(64),
            "levels":["Implicit","Discoverable","Usable","Integrated","Adaptive"]
        })).collect::<Vec<_>>()
    }))
    .unwrap();
    let response = serde_json::json!({"version":1,"summary":"Synthetic documented guidance",
        "concepts":CONCEPT_IDS.iter().map(|id| serde_json::json!({
            "conceptId":id,"maturity":2,"confidence":"medium","repositoryFactIds":[0],
            "rubricPageId":"synthetic/rubric","rationale":"Documented guidance",
            "limits":["Runtime behavior remains unverified"],
            "nextTransition":"Evidence of workflow integration","unassessedReason":null
        })).collect::<Vec<_>>()});
    (rubric, response)
}

fn synthetic_clone_prompt(value: &serde_json::Value) -> String {
    format!("Isolated synthetic compatibility probe. The following JSON is invented, not a real assessment. Return this exact JSON object and no other content. No tool actions or claims of completed checks. {value}")
}

#[test]
fn offline_synthetic_readiness_discovery_fixture() {
    use super::NativeResponseShape;
    use crate::taskmaster::readiness_model::decode_discovery;
    let fixture = serde_json::json!({"version":2,"preferredFileIds":[]});
    assert!(decode_discovery(&fixture.to_string(), 0)
        .unwrap()
        .is_empty());
    verify_offline_response(
        Some(NativeResponseShape::ReadinessDiscoveryV2),
        synthetic_clone_prompt(&fixture),
        &fixture.to_string(),
    );
}

#[test]
fn offline_synthetic_readiness_fixture() {
    use super::NativeResponseShape;
    use crate::taskmaster::readiness_model::decode;
    let (rubric, fixture) = synthetic_readiness_fixture();
    assert_eq!(
        decode(&fixture.to_string(), 1, &rubric).unwrap().totals(),
        (14, Some(28), Some(50))
    );
    verify_offline_response(
        Some(NativeResponseShape::ReadinessV1),
        synthetic_clone_prompt(&fixture),
        &fixture.to_string(),
    );
}

#[test]
fn offline_synthetic_assessment_fixture() {
    use super::NativeResponseShape;
    use crate::taskmaster::assessment_model::{parse_assessment_response, AssessmentOutcome};
    use crate::taskmaster::{runtime::KnowledgePage, RepositoryEvidence};
    let facts = [RepositoryEvidence {
        path: "synthetic/guide.md".into(),
        sha256: "a".repeat(64),
        excerpt: "Setup guidance lacks verification details".into(),
        observed_at: "2026-12-02T00:00:00Z".into(),
    }];
    let pages = [KnowledgePage {
        id: "synthetic/verification".into(),
        title: "Verification".into(),
        page_type: "concept".into(),
        status: "published".into(),
        content: "Repeatable verification guidance".into(),
        sha256: "b".repeat(64),
        related_ids: vec![],
    }];
    let fixture = serde_json::json!({"version":1,"outcome":"proposed","summary":"The setup guide omits verification details.","repositoryFactHashes":["a".repeat(64)],"knowledgePageIds":["synthetic/verification"],"unverifiedChecks":["CI configuration remains unverified."],"proposal":{"targetSurface":"documentation","title":"Verification guidance","summary":"The guide could describe expected local verification checks."},"noProposalReason":null});
    assert_eq!(
        parse_assessment_response(&fixture.to_string(), &facts, &pages)
            .unwrap()
            .outcome,
        AssessmentOutcome::Proposed
    );
    verify_offline_response(
        Some(NativeResponseShape::AssessmentV1),
        synthetic_clone_prompt(&fixture),
        &fixture.to_string(),
    );
}

#[test]
fn offline_synthetic_readiness_investigation_fixture() {
    use super::NativeResponseShape;
    use crate::taskmaster::assessment_discovery::parse_readiness_investigation;
    let pages = ["synthetic/verification".to_owned()];
    let fixture = serde_json::json!({"version":1,"conceptPageIds":pages,"requestedFileIds":[]});
    assert!(parse_readiness_investigation(&fixture.to_string(), &pages, 0).is_ok());
    verify_offline_response(
        Some(NativeResponseShape::ReadinessInvestigationV1),
        synthetic_clone_prompt(&fixture),
        &fixture.to_string(),
    );
}

#[test]
fn offline_synthetic_improvement_evidence_fixture() {
    use super::NativeResponseShape;
    use crate::taskmaster::improvement::model::InvestigationStep;
    let fixture =
        serde_json::json!({"version":1,"repositoryReads":[],"knowledgePageIds":[],"finish":true});
    assert!(
        InvestigationStep::decode(&fixture.to_string(), 0, &[])
            .unwrap()
            .finish
    );
    verify_offline_response(
        Some(NativeResponseShape::ImprovementEvidenceV1),
        synthetic_clone_prompt(&fixture),
        &fixture.to_string(),
    );
}

#[test]
fn offline_synthetic_improvement_final_fixture() {
    use super::NativeResponseShape;
    use crate::taskmaster::improvement::model::FinalResult;
    let (rubric, readiness) = synthetic_readiness_fixture();
    let facts = ["a".repeat(64)];
    let pages = ["synthetic/rubric".to_owned()];
    let fixture = serde_json::json!({
        "version":1,"summary":"Synthetic documented guidance","concepts":readiness["concepts"],
        "opportunities":[{
            "id":"synthetic-verification","targetSurface":"documentation",
            "title":"Verification guidance","summary":"The guide lacks verification details.",
            "mechanism":"Additional documentation of expected local checks.",
            "benefit":"Clearer verification expectations.","evidenceStrength":"supported_hypothesis",
            "effort":"low","risk":"low","reversibility":"high",
            "repositoryFactHashes":facts,"knowledgePageIds":pages,
            "validation":"Review of documented verification expectations.",
            "rollback":"Removal of the documentation addition."
        }],
        "preferredOpportunityId":"synthetic-verification","noProposalReason":null,
        "limitations":["Runtime behavior remains unverified"]
    });
    let validate = |text: &str| {
        let result = FinalResult::decode(text, &facts, &pages, &rubric)
            .expect("synthetic final result rejected");
        assert!(
            result.preferred_opportunity_id.as_deref() == Some("synthetic-verification"),
            "synthetic preferred opportunity mismatch"
        );
        assert_eq!(result.readiness().totals(), (14, Some(28), Some(50)));
    };
    validate(&fixture.to_string());
    verify_offline_response(
        Some(NativeResponseShape::ImprovementFinalV1),
        synthetic_clone_prompt(&fixture),
        &fixture.to_string(),
    );
}

#[test]
fn offline_synthetic_no_schema_fixture() {
    // This only verifies the offline decoder. No-schema live qualification failed.
    verify_offline_response(
        None,
        "Synthetic offline fixture".into(),
        "Synthetic response",
    );
}

#[path = "installed_codex_volume.rs"]
mod volume;

#[path = "installed_codex_signature.rs"]
mod signature;

#[test]
fn offline_profile_checks_response_shape_and_rejects_incomplete_or_unexpected_events() {
    use super::NativeResponseShape;
    let invocation = offline_profile(Some(NativeResponseShape::DiscoveryV1), "synthetic".into());
    assert!(invocation.decode(r#"{"type":"turn.started"}"#).is_err());
    assert!(invocation
        .decode(r#"{"type":"item.completed","item":{"type":"command_execution"}}"#)
        .is_err());
    assert!(invocation.decode(r#"{"type":"turn.completed"}"#).is_err());
}
