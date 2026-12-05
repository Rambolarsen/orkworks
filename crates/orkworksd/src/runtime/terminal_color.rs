use crate::harness::CommandSpec;

pub(crate) const PROTOCOL_VERSION: u8 = 1;
pub(crate) const REPLY_PROTOCOL_VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TerminalColorMode {
    Light,
    Dark,
}

impl TerminalColorMode {
    fn from_request(value: &serde_json::Value) -> Option<Self> {
        match value.as_str() {
            Some("light") => Some(Self::Light),
            Some("dark") => Some(Self::Dark),
            _ => None,
        }
    }

    pub(crate) fn colorfgbg(self) -> &'static str {
        match self {
            Self::Light => "0;15",
            Self::Dark => "15;0",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) enum TerminalColorReplyPalette {
    #[serde(rename = "phosphor-v1")]
    PhosphorV1,
}

#[cfg(test)]
impl TerminalColorReplyPalette {
    // The bounded writer will use these versioned RGB bytes to format replies.
    pub(super) fn colors(self, mode: TerminalColorMode) -> [[u8; 3]; 2] {
        match (self, mode) {
            (Self::PhosphorV1, TerminalColorMode::Light) => {
                [[0x1f, 0x23, 0x28], [0xf7, 0xf8, 0xf9]]
            }
            (Self::PhosphorV1, TerminalColorMode::Dark) => [[0xc9, 0xce, 0xd6], [0x11, 0x13, 0x19]],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TerminalColorRequest {
    mode: TerminalColorMode,
    supports_managed_replies: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_color_palette_matches_the_renderer_rgb_bytes() {
        let desktop = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop");
        let output = std::process::Command::new("node")
            .current_dir(desktop)
            .args(["--experimental-strip-types", "--input-type=module", "-e", r#"
                import { getTerminalTheme } from './src/terminalTheme.ts';
                const hexToBytes = color => color.slice(1).match(/../g).map(byte => parseInt(byte, 16));
                const result = ['light', 'dark'].map(mode => {
                    const { foreground, background } = getTerminalTheme('phosphor', mode, true);
                    return [hexToBytes(foreground), hexToBytes(background)];
                });
                console.log(JSON.stringify(result));
            "#])
            .output()
            .expect("run the renderer palette fixture with the repository Node version");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let renderer: [[[u8; 3]; 2]; 2] = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            renderer,
            [TerminalColorMode::Light, TerminalColorMode::Dark]
                .map(|mode| TerminalColorReplyPalette::PhosphorV1.colors(mode))
        );
    }

    #[test]
    fn terminal_color_reply_negotiation_keeps_unqualified_commands_legacy() {
        let mode = serde_json::json!("light");
        let version = serde_json::json!(1);
        let command = CommandSpec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "exit 0".into()],
            cwd: "/".into(),
        };
        let request = TerminalColorRequest::from_request(&mode, Some(&version));
        assert!(resolve_launch(request, Some("shell"), &command).is_none());
        #[cfg(unix)]
        assert!(resolve_launch(request, Some(SHELL_FIXTURE_ID), &command).is_none());
    }
}

impl TerminalColorRequest {
    pub(crate) fn from_request(
        mode: &serde_json::Value,
        reply_version: Option<&serde_json::Value>,
    ) -> Option<Self> {
        Some(Self {
            mode: TerminalColorMode::from_request(mode)?,
            supports_managed_replies: reply_version.and_then(serde_json::Value::as_u64)
                == Some(u64::from(REPLY_PROTOCOL_VERSION)),
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TerminalColorBinding {
    pub(crate) mode: TerminalColorMode,
    pub(crate) reply_palette: Option<TerminalColorReplyPalette>,
}

#[cfg(all(test, unix))]
pub(crate) const SHELL_FIXTURE_ID: &str = "terminal-color-shell-fixture";
#[cfg(all(test, unix))]
pub(crate) const SHELL_FIXTURE_SCRIPT: &str = r#"
if hint=$(/usr/bin/printenv COLORFGBG); then :; else hint='<unset>'; fi
printf 'launch-color=%s\n' "$hint"
read -r line
if [ "$line" = query ]; then
    stty raw -echo -iexten -echonl min 0 time 5 || exit 1
    # A dropped reply is allowed when a dispatch check is inconclusive.
    # Each attempt emits a fresh query after the previous 250 ms window.
    for attempt in 1 2 3 4; do
        printf '\033]11;?\007'
        answer=$(dd bs=1 count=25 2>/dev/null | od -An -v -tx1)
        if [ -n "$answer" ]; then
            printf 'background=%s\n' "$answer"
            break
        fi
    done
fi
"#;

pub(crate) fn resolve_launch(
    requested: Option<TerminalColorRequest>,
    harness_id: Option<&str>,
    command: &CommandSpec,
) -> Option<TerminalColorBinding> {
    #[cfg(all(test, unix))]
    let qualified = harness_id == Some(SHELL_FIXTURE_ID)
        && command.program == "/bin/sh"
        && command.args == ["-c", SHELL_FIXTURE_SCRIPT];

    // A production reader needs exact executable, version, launcher, platform,
    // and theme evidence before it can opt into this runtime contract.
    #[cfg(not(all(test, unix)))]
    let qualified = {
        let _ = (harness_id, command);
        false
    };

    let request = requested?;
    qualified.then_some(TerminalColorBinding {
        mode: request.mode,
        reply_palette: request
            .supports_managed_replies
            .then_some(TerminalColorReplyPalette::PhosphorV1),
    })
}
