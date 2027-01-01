//! Bounded image ingestion and private files owned by an ordinary session.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
};

pub(crate) const BODY_LIMIT: usize = 28 * 1024 * 1024;
const PER_FILE: usize = 5 * 1024 * 1024;
const TOTAL: usize = 20 * 1024 * 1024;
pub(crate) const MAX_IMAGES: usize = 8;
pub(crate) const MAX_SESSION_IMAGES: usize = 64;
pub(crate) const MAX_SESSION_IMAGE_BYTES: u64 = 100 * 1024 * 1024;
pub(crate) const LIVE_IMAGE_PREFIX: &str = "live-";

pub(crate) fn is_canonical_session_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.to_string() == id)
}

pub(crate) fn is_valid_bundle_image_name(name: &std::ffi::OsStr) -> bool {
    let Some((stem, extension)) = name.to_str().and_then(|name| name.split_once('.')) else {
        return false;
    };
    if !matches!(extension, "png" | "jpg" | "webp") {
        return false;
    }
    if stem.len() == 1
        && stem.as_bytes()[0].is_ascii_digit()
        && usize::from(stem.as_bytes()[0] - b'0') < MAX_IMAGES
    {
        return true;
    }
    stem.strip_prefix(LIVE_IMAGE_PREFIX)
        .is_some_and(is_canonical_session_id)
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ImageInput {
    pub name: String,
    pub mime_type: String,
    pub data_base64: String,
}
pub(crate) struct ValidatedImage {
    bytes: Vec<u8>,
    extension: &'static str,
}
pub(crate) fn validate(
    inputs: &[ImageInput],
    prompt: &str,
) -> Result<Vec<ValidatedImage>, &'static str> {
    if inputs.len() > MAX_IMAGES || prompt.len() > 65536 {
        return Err("Image requests allow eight images and 64 KiB of prompt text.");
    }
    let mut total = 0usize;
    let mut pixels = 0u64;
    let mut result = Vec::with_capacity(inputs.len());
    for input in inputs {
        if input.name.len() > 255 || input.data_base64.len() > PER_FILE.div_ceil(3) * 4 {
            return Err("Image name or data is too large.");
        }
        let bytes = STANDARD
            .decode(&input.data_base64)
            .map_err(|_| "Invalid image encoding.")?;
        total += bytes.len();
        if bytes.is_empty() || bytes.len() > PER_FILE || total > TOTAL {
            return Err("Images allow 5 MiB each and 20 MiB total.");
        }
        let format = image::guess_format(&bytes).map_err(|_| "Use PNG, JPEG, or WebP images.")?;
        let (mime, extension) = match format {
            image::ImageFormat::Png => ("image/png", "png"),
            image::ImageFormat::Jpeg => ("image/jpeg", "jpg"),
            image::ImageFormat::WebP => ("image/webp", "webp"),
            _ => return Err("Use PNG, JPEG, or WebP images."),
        };
        if input.mime_type != mime {
            return Err("Image type does not match its contents.");
        }
        let reader = image::ImageReader::with_format(Cursor::new(&bytes), format);
        let (width, height) = reader
            .into_dimensions()
            .map_err(|_| "Cannot read image dimensions.")?;
        let count = u64::from(width) * u64::from(height);
        pixels += count;
        if count == 0 || count > 16_000_000 || pixels > 40_000_000 {
            return Err(
                "Image dimensions exceed the 16 megapixel per-image or 40 megapixel total limit.",
            );
        }
        let mut reader = image::ImageReader::with_format(Cursor::new(&bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(width);
        limits.max_image_height = Some(height);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        // Drop each decoded surface before validating the next image.
        drop(
            reader
                .decode()
                .map_err(|_| "Image is corrupt or cannot be decoded within memory limits.")?,
        );
        result.push(ValidatedImage { bytes, extension });
    }
    Ok(result)
}

mod storage;
pub(crate) use storage::recover;
#[cfg(all(
    any(unix, all(windows, target_arch = "x86_64")),
    any(test, feature = "sqlite-activation")
))]
pub(crate) use storage::recover_with;
pub(crate) use storage::{bind_sql_cleanup, ImageCleanupGuard, SqlImageCleanup};
pub(crate) use storage::{prepare_cleanup, ImageBundle};

pub(crate) enum ImageDelivery {
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    NativeCodex,
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    NativeAntigravity,
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    NativeClaudeCode,
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    NativeOpenCode,
    #[cfg(all(windows, target_arch = "x86_64"))]
    NativeWindowsCodex(WindowsExecutable),
    #[cfg(all(windows, target_arch = "x86_64"))]
    NativeWindowsAntigravity(WindowsExecutable),
    #[cfg(all(windows, target_arch = "x86_64"))]
    NativeWindowsClaudeCode(WindowsExecutable),
}
#[cfg(all(windows, target_arch = "x86_64"))]
impl ImageDelivery {
    pub(crate) fn program(&self) -> &str {
        match self {
            Self::NativeWindowsCodex(executable)
            | Self::NativeWindowsAntigravity(executable)
            | Self::NativeWindowsClaudeCode(executable) => &executable.program,
        }
    }
}
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) struct WindowsExecutable {
    pub(crate) program: String,
    _parents: Vec<std::fs::File>,
    _file: std::fs::File,
}

/// Convert a Windows verbatim local drive path (`\\?\C:\...`) to an ordinary
/// drive-letter path (`C:\...`) when it fits within `MAX_PATH` and has no
/// verbatim-only components that Win32 path normalization would rewrite.
/// Leaves UNC, volume-GUID, long, or non-ordinary paths unchanged.
#[cfg(any(test, windows))]
pub(crate) fn windows_launch_program_path(raw: &str) -> &str {
    // Win32 `MAX_PATH` (260) includes the terminating UTF-16 NUL.
    const WINDOWS_MAX_PATH: usize = 260;

    let Some(stripped) = raw.strip_prefix(r"\\?\") else {
        return raw;
    };
    let bytes = stripped.as_bytes();
    if bytes.len() <= 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\'
    {
        return raw;
    }
    if stripped.encode_utf16().count() >= WINDOWS_MAX_PATH || stripped.contains('/') {
        return raw;
    }
    let relative = &stripped[3..];
    if relative.split('\\').any(|segment| {
        segment.is_empty() || matches!(segment, "." | "..") || segment.ends_with([' ', '.'])
    }) {
        return raw;
    }
    stripped
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl WindowsExecutable {
    fn pin(executable: &Path) -> Option<Self> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };

        let open_pinned_file = |path: &Path| {
            let file = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)
                .ok()?;
            let metadata = file.metadata().ok()?;
            if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            {
                return None;
            }
            Some(file)
        };

        let parents =
            crate::workspace_runtime::pin_windows_directory_path(executable.parent()?).ok()?;
        let file = open_pinned_file(executable)?;
        let raw = executable.to_str()?;
        let candidate = windows_launch_program_path(raw);
        let program = if candidate != raw {
            let same_file = (|| {
                let normalized = open_pinned_file(Path::new(candidate))?;
                let expected = crate::windows_fs::file_identity(&file).ok()?;
                let actual = crate::windows_fs::file_identity(&normalized).ok()?;
                (actual == expected).then_some(candidate)
            })();
            same_file.unwrap_or(raw).to_owned()
        } else {
            raw.to_owned()
        };
        Some(Self {
            program,
            _parents: parents,
            _file: file,
        })
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
mod windows_qualification;
#[cfg(all(test, windows, target_arch = "x86_64"))]
pub(crate) use windows_qualification::capture_fixture as capture_windows_image_fixture;

async fn delivery(
    harness: &str,
    command: &str,
    metadata_root: Option<&Path>,
) -> Option<ImageDelivery> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        match harness {
            "codex" => windows_codex_delivery(command, metadata_root?).await,
            "antigravity" => windows_antigravity_delivery(command, metadata_root?).await,
            "claude-code" => windows_claude_code_delivery(command, metadata_root?).await,
            _ => None,
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = metadata_root;
        // Compatible CLI upgrades inherit the qualified macOS arm64 routes.
        if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            return None;
        }
        match harness {
            "codex" => macos_codex_delivery(command).await,
            "antigravity" => macos_antigravity_delivery(command).await,
            "claude-code" => macos_claude_code_delivery(command).await,
            "opencode" => macos_opencode_delivery(command).await,
            _ => None,
        }
    }
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
async fn macos_codex_delivery(command: &str) -> Option<ImageDelivery> {
    use crate::harness::detect::{parse_version_token, probe_image_output};

    let tool = crate::harness::detect::probe_installed_tool(command)?;
    let version = probe_image_output(&tool.executable, "--version").await?;
    let parsed = [&version.stdout, &version.stderr]
        .into_iter()
        .filter_map(|stream| std::str::from_utf8(stream).ok())
        .find_map(parse_version_token)?;
    if parsed < (0, 163, 0) {
        return None;
    }
    let help = probe_image_output(&tool.executable, "--help").await?;
    image_help_matches(&help, has_codex_image_option).then_some(ImageDelivery::NativeCodex)
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
async fn macos_antigravity_delivery(command: &str) -> Option<ImageDelivery> {
    use crate::harness::detect::probe_image_output;

    let tool = crate::harness::detect::probe_installed_tool(command)?;
    let version = probe_image_output(&tool.executable, "--version").await?;
    if !is_qualified_antigravity_version_at_least(
        image_version_banner(&version)?,
        MACOS_ANTIGRAVITY_MIN_VERSION,
    ) {
        return None;
    }
    let help = probe_image_output(&tool.executable, "--help").await?;
    image_help_matches(&help, has_antigravity_prompt_interactive_option)
        .then_some(ImageDelivery::NativeAntigravity)
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
async fn macos_claude_code_delivery(command: &str) -> Option<ImageDelivery> {
    use crate::harness::detect::probe_image_output;

    let tool = crate::harness::detect::probe_installed_tool(command)?;
    let version = probe_image_output(&tool.executable, "--version").await?;
    if !is_qualified_claude_code_version(image_version_banner(&version)?) {
        return None;
    }
    let help = probe_image_output(&tool.executable, "--help").await?;
    image_help_matches(&help, has_claude_code_prompt_usage)
        .then_some(ImageDelivery::NativeClaudeCode)
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
async fn macos_opencode_delivery(command: &str) -> Option<ImageDelivery> {
    use crate::harness::detect::probe_image_output;

    let tool = crate::harness::detect::probe_installed_tool(command)?;
    let version = probe_image_output(&tool.executable, "--version").await?;
    if !is_qualified_opencode_version(image_version_banner(&version)?) {
        return None;
    }
    let help = probe_image_output(&tool.executable, "--help").await?;
    image_help_matches(&help, has_opencode_prompt_option).then_some(ImageDelivery::NativeOpenCode)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn pin_windows_executable(command: &str) -> Option<(PathBuf, WindowsExecutable)> {
    let tool = crate::harness::detect::probe_installed_tool(command)?;
    let is_exe = |path: &Path| {
        path.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
    };
    if !is_exe(&tool.executable) {
        return None;
    }
    let executable = std::fs::canonicalize(tool.executable).ok()?;
    if !is_exe(&executable) {
        return None;
    }
    let qualified = WindowsExecutable::pin(&executable)?;
    let launch_path = PathBuf::from(&qualified.program);
    Some((launch_path, qualified))
}

#[cfg(all(windows, target_arch = "x86_64"))]
async fn windows_codex_delivery(command: &str, metadata_root: &Path) -> Option<ImageDelivery> {
    use crate::harness::detect::probe_image_output;

    if !storage::supports_windows_images(metadata_root) {
        return None;
    }
    let (executable, qualified) = pin_windows_executable(command)?;
    let version = probe_image_output(&executable, "--version").await?;
    if !is_qualified_codex_version(image_version_banner(&version)?) {
        return None;
    }
    let help = probe_image_output(&executable, "--help").await?;
    image_help_matches(&help, has_codex_image_option)
        .then_some(ImageDelivery::NativeWindowsCodex(qualified))
}

#[cfg(all(windows, target_arch = "x86_64"))]
async fn windows_antigravity_delivery(
    command: &str,
    metadata_root: &Path,
) -> Option<ImageDelivery> {
    use crate::harness::detect::probe_image_output;

    if !storage::supports_windows_images(metadata_root) {
        return None;
    }
    let (executable, qualified) = pin_windows_executable(command)?;
    if !is_antigravity_executable(&executable) {
        return None;
    }
    let version = probe_image_output(&executable, "--version").await?;
    if !is_qualified_antigravity_version(image_version_banner(&version)?) {
        return None;
    }
    let help = probe_image_output(&executable, "--help").await?;
    image_help_matches(&help, has_antigravity_prompt_interactive_option)
        .then_some(ImageDelivery::NativeWindowsAntigravity(qualified))
}

#[cfg(all(windows, target_arch = "x86_64"))]
async fn windows_claude_code_delivery(
    command: &str,
    metadata_root: &Path,
) -> Option<ImageDelivery> {
    use crate::harness::detect::probe_image_output;

    if !storage::supports_windows_images(metadata_root) {
        return None;
    }
    let (executable, qualified) = pin_windows_executable(command)?;
    let version = probe_image_output(&executable, "--version").await?;
    if !is_qualified_claude_code_version(image_version_banner(&version)?) {
        return None;
    }
    let help = probe_image_output(&executable, "--help").await?;
    image_help_matches(&help, has_claude_code_prompt_usage)
        .then_some(ImageDelivery::NativeWindowsClaudeCode(qualified))
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
const WINDOWS_ANTIGRAVITY_MIN_VERSION: (u64, u64, u64) = (1, 5, 20);

#[cfg(any(test, not(all(windows, target_arch = "x86_64"))))]
const MACOS_ANTIGRAVITY_MIN_VERSION: (u64, u64, u64) = (1, 5, 25);

// Shared across macOS and Windows: the same CLI build, version banner format,
// and `--help` usage line exist on both platforms.
const CLAUDE_CODE_MIN_VERSION: (u64, u64, u64) = (2, 1, 332);

#[cfg(any(test, not(all(windows, target_arch = "x86_64"))))]
const MACOS_OPENCODE_MIN_VERSION: (u64, u64, u64) = (2, 4, 5);

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn is_antigravity_executable(executable: &Path) -> bool {
    executable
        .file_name()
        .is_some_and(|filename| filename.eq_ignore_ascii_case("agy.exe"))
}

fn stable_image_version(raw: &str) -> Option<(u64, u64, u64)> {
    let number = |part: &str| {
        if part.is_empty()
            || !part.bytes().all(|byte| byte.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return None;
        }
        part.parse::<u64>().ok()
    };
    let mut parts = raw.split('.');
    let version = (
        number(parts.next()?)?,
        number(parts.next()?)?,
        number(parts.next()?)?,
    );
    parts.next().is_none().then_some(version)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn is_qualified_codex_version(raw: &str) -> bool {
    raw.trim()
        .strip_prefix("codex-cli ")
        .and_then(stable_image_version)
        .is_some_and(|version| version >= (0, 172, 0))
}

fn is_qualified_antigravity_version_at_least(raw: &str, min_version: (u64, u64, u64)) -> bool {
    stable_image_version(raw.trim()).is_some_and(|version| version >= min_version)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn is_qualified_antigravity_version(raw: &str) -> bool {
    is_qualified_antigravity_version_at_least(raw, WINDOWS_ANTIGRAVITY_MIN_VERSION)
}

fn is_qualified_claude_code_version(raw: &str) -> bool {
    raw.trim()
        .strip_suffix(" (Claude Code)")
        .and_then(stable_image_version)
        .is_some_and(|version| version >= CLAUDE_CODE_MIN_VERSION)
}

#[cfg(any(test, not(all(windows, target_arch = "x86_64"))))]
fn is_qualified_opencode_version(raw: &str) -> bool {
    raw.trim()
        .strip_prefix("opencode v")
        .and_then(stable_image_version)
        .is_some_and(|version| version >= MACOS_OPENCODE_MIN_VERSION)
}

fn image_version_banner(output: &crate::probe_process::CapturedOutput) -> Option<&str> {
    let stdout = std::str::from_utf8(&output.stdout).ok()?.trim();
    let stderr = std::str::from_utf8(&output.stderr).ok()?.trim();
    match (stdout.is_empty(), stderr.is_empty()) {
        (false, true) => Some(stdout),
        (true, false) => Some(stderr),
        _ => None,
    }
}

fn image_help_matches(
    output: &crate::probe_process::CapturedOutput,
    matches: fn(&str) -> bool,
) -> bool {
    [&output.stdout, &output.stderr]
        .into_iter()
        .filter_map(|stream| std::str::from_utf8(stream).ok())
        .any(matches)
}

fn has_antigravity_prompt_interactive_option(help: &str) -> bool {
    help.lines().any(|line| {
        let mut words = line.split_whitespace();
        matches!(words.next(), Some("-i," | "--prompt-interactive"))
            && line
                .split_whitespace()
                .any(|word| word == "--prompt-interactive")
    })
}

fn has_claude_code_prompt_usage(help: &str) -> bool {
    help.lines().any(|line| {
        let mut words = line.split_whitespace();
        words.next() == Some("Usage:")
            && words.next() == Some("claude")
            && words.any(|word| word == "[prompt]")
    })
}

#[cfg(any(test, not(all(windows, target_arch = "x86_64"))))]
fn has_opencode_prompt_option(help: &str) -> bool {
    help.lines().any(|line| {
        let mut words = line.split_whitespace();
        matches!(words.next(), Some("--prompt," | "--prompt" | "-p,"))
            && line
                .split_whitespace()
                .any(|word| matches!(word, "--prompt" | "--prompt,"))
    })
}

fn has_codex_image_option(help: &str) -> bool {
    help.lines().any(|line| {
        let mut words = line.split_whitespace();
        matches!(words.next(), Some("-i," | "--image"))
            && line.split_whitespace().any(|word| word == "--image")
            && line.split_whitespace().any(|word| word == "<FILE>...")
    })
}
fn supports_antigravity_image_args(args: &[String], model_prefix: Option<&str>) -> bool {
    model_prefix.is_none() && (args.is_empty() || args == ["--model", "{model}"])
}
fn supports_opencode_image_args(args: &[String]) -> bool {
    args.is_empty()
        || args == ["--standalone"]
        || args == ["--model", "{model}"]
        || args == ["--standalone", "--model", "{model}"]
}

pub(crate) async fn delivery_for_harness(
    harness: Option<&crate::harness::registry::ResolvedHarness>,
    metadata_root: Option<&Path>,
) -> Option<ImageDelivery> {
    use crate::harness::definition::LaunchCapability;

    let harness = harness?;
    let id = harness.definition.id.as_str();
    let LaunchCapability::CommandTemplate {
        command,
        args,
        model_prefix,
    } = &harness.definition.launch
    else {
        return None;
    };
    if harness.definition.retired
        || (matches!(id, "antigravity" | "claude-code")
            && !supports_antigravity_image_args(args, model_prefix.as_deref()))
        || (id == "opencode" && !supports_opencode_image_args(args))
    {
        return None;
    }
    delivery(id, command, metadata_root).await
}

async fn supported_image_harnesses<T>(
    codex: impl std::future::Future<Output = Option<T>>,
    antigravity: impl std::future::Future<Output = Option<T>>,
    claude_code: impl std::future::Future<Output = Option<T>>,
    opencode: impl std::future::Future<Output = Option<T>>,
) -> Vec<&'static str> {
    let (codex, antigravity, claude_code, opencode) = tokio::join!(
        async { codex.await.is_some() },
        async { antigravity.await.is_some() },
        async { claude_code.await.is_some() },
        async { opencode.await.is_some() },
    );
    [
        ("codex", codex),
        ("antigravity", antigravity),
        ("claude-code", claude_code),
        ("opencode", opencode),
    ]
    .into_iter()
    .filter_map(|(id, supported)| supported.then_some(id))
    .collect()
}

#[derive(Default, Deserialize)]
pub(crate) struct CapabilityQuery {
    #[serde(default)]
    pub(crate) scope: Option<String>,
}

pub(crate) fn live_attach_supported(metadata_root: Option<&Path>) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        metadata_root.is_some_and(storage::supports_windows_images)
    }
    #[cfg(unix)]
    {
        let _ = metadata_root;
        true
    }
    #[cfg(not(any(unix, all(windows, target_arch = "x86_64"))))]
    {
        let _ = metadata_root;
        false
    }
}

pub(crate) async fn capabilities(
    axum::extract::State(state): axum::extract::State<std::sync::Arc<crate::AppState>>,
    axum::extract::Query(query): axum::extract::Query<CapabilityQuery>,
) -> axum::Json<serde_json::Value> {
    let metadata_root = state
        .workspace
        .lock()
        .unwrap()
        .as_ref()
        .map(|workspace| workspace.metadata.root_path());
    let live_attach = live_attach_supported(metadata_root.as_deref());
    if query.scope.as_deref() == Some("live") {
        return axum::Json(serde_json::json!({"version":1, "liveAttach":live_attach}));
    }
    let registry = state
        .harness_catalog
        .read()
        .expect("harness catalog lock poisoned")
        .clone();
    let supported = supported_image_harnesses(
        delivery_for_harness(registry.get("codex"), metadata_root.as_deref()),
        delivery_for_harness(registry.get("antigravity"), metadata_root.as_deref()),
        delivery_for_harness(registry.get("claude-code"), metadata_root.as_deref()),
        delivery_for_harness(registry.get("opencode"), metadata_root.as_deref()),
    )
    .await;
    axum::Json(
        serde_json::json!({"version":1, "supportedHarnesses":supported, "liveAttach":live_attach}),
    )
}

fn effective_image_prompt(prompt: &str) -> &str {
    if prompt.trim().is_empty() {
        "Describe the attached images."
    } else {
        prompt
    }
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn check_windows_command_line_limit(
    command: &crate::harness::CommandSpec,
    oversized_error: &'static str,
) -> Result<(), &'static str> {
    // Count a conservative upper bound for ConPTY's UTF-16 command line.
    // Escaping can double quotes and backslashes. Three units per argument
    // cover surrounding quotes and a separator, including the final NUL.
    const WINDOWS_COMMAND_LINE_LIMIT: usize = 32_767;
    let command_line_upper_bound: usize = std::iter::once(&command.program)
        .chain(&command.args)
        .map(|arg| {
            arg.encode_utf16().count()
                + arg
                    .bytes()
                    .filter(|&byte| matches!(byte, b'\\' | b'"'))
                    .count()
                + 3
        })
        .sum();
    if command_line_upper_bound > WINDOWS_COMMAND_LINE_LIMIT {
        return Err(oversized_error);
    }
    Ok(())
}

const WINDOWS_ANTIGRAVITY_COMMAND_LINE_ERROR: &str = "Windows Antigravity image startup exceeds the command-line limit. Shorten the prompt or remove attachments.";
const WINDOWS_CLAUDE_CODE_COMMAND_LINE_ERROR: &str = "Windows Claude Code image startup exceeds the command-line limit. Shorten the prompt or remove attachments.";

fn apply_antigravity_delivery(
    command: &mut crate::harness::CommandSpec,
    prompt: &str,
    paths: &[PathBuf],
) -> Result<String, &'static str> {
    use std::fmt::Write as _;

    let user_prompt = effective_image_prompt(prompt);
    let mut delivered = String::from(
        "Inspect the attached local image files in order using read_file before answering:\n",
    );
    for (index, path) in paths.iter().enumerate() {
        let _ = writeln!(delivered, "{}. {}", index + 1, path.display());
    }
    delivered.push('\n');
    delivered.push_str(user_prompt);
    command
        .args
        .push(format!("--prompt-interactive={delivered}"));
    #[cfg(all(windows, target_arch = "x86_64"))]
    check_windows_command_line_limit(command, WINDOWS_ANTIGRAVITY_COMMAND_LINE_ERROR)?;
    Ok(user_prompt.to_owned())
}

fn apply_claude_code_delivery(
    command: &mut crate::harness::CommandSpec,
    prompt: &str,
    paths: &[PathBuf],
) -> Result<String, &'static str> {
    use std::fmt::Write as _;

    let user_prompt = effective_image_prompt(prompt);
    let mut delivered = String::from(
        "Inspect the attached local image files in order using the Read tool before answering:\n",
    );
    for (index, path) in paths.iter().enumerate() {
        let _ = writeln!(delivered, "{}. {}", index + 1, path.display());
    }
    delivered.push('\n');
    delivered.push_str(user_prompt);
    command.args.push("--".into());
    command.args.push(delivered);
    #[cfg(all(windows, target_arch = "x86_64"))]
    check_windows_command_line_limit(command, WINDOWS_CLAUDE_CODE_COMMAND_LINE_ERROR)?;
    Ok(user_prompt.to_owned())
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn apply_opencode_delivery(
    command: &mut crate::harness::CommandSpec,
    prompt: &str,
    paths: &[PathBuf],
) -> String {
    use std::fmt::Write as _;

    let user_prompt = effective_image_prompt(prompt);
    let mut delivered = String::from(
        "Inspect the attached local image files in order using the read tool before answering:\n",
    );
    for (index, path) in paths.iter().enumerate() {
        let _ = writeln!(delivered, "{}. {}", index + 1, path.display());
    }
    delivered.push('\n');
    delivered.push_str(user_prompt);
    command.args.push(format!("--prompt={delivered}"));
    user_prompt.to_owned()
}

pub(crate) fn apply_delivery(
    route: &ImageDelivery,
    command: &mut crate::harness::CommandSpec,
    prompt: &str,
    paths: &[PathBuf],
) -> Result<String, &'static str> {
    match route {
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        ImageDelivery::NativeCodex => Ok(apply_codex_delivery(command, prompt, paths)),
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        ImageDelivery::NativeAntigravity => apply_antigravity_delivery(command, prompt, paths),
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        ImageDelivery::NativeClaudeCode => apply_claude_code_delivery(command, prompt, paths),
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        ImageDelivery::NativeOpenCode => Ok(apply_opencode_delivery(command, prompt, paths)),
        #[cfg(all(windows, target_arch = "x86_64"))]
        ImageDelivery::NativeWindowsCodex(_) => Ok(apply_codex_delivery(command, prompt, paths)),
        #[cfg(all(windows, target_arch = "x86_64"))]
        ImageDelivery::NativeWindowsAntigravity(_) => {
            apply_antigravity_delivery(command, prompt, paths)
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        ImageDelivery::NativeWindowsClaudeCode(_) => {
            apply_claude_code_delivery(command, prompt, paths)
        }
    }
}

fn apply_codex_delivery(
    command: &mut crate::harness::CommandSpec,
    prompt: &str,
    paths: &[PathBuf],
) -> String {
    let prompt = effective_image_prompt(prompt);
    for path in paths {
        command.args.push(format!("--image={}", path.display()));
    }
    command.args.push("--".into());
    command.args.push(prompt.to_owned());
    prompt.to_owned()
}
#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn windows_image_bundle_rolls_back_then_preserves_accepted_files_until_cleanup() {
        let root = tempfile::Builder::new()
            .prefix("image qualification é ")
            .tempdir()
            .unwrap();
        let id = "11111111-1111-4111-8111-111111111111";
        let publish = || {
            ImageBundle::publish(
                root.path(),
                id,
                vec![ValidatedImage {
                    bytes: b"validated fixture".to_vec(),
                    extension: "png",
                }],
            )
        };
        let bundle = publish().unwrap();
        let path = bundle.paths()[0].clone();
        assert_eq!(std::fs::read(&path).unwrap(), b"validated fixture");
        assert!(prepare_cleanup(root.path(), id).is_err());
        drop(bundle);
        assert!(!path.exists());

        let mut bundle = publish().unwrap();
        bundle.accept();
        drop(bundle);
        assert!(path.exists());
        assert!(publish().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"validated fixture");
        prepare_cleanup(root.path(), id)
            .unwrap()
            .unwrap()
            .remove()
            .unwrap();
        assert!(!path.exists());
        prepare_cleanup(root.path(), id)
            .unwrap()
            .unwrap()
            .remove()
            .unwrap();
    }
    #[tokio::test]
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    async fn codex_image_delivery_checks_minimum_version_and_installed_image_option() {
        // Catch upgrade lockouts, and accepting an installed tool without the image interface.
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("codex");
        for (version, help, exit, supported) in [
            ("0.163.0", "  -i, --image <FILE>...", 0, true),
            ("0.164.0", "  -i, --image <FILE>...", 0, true),
            ("0.166.0", "  -i, --image <FILE>...", 0, true),
            ("1.0.0", "  -i, --image <FILE>...", 0, true),
            ("0.162.0", "  -i, --image <FILE>...", 0, false),
            ("0.166.0-alpha", "  -i, --image <FILE>...", 0, false),
            ("unknown", "  -i, --image <FILE>...", 0, false),
            ("0.163.0", "Usage: codex [PROMPT]", 0, false),
            ("0.166.0", "  --image-cache <FILE>", 0, false),
            ("0.166.0", "  -i, --image <FILE>...", 1, false),
        ] {
            std::fs::write(&bin, format!(
                "#!/bin/sh\ncase \"$1\" in\n--version) echo 'codex-cli {version}';;\n--help) echo '{help}'; exit {exit};;\n*) exit 2;;\nesac\n"
            )).unwrap();
            crate::test_support::make_test_executable(&bin);
            assert_eq!(
                delivery("codex", bin.to_str().unwrap(), None)
                    .await
                    .is_some(),
                supported,
                "version={version}, help={help}, exit={exit}"
            );
        }
        assert!(delivery("generic-shell", bin.to_str().unwrap(), None)
            .await
            .is_none());
        assert!(delivery("codex", "/nonexistent/codex", None)
            .await
            .is_none());
    }

    #[tokio::test]
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    async fn macos_codex_image_delivery_uses_cold_probe_budget_and_tolerates_stderr_warning() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("codex");
        let write_script = |script: &str| {
            std::fs::write(&bin, format!("#!/bin/sh\n{script}\n")).unwrap();
            crate::test_support::make_test_executable(&bin);
        };
        let command = bin.to_str().unwrap();

        // A cold CLI startup exceeding the legacy 3s probe timeout (but within the 6s image
        // probe budget) with a benign stderr warning must still be admitted.
        write_script(
            "case \"$1\" in\n--version) sleep 3.5; printf 'WARNING: path alias exists\\n' >&2; printf 'codex-cli 0.177.4\\n';;\n--help) printf '  -i, --image <FILE>...\\n';;\n*) exit 2;;\nesac",
        );
        assert!(
            delivery("codex", command, None).await.is_some(),
            "cold >3s Codex version probe with stderr warning should succeed within 6s budget"
        );

        // Non-zero --version exit must be rejected.
        write_script(
            "case \"$1\" in\n--version) printf 'codex-cli 0.177.4\\n'; exit 1;;\n--help) printf '  -i, --image <FILE>...\\n';;\n*) exit 2;;\nesac",
        );
        assert!(
            delivery("codex", command, None).await.is_none(),
            "non-zero Codex --version exit must be rejected"
        );
    }

    #[tokio::test]
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    async fn macos_antigravity_image_delivery_checks_minimum_version_streams_and_prompt_interactive_option(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("agy");
        let write_script = |script: &str| {
            std::fs::write(&bin, format!("#!/bin/sh\n{script}\n")).unwrap();
            crate::test_support::make_test_executable(&bin);
        };
        let command = bin.to_str().unwrap();

        for (label, script, expected) in [
            (
                "1.5.25 stdout version + stderr help (matches real agy)",
                "case \"$1\" in\n--version) printf '1.5.25\\n';;\n--help) printf '  --prompt-interactive  Run an initial prompt\\n' >&2;;\n*) exit 2;;\nesac",
                true,
            ),
            (
                "1.5.26 stdout version + stdout help",
                "case \"$1\" in\n--version) printf '1.5.26\\n';;\n--help) printf '  -i, --prompt-interactive <PROMPT>\\n';;\n*) exit 2;;\nesac",
                true,
            ),
            (
                "2.0.0 stderr version + stdout help",
                "case \"$1\" in\n--version) printf '2.0.0\\n' >&2;;\n--help) printf '  --prompt-interactive  Run interactively\\n';;\n*) exit 2;;\nesac",
                true,
            ),
            (
                "1.5.24 below macOS floor",
                "case \"$1\" in\n--version) printf '1.5.24\\n';;\n--help) printf '  --prompt-interactive\\n' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "1.5.20 Windows floor below macOS floor",
                "case \"$1\" in\n--version) printf '1.5.20\\n';;\n--help) printf '  --prompt-interactive\\n' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "prerelease rejected",
                "case \"$1\" in\n--version) printf '1.5.25-beta\\n';;\n--help) printf '  --prompt-interactive\\n' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "non-exact banner rejected",
                "case \"$1\" in\n--version) printf 'agy 1.5.25\\n';;\n--help) printf '  --prompt-interactive\\n' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "dual-stream version rejected",
                "case \"$1\" in\n--version) printf '1.5.25\\n'; printf 'warning\\n' >&2;;\n--help) printf '  --prompt-interactive\\n' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "version non-zero exit rejected",
                "case \"$1\" in\n--version) printf '1.5.25\\n'; exit 1;;\n--help) printf '  --prompt-interactive\\n' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "missing help flag rejected",
                "case \"$1\" in\n--version) printf '1.5.25\\n';;\n--help) printf 'Usage of agy:\\n  --print\\n' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "prefix-only help flag rejected",
                "case \"$1\" in\n--version) printf '1.5.25\\n';;\n--help) printf '  --prompt-interactive-extra\\n' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "split-stream help flag rejected",
                "case \"$1\" in\n--version) printf '1.5.25\\n';;\n--help) printf '  --prompt-'; printf 'interactive\\n' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "help non-zero exit rejected",
                "case \"$1\" in\n--version) printf '1.5.25\\n';;\n--help) printf '  --prompt-interactive\\n' >&2; exit 1;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "help overflow rejected",
                "case \"$1\" in\n--version) printf '1.5.25\\n';;\n--help) printf '  --prompt-interactive\\n' >&2; dd if=/dev/zero bs=1024 count=70 2>/dev/null | tr '\\0' 'x' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
        ] {
            write_script(script);
            assert_eq!(
                delivery("antigravity", command, None).await.is_some(),
                expected,
                "{label}"
            );
        }

        assert!(delivery("antigravity", "/nonexistent/agy", None)
            .await
            .is_none());
    }

    #[tokio::test]
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    async fn macos_claude_code_image_delivery_checks_minimum_version_streams_and_prompt_usage() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("claude");
        let write_script = |script: &str| {
            std::fs::write(&bin, format!("#!/bin/sh\n{script}\n")).unwrap();
            crate::test_support::make_test_executable(&bin);
        };
        let command = bin.to_str().unwrap();

        for (label, script, expected) in [
            (
                "2.1.332 stdout version + stdout help (matches real claude)",
                "case \"$1\" in\n--version) printf '2.1.332 (Claude Code)\\n';;\n--help) printf 'Usage: claude [options] [command] [prompt]\\n';;\n*) exit 2;;\nesac",
                true,
            ),
            (
                "2.2.0 upgrade accepted",
                "case \"$1\" in\n--version) printf '2.2.0 (Claude Code)\\n';;\n--help) printf 'Usage: claude [options] [prompt]\\n';;\n*) exit 2;;\nesac",
                true,
            ),
            (
                "2.1.331 below floor rejected",
                "case \"$1\" in\n--version) printf '2.1.331 (Claude Code)\\n';;\n--help) printf 'Usage: claude [options] [command] [prompt]\\n';;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "prerelease rejected",
                "case \"$1\" in\n--version) printf '2.1.332-beta.1 (Claude Code)\\n';;\n--help) printf 'Usage: claude [options] [command] [prompt]\\n';;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "missing Claude Code suffix rejected",
                "case \"$1\" in\n--version) printf '2.1.332\\n';;\n--help) printf 'Usage: claude [options] [command] [prompt]\\n';;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "dual-stream version rejected",
                "case \"$1\" in\n--version) printf '2.1.332 (Claude Code)\\n'; printf 'warning\\n' >&2;;\n--help) printf 'Usage: claude [options] [command] [prompt]\\n';;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "missing [prompt] in help rejected",
                "case \"$1\" in\n--version) printf '2.1.332 (Claude Code)\\n';;\n--help) printf 'Usage: claude [options] [command]\\n';;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "split-stream help rejected",
                "case \"$1\" in\n--version) printf '2.1.332 (Claude Code)\\n';;\n--help) printf 'Usage: claude '; printf '[prompt]\\n' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "help non-zero exit rejected",
                "case \"$1\" in\n--version) printf '2.1.332 (Claude Code)\\n';;\n--help) printf 'Usage: claude [options] [command] [prompt]\\n'; exit 1;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "help overflow rejected",
                "case \"$1\" in\n--version) printf '2.1.332 (Claude Code)\\n';;\n--help) printf 'Usage: claude [options] [command] [prompt]\\n'; dd if=/dev/zero bs=1024 count=70 2>/dev/null | tr '\\0' 'x';;\n*) exit 2;;\nesac",
                false,
            ),
        ] {
            write_script(script);
            assert_eq!(
                delivery("claude-code", command, None).await.is_some(),
                expected,
                "{label}"
            );
        }

        assert!(delivery("claude-code", "/nonexistent/claude", None)
            .await
            .is_none());
    }

    #[tokio::test]
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    async fn macos_opencode_image_delivery_checks_minimum_version_streams_and_prompt_option() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("opencode");
        let write_script = |script: &str| {
            std::fs::write(&bin, format!("#!/bin/sh\n{script}\n")).unwrap();
            crate::test_support::make_test_executable(&bin);
        };
        let command = bin.to_str().unwrap();

        for (label, script, expected) in [
            (
                "2.4.5 stdout version + stdout help (matches real opencode)",
                "case \"$1\" in\n--version) printf 'opencode v2.4.5\\n';;\n--help) printf '  --prompt, -p string     Prompt to use\\n';;\n*) exit 2;;\nesac",
                true,
            ),
            (
                "2.5.0 upgrade accepted",
                "case \"$1\" in\n--version) printf 'opencode v2.5.0\\n';;\n--help) printf '  -p, --prompt string     Prompt to use\\n';;\n*) exit 2;;\nesac",
                true,
            ),
            (
                "2.4.4 below floor rejected",
                "case \"$1\" in\n--version) printf 'opencode v2.4.4\\n';;\n--help) printf '  --prompt, -p string     Prompt to use\\n';;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "prerelease rejected",
                "case \"$1\" in\n--version) printf 'opencode v2.4.5-rc.1\\n';;\n--help) printf '  --prompt, -p string     Prompt to use\\n';;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "missing opencode v prefix rejected",
                "case \"$1\" in\n--version) printf '2.4.5\\n';;\n--help) printf '  --prompt, -p string     Prompt to use\\n';;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "dual-stream version rejected",
                "case \"$1\" in\n--version) printf 'opencode v2.4.5\\n'; printf 'warning\\n' >&2;;\n--help) printf '  --prompt, -p string     Prompt to use\\n';;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "missing --prompt flag rejected",
                "case \"$1\" in\n--version) printf 'opencode v2.4.5\\n';;\n--help) printf '  --standalone            Run private server\\n';;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "split-stream help rejected",
                "case \"$1\" in\n--version) printf 'opencode v2.4.5\\n';;\n--help) printf '  --pro'; printf 'mpt, -p string\\n' >&2;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "help non-zero exit rejected",
                "case \"$1\" in\n--version) printf 'opencode v2.4.5\\n';;\n--help) printf '  --prompt, -p string     Prompt to use\\n'; exit 1;;\n*) exit 2;;\nesac",
                false,
            ),
            (
                "help overflow rejected",
                "case \"$1\" in\n--version) printf 'opencode v2.4.5\\n';;\n--help) printf '  --prompt, -p string     Prompt to use\\n'; dd if=/dev/zero bs=1024 count=70 2>/dev/null | tr '\\0' 'x';;\n*) exit 2;;\nesac",
                false,
            ),
        ] {
            write_script(script);
            assert_eq!(
                delivery("opencode", command, None).await.is_some(),
                expected,
                "{label}"
            );
        }

        assert!(delivery("opencode", "/nonexistent/opencode", None)
            .await
            .is_none());
    }

    #[test]
    fn opencode_delivery_requires_qualified_version_prompt_option_and_stock_args() {
        for version in [
            "opencode v2.4.5",
            "opencode v2.4.5\n",
            "opencode v2.5.0",
            "opencode v3.0.0",
        ] {
            assert!(
                is_qualified_opencode_version(version),
                "expected qualified OpenCode version for {version:?}"
            );
        }
        for version in [
            "opencode v2.4.4",
            "opencode v2.0.0",
            "opencode v2.4.5-beta",
            "opencode v2.4.5+meta",
            "2.4.5",
            "opencode 2.4.5",
            "warning\nopencode v2.4.5",
            "",
        ] {
            assert!(
                !is_qualified_opencode_version(version),
                "expected rejected OpenCode version for {version:?}"
            );
        }
        for help in [
            "  --prompt, -p string     Prompt to use",
            "  -p, --prompt <PROMPT>",
            "  --prompt string",
        ] {
            assert!(
                has_opencode_prompt_option(help),
                "expected OpenCode help match for {help:?}"
            );
        }
        for help in [
            "  -p string               Short alias",
            "  --prompt-extra string   Unrelated flag",
            "  --standalone            Run private server",
            "",
        ] {
            assert!(
                !has_opencode_prompt_option(help),
                "expected OpenCode help rejection for {help:?}"
            );
        }
        for args in [
            vec![],
            vec!["--standalone".into()],
            vec!["--model".into(), "{model}".into()],
            vec!["--standalone".into(), "--model".into(), "{model}".into()],
        ] {
            assert!(supports_opencode_image_args(&args), "{args:?}");
        }
        for args in [
            vec!["run".into()],
            vec!["--prompt=other".into()],
            vec!["-p".into()],
            vec!["--auto".into()],
            vec!["--".into()],
        ] {
            assert!(!supports_opencode_image_args(&args), "{args:?}");
        }
    }

    #[test]
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    fn unix_opencode_image_delivery_builds_prompt_flag_and_returns_clean_label() {
        let paths = [
            PathBuf::from("/tmp/image qualification é/0.png"),
            PathBuf::from("/tmp/image qualification é/1.jpg"),
        ];
        let mut command = crate::harness::CommandSpec {
            program: "opencode".into(),
            args: vec!["--standalone".into()],
            cwd: "/tmp/repo".into(),
        };
        let label_prompt = apply_delivery(
            &ImageDelivery::NativeOpenCode,
            &mut command,
            "--literal compare these images",
            &paths,
        )
        .unwrap();
        assert_eq!(label_prompt, "--literal compare these images");
        assert_eq!(command.args.len(), 2);
        assert_eq!(command.args[0], "--standalone");
        let delivered = command.args[1]
            .strip_prefix("--prompt=")
            .expect("opencode delivery must use --prompt=<prompt>");
        let first = delivered
            .find("/tmp/image qualification é/0.png")
            .expect("first image path present verbatim");
        let second = delivered
            .find("/tmp/image qualification é/1.jpg")
            .expect("second image path present verbatim");
        assert!(first < second, "image paths must remain in order");
        assert!(delivered.contains("read"));
        assert!(delivered.ends_with("--literal compare these images"));

        let mut image_only_command = crate::harness::CommandSpec {
            program: "opencode".into(),
            args: vec![],
            cwd: "/tmp/repo".into(),
        };
        let image_only_label = apply_delivery(
            &ImageDelivery::NativeOpenCode,
            &mut image_only_command,
            "   ",
            &paths[..1],
        )
        .unwrap();
        assert_eq!(image_only_label, "Describe the attached images.");
        let delivered = image_only_command.args[0]
            .strip_prefix("--prompt=")
            .expect("image-only opencode delivery must use --prompt=<prompt>");
        assert!(delivered.ends_with("Describe the attached images."));
    }

    #[tokio::test]
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    async fn macos_opencode_discovery_and_start_recheck_stock_args_and_eligibility() {
        use crate::harness::{
            definition::{
                BuiltinDocument, HarnessUserDocument, LaunchCapability, EMBEDDED_BUILTINS,
            },
            registry::resolve_document,
        };
        use crate::session_application::{CreateSessionCommand, SessionApplication, SessionError};
        use std::sync::Arc;

        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("opencode");
        let write_opencode = |version: &str| {
            std::fs::write(
                &bin,
                format!(
                    "#!/bin/sh\ncase \"$1\" in\n--version) printf 'opencode v{version}\\n';;\n--help) printf '  --prompt, -p string     Prompt to use\\n';;\n*) exit 2;;\nesac\n"
                ),
            )
            .unwrap();
            crate::test_support::make_test_executable(&bin);
        };
        write_opencode("2.4.5");

        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let configure = |extra_args: Option<Vec<String>>| {
            let mut builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
            let tool = builtins
                .builtins
                .iter_mut()
                .find(|tool| tool.id == "opencode")
                .unwrap();
            let LaunchCapability::CommandTemplate { command, args, .. } = &mut tool.launch else {
                panic!("opencode builtin must use CommandTemplate");
            };
            *command = bin.to_str().unwrap().to_owned();
            if let Some(custom_args) = extra_args {
                *args = custom_args;
            }
            let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
            *state.harness_catalog.write().unwrap() = Arc::new(registry);
        };

        configure(None);
        let axum::Json(discovered) = capabilities(
            axum::extract::State(state.clone()),
            axum::extract::Query(CapabilityQuery::default()),
        )
        .await;
        assert!(discovered["supportedHarnesses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == "opencode"));

        for extra_args in [vec!["run".into()], vec!["--auto".into()]] {
            configure(Some(extra_args));
            let axum::Json(discovered) = capabilities(
                axum::extract::State(state.clone()),
                axum::extract::Query(CapabilityQuery::default()),
            )
            .await;
            assert!(!discovered["supportedHarnesses"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id == "opencode"));
            let rejected = SessionApplication::new(state.clone())
                .create_session(CreateSessionCommand {
                    harness_id: Some("opencode".into()),
                    expected_workspace_path: Some(root.path().display().to_string()),
                    initial_images: vec![png()],
                    ..Default::default()
                })
                .await;
            assert!(
                matches!(rejected, Err(SessionError::BadRequest(message)) if message.starts_with("Image context is not verified"))
            );
        }

        configure(None);
        write_opencode("2.4.4");
        let rejected = SessionApplication::new(state.clone())
            .create_session(CreateSessionCommand {
                harness_id: Some("opencode".into()),
                expected_workspace_path: Some(root.path().display().to_string()),
                initial_images: vec![png()],
                ..Default::default()
            })
            .await;
        assert!(
            matches!(rejected, Err(SessionError::BadRequest(message)) if message.starts_with("Image context is not verified"))
        );
        assert!(state.sessions.lock().unwrap().is_empty());
        assert!(!root.path().join(".orkworks-test/session-images").exists());
    }

    #[test]
    fn claude_code_delivery_requires_qualified_version_and_prompt_usage() {
        for version in [
            "2.1.332 (Claude Code)",
            "2.1.332 (Claude Code)\n",
            "2.2.0 (Claude Code)",
            "3.0.0 (Claude Code)",
        ] {
            assert!(
                is_qualified_claude_code_version(version),
                "expected qualified Claude Code version for {version:?}"
            );
        }
        for version in [
            "2.1.331 (Claude Code)",
            "2.1.292 (Claude Code)",
            "2.1.332-beta (Claude Code)",
            "2.1.332+meta (Claude Code)",
            "2.1.332",
            "warning\n2.1.332 (Claude Code)",
            "",
        ] {
            assert!(
                !is_qualified_claude_code_version(version),
                "expected rejected Claude Code version for {version:?}"
            );
        }
        for help in [
            "Usage: claude [options] [command] [prompt]",
            "Usage: claude [options] [prompt]",
        ] {
            assert!(
                has_claude_code_prompt_usage(help),
                "expected Claude Code help match for {help:?}"
            );
        }
        for help in [
            "Usage: claude [options] [command]",
            "Usage: other [options] [prompt]",
            "  prompt   Your prompt",
            "",
        ] {
            assert!(
                !has_claude_code_prompt_usage(help),
                "expected Claude Code help rejection for {help:?}"
            );
        }
    }

    #[test]
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    fn unix_claude_code_image_delivery_builds_positional_prompt_and_returns_clean_label() {
        let paths = [
            PathBuf::from("/tmp/image qualification é/0.png"),
            PathBuf::from("/tmp/image qualification é/1.jpg"),
        ];
        let mut command = crate::harness::CommandSpec {
            program: "claude".into(),
            args: vec!["--model".into(), "sonnet".into()],
            cwd: "/tmp/repo".into(),
        };
        let label_prompt = apply_delivery(
            &ImageDelivery::NativeClaudeCode,
            &mut command,
            "--literal compare these images",
            &paths,
        )
        .unwrap();
        assert_eq!(label_prompt, "--literal compare these images");
        assert_eq!(command.args.len(), 4);
        assert_eq!(command.args[0], "--model");
        assert_eq!(command.args[1], "sonnet");
        assert_eq!(command.args[2], "--");
        let delivered = &command.args[3];
        let first = delivered
            .find("/tmp/image qualification é/0.png")
            .expect("first image path present verbatim");
        let second = delivered
            .find("/tmp/image qualification é/1.jpg")
            .expect("second image path present verbatim");
        assert!(first < second, "image paths must remain in order");
        assert!(delivered.contains("Read"));
        assert!(delivered.ends_with("--literal compare these images"));

        let mut image_only_command = crate::harness::CommandSpec {
            program: "claude".into(),
            args: vec![],
            cwd: "/tmp/repo".into(),
        };
        let image_only_label = apply_delivery(
            &ImageDelivery::NativeClaudeCode,
            &mut image_only_command,
            "   ",
            &paths[..1],
        )
        .unwrap();
        assert_eq!(image_only_label, "Describe the attached images.");
        assert_eq!(image_only_command.args[0], "--");
        assert!(image_only_command.args[1].ends_with("Describe the attached images."));
    }

    #[test]
    fn claude_code_image_delivery_builds_positional_prompt_with_windows_paths() {
        let paths = vec![
            PathBuf::from(r"C:\Users\alice\image qualification é\session-images\id\0.png"),
            PathBuf::from(r"C:\Users\alice\image qualification é\session-images\id\1.jpg"),
        ];
        let mut command = crate::harness::CommandSpec {
            program: "claude.exe".into(),
            args: vec!["--model".into(), "sonnet".into()],
            cwd: r"C:\repo".into(),
        };
        let label_prompt =
            apply_claude_code_delivery(&mut command, "Compare these two screenshots.", &paths)
                .unwrap();
        assert_eq!(label_prompt, "Compare these two screenshots.");
        assert_eq!(command.args.len(), 4);
        assert_eq!(command.args[0], "--model");
        assert_eq!(command.args[1], "sonnet");
        assert_eq!(command.args[2], "--");
        let delivered = &command.args[3];
        let first = delivered
            .find(r"C:\Users\alice\image qualification é\session-images\id\0.png")
            .expect("first image path present verbatim");
        let second = delivered
            .find(r"C:\Users\alice\image qualification é\session-images\id\1.jpg")
            .expect("second image path present verbatim");
        assert!(first < second, "image paths must remain in order");
        assert!(delivered.contains("Read"));
        assert!(delivered.ends_with("Compare these two screenshots."));

        let mut image_only_command = crate::harness::CommandSpec {
            program: "claude.exe".into(),
            args: vec![],
            cwd: r"C:\repo".into(),
        };
        let image_only_label =
            apply_claude_code_delivery(&mut image_only_command, "   ", &paths[..1]).unwrap();
        assert_eq!(image_only_label, "Describe the attached images.");
        assert_eq!(image_only_command.args[0], "--");
        assert!(image_only_command.args[1].ends_with("Describe the attached images."));
    }

    #[test]
    fn claude_code_image_delivery_rejects_windows_argv_that_cannot_fit() {
        let paths = [PathBuf::from(r"C:\private images\0.png")];
        for prompt in [
            "a".repeat(32_768),
            "😀".repeat(16_384),
            r#"\""#.repeat(9_000),
        ] {
            let mut command = crate::harness::CommandSpec {
                program: r"C:\Users\alice\.local\bin\claude.exe".into(),
                args: vec!["--model".into(), "sonnet".into()],
                cwd: r"C:\repo".into(),
            };
            #[cfg(all(windows, target_arch = "x86_64"))]
            assert!(apply_claude_code_delivery(&mut command, &prompt, &paths).is_err());
            #[cfg(not(all(windows, target_arch = "x86_64")))]
            {
                apply_claude_code_delivery(&mut command, &prompt, &paths).unwrap();
                assert!(check_windows_command_line_limit(
                    &command,
                    WINDOWS_CLAUDE_CODE_COMMAND_LINE_ERROR
                )
                .is_err());
            }
        }
    }

    #[tokio::test]
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    async fn macos_claude_code_discovery_and_start_recheck_stock_args_and_eligibility() {
        use crate::harness::{
            definition::{
                BuiltinDocument, HarnessUserDocument, LaunchCapability, EMBEDDED_BUILTINS,
            },
            registry::resolve_document,
        };
        use crate::session_application::{CreateSessionCommand, SessionApplication, SessionError};
        use std::sync::Arc;

        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("claude");
        let write_claude = |version: &str| {
            std::fs::write(
                &bin,
                format!(
                    "#!/bin/sh\ncase \"$1\" in\n--version) printf '{version} (Claude Code)\\n';;\n--help) printf 'Usage: claude [options] [command] [prompt]\\n';;\n*) exit 2;;\nesac\n"
                ),
            )
            .unwrap();
            crate::test_support::make_test_executable(&bin);
        };
        write_claude("2.1.332");

        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let configure = |extra_args: Option<Vec<String>>, prefix: Option<String>| {
            let mut builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
            let tool = builtins
                .builtins
                .iter_mut()
                .find(|tool| tool.id == "claude-code")
                .unwrap();
            let LaunchCapability::CommandTemplate {
                command,
                args,
                model_prefix,
            } = &mut tool.launch
            else {
                panic!("claude-code builtin must use CommandTemplate");
            };
            *command = bin.to_str().unwrap().to_owned();
            if let Some(custom_args) = extra_args {
                *args = custom_args;
            }
            *model_prefix = prefix;
            let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
            *state.harness_catalog.write().unwrap() = Arc::new(registry);
        };

        configure(None, None);
        let axum::Json(discovered) = capabilities(
            axum::extract::State(state.clone()),
            axum::extract::Query(CapabilityQuery::default()),
        )
        .await;
        assert!(discovered["supportedHarnesses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == "claude-code"));

        for (extra_args, prefix) in [
            (Some(vec!["--print".into()]), None),
            (None, Some("prefix/".into())),
        ] {
            configure(extra_args, prefix);
            let axum::Json(discovered) = capabilities(
                axum::extract::State(state.clone()),
                axum::extract::Query(CapabilityQuery::default()),
            )
            .await;
            assert!(!discovered["supportedHarnesses"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id == "claude-code"));
            let rejected = SessionApplication::new(state.clone())
                .create_session(CreateSessionCommand {
                    harness_id: Some("claude-code".into()),
                    expected_workspace_path: Some(root.path().display().to_string()),
                    initial_images: vec![png()],
                    ..Default::default()
                })
                .await;
            assert!(
                matches!(rejected, Err(SessionError::BadRequest(message)) if message.starts_with("Image context is not verified"))
            );
        }

        configure(None, None);
        write_claude("2.1.331");
        let rejected = SessionApplication::new(state.clone())
            .create_session(CreateSessionCommand {
                harness_id: Some("claude-code".into()),
                expected_workspace_path: Some(root.path().display().to_string()),
                initial_images: vec![png()],
                ..Default::default()
            })
            .await;
        assert!(
            matches!(rejected, Err(SessionError::BadRequest(message)) if message.starts_with("Image context is not verified"))
        );
        assert!(state.sessions.lock().unwrap().is_empty());
        assert!(!root.path().join(".orkworks-test/session-images").exists());
    }

    #[tokio::test]
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    async fn macos_antigravity_discovery_and_start_recheck_stock_args_and_eligibility() {
        use crate::harness::{
            definition::{
                BuiltinDocument, HarnessUserDocument, LaunchCapability, EMBEDDED_BUILTINS,
            },
            registry::resolve_document,
        };
        use crate::session_application::{CreateSessionCommand, SessionApplication, SessionError};
        use std::sync::Arc;

        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("agy");
        let write_agy = |version: &str| {
            std::fs::write(
                &bin,
                format!(
                    "#!/bin/sh\ncase \"$1\" in\n--version) printf '{version}\\n';;\n--help) printf '  --prompt-interactive  Run interactively\\n' >&2;;\n*) exit 2;;\nesac\n"
                ),
            )
            .unwrap();
            crate::test_support::make_test_executable(&bin);
        };
        write_agy("1.5.25");

        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let configure = |extra_args: Option<Vec<String>>, prefix: Option<String>| {
            let mut builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
            let tool = builtins
                .builtins
                .iter_mut()
                .find(|tool| tool.id == "antigravity")
                .unwrap();
            let LaunchCapability::CommandTemplate {
                command,
                args,
                model_prefix,
            } = &mut tool.launch
            else {
                panic!("antigravity builtin must use CommandTemplate");
            };
            *command = bin.to_str().unwrap().to_owned();
            if let Some(custom_args) = extra_args {
                *args = custom_args;
            }
            *model_prefix = prefix;
            let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
            *state.harness_catalog.write().unwrap() = Arc::new(registry);
        };

        configure(None, None);
        let axum::Json(discovered) = capabilities(
            axum::extract::State(state.clone()),
            axum::extract::Query(CapabilityQuery::default()),
        )
        .await;
        assert!(discovered["supportedHarnesses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == "antigravity"));

        // Non-stock launch arguments or model prefix disable both discovery and Start.
        for (extra_args, prefix) in [
            (Some(vec!["--print".into()]), None),
            (None, Some("prefix/".into())),
        ] {
            configure(extra_args, prefix);
            let axum::Json(discovered) = capabilities(
                axum::extract::State(state.clone()),
                axum::extract::Query(CapabilityQuery::default()),
            )
            .await;
            assert!(!discovered["supportedHarnesses"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id == "antigravity"));
            let rejected = SessionApplication::new(state.clone())
                .create_session(CreateSessionCommand {
                    harness_id: Some("antigravity".into()),
                    expected_workspace_path: Some(root.path().display().to_string()),
                    initial_images: vec![png()],
                    ..Default::default()
                })
                .await;
            assert!(
                matches!(rejected, Err(SessionError::BadRequest(message)) if message.starts_with("Image context is not verified"))
            );
        }

        // Restoring stock arguments then downgrading the binary below 1.5.25 fails Start closed.
        configure(None, None);
        write_agy("1.5.24");
        let rejected = SessionApplication::new(state.clone())
            .create_session(CreateSessionCommand {
                harness_id: Some("antigravity".into()),
                expected_workspace_path: Some(root.path().display().to_string()),
                initial_images: vec![png()],
                ..Default::default()
            })
            .await;
        assert!(
            matches!(rejected, Err(SessionError::BadRequest(message)) if message.starts_with("Image context is not verified"))
        );
        assert!(state.sessions.lock().unwrap().is_empty());
        assert!(!root.path().join(".orkworks-test/session-images").exists());
    }

    #[test]
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    fn unix_antigravity_image_delivery_accepts_prompts_above_windows_conpty_limit() {
        let paths = [PathBuf::from("/tmp/private images é/0.png")];
        let prompt = "a".repeat(40_000);
        let mut command = crate::harness::CommandSpec {
            program: "agy".into(),
            args: vec!["--model".into(), "gemini-4-neon-high".into()],
            cwd: "/tmp/repo".into(),
        };
        let label_prompt = apply_delivery(
            &ImageDelivery::NativeAntigravity,
            &mut command,
            &prompt,
            &paths,
        )
        .expect(
            "macOS/Unix Antigravity delivery should allow prompts within the 64 KiB spec limit",
        );
        assert_eq!(label_prompt, prompt);
        let delivered = command.args[2]
            .strip_prefix("--prompt-interactive=")
            .expect("antigravity delivery must use --prompt-interactive=<prompt>");
        assert!(delivered.contains("/tmp/private images é/0.png"));
        assert!(delivered.ends_with(&prompt));
    }
    fn remove_bundle(root: &std::path::Path, id: &str) -> std::io::Result<()> {
        if let Some(cleanup) = prepare_cleanup(root, id)? {
            cleanup.remove()?;
        }
        Ok(())
    }

    #[test]
    fn antigravity_image_delivery_requires_native_executable_name() {
        assert!(is_antigravity_executable(Path::new("agy.exe")));
        assert!(is_antigravity_executable(Path::new("AgY.EXE")));
        assert!(!is_antigravity_executable(Path::new("other.exe")));
        assert!(!is_antigravity_executable(Path::new("agy.cmd")));
    }

    #[tokio::test(start_paused = true)]
    async fn image_capability_probes_fit_the_client_deadline() {
        use std::time::Duration;

        let probe = || async {
            tokio::time::sleep(Duration::from_secs(6)).await;
            Some(())
        };
        let supported = tokio::time::timeout(
            Duration::from_secs(10),
            supported_image_harnesses(probe(), probe(), probe(), probe()),
        )
        .await
        .expect("independent probes must finish before the client deadline");
        assert_eq!(
            supported,
            ["codex", "antigravity", "claude-code", "opencode"]
        );
    }

    #[test]
    fn antigravity_image_delivery_requires_stock_startup_arguments() {
        let model = ["--model".into(), "{model}".into()];
        assert!(supports_antigravity_image_args(&[], None));
        assert!(supports_antigravity_image_args(&model, None));
        for option in ["--prompt-interactive=other", "-i", "--print", "--"] {
            assert!(!supports_antigravity_image_args(&[option.into()], None));
        }
        assert!(!supports_antigravity_image_args(&model, Some("prefix/")));
    }

    #[test]
    fn codex_delivery_requires_a_complete_stable_banner_at_or_above_floor() {
        for version in [
            "codex-cli 0.172.0",
            "codex-cli 0.174.0\r\n",
            "codex-cli 1.0.0",
        ] {
            assert!(is_qualified_codex_version(version), "{version:?}");
        }
        for version in [
            "codex-cli 0.171.9",
            "0.174.0",
            "codex-cli 0.174",
            "codex-cli 0.174.0-beta",
            "codex-cli 0.174.0+build",
            "codex-cli 00.174.0",
            "codex-cli 0.174.+0",
            "codex-cli 0.174.18446744073709551616",
            "codex-cli 0..174.0",
            "codex-cli 0.174.0 extra",
            "warning\ncodex-cli 0.174.0",
        ] {
            assert!(!is_qualified_codex_version(version), "{version:?}");
        }
    }

    #[test]
    fn image_probes_do_not_combine_streams() {
        use crate::probe_process::CapturedOutput;
        let captured = |stdout: &[u8], stderr: &[u8]| CapturedOutput {
            stdout: stdout.to_vec(),
            stderr: stderr.to_vec(),
        };
        assert_eq!(
            image_version_banner(&captured(b"codex-cli 0.174.0", b" \n")),
            Some("codex-cli 0.174.0")
        );
        assert_eq!(
            image_version_banner(&captured(b"", b"1.5.23\r\n")),
            Some("1.5.23")
        );
        assert_eq!(
            image_version_banner(&captured(b"codex-cli ", b"0.174.0")),
            None
        );
        assert_eq!(image_version_banner(&captured(b"1.5.23", b"warning")), None);
        assert_eq!(image_version_banner(&captured(b"1.5.23", b"1.5.23")), None);
        assert_eq!(image_version_banner(&captured(b"", b"")), None);
        assert_eq!(image_version_banner(&captured(b"1.5.23", &[255])), None);
        assert!(image_help_matches(
            &captured(b"", b"  --image <FILE>..."),
            has_codex_image_option
        ));
        assert!(!image_help_matches(
            &captured(b"  --image ", b"<FILE>..."),
            has_codex_image_option
        ));
        assert!(image_help_matches(
            &captured(b"", b"  --prompt-interactive Run an initial prompt"),
            has_antigravity_prompt_interactive_option
        ));
        assert!(!image_help_matches(
            &captured(b"  --prompt-", b"interactive Run an initial prompt"),
            has_antigravity_prompt_interactive_option
        ));
    }

    #[test]
    fn antigravity_delivery_requires_qualified_version_and_interactive_prompt_flag() {
        for version in ["1.5.20", "1.5.20\n", "1.5.20\r\n", "1.5.23", "2.0.0"] {
            assert!(
                is_qualified_antigravity_version(version),
                "expected qualified version for {version:?}"
            );
        }
        for version in ["1.5.25", "1.5.26\n", "2.0.0"] {
            assert!(
                is_qualified_antigravity_version_at_least(version, MACOS_ANTIGRAVITY_MIN_VERSION),
                "expected qualified macOS version for {version:?}"
            );
        }
        for version in ["1.5.20", "1.5.24", "1.5.25-beta"] {
            assert!(
                !is_qualified_antigravity_version_at_least(version, MACOS_ANTIGRAVITY_MIN_VERSION),
                "expected rejected macOS version for {version:?}"
            );
        }
        for version in [
            "1.5.19",
            "1.5.020",
            "1.5.+20",
            "1.5.18446744073709551616",
            "1.5.20.0",
            "1..5.20",
            "01.05.020",
            "1.5.20-beta",
            "1.5.20+meta",
            "agy 1.5.20",
            "warning\n1.5.20",
            "1.5",
            "",
        ] {
            assert!(
                !is_qualified_antigravity_version(version),
                "expected rejected version for {version:?}"
            );
        }

        for help in [
            "  --prompt-interactive            Run an initial prompt interactively and continue the session",
            "  -i, --prompt-interactive <PROMPT>",
        ] {
            assert!(
                has_antigravity_prompt_interactive_option(help),
                "expected help match for {help:?}"
            );
        }
        for help in [
            "  -i                              Short alias for --prompt-interactive",
            "  --prompt-interactive-extra      Unrelated flag",
            "Usage of agy.exe:\n  --print   Run a single prompt",
            "",
        ] {
            assert!(
                !has_antigravity_prompt_interactive_option(help),
                "expected help rejection for {help:?}"
            );
        }
    }

    #[test]
    fn antigravity_image_delivery_rejects_windows_argv_that_cannot_fit() {
        let paths = [PathBuf::from(r"C:\private images\0.png")];
        for prompt in [
            "a".repeat(32_768),
            "😀".repeat(16_384),
            r#"\""#.repeat(9_000),
        ] {
            let mut command = crate::harness::CommandSpec {
                program: r"C:\Program Files\Antigravity\agy.exe".into(),
                args: vec!["--model".into(), "gemini-4-neon-high".into()],
                cwd: r"C:\repo".into(),
            };
            #[cfg(all(windows, target_arch = "x86_64"))]
            assert!(apply_antigravity_delivery(&mut command, &prompt, &paths).is_err());
            #[cfg(not(all(windows, target_arch = "x86_64")))]
            {
                apply_antigravity_delivery(&mut command, &prompt, &paths).unwrap();
                assert!(check_windows_command_line_limit(
                    &command,
                    WINDOWS_ANTIGRAVITY_COMMAND_LINE_ERROR
                )
                .is_err());
            }
        }
    }

    #[test]
    fn antigravity_image_delivery_builds_interactive_prompt_and_returns_clean_label_prompt() {
        let paths = vec![
            PathBuf::from(r"C:\Users\alice\image qualification é\session-images\id\0.png"),
            PathBuf::from(r"C:\Users\alice\image qualification é\session-images\id\1.jpg"),
        ];
        let mut command = crate::harness::CommandSpec {
            program: "agy.exe".into(),
            args: vec!["--model".into(), "gemini-4-neon-high".into()],
            cwd: r"C:\repo".into(),
        };
        let label_prompt =
            apply_antigravity_delivery(&mut command, "Compare these two screenshots.", &paths)
                .unwrap();
        assert_eq!(label_prompt, "Compare these two screenshots.");
        assert_eq!(command.args.len(), 3);
        assert_eq!(command.args[0], "--model");
        assert_eq!(command.args[1], "gemini-4-neon-high");
        let delivered = command.args[2]
            .strip_prefix("--prompt-interactive=")
            .expect("antigravity delivery must use --prompt-interactive=<prompt>");
        let first = delivered
            .find(r"C:\Users\alice\image qualification é\session-images\id\0.png")
            .expect("first image path present verbatim");
        let second = delivered
            .find(r"C:\Users\alice\image qualification é\session-images\id\1.jpg")
            .expect("second image path present verbatim");
        assert!(first < second, "image paths must remain in order");
        assert!(delivered.contains("read_file"));
        assert!(delivered.ends_with("Compare these two screenshots."));

        let mut image_only_command = crate::harness::CommandSpec {
            program: "agy.exe".into(),
            args: vec![],
            cwd: r"C:\repo".into(),
        };
        let image_only_label =
            apply_antigravity_delivery(&mut image_only_command, "   ", &paths[..1]).unwrap();
        assert_eq!(image_only_label, "Describe the attached images.");
        let delivered = image_only_command.args[0]
            .strip_prefix("--prompt-interactive=")
            .expect("image-only antigravity delivery must use --prompt-interactive=<prompt>");
        assert!(delivered.ends_with("Describe the attached images."));
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[tokio::test]
    async fn windows_image_delivery_rejects_shims_missing_roots_and_unqualified_binaries() {
        let root = tempfile::tempdir().unwrap();
        for (harness, executable, banner) in [
            ("codex", "codex", "codex-cli 0.174.0"),
            ("antigravity", "agy", "1.5.23"),
            ("claude-code", "claude", "2.1.358 (Claude Code)"),
        ] {
            let shim = root.path().join(format!("{executable}.cmd"));
            std::fs::write(&shim, format!("@echo {banner}\r\n")).unwrap();
            assert!(delivery(harness, shim.to_str().unwrap(), Some(root.path()))
                .await
                .is_none());
            let invalid = root.path().join(format!("{executable}.exe"));
            std::fs::write(&invalid, b"not an executable").unwrap();
            assert!(
                delivery(harness, invalid.to_str().unwrap(), Some(root.path()))
                    .await
                    .is_none()
            );
            assert!(delivery(harness, executable, None).await.is_none());
        }
    }
    fn png() -> ImageInput {
        // Real 1x1 PNG, used independently of the decoder under test.
        ImageInput { name: "../a.png".into(), mime_type: "image/png".into(), data_base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=".into() }
    }
    #[test]
    fn validates_real_bytes_and_rejects_corruption_and_spoofed_type() {
        let images = validate(&[png()], "inspect").unwrap();
        assert_eq!(images[0].extension, "png");
        let mut bad = png();
        bad.data_base64 = base64::engine::general_purpose::STANDARD.encode(b"not an image");
        assert!(validate(&[bad], "inspect").is_err());
        let mut bad = png();
        bad.mime_type = "image/jpeg".into();
        assert!(validate(&[bad], "inspect").is_err());
        let mut bad = png();
        bad.name = "x".repeat(256);
        assert!(validate(&[bad], "inspect").is_err());
    }
    #[test]
    #[cfg(unix)]
    fn private_bundle_uses_generated_paths_and_rolls_back_unaccepted_files() {
        let root = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let images = validate(&[png()], "inspect").unwrap();
        let bundle = ImageBundle::publish(root.path(), &id, images).unwrap();
        let path = bundle.paths()[0].clone();
        assert_eq!(path.file_name().unwrap(), "0.png");
        assert!(path.starts_with(root.path()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        drop(bundle);
        assert!(!path.exists());
    }
    #[cfg(unix)]
    async fn isolated_case(case: &str) -> bool {
        // Other tests can fork while a session-images/.lock FD is open, retaining
        // its flock until exec despite O_CLOEXEC. Create multi-lock fixtures' FDs
        // only in an isolated child process so sibling forks cannot cause WouldBlock.
        const CHILD: &str = "ORKWORKS_IMAGE_CONTEXT_LOCK_TEST_CASE";
        let module = module_path!().split_once("::").unwrap().1;
        let test = format!("{module}::{case}");
        let marker = format!("isolated image context case: {test}");
        if std::env::var(CHILD).as_deref() != Ok(test.as_str()) {
            let output = tokio::time::timeout(
                std::time::Duration::from_secs(30),
                tokio::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", &test, "--nocapture"])
                    .env(CHILD, &test)
                    .kill_on_drop(true)
                    .output(),
            )
            .await
            .expect("isolated image context case timed out")
            .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains(&marker),
                "isolated image context case did not pass\n{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return true;
        }
        println!("{marker}");
        false
    }
    #[tokio::test]
    #[cfg(unix)]
    async fn accepted_bundle_survives_runtime_and_is_removed_with_owner() {
        if isolated_case("accepted_bundle_survives_runtime_and_is_removed_with_owner").await {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let mut bundle =
            ImageBundle::publish(root.path(), &id, validate(&[png()], "inspect").unwrap()).unwrap();
        let path = bundle.paths()[0].clone();
        bundle.accept();
        drop(bundle);
        assert!(path.exists());
        remove_bundle(root.path(), &id).unwrap();
        assert!(!path.exists());
    }
    #[test]
    fn limits_apply_before_decoding_and_reject_unbounded_prompt() {
        assert!(validate(&vec![png(); 9], "inspect").is_err());
        assert!(validate(&[png()], &"x".repeat(65537)).is_err());
        assert!(remove_bundle(std::path::Path::new("/tmp"), "../escape").is_err());
    }
    #[tokio::test]
    async fn image_creation_requires_main_authentication_before_admission() {
        let _token = crate::test_support::open_plan_token::set("image-context-test-token").await;
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let app = crate::build_router(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let client = reqwest::Client::new();
        let capability: serde_json::Value = client
            .get(format!("{url}/session-image-context"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(capability["version"], 1);
        let request = serde_json::json!({"harnessId":"generic-shell","initialImages":[png()]});
        let response = client
            .post(format!("{url}/sessions"))
            .json(&request)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
        assert!(state.sessions.lock().unwrap().is_empty());
        let response = client
            .post(format!("{url}/sessions"))
            .header("x-orkworks-open-plan-token", "image-context-test-token")
            .json(&request)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
        assert!(state.sessions.lock().unwrap().is_empty());
        server.abort();
    }
    #[tokio::test]
    #[cfg(unix)]
    async fn recovery_preserves_retained_or_unreadable_metadata_and_discards_owned_orphans() {
        if isolated_case(
            "recovery_preserves_retained_or_unreadable_metadata_and_discards_owned_orphans",
        )
        .await
        {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let metadata = crate::metadata::MetadataStore::new(root.path());
        let id = uuid::Uuid::new_v4().to_string();
        let mut bundle =
            ImageBundle::publish(root.path(), &id, validate(&[png()], "inspect").unwrap()).unwrap();
        let path = bundle.paths()[0].clone();
        bundle.accept();
        drop(bundle);
        std::fs::create_dir_all(metadata.sessions_dir()).unwrap();
        std::fs::write(
            metadata.sessions_dir().join(format!("{id}.json")),
            "corrupt metadata",
        )
        .unwrap();
        recover(root.path(), &metadata).unwrap();
        assert!(path.exists());
        std::fs::remove_file(metadata.sessions_dir().join(format!("{id}.json"))).unwrap();
        recover(root.path(), &metadata).unwrap();
        assert!(!path.exists());
    }

    #[test]
    #[cfg(unix)]
    fn rollback_remains_in_the_pinned_directory_after_path_replacement() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let bundle =
            ImageBundle::publish(root.path(), &id, validate(&[png()], "inspect").unwrap()).unwrap();
        std::fs::create_dir(outside.path().join(&id)).unwrap();
        std::fs::write(outside.path().join(&id).join("keep"), "sentinel").unwrap();
        std::fs::rename(
            root.path().join("session-images"),
            root.path().join("original"),
        )
        .unwrap();
        symlink(outside.path(), root.path().join("session-images")).unwrap();
        drop(bundle);
        assert_eq!(
            std::fs::read_to_string(outside.path().join(&id).join("keep")).unwrap(),
            "sentinel"
        );
        assert!(!root.path().join("original").join(id).exists());
    }
    #[test]
    fn native_image_arguments_own_the_text_prompt_and_preserve_literal_data() {
        let mut command = crate::harness::CommandSpec {
            program: "codex".into(),
            args: vec!["--model".into(), "example".into()],
            cwd: "/tmp".into(),
        };
        let prompt = "--literal prompt; $(touch forbidden)";
        assert_eq!(
            apply_codex_delivery(&mut command, prompt, &[PathBuf::from("/tmp/a b/é.png")]),
            prompt
        );
        assert_eq!(
            command.args,
            vec![
                "--model",
                "example",
                "--image=/tmp/a b/é.png",
                "--",
                "--literal prompt; $(touch forbidden)"
            ]
        );
    }
    #[tokio::test]
    #[cfg(unix)]
    async fn contended_cleanup_preserves_metadata_and_can_be_retried() {
        if isolated_case("contended_cleanup_preserves_metadata_and_can_be_retried").await {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let workspace = state.workspace.lock().unwrap();
        let ws = workspace.as_ref().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let storage = ws.metadata.root_path();
        ws.metadata
            .write_session(&crate::test_support::test_session_metadata(
                &id,
                "image session",
                root.path().display().to_string(),
                "ended",
                "2026-01-01T00:00:00Z",
                "2026-01-01T00:00:00Z",
            ));
        let mut old =
            ImageBundle::publish(&storage, &id, validate(&[png()], "inspect").unwrap()).unwrap();
        let image = old.paths()[0].clone();
        old.accept();
        drop(old);
        let publishing = ImageBundle::publish(
            &storage,
            &uuid::Uuid::new_v4().to_string(),
            validate(&[png()], "inspect").unwrap(),
        )
        .unwrap();
        assert!(crate::runtime::retention::delete_session_evidence(ws, &id, |_| Ok(())).is_err());
        assert!(
            ws.metadata.session_file_exists(&id).unwrap(),
            "Cleanup contention must preserve the owning metadata"
        );
        assert!(image.exists());
        drop(publishing);
        crate::runtime::retention::delete_session_evidence(ws, &id, |_| Ok(())).unwrap();
        assert!(!ws.metadata.session_file_exists(&id).unwrap());
        assert!(!image.exists());
    }
    #[tokio::test]
    #[cfg(unix)]
    async fn failed_bundle_removal_preserves_metadata_for_retry() {
        if isolated_case("failed_bundle_removal_preserves_metadata_for_retry").await {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        let workspace = state.workspace.lock().unwrap();
        let ws = workspace.as_ref().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        ws.metadata
            .write_session(&crate::test_support::test_session_metadata(
                &id,
                "image session",
                root.path().display().to_string(),
                "ended",
                "2026-01-01T00:00:00Z",
                "2026-01-01T00:00:00Z",
            ));
        let mut bundle = ImageBundle::publish(
            &ws.metadata.root_path(),
            &id,
            validate(&[png()], "inspect").unwrap(),
        )
        .unwrap();
        let directory = bundle.paths()[0].parent().unwrap().to_path_buf();
        bundle.accept();
        drop(bundle);
        // Removal deliberately refuses to recurse into unexpected child directories.
        let obstruction = directory.join("unexpected-directory");
        std::fs::create_dir(&obstruction).unwrap();
        assert!(crate::runtime::retention::delete_session_evidence(ws, &id, |_| Ok(())).is_err());
        assert!(
            ws.metadata.session_file_exists(&id).unwrap(),
            "I/O failure must preserve durable cleanup ownership"
        );
        std::fs::remove_dir(obstruction).unwrap();
        crate::runtime::retention::delete_session_evidence(ws, &id, |_| Ok(())).unwrap();
        assert!(!ws.metadata.session_file_exists(&id).unwrap());
        assert!(!directory.exists());
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn windows_executable_pin_blocks_replacement_through_startup() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("install");
        let program = parent.join("codex.exe");
        std::fs::create_dir(&parent).unwrap();
        std::fs::write(&program, b"disposable executable fixture").unwrap();

        let pin = WindowsExecutable::pin(&std::fs::canonicalize(&program).unwrap()).unwrap();
        assert!(std::fs::write(&program, b"replacement").is_err());
        assert!(std::fs::rename(&program, parent.join("renamed.exe")).is_err());
        assert!(std::fs::rename(&parent, root.path().join("renamed-install")).is_err());
        drop(pin);

        std::fs::rename(&parent, root.path().join("renamed-install")).unwrap();
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn windows_executable_pin_normalizes_verbatim_drive_program_while_pinning_handles() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("install");
        let program = parent.join("agy.exe");
        std::fs::create_dir(&parent).unwrap();
        std::fs::write(&program, b"disposable executable fixture").unwrap();

        let canonical = std::fs::canonicalize(&program).unwrap();
        let canonical_str = canonical.to_str().unwrap();
        let expected = canonical_str
            .strip_prefix(r"\\?\")
            .expect("Windows canonicalize must return a verbatim device path");

        let pin = WindowsExecutable::pin(&canonical).unwrap();
        assert_eq!(pin.program, expected);
        assert!(!pin.program.starts_with(r"\\?\"));
        assert!(std::fs::write(&program, b"replacement").is_err());
        assert!(std::fs::rename(&program, parent.join("renamed.exe")).is_err());
        assert!(std::fs::rename(&parent, root.path().join("renamed-install")).is_err());
        drop(pin);

        let (_, qualified) = pin_windows_executable(program.to_str().unwrap()).unwrap();
        assert_eq!(qualified.program, expected);
        assert!(std::fs::write(&program, b"replacement").is_err());
        drop(qualified);

        std::fs::rename(&parent, root.path().join("renamed-install")).unwrap();
    }

    #[test]
    fn windows_launch_program_path_normalizes_safe_drive_paths_and_falls_back_safely() {
        assert_eq!(
            windows_launch_program_path(r"\\?\C:\Users\alice\.local\bin\agy.exe"),
            r"C:\Users\alice\.local\bin\agy.exe"
        );
        assert_eq!(
            windows_launch_program_path(r"\\?\c:\Program Files\Codex\codex.exe"),
            r"c:\Program Files\Codex\codex.exe"
        );
        assert_eq!(
            windows_launch_program_path(r"\\?\D:\café\agy.exe"),
            r"D:\café\agy.exe"
        );
        assert_eq!(
            windows_launch_program_path(r"C:\Users\alice\agy.exe"),
            r"C:\Users\alice\agy.exe"
        );

        let prefix = r"C:\";
        let suffix = r"\agy.exe";
        let fit_fill = "a".repeat(259 - prefix.len() - suffix.len());
        let fit_ordinary = format!("{prefix}{fit_fill}{suffix}");
        assert_eq!(fit_ordinary.encode_utf16().count(), 259);
        let fit_verbatim = format!(r"\\?\{fit_ordinary}");
        assert_eq!(windows_launch_program_path(&fit_verbatim), fit_ordinary);

        let over_fill = "a".repeat(260 - prefix.len() - suffix.len());
        let over_verbatim = format!(r"\\?\{prefix}{over_fill}{suffix}");
        assert_eq!(
            over_verbatim
                .strip_prefix(r"\\?\")
                .unwrap()
                .encode_utf16()
                .count(),
            260
        );
        assert_eq!(windows_launch_program_path(&over_verbatim), over_verbatim);

        // A supplementary scalar uses 2 UTF-16 code units, pushing length to 260.
        let surrogate_fill = format!("{}😀", "a".repeat(258 - prefix.len() - suffix.len()));
        let surrogate_verbatim = format!(r"\\?\{prefix}{surrogate_fill}{suffix}");
        assert_eq!(
            surrogate_verbatim
                .strip_prefix(r"\\?\")
                .unwrap()
                .encode_utf16()
                .count(),
            260
        );
        assert_eq!(
            windows_launch_program_path(&surrogate_verbatim),
            surrogate_verbatim
        );

        for unchanged in [
            r"\\?\UNC\server\share\agy.exe",
            r"\\?\Volume{12345678-1234-1234-1234-1234567890ab}\agy.exe",
            r"\\?\C:relative\agy.exe",
            r"\\?\C:\",
            r"\\?\C:\dir/sub\agy.exe",
            r"\\?\C:\dir\\agy.exe",
            r"\\?\C:\dir\.\agy.exe",
            r"\\?\C:\dir\..\agy.exe",
            r"\\?\C:\dir \agy.exe",
            r"\\?\C:\dir.\agy.exe",
            r"\\?\C:\dir\agy.exe ",
            r"\\?\C:\dir\agy.exe.",
        ] {
            assert_eq!(
                windows_launch_program_path(unchanged),
                unchanged,
                "path must keep safe verbatim fallback: {unchanged}"
            );
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[tokio::test]
    #[ignore = "requires the installed native Antigravity CLI executable"]
    async fn qualify_windows_antigravity_production_delivery_resolves_the_native_executable() {
        let root = tempfile::tempdir().unwrap();
        let executable = PathBuf::from(
            std::env::var_os("ORKWORKS_IMAGE_FIXTURE_ANTIGRAVITY")
                .expect("set ORKWORKS_IMAGE_FIXTURE_ANTIGRAVITY"),
        );
        let command = executable.to_str().unwrap();
        let canonical = std::fs::canonicalize(&executable).unwrap();
        let expected = windows_launch_program_path(canonical.to_str().unwrap());
        let route = delivery("antigravity", command, Some(root.path())).await;
        assert!(matches!(
            route,
            Some(ImageDelivery::NativeWindowsAntigravity(qualified))
                if qualified.program == expected
                    && std::fs::canonicalize(&qualified.program).unwrap() == canonical
        ));
        assert!(delivery("antigravity", command, None).await.is_none());
        assert!(
            delivery("antigravity", command, Some(&root.path().join("absent")))
                .await
                .is_none()
        );
        let shim = root.path().join("agy.cmd");
        std::fs::write(&shim, b"@echo 1.5.20").unwrap();
        assert!(
            delivery("antigravity", shim.to_str().unwrap(), Some(root.path()))
                .await
                .is_none()
        );
        assert!(!root.path().join("session-images").exists());
    }

    /// Opt in to version and help probes against the local native executable.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[tokio::test]
    #[ignore = "requires the installed qualified native Codex executable"]
    async fn qualify_windows_production_delivery_resolves_the_native_executable() {
        let root = tempfile::tempdir().unwrap();
        let executable = PathBuf::from(
            std::env::var_os("ORKWORKS_IMAGE_FIXTURE_CODEX")
                .expect("set ORKWORKS_IMAGE_FIXTURE_CODEX"),
        );
        let command = executable.to_str().unwrap();
        let canonical = std::fs::canonicalize(&executable).unwrap();
        let expected = windows_launch_program_path(canonical.to_str().unwrap());
        let route = delivery("codex", command, Some(root.path())).await;
        assert!(matches!(
            route,
            Some(ImageDelivery::NativeWindowsCodex(qualified))
                if qualified.program == expected
                    && std::fs::canonicalize(&qualified.program).unwrap() == canonical
        ));
        assert!(delivery("codex", command, None).await.is_none());
        assert!(
            delivery("codex", command, Some(&root.path().join("absent")))
                .await
                .is_none()
        );
        let shim = root.path().join("codex.cmd");
        std::fs::write(&shim, b"@echo codex-cli 0.172.0").unwrap();
        assert!(delivery("codex", shim.to_str().unwrap(), Some(root.path()))
            .await
            .is_none());
        assert!(!root.path().join("session-images").exists());
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[tokio::test]
    #[ignore = "requires the installed qualified native Claude Code executable"]
    async fn qualify_windows_claude_code_production_delivery_resolves_the_native_executable() {
        let root = tempfile::tempdir().unwrap();
        let executable = PathBuf::from(
            std::env::var_os("ORKWORKS_IMAGE_FIXTURE_CLAUDE_CODE")
                .expect("set ORKWORKS_IMAGE_FIXTURE_CLAUDE_CODE"),
        );
        let command = executable.to_str().unwrap();
        let canonical = std::fs::canonicalize(&executable).unwrap();
        let expected = windows_launch_program_path(canonical.to_str().unwrap());
        let route = delivery("claude-code", command, Some(root.path())).await;
        assert!(matches!(
            route,
            Some(ImageDelivery::NativeWindowsClaudeCode(qualified))
                if qualified.program == expected
                    && std::fs::canonicalize(&qualified.program).unwrap() == canonical
        ));
        assert!(delivery("claude-code", command, None).await.is_none());
        assert!(
            delivery("claude-code", command, Some(&root.path().join("absent")))
                .await
                .is_none()
        );
        let shim = root.path().join("claude.cmd");
        std::fs::write(&shim, b"@echo 2.1.358 (Claude Code)").unwrap();
        assert!(
            delivery("claude-code", shim.to_str().unwrap(), Some(root.path()))
                .await
                .is_none()
        );
        assert!(!root.path().join("session-images").exists());
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[tokio::test]
    #[ignore = "requires installed native Codex, Antigravity, and Claude Code version/help probes"]
    async fn qualify_windows_image_admission_rechecks_replaced_executable_at_start() {
        use crate::session_application::{CreateSessionCommand, SessionApplication, SessionError};
        for (harness, env, filename) in [
            ("codex", "ORKWORKS_IMAGE_FIXTURE_CODEX", "codex.exe"),
            (
                "antigravity",
                "ORKWORKS_IMAGE_FIXTURE_ANTIGRAVITY",
                "agy.exe",
            ),
            (
                "claude-code",
                "ORKWORKS_IMAGE_FIXTURE_CLAUDE_CODE",
                "claude.exe",
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            let executable = root.path().join(filename);
            let installed = PathBuf::from(std::env::var_os(env).expect("native executable path"));
            std::fs::copy(std::fs::canonicalize(installed).unwrap(), &executable).unwrap();
            let state = crate::test_support::test_app_state_with_workspace(root.path());
            windows_qualification::configure_executable(&state, harness, executable.clone());

            let axum::Json(discovered) = capabilities(
                axum::extract::State(state.clone()),
                axum::extract::Query(CapabilityQuery::default()),
            )
            .await;
            assert!(discovered["supportedHarnesses"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id == harness));

            // Only the disposable copy is replaced. The new file cannot launch a tool.
            std::fs::rename(&executable, root.path().join("previous.exe")).unwrap();
            std::fs::write(&executable, b"not an executable").unwrap();
            let rejected = SessionApplication::new(state.clone())
                .create_session(CreateSessionCommand {
                    harness_id: Some(harness.into()),
                    expected_workspace_path: Some(root.path().display().to_string()),
                    initial_images: vec![png()],
                    ..Default::default()
                })
                .await;
            assert!(
                matches!(rejected, Err(SessionError::BadRequest(message)) if message.starts_with("Image context is not verified"))
            );
            let axum::Json(discovered) = capabilities(
                axum::extract::State(state.clone()),
                axum::extract::Query(CapabilityQuery::default()),
            )
            .await;
            assert!(!discovered["supportedHarnesses"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id == harness));
            assert!(state.sessions.lock().unwrap().is_empty());
            assert!(state.session_pids.lock().unwrap().is_empty());
            assert!(!root.path().join(".orkworks-test/session-images").exists());
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[tokio::test]
    #[ignore = "requires the installed Codex version/help probes"]
    async fn qualify_windows_image_publication_before_session_record_flush() {
        use crate::metadata::atomic_write::testing::{install, SyncPoint};
        use crate::session_application::{CreateSessionCommand, SessionApplication, SessionError};
        use std::{cell::RefCell, fs, io, rc::Rc, sync::Arc};

        let root = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        windows_qualification::configure(&state, "codex");
        let input = png();
        let expected = STANDARD.decode(&input.data_base64).unwrap();
        let publication = Rc::new(RefCell::new(None));
        let observed = publication.clone();
        let _hook = install(move |point, record| {
            let sessions = record.parent().unwrap();
            if !sessions.ends_with("sessions") {
                return Ok(());
            }
            assert_eq!(point, SyncPoint::File);
            assert!(!record.try_exists().unwrap());
            let id = record.file_stem().unwrap();
            let bundle = sessions.parent().unwrap().join("session-images").join(id);
            let manifest: serde_json::Value =
                serde_json::from_slice(&fs::read(bundle.join("owner.json")).unwrap()).unwrap();
            assert_eq!(manifest["session"], id.to_str().unwrap());
            assert_eq!(fs::read(bundle.join("0.png")).unwrap(), expected);
            assert!(observed
                .borrow_mut()
                .replace((record.to_path_buf(), bundle))
                .is_none());
            Err(io::Error::other("injected creating-record flush failure"))
        });

        // Hold preflight closed even if the failure hook is bypassed.
        let result = windows_qualification::FIXTURE
            .scope(
                Arc::new(windows_qualification::Fixture::new(true)),
                SessionApplication::new(state.clone()).create_session(CreateSessionCommand {
                    reasoning_effort: None,
                    harness_id: Some("codex".into()),
                    model: None,
                    initial_prompt: None,
                    initial_images: vec![input],
                    expected_workspace_path: Some(root.path().display().to_string()),
                    ..Default::default()
                }),
            )
            .await;
        let (record, bundle) = publication
            .borrow_mut()
            .take()
            .expect("creating-record flush reached after bundle publication");
        assert!(matches!(
            result,
            Err(SessionError::Internal(
                "Cannot save the new session. Check storage access and retry."
            ))
        ));
        assert!(!record.try_exists().unwrap());
        assert!(!bundle.try_exists().unwrap());
        assert!(state.session_pids.lock().unwrap().is_empty());
    }

    #[tokio::test]
    #[ignore = "requires an installed, authenticated coding tool and a trusted checkout"]
    async fn qualify_installed_image_delivery() {
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_test_writer()
            .try_init();
        let harness =
            std::env::var("ORKWORKS_IMAGE_FIXTURE_HARNESS").unwrap_or_else(|_| "codex".into());
        let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let root = tempfile::Builder::new()
            .prefix("image qualification é ")
            .tempdir_in(target)
            .unwrap();
        let workspace_path = std::env::var_os("ORKWORKS_IMAGE_FIXTURE_WORKSPACE")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.path().to_path_buf());
        let state = crate::test_support::test_app_state_with_workspace(root.path());
        if workspace_path != root.path() {
            state
                .workspace
                .lock()
                .unwrap()
                .as_mut()
                .expect("qualification workspace")
                .path = workspace_path.clone();
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        windows_qualification::configure(&state, &harness);
        let model = std::env::var("ORKWORKS_IMAGE_FIXTURE_MODEL").ok();
        let make_image = |circle: [u8; 3], rectangle: [u8; 3]| {
            let mut image = image::RgbImage::from_pixel(256, 128, image::Rgb([255, 255, 255]));
            for y in 0i32..128 {
                for x in 0i32..256 {
                    if (x - 64).pow(2) + (y - 64).pow(2) < 40 * 40 {
                        image.put_pixel(x as u32, y as u32, image::Rgb(circle));
                    }
                    if (160..224).contains(&x) && (32..96).contains(&y) {
                        image.put_pixel(x as u32, y as u32, image::Rgb(rectangle));
                    }
                }
            }
            let mut bytes = Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            ImageInput {
                name: "visual.png".into(),
                mime_type: "image/png".into(),
                data_base64: STANDARD.encode(bytes.into_inner()),
            }
        };
        #[cfg(all(windows, target_arch = "x86_64"))]
        let cases = [
            ("multiple", false, false),
            ("image-only", true, false),
            ("denied-read", true, true),
        ];
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        let cases = [("multiple", false, false), ("image-only", true, false)];
        let selected = std::env::var("ORKWORKS_IMAGE_FIXTURE_CASES").ok();
        let selected = selected.as_deref().map(|value| {
            let names = value.split(',').collect::<Vec<_>>();
            assert!(names
                .iter()
                .all(|name| cases.iter().any(|case| case.0 == *name)));
            names
        });
        let mut passed = true;
        for (name, image_only, deny_reads) in cases {
            if selected
                .as_ref()
                .is_some_and(|names| !names.contains(&name))
            {
                continue;
            }
            let inputs = if image_only {
                vec![make_image([255, 0, 0], [0, 180, 0])]
            } else {
                vec![
                    make_image([255, 0, 0], [0, 180, 0]),
                    make_image([0, 0, 255], [255, 160, 0]),
                ]
            };
            let run = async {
                let info = crate::session_application::SessionApplication::new(state.clone()).create_session(crate::session_application::CreateSessionCommand {
            reasoning_effort: None,
                harness_id: Some(harness.clone()), model: model.clone(),
                initial_prompt: if image_only {None} else {Some("For each image in order, give the circle color then rectangle color. Reply with only those four color names.".into())},
                initial_images:inputs,expected_workspace_path:Some(workspace_path.display().to_string()),
                ..Default::default()
            }).await.unwrap();
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(90);
                let mut saw = false;
                let mut last_output = String::new();
                while tokio::time::Instant::now() < deadline {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    let (output, status, failure) = state
                        .sessions
                        .lock()
                        .unwrap()
                        .get(&info.id)
                        .map(|h| {
                            (
                                crate::peon::strip_ansi(&String::from_utf8_lossy(
                                    &h.runtime
                                        .replay
                                        .snapshot()
                                        .into_iter()
                                        .flat_map(|(_, bytes)| bytes)
                                        .collect::<Vec<_>>(),
                                )),
                                h.info.status.clone(),
                                h.info.startup_failure.clone(),
                            )
                        })
                        .unwrap_or_default();
                    let lower = output.to_lowercase();
                    if deny_reads {
                        if status == "error" || status == "ended" {
                            saw = status == "error"
                                && failure.as_ref().is_some_and(|failure| {
                                    failure.code == crate::startup_failure::StartupFailureCode::ImageAttachmentUnavailable
                                })
                                && !state.session_pids.lock().unwrap().contains_key(&info.id);
                            last_output = format!("status={status} startup_failure={failure:?}");
                            break;
                        }
                        continue;
                    }
                    if status == "error" || status == "ended" {
                        last_output = format!("status={status}\n{output}");
                        break;
                    }
                    let expected = if image_only {
                        vec!["red", "green"]
                    } else {
                        vec!["red", "green", "blue", "orange"]
                    };
                    let recognized = if image_only {
                        expected.iter().all(|color| lower.contains(color))
                    } else {
                        expected
                            .iter()
                            .try_fold(lower.as_str(), |rest, color| {
                                rest.split_once(*color).map(|(_, remaining)| remaining)
                            })
                            .is_some()
                    };
                    if recognized && (image_only || !lower.contains("what would you like")) {
                        saw = true;
                        last_output = output;
                        break;
                    }
                    last_output = output;
                }
                #[cfg(all(windows, target_arch = "x86_64"))]
                windows_qualification::release_read_lock();
                crate::session_application::SessionApplication::new(state.clone())
                    .delete_session(&info.id)
                    .await
                    .unwrap();
                for _ in 0..40 {
                    if !state.session_pids.lock().unwrap().contains_key(&info.id) {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                println!("qualification {harness} model={model:?} case={name} passed={saw} output:\n{last_output}");
                saw
            };
            #[cfg(all(windows, target_arch = "x86_64"))]
            let outcome = windows_qualification::FIXTURE
                .scope(
                    std::sync::Arc::new(windows_qualification::Fixture::new(deny_reads)),
                    run,
                )
                .await;
            #[cfg(not(all(windows, target_arch = "x86_64")))]
            let outcome = run.await;
            passed &= outcome;
        }
        assert!(
            passed,
            "One or more expected fixture outcomes were not observed"
        );
    }

    #[test]
    fn bundle_image_name_validator_enforces_locked_grammar() {
        use std::ffi::OsStr;
        for valid in [
            "0.png",
            "7.webp",
            "3.jpg",
            "live-11111111-1111-4111-8111-111111111111.png",
            "live-aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee.jpg",
            "live-00000000-0000-0000-0000-000000000000.webp",
        ] {
            assert!(
                is_valid_bundle_image_name(OsStr::new(valid)),
                "expected valid bundle leaf: {valid}"
            );
        }
        for invalid in [
            "",
            "owner.json",
            "8.png",
            "10.png",
            "0.gif",
            "0.PNG",
            "live-.png",
            "live-not-a-uuid.png",
            "live-AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE.png",
            "live-11111111-1111-4111-8111-111111111111.gif",
            "../0.png",
            "live-11111111-1111-4111-8111-111111111111.png.extra",
        ] {
            assert!(
                !is_valid_bundle_image_name(OsStr::new(invalid)),
                "expected invalid bundle leaf: {invalid}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn append_creates_appends_enforces_caps_rejects_tampered_and_cleans_up() {
        if isolated_case("append_creates_appends_enforces_caps_rejects_tampered_and_cleans_up")
            .await
        {
            return;
        }
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let id = "11111111-1111-4111-8111-111111111111";

        // 1. Creates bundle when absent (with 0700 dir, 0600 files, owner.json, live-<uuid>.png).
        let created = ImageBundle::append(
            dir.path(),
            id,
            vec![ValidatedImage {
                bytes: b"first".to_vec(),
                extension: "png",
            }],
        )
        .unwrap();
        assert_eq!(created.len(), 1);
        assert!(is_valid_bundle_image_name(created[0].file_name().unwrap()));
        assert!(created[0]
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with(LIVE_IMAGE_PREFIX));
        assert_eq!(std::fs::read(&created[0]).unwrap(), b"first");
        let bundle_dir = dir.path().join("session-images").join(id);
        assert_eq!(
            std::fs::metadata(&bundle_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&created[0]).unwrap().permissions().mode() & 0o777,
            0o600
        );

        // 2. Appends to existing bundle and preserves prior image.
        let appended = ImageBundle::append(
            dir.path(),
            id,
            vec![ValidatedImage {
                bytes: b"second".to_vec(),
                extension: "jpg",
            }],
        )
        .unwrap();
        assert_eq!(appended.len(), 1);
        assert_ne!(created[0], appended[0]);
        assert_eq!(std::fs::read(&created[0]).unwrap(), b"first");
        assert_eq!(std::fs::read(&appended[0]).unwrap(), b"second");

        // 3. Rejects unexpected entry in bundle without deleting prior files.
        let stray = bundle_dir.join("stray.txt");
        std::fs::write(&stray, b"stray").unwrap();
        let stray_err = ImageBundle::append(
            dir.path(),
            id,
            vec![ValidatedImage {
                bytes: b"third".to_vec(),
                extension: "png",
            }],
        )
        .unwrap_err();
        assert_eq!(stray_err.kind(), std::io::ErrorKind::InvalidData);
        std::fs::remove_file(&stray).unwrap();

        // 4. Enforces 64-image cumulative cap without deleting existing files.
        for _ in 0..7 {
            let batch = (0..8)
                .map(|_| ValidatedImage {
                    bytes: b"x".to_vec(),
                    extension: "png",
                })
                .collect();
            ImageBundle::append(dir.path(), id, batch).unwrap();
        }
        // Now at 2 + 56 = 58; add 6 to reach exactly 64.
        let batch_six = (0..6)
            .map(|_| ValidatedImage {
                bytes: b"y".to_vec(),
                extension: "webp",
            })
            .collect();
        ImageBundle::append(dir.path(), id, batch_six).unwrap();
        // 65th must fail with InvalidInput.
        let cap_err = ImageBundle::append(
            dir.path(),
            id,
            vec![ValidatedImage {
                bytes: b"overflow".to_vec(),
                extension: "png",
            }],
        )
        .unwrap_err();
        assert_eq!(cap_err.kind(), std::io::ErrorKind::InvalidInput);
        assert!(std::fs::read(&created[0]).unwrap() == b"first");

        // 5. Existing prepare_cleanup removes all 64 live images + owner.json + bundle dir.
        let cleanup = prepare_cleanup(dir.path(), id).unwrap().unwrap();
        cleanup.remove().unwrap();
        drop(cleanup);
        assert!(!bundle_dir.exists());

        // 6. Appending onto an initial-image bundle created via publish preserves 0.png
        //    (use a fresh tempdir so publish's non-blocking lock never contends with prior cleanup).
        let dir2 = tempfile::tempdir().unwrap();
        let bundle_dir2 = dir2.path().join("session-images").join(id);
        let mut initial = ImageBundle::publish(
            dir2.path(),
            id,
            vec![ValidatedImage {
                bytes: b"initial".to_vec(),
                extension: "png",
            }],
        )
        .unwrap();
        initial.accept();
        drop(initial);
        let live_after_initial = ImageBundle::append(
            dir2.path(),
            id,
            vec![ValidatedImage {
                bytes: b"live".to_vec(),
                extension: "png",
            }],
        )
        .unwrap();
        assert_eq!(
            std::fs::read(bundle_dir2.join("0.png")).unwrap(),
            b"initial"
        );
        assert_eq!(std::fs::read(&live_after_initial[0]).unwrap(), b"live");

        // 7. Rejects tampered owner.json without writing new files.
        std::fs::write(
            bundle_dir2.join("owner.json"),
            br#"{"owner":"foreign","session":"11111111-1111-4111-8111-111111111111"}"#,
        )
        .unwrap();
        let tamper_err = ImageBundle::append(
            dir2.path(),
            id,
            vec![ValidatedImage {
                bytes: b"nope".to_vec(),
                extension: "png",
            }],
        )
        .unwrap_err();
        assert_eq!(tamper_err.kind(), std::io::ErrorKind::InvalidData);

        // 8. Enforces the 100 MiB cumulative byte cap cleanly without altering prior files.
        let dir3 = tempfile::tempdir().unwrap();
        let five_mib = vec![0u8; 5 * 1024 * 1024];
        for _ in 0..5 {
            let batch = (0..4)
                .map(|_| ValidatedImage {
                    bytes: five_mib.clone(),
                    extension: "png",
                })
                .collect();
            ImageBundle::append(dir3.path(), id, batch).unwrap();
        }
        // Now at 20 files = exactly 100 MiB; adding 1 more byte must fail with InvalidInput.
        let byte_cap_err = ImageBundle::append(
            dir3.path(),
            id,
            vec![ValidatedImage {
                bytes: b"1".to_vec(),
                extension: "png",
            }],
        )
        .unwrap_err();
        assert_eq!(byte_cap_err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[tokio::test]
    async fn capabilities_live_scope_reports_live_attach_without_harness_probes() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let axum::Json(payload) = capabilities(
            axum::extract::State(state),
            axum::extract::Query(CapabilityQuery {
                scope: Some("live".into()),
            }),
        )
        .await;
        assert_eq!(payload["version"], 1);
        assert!(payload["liveAttach"].is_boolean());
        assert!(
            payload.get("supportedHarnesses").is_none(),
            "live scope must skip harness capability probes"
        );
        #[cfg(unix)]
        assert_eq!(payload["liveAttach"], true);
    }
}
