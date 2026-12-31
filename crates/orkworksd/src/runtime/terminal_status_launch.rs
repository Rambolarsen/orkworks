//! Source-owned Antigravity launch qualification with owner-accepted limited coverage.

use super::terminal_status::Profile;
use crate::harness::{
    definition::{BuiltinDocument, DefinitionOrigin, EMBEDDED_BUILTINS},
    registry::ResolvedHarness,
    CommandSpec,
};

// Stable Antigravity CLI releases >= 1.5.16 on macOS arm64 and Windows x64
// inherit the qualified OSC 7501 terminal-status route (ADR 0120).
// Versions below 1.5.16, prereleases, and other platforms remain unqualified.
const MIN_QUALIFIED_VERSION: (u64, u64, u64) = (1, 5, 16);

fn is_qualified_platform(os: &str, arch: &str) -> bool {
    matches!((os, arch), ("macos", "aarch64") | ("windows", "x86_64"))
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn normalize_launch_program(executable: &std::path::Path) -> Option<String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    };

    let open_regular_file = |path: &std::path::Path| {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .ok()?;
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
        Some(file)
    };

    let raw = executable.to_str()?;
    let candidate = crate::image_context::windows_launch_program_path(raw);
    if candidate != raw {
        let same_file = (|| {
            let expected_file = open_regular_file(executable)?;
            let actual_file = open_regular_file(std::path::Path::new(candidate))?;
            let expected = crate::windows_fs::file_identity(&expected_file).ok()?;
            let actual = crate::windows_fs::file_identity(&actual_file).ok()?;
            (actual == expected).then_some(candidate)
        })();
        return Some(same_file.unwrap_or(raw).to_owned());
    }
    Some(raw.to_owned())
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn normalize_launch_program(executable: &std::path::Path) -> Option<String> {
    executable.to_str().map(ToOwned::to_owned)
}

pub(crate) fn is_stock_antigravity_launch_command(
    command: &CommandSpec,
    model: Option<&str>,
) -> bool {
    if command.program != "agy" {
        return false;
    }
    match model {
        Some(model) => command.args == ["--model", model],
        None => command.args.is_empty(),
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum LaunchIntent<'a> {
    Fresh { initial_prompt: Option<&'a str> },
    ExactResume(&'a str),
    ContinueResume,
}

#[derive(Clone, Debug)]
pub(crate) struct LaunchRequest {
    command: CommandSpec,
}
impl LaunchRequest {
    pub(crate) fn new(
        harness: &ResolvedHarness,
        command: &CommandSpec,
        model: Option<&str>,
        intent: LaunchIntent<'_>,
    ) -> Option<Self> {
        if harness.definition.id != "antigravity" || harness.origin == DefinitionOrigin::Custom {
            return None;
        }
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).ok()?;
        let builtin = builtins.builtins.iter().find(|h| h.id == "antigravity")?;
        let actual = &harness.definition;
        if actual.launch != builtin.launch
            || actual.resume != builtin.resume
            || actual.integration != builtin.integration
            || actual.session_signals != builtin.session_signals
        {
            return None;
        }
        let mut expected = match intent {
            LaunchIntent::Fresh { .. } => harness.build_launch(&command.cwd, model),
            LaunchIntent::ExactResume(id) => harness.build_resume(
                crate::harness::ResumeStrategy::Exact,
                &command.cwd,
                Some(id),
                None,
                model,
            )?,
            LaunchIntent::ContinueResume => harness.build_resume(
                crate::harness::ResumeStrategy::LatestCwd,
                &command.cwd,
                None,
                None,
                model,
            )?,
        };
        // Mirror the existing source-owned initial-prompt route, comparing the
        // exact submitted prompt rather than allowing an arbitrary argv suffix.
        if let LaunchIntent::Fresh { initial_prompt } = intent {
            if is_stock_antigravity_launch_command(&expected, model) {
                if let Some(prompt) = initial_prompt.filter(|text| !text.trim().is_empty()) {
                    expected.args.push(format!("--prompt-interactive={prompt}"));
                }
            }
        }
        (expected == *command).then(|| Self {
            command: command.clone(),
        })
    }
}

fn parse_release_component(part: &str) -> Option<u64> {
    if part.is_empty()
        || (part.len() > 1 && part.starts_with('0'))
        || !part.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    part.parse::<u64>().ok()
}

fn parse_exact_release_version(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.trim().split('.');
    let major = parse_release_component(parts.next()?)?;
    let minor = parse_release_component(parts.next()?)?;
    let patch = parse_release_component(parts.next()?)?;
    parts.next().is_none().then_some((major, minor, patch))
}

fn qualified_version(version: &str, min_version: (u64, u64, u64)) -> bool {
    parse_exact_release_version(version).is_some_and(|parsed| parsed >= min_version)
}

pub(crate) async fn prepare(
    request: Option<LaunchRequest>,
    command: &mut CommandSpec,
) -> Option<Profile> {
    prepare_qualified(
        request,
        command,
        is_qualified_platform(std::env::consts::OS, std::env::consts::ARCH),
        MIN_QUALIFIED_VERSION,
    )
    .await
}

async fn prepare_qualified(
    request: Option<LaunchRequest>,
    command: &mut CommandSpec,
    platform: bool,
    min_version: (u64, u64, u64),
) -> Option<Profile> {
    if !platform {
        return None;
    }
    let request = request?;
    if request.command != *command {
        return None;
    }
    let tool = crate::harness::detect::probe_installed_tool(&command.program)?;
    let executable = std::fs::canonicalize(tool.executable).ok()?;
    let launch_program = normalize_launch_program(&executable)?;
    let mut probe = std::process::Command::new(&launch_program);
    probe.arg("--version").env_clear();
    for key in [
        "PATH",
        "HOME",
        "USER",
        "USERPROFILE",
        "LOGNAME",
        "LANG",
        "LC_ALL",
        "TMPDIR",
        "TEMP",
        "TMP",
        "SYSTEMROOT",
        "COMSPEC",
        "PATHEXT",
    ] {
        if let Some(value) = std::env::var_os(key) {
            probe.env(key, value);
        }
    }
    let output = crate::probe_process::run(
        &mut probe,
        crate::probe_process::ProbePolicy {
            max_bytes: 64 * 1024,
            reject_overflow: true,
            require_success: true,
        },
        std::time::Duration::from_secs(3),
    )
    .await
    .ok()?;
    // A noisy banner is not evidence of the requested executable/version.
    if !output.stderr.is_empty()
        || !qualified_version(std::str::from_utf8(&output.stdout).ok()?, min_version)
    {
        return None;
    }
    command.program = launch_program;
    Some(Profile::Antigravity)
}

// Synthetic executables only. This seam never changes the shipping minimum version.
#[cfg(test)]
pub(crate) async fn prepare_fixture(command: &mut CommandSpec) -> Option<Profile> {
    prepare_qualified(
        Some(LaunchRequest {
            command: command.clone(),
        }),
        command,
        true,
        MIN_QUALIFIED_VERSION,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::definition::{BuiltinDocument, HarnessUserDocument, EMBEDDED_BUILTINS};
    use crate::harness::registry::resolve_document;

    fn harness() -> crate::harness::registry::ResolvedHarness {
        resolve_document(
            &BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap(),
            &HarnessUserDocument::default(),
        )
        .unwrap()
        .get("antigravity")
        .unwrap()
        .clone()
    }

    #[test]
    fn antigravity_terminal_request_rejects_overrides_and_changed_argv() {
        let original = harness();
        let command = original.build_launch("/repo", Some("fixture-model"));
        let fresh = LaunchIntent::Fresh {
            initial_prompt: None,
        };
        assert!(LaunchRequest::new(&original, &command, Some("fixture-model"), fresh).is_some());
        let mut changed = original.clone();
        changed.origin = crate::harness::definition::DefinitionOrigin::Custom;
        assert!(LaunchRequest::new(&changed, &command, Some("fixture-model"), fresh).is_none());
        let mut command_override = command.clone();
        command_override.program = "/custom/agy".into();
        assert!(
            LaunchRequest::new(&original, &command_override, Some("fixture-model"), fresh)
                .is_none()
        );
        let mut argv_override = command.clone();
        argv_override.args.push("--unqualified-flag".into());
        assert!(
            LaunchRequest::new(&original, &argv_override, Some("fixture-model"), fresh).is_none()
        );
    }

    #[test]
    fn antigravity_terminal_request_accepts_only_exact_source_resume() {
        let original = harness();
        let id = "12345678-1234-1234-1234-123456789abc";
        let command = original
            .build_resume(
                crate::harness::ResumeStrategy::Exact,
                "/repo",
                Some(id),
                None,
                Some("fixture-model"),
            )
            .unwrap();
        assert!(LaunchRequest::new(
            &original,
            &command,
            Some("fixture-model"),
            LaunchIntent::ExactResume(id),
        )
        .is_some());
        assert!(LaunchRequest::new(
            &original,
            &command,
            Some("fixture-model"),
            LaunchIntent::Fresh {
                initial_prompt: None,
            },
        )
        .is_none());
        assert!(LaunchRequest::new(
            &original,
            &command,
            Some("fixture-model"),
            LaunchIntent::ContinueResume,
        )
        .is_none());
        assert!(LaunchRequest::new(
            &original,
            &command,
            Some("fixture-model"),
            LaunchIntent::ExactResume("other"),
        )
        .is_none());
    }

    #[test]
    fn antigravity_terminal_request_accepts_built_in_continue_resume_only() {
        let original = harness();
        let command = original
            .build_resume(
                crate::harness::ResumeStrategy::LatestCwd,
                "/repo",
                None,
                None,
                Some("fixture-model"),
            )
            .unwrap();
        assert!(LaunchRequest::new(
            &original,
            &command,
            Some("fixture-model"),
            LaunchIntent::ContinueResume,
        )
        .is_some());
        assert!(
            LaunchRequest::new(&original, &command, None, LaunchIntent::ContinueResume,).is_some()
        );
        assert!(LaunchRequest::new(
            &original,
            &command,
            Some("fixture-model"),
            LaunchIntent::Fresh {
                initial_prompt: None,
            },
        )
        .is_none());
        assert!(LaunchRequest::new(
            &original,
            &command,
            Some("fixture-model"),
            LaunchIntent::ExactResume("12345678-1234-1234-1234-123456789abc"),
        )
        .is_none());

        let mut custom = original.clone();
        custom.origin = crate::harness::definition::DefinitionOrigin::Custom;
        assert!(LaunchRequest::new(
            &custom,
            &command,
            Some("fixture-model"),
            LaunchIntent::ContinueResume,
        )
        .is_none());

        let mut overridden_resume = original.clone();
        overridden_resume.definition.resume = None;
        assert!(LaunchRequest::new(
            &overridden_resume,
            &command,
            Some("fixture-model"),
            LaunchIntent::ContinueResume,
        )
        .is_none());

        let mut extra_arg = command.clone();
        extra_arg.args.push("--unqualified-flag".into());
        assert!(LaunchRequest::new(
            &original,
            &extra_arg,
            Some("fixture-model"),
            LaunchIntent::ContinueResume,
        )
        .is_none());
    }

    #[test]
    fn antigravity_terminal_request_compares_the_source_initial_prompt_exactly() {
        let original = harness();
        let mut command = original.build_launch("/repo", None);
        command
            .args
            .push("--prompt-interactive=fixture task".into());
        assert!(LaunchRequest::new(
            &original,
            &command,
            None,
            LaunchIntent::Fresh {
                initial_prompt: Some("fixture task"),
            },
        )
        .is_some());
        assert!(LaunchRequest::new(
            &original,
            &command,
            None,
            LaunchIntent::Fresh {
                initial_prompt: Some("other task"),
            },
        )
        .is_none());
        assert!(LaunchRequest::new(
            &original,
            &command,
            None,
            LaunchIntent::Fresh {
                initial_prompt: None,
            },
        )
        .is_none());

        let mut command_with_model = original.build_launch("/repo", Some("fixture-model"));
        command_with_model
            .args
            .push("--prompt-interactive=fixture task".into());
        assert!(LaunchRequest::new(
            &original,
            &command_with_model,
            Some("fixture-model"),
            LaunchIntent::Fresh {
                initial_prompt: Some("fixture task"),
            },
        )
        .is_some());
        assert!(LaunchRequest::new(
            &original,
            &command_with_model,
            Some("fixture-model"),
            LaunchIntent::Fresh {
                initial_prompt: Some("other task"),
            },
        )
        .is_none());
        assert!(LaunchRequest::new(
            &original,
            &command_with_model,
            Some("other-model"),
            LaunchIntent::Fresh {
                initial_prompt: Some("fixture task"),
            },
        )
        .is_none());
    }

    #[test]
    fn antigravity_terminal_version_evidence_requires_the_entire_exact_version() {
        for version in [
            "1.5.16",
            "1.5.16\n",
            "1.5.17",
            "1.5.17\n",
            "1.5.18",
            "1.5.18\n",
            "1.5.19",
            "1.5.25",
            "1.5.25\r\n",
            "1.6.0",
            "2.0.0",
        ] {
            assert!(
                qualified_version(version, MIN_QUALIFIED_VERSION),
                "expected {version:?} to qualify"
            );
        }
        for version in [
            "0.9.9",
            "1.4.0",
            "1.5.0",
            "1.5.15",
            "1.5.16-beta",
            "1.5.17-beta",
            "1.5.18-beta",
            "1.5.25-rc.1",
            "1.5.25+build.1",
            "agy 1.5.16",
            "warning\n1.5.16",
            "agy 1.5.17",
            "warning\n1.5.17",
            "agy 1.5.18",
            "warning\n1.5.18",
            "agy 1.5.25",
            "warning\n1.5.25",
            "v1.5.25",
            "1.5",
            "1.5.25.0",
            "01.5.25",
            "1.05.25",
            "1.5.25 extra",
            "",
        ] {
            assert!(
                !qualified_version(version, MIN_QUALIFIED_VERSION),
                "expected {version:?} to be rejected"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn version_probe_limits_environment() {
        use std::os::unix::fs::PermissionsExt;

        // Re-enter only this test so parallel tests never see the synthetic keys.
        const CHILD: &str = "ORKWORKS_VERSION_PROBE_FIXTURE";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "runtime::terminal_status_launch::tests::version_probe_limits_environment",
                ])
                .env_clear()
                .env(CHILD, "1")
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", "/synthetic-home")
                .env("ORKWORKS_REPORT_TOKEN", "synthetic")
                .env("OPENAI_API_KEY", "synthetic")
                .env("GH_TOKEN", "synthetic")
                .env("UNRELATED_SECRET", "")
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "isolated version probe test did not pass"
            );
            return;
        }

        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("fake-avy");
        std::fs::write(
            &executable,
            r#"#!/bin/sh
[ "$1" = "--version" ] && [ "$HOME" = "/synthetic-home" ] || exit 1
[ -z "${ORKWORKS_REPORT_TOKEN+x}${OPENAI_API_KEY+x}${GH_TOKEN+x}${UNRELATED_SECRET+x}" ] || exit 2
echo 1.5.25
"#,
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut command = CommandSpec {
            program: executable.to_str().unwrap().into(),
            args: vec![],
            cwd: root.path().to_str().unwrap().into(),
        };
        assert!(prepare_fixture(&mut command).await.is_some());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn antigravity_qualified_probe_pins_canonical_executable_and_falls_back_without_mutation()
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("fake-avy");
        let link = root.path().join("fake-link");
        symlink(&executable, &link).unwrap();
        for (body, accepted) in [
            ("printf '1.5.16\\n'", true),
            ("printf '1.5.16\\n'; exit 1", false),
            ("printf '1.5.16-beta\\n'", false),
            ("printf 'warning' >&2; printf '1.5.16\\n'", false),
            ("printf '1.5.15\\n'", false),
            ("printf '1.5.17\\n'", true),
            ("printf '1.5.17\\n'; exit 1", false),
            ("printf '1.5.17-beta\\n'", false),
            ("printf 'warning' >&2; printf '1.5.17\\n'", false),
            ("printf '1.5.18\\n'", true),
            ("printf '1.5.18\\n'; exit 1", false),
            ("printf '1.5.18-beta\\n'", false),
            ("printf 'warning' >&2; printf '1.5.18\\n'", false),
            ("printf 'agy 1.5.18\\n'", false),
            ("printf '1.5.19\\n'", true),
            ("printf '1.5.25\\n'", true),
            ("printf '1.5.25\\n'; exit 1", false),
            ("printf '1.5.25-rc.1\\n'", false),
            ("printf '1.5.25+build.1\\n'", false),
            ("printf 'warning' >&2; printf '1.5.25\\n'", false),
            ("printf 'agy 1.5.25\\n'", false),
            ("printf '1.6.0\\n'", true),
            ("sleep 4", false),
        ] {
            std::fs::write(&executable, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut command = CommandSpec {
                program: link.to_str().unwrap().into(),
                args: vec![],
                cwd: root.path().to_str().unwrap().into(),
            };
            let before = command.clone();
            assert_eq!(
                prepare_fixture(&mut command).await.is_some(),
                accepted,
                "{body}"
            );
            if accepted {
                assert_eq!(
                    std::path::Path::new(&command.program),
                    std::fs::canonicalize(&executable).unwrap()
                );
                for (proof, platform, changed_argv) in [
                    (None, true, false),
                    (
                        Some(LaunchRequest {
                            command: before.clone(),
                        }),
                        false,
                        false,
                    ),
                    (
                        Some(LaunchRequest {
                            command: before.clone(),
                        }),
                        true,
                        true,
                    ),
                ] {
                    let mut rejected = before.clone();
                    if changed_argv {
                        rejected.args.push("--unqualified-flag".into());
                    }
                    let unchanged = rejected.clone();
                    assert!(prepare_qualified(
                        proof,
                        &mut rejected,
                        platform,
                        MIN_QUALIFIED_VERSION
                    )
                    .await
                    .is_none());
                    assert_eq!(rejected, unchanged);
                }
            } else {
                assert_eq!(command, before);
            }
        }
    }

    #[tokio::test]
    async fn antigravity_native_profile_requires_source_proof() {
        let original = harness();
        let mut command = original.build_launch("/repo", None);
        let before = command.clone();
        assert!(prepare(None, &mut command).await.is_none());
        assert_eq!(command, before);
    }

    #[test]
    fn antigravity_platform_gate_admits_only_macos_arm64_and_windows_x64() {
        assert!(is_qualified_platform("macos", "aarch64"));
        assert!(is_qualified_platform("windows", "x86_64"));
        for (os, arch) in [
            ("macos", "x86_64"),
            ("windows", "aarch64"),
            ("linux", "x86_64"),
            ("linux", "aarch64"),
        ] {
            assert!(
                !is_qualified_platform(os, arch),
                "expected ({os}, {arch}) to remain unqualified"
            );
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[tokio::test]
    async fn antigravity_windows_probe_normalizes_verbatim_path_and_rejects_unqualified_versions() {
        let root = tempfile::tempdir().unwrap();
        let shim = root.path().join("fake-agy.cmd");
        let canonical = std::fs::canonicalize(root.path())
            .unwrap()
            .join("fake-agy.cmd");
        assert!(
            canonical.to_str().unwrap().starts_with(r"\\?\"),
            "Windows canonicalize should yield a verbatim device path"
        );

        for (body, accepted) in [
            ("@echo off\r\necho 1.5.16\r\n", true),
            ("@echo off\r\necho 1.5.25\r\n", true),
            ("@echo off\r\necho 1.6.0\r\n", true),
            ("@echo off\r\necho 1.5.15\r\n", false),
            ("@echo off\r\necho 1.5.25-rc.1\r\n", false),
            ("@echo off\r\necho agy 1.5.25\r\n", false),
            ("@echo off\r\necho warning 1>&2\r\necho 1.5.25\r\n", false),
            ("@echo off\r\necho 1.5.25\r\nexit /b 1\r\n", false),
        ] {
            std::fs::write(&shim, body).unwrap();
            let mut command = CommandSpec {
                program: shim.to_str().unwrap().into(),
                args: vec![],
                cwd: root.path().to_str().unwrap().into(),
            };
            let before = command.clone();
            let result = prepare_qualified(
                Some(LaunchRequest {
                    command: command.clone(),
                }),
                &mut command,
                is_qualified_platform(std::env::consts::OS, std::env::consts::ARCH),
                MIN_QUALIFIED_VERSION,
            )
            .await;
            assert_eq!(result.is_some(), accepted, "{body:?}");
            if accepted {
                assert!(
                    !command.program.starts_with(r"\\?\"),
                    "Windows launch program must normalize verbatim path: {:?}",
                    command.program
                );
                assert_eq!(
                    std::fs::canonicalize(&command.program).unwrap(),
                    std::fs::canonicalize(&shim).unwrap()
                );
            } else {
                assert_eq!(command, before);
            }
        }
    }
}
