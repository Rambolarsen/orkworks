//! Detects whether a harness's configured launch command resolves to an
//! installed, executable binary — either on `PATH` or at an absolute
//! override path. On Windows, a bare command that misses the inherited
//! `PATH` is also searched in the *current* registered system/user `PATH`
//! (bounded native registry read), so a tool installed after the sidecar
//! process started is still detected; inherited-`PATH` order and absolute
//! overrides keep precedence.

use std::env;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::definition::VersionRequirement;
use super::integration::DetectedTool;
use super::probe_cache::{VersionProbeCache, VersionProbeCacheKey};

pub(crate) fn probe_installed_tool(command: &str) -> Option<DetectedTool> {
    if command.is_empty() {
        return None;
    }
    let path = Path::new(command);
    if path.is_absolute() {
        return is_executable_file(path).then(|| DetectedTool {
            executable: path.to_path_buf(),
            compatible: true,
        });
    }
    let path_var = env::var_os("PATH")?;
    let fallback: fn() -> Vec<PathBuf> = if cfg!(windows) {
        windows_registered_fallback_dirs
    } else {
        || Vec::new()
    };
    probe_bare_command(command, &path_var, fallback)
}

/// Resolve with established inherited PATH executable rules but never retry
/// the registered PATH. Strict presence is not itself an executable grant.
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn probe_inherited_tool(command: &str) -> Option<DetectedTool> {
    let path = env::var_os("PATH")?;
    probe_bare_command(command, &path, Vec::new)
}

/// Searches a bare launch `command` first in the process-inherited `PATH`
/// directories (`process_path`), then — only after they miss — in
/// directories supplied by `fallback` (on Windows: the current registered
/// system/user PATH, computed lazily exactly once on a miss). This ordering
/// keeps normal lookup and any explicit absolute override fully in charge —
/// the fallback only widens the search after the inherited environment
/// misses, never replaces it.
fn probe_bare_command<F: Fn() -> Vec<PathBuf>>(
    command: &str,
    process_path: &std::ffi::OsStr,
    fallback: F,
) -> Option<DetectedTool> {
    let candidates = if cfg!(windows) {
        windows_candidate_names(command, &env::var("PATHEXT").unwrap_or_default())
    } else {
        vec![command.to_string()]
    };
    let process_dirs: Vec<PathBuf> = env::split_paths(process_path).collect();
    if let Some(tool) = find_executable_in_dirs(&candidates, process_dirs.iter().cloned()) {
        return Some(tool);
    }
    find_executable_in_dirs(&candidates, fallback())
}

/// Finds the first directory in `dirs` containing an executable candidate
/// for `command`, preserving directory order.
fn find_executable_in_dirs<I: IntoIterator<Item = PathBuf>>(
    candidates: &[String],
    dirs: I,
) -> Option<DetectedTool> {
    for dir in dirs {
        for candidate in candidates {
            let full = dir.join(candidate);
            if is_executable_file(&full) {
                return Some(DetectedTool {
                    executable: full,
                    compatible: true,
                });
            }
        }
    }
    None
}

/// Filenames to try for `command` in one `PATH` directory on Windows: the
/// bare name plus each `PATHEXT` extension, unless `command` already ends
/// in one of them. `pathext` is the raw `PATHEXT` env var value (semicolon
/// separated, e.g. `".COM;.EXE;.BAT"`); an empty/blank string falls back to
/// the common default `exe;cmd;bat`. This is a plain function (not gated
/// behind `cfg(windows)`) so its logic is unit-testable on any host — the
/// OS decision about whether to call it at all lives in
/// `probe_installed_tool` via `cfg!(windows)`.
fn windows_candidate_names(command: &str, pathext: &str) -> Vec<String> {
    let pathext = if pathext.trim().is_empty() {
        "exe;cmd;bat"
    } else {
        pathext
    };
    let extensions: Vec<String> = pathext
        .split(';')
        .map(|ext| ext.trim().trim_start_matches('.').to_lowercase())
        .filter(|ext| !ext.is_empty())
        .collect();
    let lower_command = command.to_lowercase();
    if extensions
        .iter()
        .any(|ext| lower_command.ends_with(&format!(".{ext}")))
    {
        return vec![command.to_string()];
    }
    extensions
        .iter()
        .map(|ext| format!("{command}.{ext}"))
        .collect()
}

/// Taskmaster's Store fallback must distinguish a complete search miss from
/// uncertainty. Presence includes opaque entries (wrappers, aliases and
/// reparse points); this result is not itself an executable trust grant.
#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WindowsCodexLookup {
    Inherited(PathBuf),
    Registered(PathBuf),
    Missing,
    Indeterminate,
}

#[cfg(any(windows, test))]
fn valid_inherited_windows_path_quotes(path: &std::ffi::OsStr) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    let (mut start, mut quoted, mut closed) = (true, false, false);
    for ch in text.chars() {
        if ch == '\0' {
            return false;
        }
        if quoted {
            if ch == '"' {
                quoted = false;
                closed = true;
            }
            continue;
        }
        match ch {
            ';' => (start, closed) = (true, false),
            '"' if start && !closed => {
                quoted = true;
                start = false;
            }
            '"' => return false,
            _ if closed => return false,
            _ => start = false,
        }
    }
    !quoted
}

#[cfg(any(windows, test))]
fn strict_codex_lookup(
    inherited: Option<&std::ffi::OsStr>,
    pathext: Option<&str>,
    registered: impl FnOnce() -> Result<Vec<PathBuf>, ()>,
    mut inspect: impl FnMut(&Path) -> std::io::Result<()>,
) -> WindowsCodexLookup {
    let Some(inherited) = inherited.filter(|value| !value.is_empty()) else {
        return WindowsCodexLookup::Indeterminate;
    };
    if cfg!(windows) && !valid_inherited_windows_path_quotes(inherited) {
        return WindowsCodexLookup::Indeterminate;
    }
    let pathext = pathext.unwrap_or_default();
    // Reject malformed extensions rather than treating them as an absent
    // candidate. Supplemental common executable/wrapper names are only
    // presence checks; they cannot change ordinary launch precedence.
    if pathext
        .split(';')
        .map(str::trim)
        .filter(|ext| !ext.is_empty())
        .any(|ext| {
            let ext = ext.strip_prefix('.').unwrap_or(ext);
            ext.is_empty() || !ext.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
    {
        return WindowsCodexLookup::Indeterminate;
    }
    let mut candidates = windows_candidate_names("codex", pathext);
    for name in ["codex", "codex.exe", "codex.com", "codex.cmd", "codex.bat"] {
        if !candidates.iter().any(|candidate| candidate == name) {
            candidates.push(name.into());
        }
    }
    let mut scan = |dirs: Vec<PathBuf>| -> Result<Option<PathBuf>, ()> {
        for dir in dirs {
            if !dir.is_absolute() {
                return Err(());
            }
            for candidate in &candidates {
                let path = dir.join(candidate);
                match inspect(&path) {
                    Ok(()) => return Ok(Some(path)),
                    Err(error) if definite_lookup_miss(&error) => {}
                    Err(_) => return Err(()),
                }
            }
        }
        Ok(None)
    };
    match scan(env::split_paths(inherited).collect()) {
        Ok(Some(path)) => WindowsCodexLookup::Inherited(path),
        Err(()) => WindowsCodexLookup::Indeterminate,
        Ok(None) => match registered().and_then(scan) {
            Ok(Some(path)) => WindowsCodexLookup::Registered(path),
            Ok(None) => WindowsCodexLookup::Missing,
            Err(()) => WindowsCodexLookup::Indeterminate,
        },
    }
}

#[cfg(any(windows, test))]
fn definite_lookup_miss(error: &std::io::Error) -> bool {
    if cfg!(windows) {
        // ERROR_FILE_NOT_FOUND or ERROR_PATH_NOT_FOUND are definite misses.
        // Other native failure codes must not be swallowed as absence.
        match error.raw_os_error() {
            Some(2 | 3) => true,
            Some(_) => false,
            None => error.kind() == std::io::ErrorKind::NotFound,
        }
    } else {
        error.kind() == std::io::ErrorKind::NotFound
    }
}

#[cfg(all(windows, test))]
pub(crate) fn strict_windows_codex_lookup() -> WindowsCodexLookup {
    strict_windows_codex_lookup_with_inspector(inspect_windows_codex_candidate)
}

#[cfg(windows)]
fn strict_windows_codex_lookup_with_inspector(
    inspect: impl FnMut(&Path) -> std::io::Result<()>,
) -> WindowsCodexLookup {
    let inherited = env::var_os("PATH");
    let pathext = match env::var("PATHEXT") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(env::VarError::NotUnicode(_)) => return WindowsCodexLookup::Indeterminate,
    };
    strict_codex_lookup(
        inherited.as_deref(),
        pathext.as_deref(),
        strict_registered_windows_path_dirs,
        inspect,
    )
}

#[cfg(windows)]
fn inspect_windows_codex_candidate(path: &Path) -> std::io::Result<()> {
    windows_path_attributes(path).map(|_| ())
}

/// Recheck the same precedence at the action boundary without visiting known
/// remote or redirected directories. The query budget is checked between
/// native calls (not a claim that synchronous filesystem calls are cancellable).
#[cfg(windows)]
pub(crate) fn strict_local_windows_codex_lookup() -> WindowsCodexLookup {
    use std::io::{Error, ErrorKind};
    use std::time::Instant;
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut remaining = 4096usize;
    let mut budget = || {
        remaining = remaining.checked_sub(1).ok_or(ErrorKind::TimedOut)?;
        if Instant::now() >= deadline {
            return Err(Error::from(ErrorKind::TimedOut));
        }
        Ok(())
    };
    let mut previous: Option<(PathBuf, bool)> = None;
    let result = strict_windows_codex_lookup_with_inspector(|path| {
        budget()?;
        let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
        if previous.as_ref().is_none_or(|(last, _)| last != dir) {
            let present = match local_windows_search_directory(dir, &mut budget) {
                Ok(()) => true,
                Err(error) if definite_lookup_miss(&error) => false,
                Err(error) => return Err(error),
            };
            previous = Some((dir.to_owned(), present));
        }
        if !previous.as_ref().is_some_and(|(_, present)| *present) {
            return Err(ErrorKind::NotFound.into());
        }
        inspect_windows_codex_candidate(path)
    });
    if Instant::now() >= deadline {
        WindowsCodexLookup::Indeterminate
    } else {
        result
    }
}

#[cfg(windows)]
fn local_windows_search_directory(
    dir: &Path,
    budget: &mut impl FnMut() -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::io::ErrorKind;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Prefix};
    use windows_sys::Win32::Storage::FileSystem::{
        GetDriveTypeW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    };
    let mut components = dir.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err(ErrorKind::InvalidInput.into());
    };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        || components.next() != Some(Component::RootDir)
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut root = PathBuf::from(prefix.as_os_str());
    root.push(r"\");
    let mut wide: Vec<u16> = root.as_os_str().encode_wide().collect();
    wide.push(0);
    budget()?;
    // SAFETY: root is a NUL-terminated drive-letter root; DRIVE_FIXED is 3.
    if unsafe { GetDriveTypeW(wide.as_ptr()) } != 3 {
        return Err(ErrorKind::InvalidInput.into());
    }
    for component in components {
        let Component::Normal(name) = component else {
            return Err(ErrorKind::InvalidInput.into());
        };
        root.push(name);
        budget()?;
        let attrs = windows_path_attributes(&root)?;
        if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 || attrs & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(ErrorKind::InvalidInput.into());
        }
    }
    Ok(())
}

#[cfg(windows)]
fn windows_path_attributes(path: &Path) -> std::io::Result<u32> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetFileAttributesW, INVALID_FILE_ATTRIBUTES};

    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    wide.push(0);
    // SAFETY: NUL-terminated path. GetFileAttributesW reports the link's
    // attributes without opening its target, so opaque entries block fallback.
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(attrs)
    }
}

/// Whether a Windows-style PATH entry is absolute: a UNC path (`\\server\…`)
/// or a drive-letter path rooted at a separator (`C:\…`, `C:/…`). Drive-relative
/// entries (`C:nodir`) are not absolute, so a stale or hostile value cannot
/// redirect the fallback into the current working directory.
#[cfg(any(windows, test))]
fn windows_style_path_is_absolute(entry: &str) -> bool {
    let bytes = entry.as_bytes();
    if bytes.starts_with(b"\\\\") {
        return true;
    }
    let drive = matches!(bytes.first(), Some(b) if b.is_ascii_alphabetic())
        && matches!(bytes.get(1), Some(b':'));
    drive && matches!(bytes.get(2), Some(sep) if *sep == b'\\' || *sep == b'/')
}

/// Parses an already environment-expanded registered Windows `Path` value
/// into absolute directory candidates: semicolon-separated, trimmed, with
/// surrounding quotes stripped; empty, relative and duplicate entries are
/// skipped while preserving first-seen order.
#[cfg(any(windows, test))]
fn registered_windows_path_dirs(raw: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for entry in raw.split(';') {
        let trimmed = entry.trim().trim_matches('"');
        if trimmed.is_empty() || !windows_style_path_is_absolute(trimmed) {
            continue;
        }
        let dir = PathBuf::from(trimmed);
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// Non-Windows stub: the registered-PATH fallback is Windows-only, so other
/// platforms contribute no fallback directories.
#[cfg(not(windows))]
fn windows_registered_fallback_dirs() -> Vec<PathBuf> {
    Vec::new()
}

/// Reads the *current* registered Windows system and user `Path` values for
/// the stale-inherited-PATH fallback. Bounded to `MAX_REGISTRY_PATH_UNITS`
/// UTF-16 code units per value; the registry (not a shell, not an
/// install-directory scan) is the
/// only extra source, and a missing, oversized or unreadable value simply
/// contributes no fallback directories.
///
/// # Errors
///
/// Registry failures are swallowed by design: an unavailable fallback is
/// indistinguishable from no registered tool, and probe results stay `None`.
#[cfg(windows)]
fn windows_registered_fallback_dirs() -> Vec<PathBuf> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    const SESSION_MANAGER_ENVIRONMENT: &str =
        "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment";
    const USER_ENVIRONMENT: &str = "Environment";

    let mut dirs = Vec::new();
    for (hive, subkey) in [
        (HKEY_LOCAL_MACHINE, SESSION_MANAGER_ENVIRONMENT),
        (HKEY_CURRENT_USER, USER_ENVIRONMENT),
    ] {
        if let Some(raw) = read_registry_path_value(hive, subkey) {
            for dir in registered_windows_path_dirs(&raw) {
                if !dirs.contains(&dir) {
                    dirs.push(dir);
                }
            }
        }
    }
    dirs
}

/// One read is bounded to this many UTF-16 code units (128 KiB) so a corrupt
/// or hostile value cannot force an unbounded allocation.
#[cfg(windows)]
const MAX_REGISTRY_PATH_UNITS: usize = 64 * 1024;

#[cfg(any(windows, test))]
fn bounded_registry_units(buf: &[u16], bytes: u32) -> Result<Vec<u16>, ()> {
    if bytes % 2 != 0 {
        return Err(());
    }
    let units = buf.get(..(bytes as usize / 2)).ok_or(())?;
    let Some((&0, value)) = units.split_last() else {
        return Err(());
    };
    Ok(value.to_vec())
}

// Keep the ordinary detector's previous lossy registry semantics; this is
// intentionally not used by the strict selection/admission path.
#[cfg(any(windows, test))]
fn legacy_registry_units(buf: &[u16], bytes: u32) -> Option<Vec<u16>> {
    if bytes == 0 {
        return None;
    }
    let units = (bytes as usize / 2).saturating_sub(1).min(buf.len());
    Some(buf[..units].to_vec())
}

#[cfg(any(windows, test))]
fn strict_registry_string(units: &[u16]) -> Result<String, ()> {
    if units.contains(&0) {
        return Err(());
    }
    String::from_utf16(units).map_err(|_| ())
}

#[cfg(any(windows, test))]
fn validate_then_expand_registry_path(
    units: &[u16],
    needs_expansion: bool,
    expand: impl FnOnce(&str) -> Result<String, ()>,
) -> Result<String, ()> {
    let raw = strict_registry_string(units)?;
    if !needs_expansion {
        return Ok(raw);
    }
    let expanded = expand(&raw)?;
    // A remaining nonempty paired expansion token is ambiguous. Literal
    // unpaired percent signs and empty pairs are valid directory characters.
    let mut percent_segments = expanded.split('%').skip(1).peekable();
    while let Some(token) = percent_segments.next() {
        if percent_segments.peek().is_some() && !token.is_empty() {
            return Err(());
        }
    }
    if expanded.contains('\0') {
        return Err(());
    }
    Ok(expanded)
}

#[cfg(any(windows, test))]
fn strict_registered_path_entries(raw: &str) -> Result<Vec<PathBuf>, ()> {
    // A semicolon is a separator only outside a quoted directory. Validate
    // quote placement per complete entry below.
    let mut entries = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    for (index, ch) in raw.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                entries.push(&raw[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if quoted {
        return Err(());
    }
    entries.push(&raw[start..]);
    let mut dirs = Vec::new();
    for entry in entries.into_iter().map(str::trim) {
        let entry = if let Some(quoted) = entry.strip_prefix('"') {
            quoted.strip_suffix('"').ok_or(())?
        } else {
            entry
        };
        if entry.contains('"') {
            return Err(());
        }
        // Existing registered PATH contract ignores empty entries only.
        if entry.is_empty() {
            continue;
        }
        if !windows_style_path_is_absolute(entry) {
            return Err(());
        }
        let dir = PathBuf::from(entry);
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    Ok(dirs)
}

/// Bounded native registry query. For strict lookup, return raw bytes and type
/// before any expansion; the ordinary detector retains its existing auto-expand
/// and lossy-conversion behavior.
#[cfg(windows)]
unsafe fn read_registry_path_units(
    hive: windows_sys::Win32::System::Registry::HKEY,
    subkey: *const u16,
    value_name: *const u16,
    raw: bool,
) -> Result<Option<(Vec<u16>, u32)>, ()> {
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS,
    };
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    };
    let mut buf = vec![0u16; MAX_REGISTRY_PATH_UNITS];
    let mut len = (buf.len() * 2) as u32;
    let mut kind = 0;
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | if raw { RRF_NOEXPAND } else { 0 };
    // SAFETY: predefined hive and NUL-terminated key/name provided by caller,
    // writable buffer, output type and byte capacity are valid for the call.
    let err = unsafe {
        RegGetValueW(
            hive,
            subkey,
            value_name,
            flags,
            &mut kind,
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if matches!(err, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        return Ok(None);
    }
    if err != ERROR_SUCCESS {
        return Err(());
    }
    if raw {
        bounded_registry_units(&buf, len).map(|units| Some((units, kind)))
    } else {
        Ok(legacy_registry_units(&buf, len).map(|units| (units, kind)))
    }
}

#[cfg(windows)]
fn read_registry_path_units_for_key(
    hive: windows_sys::Win32::System::Registry::HKEY,
    subkey: &str,
    raw: bool,
) -> Result<Option<(Vec<u16>, u32)>, ()> {
    let subkey_wide: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let value_name: Vec<u16> = b"Path\0".iter().map(|b| *b as u16).collect();
    // SAFETY: both strings NUL-terminated; hive is one of the predefined keys.
    unsafe { read_registry_path_units(hive, subkey_wide.as_ptr(), value_name.as_ptr(), raw) }
}

#[cfg(windows)]
fn read_registry_path_value(
    hive: windows_sys::Win32::System::Registry::HKEY,
    subkey: &str,
) -> Option<String> {
    read_registry_path_units_for_key(hive, subkey, false)
        .ok()
        .flatten()
        .map(|(units, _)| String::from_utf16_lossy(&units))
}

#[cfg(windows)]
fn expand_registry_path(raw: &str) -> Result<String, ()> {
    // Exact Win32 Environment API ABI; keep the frozen Cargo feature set.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ExpandEnvironmentStringsW(
            source: *const u16,
            destination: *mut u16,
            capacity: u32,
        ) -> u32;
    }
    let source: Vec<u16> = raw.encode_utf16().chain([0]).collect();
    let mut output = vec![0u16; MAX_REGISTRY_PATH_UNITS];
    // SAFETY: validated raw source is NUL-terminated; output holds capacity units.
    let used = unsafe {
        ExpandEnvironmentStringsW(source.as_ptr(), output.as_mut_ptr(), output.len() as u32)
    };
    let bytes = used.checked_mul(2).ok_or(())?;
    strict_registry_string(&bounded_registry_units(&output, bytes)?)
}

#[cfg(windows)]
fn strict_registered_windows_path_dirs() -> Result<Vec<PathBuf>, ()> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_EXPAND_SZ, REG_SZ,
    };
    let mut dirs = Vec::new();
    for (hive, subkey) in [
        (
            HKEY_LOCAL_MACHINE,
            "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment",
        ),
        (HKEY_CURRENT_USER, "Environment"),
    ] {
        if let Some((units, kind)) = read_registry_path_units_for_key(hive, subkey, true)? {
            let needs_expansion = match kind {
                REG_SZ => false,
                REG_EXPAND_SZ => true,
                _ => return Err(()),
            };
            let raw =
                validate_then_expand_registry_path(&units, needs_expansion, expand_registry_path)?;
            for dir in strict_registered_path_entries(&raw)? {
                if !dirs.contains(&dir) {
                    dirs.push(dir);
                }
            }
        }
    }
    Ok(dirs)
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

#[cfg(windows)]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// Caps how much of a probed tool's stdout/stderr is buffered. A version
/// string is a handful of bytes; this is generous headroom for a noisy
/// banner while still bounding memory if the tool is broken or hostile and
/// writes continuously for the whole probe timeout. Each stream gets its
/// own cap, so total worst-case buffering is `2 * MAX_PROBE_OUTPUT_BYTES`.
const MAX_PROBE_OUTPUT_BYTES: usize = 64 * 1024;

/// Runs `<executable> --version`, bounded to 3 seconds and to
/// `MAX_PROBE_OUTPUT_BYTES` per stream, and returns the combined
/// stdout+stderr text (some CLIs print version info to stderr; non-UTF8
/// bytes are lossily converted rather than treated as an error). Returns
/// `None` on any spawn error or timeout.
///
/// Reads stdout and stderr through an explicit byte cap (`AsyncReadExt::
/// take`) rather than `Command::output()`, which buffers both streams
/// without any size limit — a broken or hostile tool that writes
/// continuously for the full timeout would otherwise let a single Settings
/// status request buffer unbounded memory. Once each stream's cap is hit,
/// the read stops there (not an error) and any further output the child
/// writes just backs up in the OS pipe buffer, which the child sees as
/// ordinary write-side backpressure — it does not need to be drained for
/// the timeout and invocation-owned native cleanup to still take effect.
pub(crate) async fn probe_tool_version(executable: &Path) -> Option<String> {
    probe_tool_version_with_timeout(executable, Duration::from_secs(3)).await
}

async fn probe_tool_version_with_timeout(executable: &Path, timeout: Duration) -> Option<String> {
    probe_tool_output(executable, "--version", timeout, false).await
}

fn discovery_env_key(key: &std::ffi::OsStr, windows: bool) -> bool {
    const COMMON: &[&str] = &[
        "PATH", "HOME", "TMPDIR", "TMP", "TEMP", "LANG", "LC_ALL", "LC_CTYPE",
    ];
    const WINDOWS: &[&str] = &[
        "SystemRoot",
        "WINDIR",
        "SystemDrive",
        "ComSpec",
        "PATHEXT",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "APPDATA",
        "LOCALAPPDATA",
    ];
    let Some(key) = key.to_str() else {
        return false;
    };
    if windows {
        COMMON
            .iter()
            .chain(WINDOWS)
            .any(|name| key.eq_ignore_ascii_case(name))
    } else {
        COMMON.contains(&key)
    }
}

// Capability checks only. Account and interactive commands have separate
// policies. Preserve native path values without decoding them.
pub(crate) fn discovery_command(executable: &Path, args: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new(executable);
    command
        .args(args)
        .env_clear()
        .envs(env::vars_os().filter(|(key, _)| discovery_env_key(key, cfg!(windows))));
    command
}

pub(crate) async fn probe_image_output(
    executable: &Path,
    argument: &str,
) -> Option<crate::probe_process::CapturedOutput> {
    let mut command = discovery_command(executable, &[argument]);
    run_image_probe(&mut command).await
}

const IMAGE_PROBE_TIMEOUT: Duration = Duration::from_secs(6);

async fn run_image_probe(
    command: &mut std::process::Command,
) -> Option<crate::probe_process::CapturedOutput> {
    crate::probe_process::run(
        command,
        crate::probe_process::ProbePolicy {
            max_bytes: MAX_PROBE_OUTPUT_BYTES,
            reject_overflow: true,
            require_success: true,
        },
        IMAGE_PROBE_TIMEOUT,
    )
    .await
    .ok()
}

async fn probe_tool_output(
    executable: &Path,
    argument: &str,
    timeout: Duration,
    require_success: bool,
) -> Option<String> {
    let mut command = discovery_command(executable, &[argument]);
    let output = crate::probe_process::run(
        &mut command,
        crate::probe_process::ProbePolicy {
            max_bytes: MAX_PROBE_OUTPUT_BYTES,
            reject_overflow: false,
            require_success,
        },
        timeout,
    )
    .await
    .ok()?;
    Some(
        String::from_utf8_lossy(&output.stdout).into_owned()
            + &String::from_utf8_lossy(&output.stderr),
    )
}

/// Extracts the first `major.minor[.patch]`-shaped token from arbitrary CLI
/// output. A generic heuristic, not a real version parser — see the design
/// spec for the accepted limitations (e.g. a noisy banner with an unrelated
/// leading numeric token). A missing patch component defaults to 0.
///
/// A token immediately followed by `-` or `+` (semver's prerelease/build-
/// metadata separators, e.g. `0.114.0-alpha.1`) is treated as unparseable
/// rather than accepted as its numeric prefix — a prerelease must not
/// silently compare equal to its corresponding stable release.
pub(crate) fn parse_version_token(text: &str) -> Option<(u64, u64, u64)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !(bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        let followed_by_prerelease_marker = bytes.get(i).is_some_and(|&b| b == b'-' || b == b'+');
        if followed_by_prerelease_marker {
            continue;
        }
        let token = &text[start..i];
        let parts: Vec<&str> = token.split('.').filter(|part| !part.is_empty()).collect();
        if !(2..=3).contains(&parts.len()) {
            continue;
        }
        let Some(numbers) = parts
            .iter()
            .map(|part| part.parse::<u64>().ok())
            .collect::<Option<Vec<u64>>>()
        else {
            continue;
        };
        return Some((numbers[0], numbers[1], numbers.get(2).copied().unwrap_or(0)));
    }
    None
}

/// Runs the full version-detection-and-gating pipeline: probes whether
/// `command` resolves to an installed binary, and if `min_version` is set
/// and the binary resolves, spawns `<executable> --version` to check the
/// version requirement. Returns `None` when the command is not found at all;
/// returns `Some(DetectedTool { compatible: false, .. })` when the binary
/// exists but no version string can be extracted, or when the extracted
/// version is below the requirement, or when the version is a prerelease.
pub(crate) async fn resolve_tool_gate(
    cache: &VersionProbeCache,
    harness_id: &str,
    command: &str,
    min_version: Option<&VersionRequirement>,
) -> Option<DetectedTool> {
    let mut tool = probe_installed_tool(command)?;
    let Some(requirement) = min_version else {
        return Some(tool);
    };
    tool.compatible = cached_tool_version(cache, harness_id, command, &tool.executable)
        .await
        .is_some_and(|version| version >= requirement.min);
    Some(tool)
}

async fn cached_tool_version(
    cache: &VersionProbeCache,
    harness_id: &str,
    command: &str,
    executable: &Path,
) -> Option<(u64, u64, u64)> {
    cache
        .probe_or_get(
            VersionProbeCacheKey {
                harness_id: harness_id.to_owned(),
                launch_command: command.to_owned(),
                executable: executable.to_path_buf(),
            },
            std::time::Instant::now(),
            Duration::from_secs(30),
            Duration::from_secs(5),
            || probe_tool_version(executable),
        )
        .await
}

/// Probes the configured command's version via `cache` and extracts only a
/// numeric `major.minor.patch` token parsed by [`parse_version_token`].
/// Raw CLI output, paths, and error strings are never returned.
pub(crate) async fn probe_safe_tool_version(
    cache: &VersionProbeCache,
    harness_id: &str,
    command: &str,
) -> Option<String> {
    let tool = probe_installed_tool(command)?;
    cached_tool_version(cache, harness_id, command, &tool.executable)
        .await
        .map(|(major, minor, patch)| format!("{major}.{minor}.{patch}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::FakePath;

    #[test]
    fn empty_command_returns_none() {
        assert!(probe_installed_tool("").is_none());
    }

    #[test]
    fn absolute_path_that_does_not_exist_returns_none() {
        assert!(probe_installed_tool("/definitely/not/a/real/path/xyz").is_none());
    }

    #[test]
    fn bare_command_not_found_on_path_returns_none() {
        let dir = tempfile::tempdir().unwrap();
        let _fake_path = FakePath::prepend(dir.path());
        assert!(probe_installed_tool("definitely-not-a-real-binary-xyz").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn bare_command_found_and_executable_on_path_returns_detected_tool() {
        use crate::test_support::make_test_executable;
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("toolfake");
        fs::write(&bin, "#!/bin/sh\n").unwrap();
        make_test_executable(&bin);
        let _fake_path = FakePath::prepend(dir.path());

        let detected = probe_installed_tool("toolfake").expect("should be detected");
        assert_eq!(detected.executable, bin);
        assert!(detected.compatible);
    }

    #[cfg(unix)]
    #[test]
    fn bare_command_found_but_not_executable_returns_none() {
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("toolfake");
        fs::write(&bin, "#!/bin/sh\n").unwrap();
        // Deliberately leave default (non-executable) permissions.
        let _fake_path = FakePath::prepend(dir.path());

        assert!(probe_installed_tool("toolfake").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn absolute_path_that_exists_and_is_executable_returns_detected_tool() {
        use crate::test_support::make_test_executable;
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("toolfake");
        fs::write(&bin, "#!/bin/sh\n").unwrap();
        make_test_executable(&bin);

        let detected = probe_installed_tool(bin.to_str().unwrap()).expect("should be detected");
        assert_eq!(detected.executable, bin);
    }

    #[cfg(unix)]
    #[test]
    fn absolute_path_that_exists_but_is_not_executable_returns_none() {
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("toolfake");
        fs::write(&bin, "#!/bin/sh\n").unwrap();

        assert!(probe_installed_tool(bin.to_str().unwrap()).is_none());
    }

    #[test]
    fn windows_candidate_names_appends_each_pathext_extension() {
        assert_eq!(
            windows_candidate_names("claude", "EXE;CMD;BAT"),
            vec!["claude.exe", "claude.cmd", "claude.bat"]
        );
    }

    #[test]
    fn windows_candidate_names_does_not_double_append_a_known_extension() {
        assert_eq!(
            windows_candidate_names("claude.cmd", "EXE;CMD;BAT"),
            vec!["claude.cmd"]
        );
    }

    #[test]
    fn windows_candidate_names_falls_back_to_default_extensions_when_pathext_is_empty() {
        assert_eq!(
            windows_candidate_names("claude", ""),
            vec!["claude.exe", "claude.cmd", "claude.bat"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn find_executable_in_dirs_searches_dirs_in_order() {
        use crate::test_support::make_test_executable;
        use std::fs;

        let miss = tempfile::tempdir().unwrap();
        let hit = tempfile::tempdir().unwrap();
        let bin = hit.path().join("toolfake");
        fs::write(&bin, "#!/bin/sh\n").unwrap();
        make_test_executable(&bin);

        let detected = find_executable_in_dirs(
            &["toolfake".to_string()],
            [miss.path().to_path_buf(), hit.path().to_path_buf()],
        )
        .expect("should be detected in the second directory");
        assert_eq!(detected.executable, bin);
    }

    #[test]
    fn find_executable_in_dirs_returns_none_when_no_dir_matches() {
        let miss = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        assert!(find_executable_in_dirs(
            &["definitely-not-a-real-binary-xyz".to_string()],
            [miss.path().to_path_buf(), other.path().to_path_buf()]
        )
        .is_none());
    }

    #[cfg(unix)]
    #[test]
    fn probe_bare_command_uses_fallback_dirs_after_process_path_misses() {
        use crate::test_support::make_test_executable;
        use std::fs;

        let stale = tempfile::tempdir().unwrap();
        let registered = tempfile::tempdir().unwrap();
        let bin = registered.path().join("toolfakereg.exe");
        fs::write(&bin, "stub\n").unwrap();
        make_test_executable(&bin);

        let detected = probe_bare_command(
            "toolfakereg.exe",
            &std::env::join_paths([stale.path()]).unwrap(),
            || vec![registered.path().to_path_buf()],
        )
        .expect("registered fallback should be searched after the stale PATH misses");
        assert_eq!(detected.executable, bin);
    }

    #[cfg(unix)]
    #[test]
    fn probe_bare_command_prefers_process_path_over_fallback() {
        use crate::test_support::make_test_executable;
        use std::fs;

        let on_path = tempfile::tempdir().unwrap();
        let registered = tempfile::tempdir().unwrap();
        let path_bin = on_path.path().join("toolfakereg.exe");
        fs::write(&path_bin, "stub\n").unwrap();
        make_test_executable(&path_bin);

        let detected = probe_bare_command(
            "toolfakereg.exe",
            &std::env::join_paths([on_path.path()]).unwrap(),
            || vec![registered.path().to_path_buf()],
        )
        .expect("process PATH hit should win");
        assert_eq!(detected.executable, path_bin);
    }

    #[test]
    fn registered_windows_path_dirs_splits_trims_and_filters() {
        let raw = " C:\\Tools\\Links ;\"C:\\Program Files\\X\";;relative\\dir;C:\\Tools\\Links ";
        assert_eq!(
            registered_windows_path_dirs(raw),
            vec![
                PathBuf::from("C:\\Tools\\Links"),
                PathBuf::from("C:\\Program Files\\X"),
            ]
        );
    }

    #[test]
    fn registered_windows_path_dirs_skips_drive_relative_and_empty_entries() {
        let raw = ";;relative\\dir;C:nodir;.\\x";
        assert_eq!(registered_windows_path_dirs(raw), Vec::<PathBuf>::new());
    }

    #[test]
    fn windows_style_path_is_absolute_recognizes_drive_and_unc() {
        assert!(windows_style_path_is_absolute("C:\\Tools"));
        assert!(windows_style_path_is_absolute("C:/Tools"));
        assert!(windows_style_path_is_absolute("\\\\server\\share"));
        assert!(!windows_style_path_is_absolute("relative\\dir"));
        assert!(!windows_style_path_is_absolute("C:nodir"));
        assert!(!windows_style_path_is_absolute(""));
    }

    #[cfg(windows)]
    #[test]
    fn registered_windows_fallback_dirs_reads_current_registry_paths() {
        for dir in windows_registered_fallback_dirs() {
            let text = dir.to_string_lossy();
            assert!(
                windows_style_path_is_absolute(&text),
                "fallback dir must be absolute: {text}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn probe_installed_tool_resolves_windows_style_executable_name() {
        use std::fs;

        let registered = tempfile::tempdir().unwrap();
        let bin = registered.path().join("toolfake-win.exe");
        fs::write(&bin, "stub\n").unwrap();
        let _fake_path = FakePath::prepend(registered.path());
        // FakePath::prepend puts the tool's own directory first, so this test
        // asserts the resolution succeeds; the stale-PATH ordering case is
        // covered by probe_bare_command_uses_fallback_dirs_after_process_path_misses.
        let detected = probe_installed_tool("toolfake-win.exe").expect("should be detected");
        assert_eq!(detected.executable, bin);
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[tokio::test]
    async fn image_probe_rejects_failed_bounded_process_output() {
        let command = |script: &str| {
            let mut command = std::process::Command::new("powershell.exe");
            command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
            command
        };
        // The first start of PowerShell can take longer than a probe may.
        command("exit 0").status().unwrap();
        let output = run_image_probe(&mut command("Write-Output '1.5.23'"))
            .await
            .expect("successful probe");
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "1.5.23");
        for script in [
            "Write-Output '1.5.23'; exit 1",
            "Write-Output ('x' * 65537)",
            "[Console]::Error.WriteLine(('x' * 65537))",
            "Start-Sleep -Seconds 10",
        ] {
            assert!(
                run_image_probe(&mut command(script)).await.is_none(),
                "failed, oversized or timed-out probe must not admit: {script}"
            );
        }
    }

    #[test]
    fn image_probe_timeout_allows_cold_cli_startup_within_bounded_limit() {
        assert!(IMAGE_PROBE_TIMEOUT >= Duration::from_secs(6));
        assert!(IMAGE_PROBE_TIMEOUT < Duration::from_secs(10));
    }

    #[test]
    fn discovery_environment_matches_only_platform_launch_keys() {
        for name in [
            "PATH", "HOME", "TMPDIR", "TMP", "TEMP", "LANG", "LC_ALL", "LC_CTYPE",
        ] {
            assert!(discovery_env_key(name.as_ref(), false));
            assert!(discovery_env_key(name.as_ref(), true));
        }
        for name in [
            "Path",
            "sYsTeMrOoT",
            "WINDIR",
            "SystemDrive",
            "ComSpec",
            "PATHEXT",
            "USERPROFILE",
            "HOMEDRIVE",
            "HOMEPATH",
            "APPDATA",
            "LOCALAPPDATA",
        ] {
            assert!(!discovery_env_key(name.as_ref(), false));
            assert!(discovery_env_key(name.as_ref(), true));
        }
        for name in [
            "ORKWORKS_API_TOKEN",
            "Gh_Token",
            "AWS_SECRET_ACCESS_KEY",
            "NODE_OPTIONS",
            "LD_PRELOAD",
            "DYLD_INSERT_LIBRARIES",
            "HTTPS_PROXY",
            "PATH_EXTRA",
            "LC_SECRET",
        ] {
            assert!(!discovery_env_key(name.as_ref(), false));
            assert!(!discovery_env_key(name.as_ref(), true));
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn discovery_probes_limit_inheritance_without_retrying() {
        const FIXTURE: &str = "ORKWORKS_DISCOVERY_FIXTURE";
        if env::var_os(FIXTURE).is_none() {
            // Keep synthetic credentials out of the shared test process.
            let output = std::process::Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "harness::detect::tests::discovery_probes_limit_inheritance_without_retrying",
                    "--nocapture",
                ])
                .env_clear()
                .env(FIXTURE, "1")
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", "/synthetic-home")
                .env("LC_ALL", "C")
                .env("ORKWORKS_OPEN_PLAN_TOKEN", "synthetic")
                .env("GH_TOKEN", "synthetic")
                .env("UNRELATED_KEY", "synthetic")
                .env("HTTPS_PROXY", "synthetic")
                .env("NODE_OPTIONS", "synthetic")
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "isolated probe check failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("env-tool");
        crate::test_support::write_test_executable(
            &bin,
            r#"#!/bin/sh
echo "$1" >> "$0.calls"
test "$PATH" = /usr/bin:/bin && test "$HOME" = /synthetic-home && test "$LC_ALL" = C || exit 1
test -z "$ORKWORKS_OPEN_PLAN_TOKEN$GH_TOKEN$UNRELATED_KEY$HTTPS_PROXY$NODE_OPTIONS$ORKWORKS_DISCOVERY_FIXTURE" || exit 2
test "$1" != --fail || exit 3
echo "ok $1"
"#,
        );
        let version = probe_tool_output(&bin, "--version", Duration::from_secs(30), true)
            .await
            .expect("version probe");
        assert_eq!(version.trim(), "ok --version");
        let image = probe_image_output(&bin, "--help")
            .await
            .expect("image probe");
        assert_eq!(image.stdout, b"ok --help\n");
        assert!(probe_image_output(&bin, "--fail").await.is_none());
        assert_eq!(
            std::fs::read_to_string(bin.with_extension("calls")).unwrap(),
            "--version\n--help\n--fail\n"
        );
    }

    #[test]
    fn parse_version_token_finds_a_three_component_version() {
        assert_eq!(
            parse_version_token("codex-cli 0.114.2\n"),
            Some((0, 114, 2))
        );
    }

    #[test]
    fn parse_version_token_accepts_a_missing_patch_component() {
        assert_eq!(parse_version_token("gemini version 2.9\n"), Some((2, 9, 0)));
    }

    #[test]
    fn parse_version_token_picks_the_first_numeric_token_in_a_noisy_banner() {
        // Known, accepted limitation (documented in the design spec): this is
        // a generic heuristic, not a real parser, so an unrelated leading
        // numeric token (a bundled dependency version here) wins over the
        // actual tool version later in the same banner.
        assert_eq!(
            parse_version_token("built against libfoo 6.2.1, tool 0.114.2"),
            Some((6, 2, 1))
        );
    }

    #[test]
    fn parse_version_token_returns_none_for_output_with_no_numeric_token() {
        assert_eq!(
            parse_version_token("no version information available"),
            None
        );
    }

    #[test]
    fn parse_version_token_returns_none_for_empty_output() {
        assert_eq!(parse_version_token(""), None);
    }

    #[test]
    fn parse_version_token_treats_a_prerelease_suffix_as_unparseable() {
        // 0.114.0-alpha.1 must not compare equal to the stable 0.114.0 —
        // prereleases sort below their corresponding stable release and may
        // lack the finalized feature a min_version threshold is gating on.
        // Returning None here (rather than silently stripping the suffix)
        // makes the caller's existing "can't confirm" -> compatible: false
        // path do the right thing without needing full semver ordering.
        assert_eq!(parse_version_token("codex-cli 0.114.0-alpha.1"), None);
    }

    #[test]
    fn parse_version_token_treats_a_build_metadata_suffix_as_unparseable() {
        assert_eq!(parse_version_token("tool 1.2.3+build.5"), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn probe_tool_version_returns_combined_stdout_and_stderr() {
        use crate::test_support::make_test_executable;

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("fake-tool");
        std::fs::write(&bin, "#!/bin/sh\necho 'fake-tool 1.2.3'\n").unwrap();
        make_test_executable(&bin);

        // probe_tool_version's 3s deadline is production behavior, so the
        // test cannot widen it. It covers the child's fork/exec latency, and
        // under full-suite parallel load that occasionally misses 3s even for
        // a trivial script, making the probe legitimately return None
        // (observed flake, issue #623). Retry with a fresh probe per attempt:
        // a deterministic regression (spawn broken, writer wrong) still
        // returns None every attempt and fails, while scheduling noise only
        // shifts which attempt lands.
        let mut output = None;
        for attempt in 0..5 {
            output = probe_tool_version(&bin).await;
            if output.is_some() {
                if attempt > 0 {
                    eprintln!("probe succeeded on attempt {attempt}");
                }
                break;
            }
        }
        let output = output.expect("probe should return output within 5 attempts under load");
        assert_eq!(parse_version_token(&output), Some((1, 2, 3)));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn probe_tool_version_terminates_within_the_timeout_for_a_binary_that_never_stops_writing(
    ) {
        use crate::test_support::make_test_executable;

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("firehose");
        // Writes ~3MB of filler — many times over MAX_PROBE_OUTPUT_BYTES
        // and any real OS pipe buffer. Once the capped stdout reader stops
        // draining past its limit, this binary blocks on write-side
        // backpressure and never exits on its own; since its stderr is
        // still open (the process hasn't exited), the read on that stream
        // only ever completes via child-exit-driven EOF, which never
        // happens here. So this case legitimately runs out the full probe
        // timeout before probe_tool_version returns None — that's the
        // correct, accepted worst case for a genuinely adversarial writer.
        // The guarantee this fix provides is bounded *memory* (verified
        // indirectly here: nothing about this test's assertions could pass
        // if the read attempted to buffer the full ~3MB before giving up)
        // and bounded *latency* — still bounded by the existing timeout,
        // just not below it. A well-behaved tool's stdout and stderr both
        // close together when it exits normally, long before either the
        // cap or the timeout matters — see the sibling test using a small,
        // real version string for that path.
        std::fs::write(
            &bin,
            "#!/bin/sh\ni=0\nwhile [ $i -lt 3000 ]; do printf '%1000s' x; i=$((i+1)); done\n",
        )
        .unwrap();
        make_test_executable(&bin);

        let start = std::time::Instant::now();
        let output = probe_tool_version(&bin).await;
        let elapsed = start.elapsed();

        assert_eq!(
            output, None,
            "a writer that never exits must time out, not return partial output"
        );
        assert!(
            elapsed < std::time::Duration::from_secs(4),
            "must terminate via the existing 3s probe timeout rather than hanging forever, \
             took {elapsed:?}"
        );
    }

    #[cfg(unix)]
    fn write_silent_exit_fixture(bin: &Path) {
        std::fs::write(
            bin,
            "#!/bin/sh\nif [ \"$1\" = --fixture-ready ]; then printf 'fixture-ready\\n'; exit 0; fi\nexit 1\n",
        )
        .unwrap();
        crate::test_support::make_test_executable(bin);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn silent_exit_fixture_waits_for_a_retained_writer_before_probing() {
        use std::future::{poll_fn, Future};
        use std::task::Poll;

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("silent-exit");
        write_silent_exit_fixture(&bin);
        let writer = std::fs::OpenOptions::new().write(true).open(&bin).unwrap();
        let spawn_error = tokio::process::Command::new(&bin)
            .arg("--version")
            .spawn()
            .unwrap_err();
        assert_eq!(spawn_error.raw_os_error(), Some(libc::ETXTBSY));
        eprintln!("retained-writer spawn error: {spawn_error}");
        assert_eq!(
            probe_tool_version_with_timeout(&bin, Duration::from_secs(30)).await,
            None,
            "production probes must still reject spawn errors without retrying"
        );

        let readiness = await_fixture_executable(&bin, Duration::from_secs(30));
        tokio::pin!(readiness);
        poll_fn(|cx| {
            assert!(readiness.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(writer);
        readiness.await.unwrap();

        assert_eq!(
            probe_tool_version_with_timeout(&bin, Duration::from_secs(30)).await,
            Some(String::new())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn probe_tool_version_returns_empty_text_for_a_silent_nonzero_exit() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("fake-tool");
        write_silent_exit_fixture(&bin);
        let fixture_budget = Duration::from_secs(30);
        #[cfg(unix)]
        await_fixture_executable(&bin, fixture_budget)
            .await
            .unwrap();

        // A silent nonzero exit is a parse-failure case for the caller,
        // not a spawn failure. First establish fixture readiness so a fork
        // retaining its writer cannot turn this into ETXTBSY (issue #714).
        // This is a short, local fixture; don't make its correctness depend
        // on satisfying the production spawn timeout under suite load.
        let started = std::time::Instant::now();
        let output = probe_tool_version_with_timeout(&bin, fixture_budget).await;
        let elapsed = started.elapsed();
        assert_eq!(
            output,
            Some(String::new()),
            "silent probe returned no output after {elapsed:?}"
        );
        assert_eq!(parse_version_token(&output.unwrap()), None);
    }

    #[cfg(unix)]
    async fn await_fixture_executable(bin: &Path, budget: Duration) -> std::io::Result<()> {
        // A concurrently forked process can briefly retain the descriptor used to
        // write this script, even after the parent closes it. Linux then rejects
        // exec with ETXTBSY before the fixture can write its PID. Establish that
        // exact inode is executable before starting the production timeout probe.
        let deadline = tokio::time::Instant::now() + budget;
        loop {
            let spawn = tokio::process::Command::new(bin)
                .arg("--fixture-ready")
                .kill_on_drop(true)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn();
            match spawn {
                Ok(child) => {
                    let output = tokio::time::timeout_at(deadline, child.wait_with_output())
                        .await
                        .map_err(|_| {
                            std::io::Error::new(
                                std::io::ErrorKind::TimedOut,
                                "fixture readiness deadline",
                            )
                        })??;
                    return if output.status.success()
                        && output.stdout == b"fixture-ready\n"
                        && output.stderr.is_empty()
                    {
                        Ok(())
                    } else {
                        Err(std::io::Error::other(format!(
                            "fixture readiness failed: status={}, stdout={:?}, stderr={:?}",
                            output.status, output.stdout, output.stderr
                        )))
                    };
                }
                Err(error)
                    if error.raw_os_error() == Some(libc::ETXTBSY)
                        && tokio::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(error) => return Err(error),
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn hanging_fixture_readiness_rejects_a_retained_writer_before_probe_start() {
        use crate::test_support::make_test_executable;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("hanging-fixture");
        let pidfile = dir.path().join("child.pid");
        std::fs::write(&bin, format!(
            "#!/bin/sh\nif [ \"$1\" = --fixture-ready ]; then printf 'fixture-ready\\n'; exit 0; fi\necho $$ > \"{}\"\nexec sleep 30\n", pidfile.display()
        )).unwrap();
        make_test_executable(&bin);
        let writer = std::fs::OpenOptions::new().write(true).open(&bin).unwrap();
        let result = tokio::time::timeout(
            Duration::from_secs(4),
            await_fixture_executable(&bin, Duration::from_secs(3)),
        )
        .await
        .expect("retained-writer readiness rejection must remain bounded");
        assert!(
            result.is_err(),
            "readiness must not treat an unspawned fixture as success"
        );
        assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::ETXTBSY));
        assert!(!pidfile.exists());
        drop(writer);
        await_fixture_executable(&bin, Duration::from_secs(3))
            .await
            .unwrap();
        assert!(
            !pidfile.exists(),
            "readiness must not start the hanging body"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn version_probe_timeout_stops_non_exec_wrapper_descendant() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("wrapper");
        let heartbeat = dir.path().join("heartbeat");
        let pidfile = dir.path().join("descendant.pid");
        std::fs::write(&bin, format!("#!/bin/sh\nif [ \"$1\" = --fixture-ready ]; then echo fixture-ready; exit 0; fi\n(while :; do printf x >> '{}'; sleep 0.01; done) &\necho $! > '{}'\nwait\n", heartbeat.display(), pidfile.display())).unwrap();
        crate::test_support::make_test_executable(&bin);
        await_fixture_executable(&bin, Duration::from_secs(3))
            .await
            .unwrap();
        let result = probe_tool_version_with_timeout(&bin, Duration::from_secs(1)).await;
        assert!(result.is_none());
        let pid: i32 = std::fs::read_to_string(&pidfile)
            .expect("fixture must reach descendant spawn")
            .trim()
            .parse()
            .unwrap();
        struct Cleanup(i32);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                unsafe {
                    libc::kill(self.0, libc::SIGKILL);
                }
            }
        }
        let _cleanup = Cleanup(pid);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let before = std::fs::metadata(&heartbeat).unwrap().len();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(
            std::fs::metadata(&heartbeat).unwrap().len(),
            before,
            "timeout killed the wrapper but left its descendant running"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn probe_tool_version_kills_a_hanging_binary_when_the_timeout_fires() {
        use crate::test_support::make_test_executable;

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("hangs-forever");
        let pidfile = dir.path().join("child.pid");
        // `exec` replaces the shell process image with `sleep`, so there is
        // exactly one process for kill_on_drop's SIGKILL to reach — without
        // `exec`, `sh` would fork `sleep` as a *grandchild* that
        // kill_on_drop's signal to the immediate child (`sh`) would never
        // reach, leaking an orphaned `sleep` even with the fix in place.
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\nif [ \"$1\" = --fixture-ready ]; then printf 'fixture-ready\\n'; exit 0; fi\necho $$ > \"{}\"\nexec sleep 30\n",
                pidfile.display()
            ),
        )
        .unwrap();
        make_test_executable(&bin);
        await_fixture_executable(&bin, Duration::from_secs(3))
            .await
            .unwrap();

        let start = std::time::Instant::now();
        let result = probe_tool_version(&bin).await;
        assert!(result.is_none(), "a timed-out probe must not return output");
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(2900),
            "probe returned before reaching its timeout; fixture startup/read failure is not timeout coverage"
        );
        assert!(
            elapsed < Duration::from_secs(5),
            "must not wait past the 3s timeout"
        );

        let pid: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // SIGKILL delivery/reaping is asynchronous — tokio reaps the killed
        // child via a background task on the *same* current-thread runtime
        // this test runs on, so the poll must yield with `tokio::time::sleep`
        // rather than block the thread with `std::thread::sleep`; blocking
        // here would starve that reaping task and make this loop spin until
        // timeout even though the kill succeeded.
        for _ in 0..20 {
            if unsafe { libc::kill(pid, 0) } != 0 {
                return; // ESRCH: process no longer exists.
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("child process {pid} is still alive after kill_on_drop should have killed it");
    }
}

#[cfg(test)]
mod strict_codex_lookup_tests {
    use super::*;
    use std::ffi::OsStr;
    use std::io;

    #[test]
    fn strict_lookup_preserves_directory_order_and_does_not_consult_registry_after_found() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        let process = env::join_paths([&first, &second]).unwrap();
        let expected = first.join("codex.cmd");
        let later = second.join("codex.exe");
        let result = strict_codex_lookup(
            Some(&process),
            Some(".EXE;.CMD"),
            || panic!("registry must not be read"),
            |path| {
                if path == expected || path == later {
                    Ok(())
                } else {
                    Err(io::ErrorKind::NotFound.into())
                }
            },
        );
        assert_eq!(result, WindowsCodexLookup::Inherited(expected));
    }

    #[test]
    fn strict_lookup_only_confirms_miss_after_both_sources_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let registered = dir.path().join("registered");
        let process = env::join_paths([dir.path()]).unwrap();
        let result = strict_codex_lookup(
            Some(&process),
            Some(".EXE"),
            || Ok(vec![registered.clone()]),
            |_| Err(io::ErrorKind::NotFound.into()),
        );
        assert_eq!(result, WindowsCodexLookup::Missing);
        let result = strict_codex_lookup(
            Some(&process),
            Some(".EXE"),
            || Ok(vec![registered.clone()]),
            |path| {
                if path == registered.join("codex.exe") {
                    Ok(())
                } else {
                    Err(io::ErrorKind::NotFound.into())
                }
            },
        );
        assert_eq!(
            result,
            WindowsCodexLookup::Registered(registered.join("codex.exe"))
        );
    }

    #[test]
    fn strict_lookup_fails_closed_for_unknown_metadata_registry_or_relative_path() {
        let dir = tempfile::tempdir().unwrap();
        let process = env::join_paths([dir.path()]).unwrap();
        assert_eq!(
            strict_codex_lookup(
                Some(&process),
                Some(".EXE"),
                || Ok(vec![]),
                |_| Err(io::ErrorKind::PermissionDenied.into())
            ),
            WindowsCodexLookup::Indeterminate
        );
        assert_eq!(
            strict_codex_lookup(
                Some(&process),
                Some(".EXE"),
                || Err(()),
                |_| Err(io::ErrorKind::NotFound.into())
            ),
            WindowsCodexLookup::Indeterminate
        );
        assert_eq!(
            strict_codex_lookup(
                Some(OsStr::new("relative")),
                Some(".EXE"),
                || panic!("invalid inherited PATH"),
                |_| panic!("relative directory inspected")
            ),
            WindowsCodexLookup::Indeterminate
        );
        assert_eq!(
            strict_codex_lookup(
                None,
                Some(".EXE"),
                || panic!("missing inherited PATH"),
                |_| panic!("missing inherited PATH")
            ),
            WindowsCodexLookup::Indeterminate
        );
        assert_eq!(
            strict_codex_lookup(
                Some(&process),
                Some(r".EXE;..\bad"),
                || panic!("invalid extension"),
                |_| panic!("invalid extension")
            ),
            WindowsCodexLookup::Indeterminate
        );
    }

    #[test]
    fn strict_lookup_treats_opaque_wrapper_as_present_even_if_omitted_from_pathext() {
        let dir = tempfile::tempdir().unwrap();
        let process = env::join_paths([dir.path()]).unwrap();
        let wrapper = dir.path().join("codex.cmd");
        let result = strict_codex_lookup(
            Some(&process),
            Some(".EXE"),
            || panic!("wrapper blocks fallback"),
            |path| {
                if path == wrapper {
                    Ok(())
                } else {
                    Err(io::ErrorKind::NotFound.into())
                }
            },
        );
        assert_eq!(result, WindowsCodexLookup::Inherited(wrapper));
    }
}
#[cfg(all(test, windows))]
#[test]
#[ignore = "read-only actual Windows PATH/registry lookup; no executable launch"]
fn strict_codex_lookup_actual_environment() {
    // Fixed outcome only: do not disclose host PATH entries.
    let result = strict_windows_codex_lookup();
    let outcome = match result {
        WindowsCodexLookup::Inherited(_) => "inherited",
        WindowsCodexLookup::Registered(_) => "registered",
        WindowsCodexLookup::Missing => "missing",
        WindowsCodexLookup::Indeterminate => "indeterminate",
    };
    println!("native installed-Codex PATH lookup: {outcome}");
}

#[cfg(test)]
#[test]
fn registry_path_units_keep_legacy_string_but_strict_lookup_rejects_embedded_nul() {
    assert_eq!(bounded_registry_units(&[65, 0], 4).unwrap(), vec![65]);
    let raw = bounded_registry_units(&[65, 0, 66, 0], 8).unwrap();
    assert_eq!(String::from_utf16_lossy(&raw), "A\0B");
    assert!(strict_registry_string(&raw).is_err());
    assert_eq!(strict_registry_string(&[65, 66]).unwrap(), "AB");
    // Legacy detector removed the last reported unit and decoded lossily,
    // even on successful malformed registry metadata; strict remains closed.
    assert_eq!(legacy_registry_units(&[65, 66], 4), Some(vec![65]));
    assert_eq!(legacy_registry_units(&[65, 0], 1), Some(vec![]));
    assert_eq!(legacy_registry_units(&[65, 66], 8), Some(vec![65, 66]));
    assert_eq!(legacy_registry_units(&[65, 0], 0), None);
    for (value, bytes) in [
        (&[65u16, 0][..], 1),
        (&[65, 0], 6),
        (&[65, 66], 4),
        (&[], 0),
    ] {
        assert!(bounded_registry_units(value, bytes).is_err());
    }
}

#[cfg(test)]
#[test]
fn strict_registry_validates_raw_expandable_string_before_expansion() {
    let result = validate_then_expand_registry_path(&[65, 0, 66], true, |_| {
        panic!("malformed raw registry value must not expand")
    });
    assert!(result.is_err());
    let raw: Vec<u16> = r"%SYSTEMROOT%\System32".encode_utf16().collect();
    assert_eq!(
        validate_then_expand_registry_path(&raw, true, |_| Ok(r"C:\Windows\System32".into()))
            .unwrap(),
        r"C:\Windows\System32"
    );
    assert!(validate_then_expand_registry_path(
        &raw,
        true,
        |_| Ok(r"%SYSTEMROOT%\System32".into())
    )
    .is_err());
    for literal in [r"C:\Tools\100%", r"C:\Tools\100%%"] {
        assert_eq!(
            validate_then_expand_registry_path(&raw, true, |_| Ok(literal.into())).unwrap(),
            literal
        );
    }
    for unresolved in [r"C:\%MISSING%\bin", r"C:\%%MISSING%"] {
        assert!(validate_then_expand_registry_path(&raw, true, |_| Ok(unresolved.into())).is_err());
    }
    assert_eq!(
        validate_then_expand_registry_path(&[65], false, |_| panic!("REG_SZ must not expand"))
            .unwrap(),
        "A"
    );
}

#[cfg(test)]
#[test]
fn strict_registered_path_parser_rejects_unbalanced_or_inner_quotes() {
    let valid = strict_registered_path_entries(r#""C:\Program Files\Tools";C:\bin;"#).unwrap();
    assert_eq!(
        valid,
        vec![
            PathBuf::from(r"C:\Program Files\Tools"),
            PathBuf::from(r"C:\bin")
        ]
    );
    assert_eq!(
        strict_registered_path_entries(r#""C:\semi;colon"; C:\bin"#).unwrap(),
        vec![PathBuf::from(r"C:\semi;colon"), PathBuf::from(r"C:\bin")]
    );
    for bad in [
        r#""C:\bin"#,
        r#"C:\bin""#,
        r#"""C:\bin"""#,
        r#"C:\b"in"#,
        "relative",
    ] {
        assert!(
            strict_registered_path_entries(bad).is_err(),
            "malformed registered entry accepted"
        );
    }
}

#[cfg(test)]
#[test]
fn strict_inherited_windows_path_quotes_are_balanced_and_entry_scoped() {
    use std::ffi::OsStr;
    for valid in [
        r"C:\bin;C:\other",
        r#""C:\semi;colon";C:\bin"#,
        r#"C:\bin;"C:\Program Files\tool""#,
    ] {
        assert!(valid_inherited_windows_path_quotes(OsStr::new(valid)));
    }
    for bad in [
        r#"C:\bin""#,
        r#""C:\bin"#,
        r#"C:\b"in""#,
        r#""C:\bin"x"#,
        r#"""C:\bin"""#,
    ] {
        assert!(!valid_inherited_windows_path_quotes(OsStr::new(bad)));
    }
}

#[cfg(all(test, windows))]
#[test]
fn strict_lookup_does_not_scan_unmatched_inherited_quote() {
    use std::ffi::OsStr;
    assert_eq!(
        strict_codex_lookup(
            Some(OsStr::new(r#"C:\bin""#)),
            Some(".EXE"),
            || panic!("malformed inherited PATH"),
            |_| panic!("malformed inherited PATH")
        ),
        WindowsCodexLookup::Indeterminate
    );
}

#[cfg(all(test, windows))]
#[test]
fn local_search_directory_refuses_nonlocal_and_limits_queries() {
    use std::io::ErrorKind;
    let mut calls = 0;
    let mut budget = || {
        calls += 1;
        Ok(())
    };
    assert!(
        local_windows_search_directory(Path::new(r"\\not-a-server\share"), &mut budget).is_err()
    );
    assert_eq!(calls, 0, "UNC is rejected before any native query");
    let directory = tempfile::tempdir().unwrap();
    let mut budget = || Err(ErrorKind::TimedOut.into());
    assert_eq!(
        local_windows_search_directory(directory.path(), &mut budget)
            .unwrap_err()
            .kind(),
        ErrorKind::TimedOut
    );
    let mut budget = || Ok(());
    assert!(local_windows_search_directory(directory.path(), &mut budget).is_ok());
}
