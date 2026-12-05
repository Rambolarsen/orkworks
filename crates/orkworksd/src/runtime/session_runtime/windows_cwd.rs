//! Windows PTY launch directory handling for Command Prompt and batch scripts.
use std::io;
use std::path::Path;

/// Command Prompt treats Windows canonical device paths (\\?\C:\...) like UNC
/// paths. Keep the canonical path in session metadata and simplify only the
/// child's cwd when it runs Command Prompt or a batch script.
pub(super) fn process_cwd(cwd: &str, program: &str) -> io::Result<String> {
    let program = Path::new(program);
    let is_command_prompt = program.file_name().is_some_and(|name| {
        name.eq_ignore_ascii_case("cmd") || name.eq_ignore_ascii_case("cmd.exe")
    });
    let is_batch_script = program.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat")
    });
    if !is_command_prompt && !is_batch_script {
        return Ok(cwd.to_owned());
    }

    if let Some(path) = cwd.strip_prefix(r"\\?\") {
        let bytes = path.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\'
        {
            return Ok(path.to_owned());
        }
    } else if !cwd.starts_with(r"\\") {
        return Ok(cwd.to_owned());
    }

    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "Windows Command Prompt and batch scripts require a local drive workspace",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};

    #[test]
    fn npm_cmd_shim_starts_in_selected_workspace() {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("repo with spaces");
        std::fs::create_dir(&workspace).unwrap();
        let record = root.path().join("launched-cwd.txt");
        let shim = root.path().join("codex.cmd");
        std::fs::write(
            &shim,
            format!("@echo off\r\ncd > \"{}\"\r\n", record.display()),
        )
        .unwrap();

        let canonical = workspace.canonicalize().unwrap();
        let canonical_text = canonical.to_str().unwrap();
        assert!(
            canonical_text.starts_with(r"\\?\"),
            "Windows canonicalization must exercise the device path"
        );
        let launch_cwd = process_cwd(canonical_text, shim.to_str().unwrap()).unwrap();
        assert_eq!(launch_cwd, canonical_text.trim_start_matches(r"\\?\"));
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let mut command = CommandBuilder::new(shim.to_str().unwrap());
        command.cwd(&launch_cwd);
        let mut child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        child.wait().unwrap();

        let actual = std::fs::read_to_string(&record).unwrap();
        assert_eq!(
            std::path::Path::new(actual.trim()).canonicalize().unwrap(),
            canonical,
            "cmd shim did not start in the selected workspace"
        );
    }

    #[test]
    fn command_prompt_starts_in_selected_workspace() {
        use std::io::Read;

        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("repo with spaces & notes");
        std::fs::create_dir(&workspace).unwrap();
        let canonical = workspace.canonicalize().unwrap();
        let canonical_text = canonical.to_str().unwrap();
        let expected = canonical_text
            .strip_prefix(r"\\?\")
            .expect("Windows canonicalization must exercise the device path");
        let cmd = Path::new(&std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        let program = cmd.to_str().unwrap();
        let launch_cwd = process_cwd(canonical_text, program).unwrap();

        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 512,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let mut reader = pair.master.try_clone_reader().unwrap();
        let drain = std::thread::spawn(move || {
            let mut output = Vec::new();
            reader.read_to_end(&mut output).unwrap();
            output
        });
        let mut command = CommandBuilder::new(program);
        command.args(["/D", "/C", "cd"]);
        command.cwd(launch_cwd);
        let mut child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let status = child.wait().unwrap();
        drop(pair.master);
        let output = drain.join().unwrap();
        let output = String::from_utf8_lossy(&output);
        assert!(
            status.success() && output.lines().any(|line| line.ends_with(expected)),
            "Command Prompt did not start in the selected workspace ({status}): {output:?}"
        );
    }

    #[test]
    fn command_prompt_and_shims_need_the_simplified_cwd() {
        let cwd = r"\\?\C:\repo";
        assert_eq!(process_cwd(cwd, "codex.exe").unwrap(), cwd);
        for program in [
            "cmd",
            r"C:\Windows\System32\CmD.ExE",
            "codex.CMD",
            "codex.bat",
        ] {
            assert_eq!(process_cwd(cwd, program).unwrap(), r"C:\repo");
        }
    }

    #[test]
    fn ordinary_drive_workspace_is_preserved() {
        let cwd = r"C:\repo with spaces";
        assert_eq!(process_cwd(cwd, "codex.cmd").unwrap(), cwd);
    }

    #[test]
    fn command_prompt_and_shims_reject_unc_workspaces() {
        for program in ["cmd.exe", "codex.cmd", "codex.bat"] {
            for cwd in [
                r"\\?\UNC\server\share\repo",
                r"\\server\share\repo",
                r"\\?\Volume{fixture}\repo",
            ] {
                assert_eq!(
                    process_cwd(cwd, program).unwrap_err().kind(),
                    io::ErrorKind::InvalidInput
                );
            }
        }
        let unc = r"\\?\UNC\server\share\repo";
        assert_eq!(process_cwd(unc, "codex.exe").unwrap(), unc);
    }
}
